//! Pull a public subscription into a private preview. HTTP requires explicit
//! consent for each manual pull or an explicit schedule, and no TLS downgrade.
mod smart;
use crate::{
    config::{self, Config, Mode, Result, Udp},
    system as sys,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
pub(crate) use smart::{identity, tick};
use std::{
    fs,
    io::{Read, Write},
    net::{IpAddr, ToSocketAddrs},
    path::Path,
    process::Stdio,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const MAX: usize = 2 * 1024 * 1024;
const BAD: &str = "请输入完整的公网 HTTP 或 HTTPS 订阅链接，不包含账号、片段或空格。";
const PRIVATE: &str = "订阅地址必须指向公网服务，内网和本机地址不可用。";
const CONSENT: &str = "HTTP 会明文传输订阅链接和节点信息，请先确认允许本次 HTTP 拉取。";
const DOWNGRADE: &str = "已阻止从 HTTPS 跳转到明文 HTTP，请检查订阅链接。";
const DOWNLOAD: &str = "拉取失败，请检查订阅链接和路由器网络。已保留原设置。";
const EXPIRED: &str = "订阅已经更新或被移除，请刷新节点列表。";

#[derive(Serialize, Deserialize, Clone)]
pub struct Source {
    #[serde(default)]
    url: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    label: String,
    pub updated: u64,
    pub count: usize,
}
#[derive(Deserialize, Clone)]
pub struct Selection {
    pub token: String,
    pub index: usize,
}
#[derive(Serialize, Deserialize)]
struct Removed {
    index: usize,
    key: String,
    node: Value,
}
#[derive(Serialize, Deserialize)]
pub struct Catalog {
    #[serde(default)]
    meta: smart::Metadata,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    trash: Vec<Removed>,
    pub keys: Vec<String>,
    source: Source,
    token: String,
    pub nodes: Vec<Value>,
    skipped: usize,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
impl Source {
    pub fn public(&self) -> Value {
        let (host, scheme, port) = authority(&self.url)
            .map(|a| (a.host, a.scheme, a.port))
            .unwrap_or(("", "", 0));
        json!({"host":host,"scheme":scheme,"port":port,"updated":self.updated,"count":self.count,"id":self.id,"label":self.label})
    }
}
fn public_ip(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v) => {
            let [a, b, c, _] = v.octets();
            !(v.is_private()
                || v.is_loopback()
                || v.is_link_local()
                || v.is_unspecified()
                || v.is_multicast()
                || v.is_documentation()
                || a == 0
                || a >= 224
                || a == 100 && (64..=127).contains(&b)
                || a == 198 && (b == 18 || b == 19)
                || a == 192 && b == 0 && c == 0)
        }
        IpAddr::V6(v) => {
            let p = v.segments();
            p[0] & 0xe000 == 0x2000
                && p[0] != 0x2002
                && !(p[0] == 0x2001 && (p[1] == 0xdb8 || p[1] < 0x200))
        }
    }
}

#[derive(Debug, PartialEq)]
struct Endpoint<'a> {
    scheme: &'static str,
    host: &'a str,
    port: u16,
}

fn authority(url: &str) -> Result<Endpoint<'_>> {
    if !url.is_ascii()
        || url.len() > 4096
        || url
            .bytes()
            .any(|c| c <= 32 || c == 127 || matches!(c, b'"' | b'\\' | b'#'))
    {
        return Err(BAD);
    }
    let (protocol, rest) = url.split_once("://").ok_or(BAD)?;
    let (scheme, default_port) = if protocol.eq_ignore_ascii_case("https") {
        ("https", 443)
    } else if protocol.eq_ignore_ascii_case("http") {
        ("http", 80)
    } else {
        return Err(BAD);
    };
    let host = rest.split(['/', '?']).next().ok_or(BAD)?;
    let (name, p) = if let Some((n, p)) = host.rsplit_once(':') {
        if !p.bytes().all(|b| b.is_ascii_digit()) {
            return Err(BAD);
        }
        (n, p.parse::<u16>().ok().filter(|p| *p != 0).ok_or(BAD)?)
    } else {
        (host, default_port)
    };
    if !phoneproxy_common::valid_host(name)
        || !name.contains('.')
        || name.ends_with('.')
        || name.contains(':')
        || name.to_ascii_lowercase().ends_with(".local")
        || name.to_ascii_lowercase().ends_with(".lan")
        || name
            .split('.')
            .any(|p| p.starts_with("0x") || p.starts_with("0X"))
    {
        return Err(BAD);
    }
    if let Ok(ip) = name.parse::<IpAddr>() {
        if !public_ip(ip) {
            return Err(PRIVATE);
        }
    }
    Ok(Endpoint {
        scheme,
        host: name,
        port: p,
    })
}

fn checked_hop(url: &str, allow_http: bool, tls_seen: bool) -> Result<Endpoint<'_>> {
    let endpoint = authority(url)?;
    if endpoint.scheme == "http" {
        if tls_seen {
            return Err(DOWNGRADE);
        }
        if !allow_http {
            return Err(CONSENT);
        }
    }
    Ok(endpoint)
}

// Resolve, validate and pin each hop. curl sees no subscription token in
// argv or the environment, and cannot follow an unchecked redirect.
fn fetch(url: &str, allow_http: bool) -> Result<(String, Option<smart::Quota>)> {
    let mut current = url.to_owned();
    let start = Instant::now();
    let mut tls_seen = false;
    for _ in 0..4 {
        let Endpoint { host, port, scheme } = checked_hop(&current, allow_http, tls_seen)?;
        tls_seen |= scheme == "https";
        let ips: Vec<_> = (host, port)
            .to_socket_addrs()
            .map_err(|_| "无法解析订阅服务器的域名。")?
            .collect();
        if ips.is_empty() || ips.iter().any(|x| !public_ip(x.ip())) {
            return Err(PRIVATE);
        }
        let mut pins = Vec::new();
        for a in ips.iter().take(6) {
            let s = match a.ip() {
                IpAddr::V4(v) => v.to_string(),
                IpAddr::V6(v) => format!("[{v}]"),
            };
            if !pins.contains(&s) {
                pins.push(s);
            }
        }
        let timeout = 14_u64.saturating_sub(start.elapsed().as_secs());
        if timeout == 0 {
            return Err("订阅服务器响应超时。");
        }
        let mut child = sys::command("curl")
            .args([
                "-q",
                "--silent",
                "--globoff",
                "--proto",
                if tls_seen { "=https" } else { "=http" },
                "--noproxy",
                "*",
                "--compressed",
                "--connect-timeout",
                "5",
                "--max-time",
                &timeout.to_string(),
                "--max-filesize",
                &MAX.to_string(),
                "--user-agent",
                "Clash.Meta/1.19.36",
                "--write-out",
                "\n%{http_code}\t%{redirect_url}\t%header{subscription-userinfo}",
                "--config",
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|_| "路由器缺少 curl。请安装 curl 和 ca-bundle，或改用粘贴配置。")?;
        let command = format!(
            "resolve = \"{host}:{port}:{}\"\nurl = \"{current}\"\n",
            pins.join(",")
        );
        let sent = child
            .stdin
            .take()
            .is_some_and(|mut p| p.write_all(command.as_bytes()).is_ok());
        let mut bytes = Vec::new();
        let read = child.stdout.take().is_some_and(|out| {
            out.take((MAX + 8192) as u64)
                .read_to_end(&mut bytes)
                .is_ok()
        });
        if !sent || !read || bytes.len() >= MAX + 8192 {
            let _ = child.kill();
            let _ = child.wait();
            return Err(DOWNLOAD);
        }
        let done = child.wait().map_err(|_| DOWNLOAD)?;
        if !done.success() {
            return Err(match done.code() {
                Some(28) => "拉取订阅超时，请检查路由器直连网络。",
                Some(60) => "订阅服务器证书验证失败，请检查系统时间和 CA 证书。",
                Some(63) => "订阅内容大于 2 MiB。",
                _ => DOWNLOAD,
            });
        }
        let pos = bytes.iter().rposition(|&x| x == b'\n').ok_or(DOWNLOAD)?;
        let trailer = std::str::from_utf8(&bytes[pos + 1..]).map_err(|_| DOWNLOAD)?;
        let (code, rest) = trailer.split_once('\t').ok_or(DOWNLOAD)?;
        let (next, header) = rest.split_once('\t').ok_or(DOWNLOAD)?;
        let info = smart::quota(header);
        match code {
            "200" => {
                if pos > MAX {
                    return Err("订阅内容大于 2 MiB。");
                }
                bytes.truncate(pos);
                return Ok((
                    String::from_utf8(bytes).map_err(|_| "订阅内容不是 UTF-8 格式。")?,
                    info,
                ));
            }
            "301" | "302" | "303" | "307" | "308" => current = next.to_string(),
            "401" | "403" => return Err("订阅访问被拒绝，请检查链接是否已过期。"),
            "404" => return Err("订阅地址不存在，请检查路径。"),
            "429" => return Err("订阅请求过于频繁，请稍后再试。"),
            _ => return Err(DOWNLOAD),
        }
    }
    Err("订阅重定向过多。")
}

impl Catalog {
    fn parse(url: String, raw: &str, token: String) -> Result<Self> {
        let Value::Array(values) = phoneproxy_import::parse(0, raw)? else {
            return Err(DOWNLOAD);
        };
        let total = values.len();
        let mut bytes = 0;
        let mut nodes = Vec::new();
        for node in values {
            if let Ok(valid) = config::clean_node(Mode::Mihomo, Udp::Block, node) {
                let size = serde_json::to_vec(&valid).map_err(|_| DOWNLOAD)?.len();
                if nodes.len() >= 512 || bytes + size > MAX {
                    break;
                }
                bytes += size;
                nodes.push(valid);
            }
        }
        if nodes.is_empty() {
            return Err("订阅未提供可独立使用的代理节点。请使用 Clash Meta 订阅。");
        }
        let count = nodes.len();
        Ok(Self {
            trash: vec![],
            meta: Default::default(),
            keys: (0..count)
                .map(|_| random_id())
                .collect::<Result<Vec<_>>>()?,
            source: Source {
                id: random_id()?,
                label: String::new(),
                url,
                updated: now(),
                count,
            },
            token,
            nodes,
            skipped: total - count,
        })
    }
    fn response(&self) -> Value {
        let nodes: Vec<_> = self
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                json!({
                    "id":self.keys[i],"favorite":self.favorite(&self.keys[i]),"index":i,"type":n["type"],
                    "name":n["name"].as_str().unwrap_or("").chars().take(96).collect::<String>(),
                    "udp":n["udp"]!=false&&!matches!(n["type"].as_str(),Some("http"|"ssh"))
                })
            })
            .collect();
        let trash=self.trash.iter().map(|t|json!({"id":t.key,"name":t.node["name"].as_str().unwrap_or_default().chars().take(96).collect::<String>(),"type":t.node["type"]})).collect::<Vec<_>>();
        json!({"ok":true,"source":self.description(),"token":self.token,"nodes":nodes,"skipped":self.skipped,"removed":self.trash.len(),"trash":trash})
    }

    // Move entries out of the usable catalog without throwing away credentials.
    // Running configuration and persistent references always win over tests.
    fn partition(&mut self, removed: &std::collections::BTreeSet<String>) {
        for i in (0..self.keys.len()).rev() {
            if removed.contains(&self.keys[i]) {
                self.trash.push(Removed {
                    index: i,
                    key: self.keys.remove(i),
                    node: self.nodes.remove(i),
                });
            }
        }
        self.source.count = self.nodes.len();
    }
    fn restore(&mut self) {
        while let Some(entry) = self.trash.pop() {
            let pos = entry.index.min(self.nodes.len());
            self.nodes.insert(pos, entry.node);
            self.keys.insert(pos, entry.key);
        }
        self.source.count = self.nodes.len();
    }
    fn protected(&self, i: usize, c: &Config) -> bool {
        let id = &self.keys[i];
        self.favorite(id) || self.bound(i, c)
    }
    fn bound(&self, i: usize, c: &Config) -> bool {
        let id = &self.keys[i];
        c.primary_id.as_ref() == Some(id)
            || (c.primary_id.is_none() && c.node.as_ref() == Some(&self.nodes[i]))
            || c.snapshots.contains_key(id)
    }
    fn cleanup(
        &mut self,
        c: &Config,
        batch: &str,
        skip: &[String],
        tests: &Value,
        ts: u64,
    ) -> Result<usize> {
        if !valid_id(batch) {
            return Err("请先完成本轮双站复测。");
        }
        let mut remove = std::collections::BTreeSet::new();
        let mut healthy = false;
        for (i, id) in self.keys.iter().enumerate() {
            let t = &tests[id];
            let Some(time) = t["time"].as_u64() else {
                continue;
            };
            if t["batch"] != batch
                || t["verified"] != true
                || t["attempts"] != 2
                || t["version"] != self.token
                || time > ts
                || ts - time > 7200
            {
                continue;
            }
            if t["alive"] == true {
                healthy = true;
                continue;
            }
            if t["alive"] == false
                && t["passed"] == 0
                && !self.protected(i, c)
                && !skip.contains(id)
            {
                remove.insert(id.clone());
            }
        }
        if !healthy {
            return Err("没有节点通过本轮复测，可能是网络异常。未清理任何节点。");
        }
        self.partition(&remove);
        Ok(remove.len())
    }

    fn replace_metadata(&mut self, old: &Self) {
        self.source.id.clone_from(&old.source.id);
        self.source.label.clone_from(&old.source.label);
        // Identical nodes keep their ID when the provider changes ordering.
        // A changed credential or address never silently reassigns a device.
        let mut used = vec![false; old.nodes.len()];
        let mut retained = vec![false; self.nodes.len()];
        for (i, node) in self.nodes.iter().enumerate() {
            if let Some(j) = old
                .nodes
                .iter()
                .enumerate()
                .position(|(j, n)| !used[j] && node == n)
            {
                used[j] = true;
                retained[i] = true;
                self.keys[i].clone_from(&old.keys[j]);
            }
        }
        let mut exclude = std::collections::BTreeSet::new();
        for old in &old.trash {
            if let Some((i, _)) = self.nodes.iter().enumerate().find(|(i, n)| {
                !retained[*i] && *n == &old.node && !exclude.contains(&self.keys[*i])
            }) {
                self.keys[i].clone_from(&old.key);
                exclude.insert(old.key.clone());
            }
        }
        self.partition(&exclude);
        self.inherit(old);
    }
}

const LIBRARY: &str = "/etc/phoneproxy/subscriptions";
const READ_ERR: &str = "无法读取本地订阅。已保留原始文件，请检查磁盘与权限。";
pub fn valid_id(id: &str) -> bool {
    id.len() == 24 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn random_id() -> Result<String> {
    let mut b = [0u8; 12];
    fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut b))
        .map_err(|_| READ_ERR)?;
    Ok(b.iter().map(|v| format!("{v:02x}")).collect())
}

fn catalog_path(dir: &Path, id: &str) -> Result<std::path::PathBuf> {
    if !valid_id(id) {
        return Err(EXPIRED);
    }
    Ok(dir.join(format!("{id}.json")))
}

fn load_catalog(dir: &Path, id: &str) -> Result<Catalog> {
    let p = catalog_path(dir, id)?;
    let meta = fs::symlink_metadata(&p).map_err(|_| EXPIRED)?;
    if !meta.is_file() || meta.len() > (MAX + 65536) as u64 {
        return Err(READ_ERR);
    }
    let c: Catalog =
        serde_json::from_slice(&fs::read(&p).map_err(|_| READ_ERR)?).map_err(|_| READ_ERR)?;
    if c.source.id != id
        || c.nodes.is_empty()
        || c.nodes.len() != c.keys.len()
        || c.keys.iter().any(|k| !valid_id(k))
        || c.nodes.len() + c.trash.len() > 512
        || c.trash.iter().any(|e| !valid_id(&e.key))
    {
        return Err(READ_ERR);
    }
    Ok(c)
}

fn ids(dir: &Path) -> Result<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Ok(list) => list,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        _ => return Err(READ_ERR),
    };
    let mut ids = Vec::new();
    for f in entries {
        let path = f.map_err(|_| READ_ERR)?.path();
        if let Some(id) = path
            .file_name()
            .and_then(|v| v.to_str())
            .and_then(|v| v.strip_suffix(".json"))
            .filter(|v| valid_id(v))
        {
            ids.push(id.to_string());
        }
    }
    ids.sort();
    Ok(ids)
}
fn save_catalog(dir: &Path, c: &Catalog) -> Result<()> {
    sys::private_dir(dir)?;
    let path = catalog_path(dir, &c.source.id)?;
    let bytes = serde_json::to_vec(c).map_err(|_| sys::WRITE_ERROR)?;
    if bytes.len() > MAX + 65536 {
        return Err("订阅列表过大，已保留上次的节点。");
    }
    sys::write(&path, &bytes)
}
pub fn summaries() -> Result<Value> {
    let dir = Path::new(LIBRARY);
    let mut feeds = Vec::new();
    for id in ids(dir)? {
        let c = load_catalog(dir, &id)?;
        feeds.push(c.description());
    }
    feeds.sort_by_key(|v| std::cmp::Reverse(v["updated"].as_u64().unwrap_or(0)));
    Ok(Value::Array(feeds))
}
pub fn visit(mut f: impl FnMut(Catalog)) -> Result<()> {
    let dir = Path::new(LIBRARY);
    for id in ids(dir)? {
        f(load_catalog(dir, &id)?);
    }
    Ok(())
}
pub fn lookup_many(wanted: &[String]) -> Result<std::collections::BTreeMap<String, Value>> {
    let mut found = std::collections::BTreeMap::new();
    if wanted.is_empty() {
        return Ok(found);
    }
    let dir = Path::new(LIBRARY);
    for id in ids(dir)? {
        let c = load_catalog(dir, &id)?;
        for (k, n) in c.keys.into_iter().zip(c.nodes) {
            if wanted.contains(&k) {
                found.insert(k, n);
            }
        }
    }
    Ok(found)
}
pub fn by_token(token: &str) -> Result<Catalog> {
    if !valid_id(token) {
        return Err(EXPIRED);
    }
    let dir = Path::new(LIBRARY);
    for id in ids(dir)? {
        let c = load_catalog(dir, &id)?;
        if c.token == token {
            return Ok(c);
        }
    }
    Err(EXPIRED)
}

fn source_for(dir: &Path, url: &str) -> Result<Option<Catalog>> {
    for id in ids(dir)? {
        let c = load_catalog(dir, &id)?;
        if c.source.url == url {
            return Ok(Some(c));
        }
    }
    Ok(None)
}

pub fn nodes(raw: &str) -> Result<Value> {
    let form: Value = serde_json::from_str(raw).map_err(|_| BAD)?;
    let id = form["id"].as_str().ok_or(EXPIRED)?;
    let c = load_catalog(Path::new(LIBRARY), id)?;
    let mut reply = c.response();
    let active = sys::load()?;
    reply["currentId"] = json!(active
        .node
        .as_ref()
        .and_then(|n| c.nodes.iter().position(|v| v == n))
        .map(|i| &c.keys[i]));
    reply["protected"] = json!(c
        .keys
        .iter()
        .enumerate()
        .filter(|(i, _)| c.protected(*i, &active))
        .map(|(_, id)| id)
        .collect::<Vec<_>>());
    reply["tests"] = crate::bench::history(&c.keys);
    Ok(reply)
}
pub fn manage(raw: &str) -> Result<Value> {
    let _lock = sys::lock("subscribe.lock", false)?;
    let _settings = sys::lock("config.lock", false)?;
    let form: Value = serde_json::from_str(raw).map_err(|_| BAD)?;
    let id = form["id"].as_str().ok_or(EXPIRED)?;
    let dir = Path::new(LIBRARY);
    let mut c = load_catalog(dir, id)?;
    if form["token"] != c.token {
        return Err(EXPIRED);
    }
    match form["op"].as_str() {
        Some(op @ ("commit" | "cancel")) => {
            return smart::preview_action(&c, op, form["label"].as_str().unwrap_or_default())
        }
        Some(op @ ("favorite" | "dedup" | "duplicates" | "recover")) => {
            return smart::manage_nodes(&mut c, &form, op)
        }
        Some("schedule") => smart::configure(&mut c, &form)?,

        Some("prune") | Some("restore") => {
            let count = if form["op"] == "restore" {
                let n = c.trash.len();
                c.restore();
                n
            } else {
                let skip: Vec<String> =
                    serde_json::from_str(form["skip"].as_str().unwrap_or("[]")).map_err(|_| BAD)?;
                let tests = crate::bench::history(&c.keys);
                c.cleanup(
                    &sys::load()?,
                    form["batch"].as_str().unwrap_or_default(),
                    &skip,
                    &tests,
                    now(),
                )?
            };
            if count > 0 {
                c.token = random_id()?;
                save_catalog(dir, &c)?;
                crate::dynamic::queue();
            }
            return Ok(
                json!({"ok":true,"changed":count,"removed":c.trash.len(),"remaining":c.nodes.len()}),
            );
        }
        Some("rename") => {
            let name = form["label"].as_str().unwrap_or("").trim();
            if name.chars().any(char::is_control)
                || name.chars().count() > 48
                || name.contains("://")
            {
                return Err("请输入 48 字以内的订阅备注，不要填写链接。");
            }
            c.source.label = name.to_string();
            save_catalog(dir, &c)?;
        }
        Some("remove") => {
            let cfg = sys::load()?;
            if cfg
                .subscription
                .as_ref()
                .is_some_and(|sub| sub.url == c.source.url)
                || c.keys.iter().any(|k| cfg.snapshots.contains_key(k))
                || cfg.egress.as_ref().is_some_and(|p| {
                    p.groups
                        .iter()
                        .any(|g| g.dynamic.as_ref().is_some_and(|f| f.source == id))
                })
            {
                return Err("当前配置还在使用此订阅，请先检查主节点、设备绑定、代理组和分流规则。");
            }
            fs::remove_file(catalog_path(dir, id)?).map_err(|_| sys::WRITE_ERROR)?;
            sys::remove("next-feed-check");
            crate::dynamic::queue();
        }
        _ => return Err("未知订阅操作。"),
    }
    Ok(json!({"ok":true,"feeds":summaries()?}))
}
pub fn pull(raw: &str) -> Result<Value> {
    #[derive(Deserialize, Default)]
    #[serde(default, rename_all = "camelCase")]
    struct Request {
        url: String,
        id: String,
        cached: bool,
        allow_http: bool,
        preview: bool,
    }
    let form: Request = serde_json::from_str(raw).map_err(|_| BAD)?;
    let _lock = sys::lock("subscribe.lock", false)?;
    let dir = Path::new(LIBRARY);
    let (url, existing) = if !form.id.is_empty() {
        if !form.url.trim().is_empty() {
            return Err(BAD);
        }
        let c = load_catalog(dir, &form.id)?;
        (c.source.url.clone(), Some(c))
    } else {
        let url = if form.url.trim().is_empty() {
            sys::load()?.subscription.ok_or("请先输入订阅链接。")?.url
        } else {
            form.url.trim().to_owned()
        };
        let c = source_for(dir, &url)?;
        (url, c)
    };
    if form.cached {
        return existing
            .map(|c| c.response())
            .ok_or("本机尚未保存完整列表，请先更新订阅。");
    }
    if existing.is_none() && ids(dir)?.len() >= 8 {
        return Err("已保存 8 个订阅，请先删除不用的订阅。");
    }
    let (data, quota) = fetch(&url, form.allow_http)?;
    let mut c = Catalog::parse(url, &data, random_id()?)?;
    c.meta.quota = quota;
    if let Some(prev) = existing {
        c.replace_metadata(&prev);
        if !c.nodes.is_empty() {
            c.meta.diff = Some(c.diff(&prev, &sys::load()?));
            if form.preview {
                return smart::preview(c);
            }
        }
    }
    if c.nodes.is_empty() {
        return Err("更新结果中没有可用的未清理节点，已保留原列表。");
    }
    sys::private_dir(Path::new("/etc/phoneproxy"))?;
    smart::commit(&c)?;
    let mut result = c.response();
    result["feeds"] = summaries()?;
    Ok(result)
}

/// A local, read-only diagnostic. Do not generate a token, use or replace
/// the preview cache, return node details, or open a connection to any node.
pub fn check(url: &str, allow_http: bool) -> Result<Value> {
    let url = url.trim();
    let (raw, _) = fetch(url, allow_http)?;
    let catalog = Catalog::parse(url.to_owned(), &raw, String::new())?;
    let mut types = std::collections::BTreeMap::new();
    for node in &catalog.nodes {
        if let Some(protocol) = node["type"].as_str() {
            *types.entry(protocol).or_insert(0_usize) += 1;
        }
    }
    Ok(json!({"ok":true,"count":catalog.nodes.len(),"types":types,"skipped":catalog.skipped}))
}
pub fn resolve(next: &mut Config, old: &Config) -> Result<()> {
    // A request can reference a preview by opaque token and index. Neither a
    // submitted URL nor a browser-supplied node may substitute its contents.
    next.subscription = None;
    if next.mode == Mode::Tailscale {
        let id = next
            .primary_id
            .take()
            .or_else(|| old.primary_id.clone())
            .ok_or("请先添加 Tailscale 出口。")?;
        next.node = Some(crate::tailnet::lookup(&id)?);
        next.primary_id = Some(id);
        next.selection = None;
        return Ok(());
    }
    next.primary_id = None;
    if next.mode != Mode::Subscription {
        return Ok(());
    }
    if let Some(sel) = next.selection.take() {
        let catalog = by_token(&sel.token)?;
        if sel.token.is_empty() || sel.token != catalog.token {
            return Err(EXPIRED);
        }
        next.primary_id = Some(catalog.keys.get(sel.index).ok_or(EXPIRED)?.clone());
        next.node = Some(catalog.nodes.into_iter().nth(sel.index).ok_or(EXPIRED)?);
        next.subscription = Some(catalog.source);
    } else if old.mode == Mode::Subscription {
        next.primary_id.clone_from(&old.primary_id);
        next.node.clone_from(&old.node);
        next.subscription.clone_from(&old.subscription);
    } else {
        return Err("请拉取订阅并选择节点。");
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cleanup_uses_real_current_tests_and_preserves_referenced_nodes() {
        let url = "https://example.test/list";
        let raw = (0..7)
            .map(|i| {
                format!(
                    "  - {{name: test-{i}, type: http, server: test.example, port: {}}}",
                    8100 + i
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let raw = format!("proxies:\n{raw}");
        let mut feed = Catalog::parse(url.into(), &raw, random_id().unwrap()).unwrap();
        let batch = random_id().unwrap();
        let original = feed.keys.clone();
        let mut config = Config {
            primary_id: Some(original[0].clone()),
            node: Some(feed.nodes[0].clone()),
            ..Default::default()
        };
        config
            .snapshots
            .insert(original[1].clone(), feed.nodes[1].clone());
        let mut history = json!({});
        for id in &original {
            history[id] = json!({"time":10000,"batch":batch,"version":feed.token,"attempts":2,"verified":true,"alive":false,"passed":0});
        }
        assert!(feed.cleanup(&config, &batch, &[], &history, 10000).is_err());
        assert_eq!(feed.keys, original);
        history[&original[6]]["alive"] = json!(true);
        history[&original[6]]["passed"] = json!(1);
        history[&original[4]]["time"] = json!(1);
        history[&original[5]]["version"] = json!("old");
        let draft = vec![original[3].clone()];
        assert_eq!(
            feed.cleanup(&config, &batch, &draft, &history, 10000),
            Ok(1)
        );
        assert!(!feed.keys.contains(&original[2]));
        assert_eq!(feed.trash.len(), 1);
        let mut refreshed = Catalog::parse(url.into(), &raw, random_id().unwrap()).unwrap();
        refreshed.replace_metadata(&feed);
        assert_eq!(refreshed.keys, feed.keys);
        refreshed.restore();
        assert_eq!(refreshed.keys, original);
        assert_eq!(refreshed.source.count, 7);
    }
    #[test]
    fn identical_duplicates_keep_the_used_id_before_discarded_copies() {
        let node = "{type: http, name: Duplicate, server: demo.invalid, port: 3128}";
        let url = "https://example.test/";
        let mut original = Catalog::parse(
            url.into(),
            &format!("[{node}, {node}]"),
            random_id().unwrap(),
        )
        .unwrap();
        let keep = original.keys[0].clone();
        let remove = original.keys[1].clone();
        original.partition(&std::collections::BTreeSet::from([remove.clone()]));
        let mut refreshed = Catalog::parse(
            url.into(),
            &format!("[{node}, {node}]"),
            random_id().unwrap(),
        )
        .unwrap();
        refreshed.replace_metadata(&original);
        assert_eq!(refreshed.keys, std::slice::from_ref(&keep));
        assert_eq!(refreshed.trash[0].key, remove);
        let mut single =
            Catalog::parse(url.into(), &format!("[{node}]"), random_id().unwrap()).unwrap();
        single.replace_metadata(&original);
        assert_eq!(single.keys, [keep]);
        assert!(single.trash.is_empty());
    }
    #[test]
    fn saved_feed_survives_age_reorder_and_failed_replacement() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("feeds");
        let url = "https://service.example/fixture-only";
        let a = "{type: socks5, name: North, server: north.example, port: 1080}";
        let b = "{type: http, name: South, server: south.example, port: 8080}";
        let mut feed =
            Catalog::parse(url.into(), &format!("[{a}, {b}]"), random_id().unwrap()).unwrap();
        feed.source.updated = 1;
        save_catalog(&dir, &feed).unwrap();
        let path = catalog_path(&dir, &feed.source.id).unwrap();
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        let restored = load_catalog(&dir, &feed.source.id).unwrap();
        assert_eq!(restored.response(), feed.response());
        assert!(Catalog::parse(url.into(), "proxies: []", random_id().unwrap()).is_err());
        assert_eq!(
            load_catalog(&dir, &feed.source.id).unwrap().token,
            feed.token
        );
        let mut refresh =
            Catalog::parse(url.into(), &format!("[{b}, {a}]"), random_id().unwrap()).unwrap();
        refresh.replace_metadata(&feed);
        assert_eq!(refresh.source.id, feed.source.id);
        assert_eq!(refresh.keys[1], feed.keys[0]);
        assert_ne!(refresh.token, feed.token);
        save_catalog(&dir, &refresh).unwrap();
        assert_eq!(ids(&dir).unwrap().len(), 1);
        assert!(!refresh.response().to_string().contains("north.example"));
        assert!(!refresh.response().to_string().contains("fixture-only"));
        assert!(catalog_path(&dir, "../config").is_err());
        let mut replaced = Catalog::parse(
            url.into(),
            &format!("[{}]", a.replace("north.example", "new.example")),
            random_id().unwrap(),
        )
        .unwrap();
        replaced.replace_metadata(&refresh);
        assert!(!refresh.keys.contains(&replaced.keys[0]));
    }
    #[test]
    fn plain_http_is_per_request_and_cannot_downgrade_tls() {
        let url = "http://1.1.1.1:11111/opaque/clmi.yaml?token=fixture";
        assert_eq!(checked_hop(url, false, false), Err(CONSENT));
        assert_eq!(checked_hop(url, true, true), Err(DOWNGRADE));
        assert_eq!(checked_hop(url, false, true), Err(DOWNGRADE));
        assert_eq!(
            checked_hop(url, true, false).unwrap(),
            Endpoint {
                scheme: "http",
                host: "1.1.1.1",
                port: 11111
            }
        );
        assert_eq!(authority("HTTP://feed.example/a").unwrap().port, 80);
        assert_eq!(
            checked_hop("https://feed.example/a", false, false)
                .unwrap()
                .port,
            443
        );
        assert_eq!(
            checked_hop("HTTPS://feed.example:8443/a", true, true)
                .unwrap()
                .port,
            8443
        );
        let source = Source {
            id: String::new(),
            label: String::new(),
            url: url.into(),
            updated: 10,
            count: 3,
        };
        assert_eq!(
            source.public(),
            json!({"host":"1.1.1.1","port":11111,"scheme":"http","updated":10,"count":3,"id":"","label":""})
        );
        assert_eq!(check(url, false), Err(CONSENT));
    }
    #[test]
    fn block_local_and_ambiguous_destinations() {
        for u in [
            "http://127.0.0.1:11111/clmi.yaml",
            "http://localhost",
            "http://192.168.1.1/",
            "http://100.64.0.1/",
            "http://intranet.LAN/",
            "http://a.example:0/",
            "http://a.example:65536/",
            "http://user@a.example/",
            "https://127.0.0.1",
            "https://192.168.1.1/",
            "https://0x7f.1/",
            "https://127.1/",
            "https://a.test:+443/",
            "https://169.254.169.254/",
            "https://[::1]/",
            "https://token@example.test/x",
            "https://a.test/a\nurl = x",
            "https://localhost/",
            "file:///a",
        ] {
            assert!(authority(u).is_err(), "{u}");
        }
        assert!(!public_ip("::ffff:127.0.0.1".parse().unwrap()));
        assert!(!public_ip("fc00::5".parse().unwrap()));
        assert!(!public_ip("192.0.0.8".parse().unwrap()));
        assert!(public_ip("192.0.43.8".parse().unwrap()));
        assert!(public_ip("1.1.1.1".parse().unwrap()));
    }
    #[test]
    fn preview_and_saved_config_hide_secrets() {
        let catalog=Catalog::parse("https://demo.example/token?secret=fixture".into(),
   "proxies:\n - {name: one, type: socks5, server: proxy.example, port: 443, password: secret-1}\n - {name: two, type: http, server: proxy.example, port: 3128, password: secret-2}","id".into()).unwrap();
        let response = catalog.response();
        assert_eq!(response["nodes"][1]["udp"], false);
        assert!(!response.to_string().contains("secret"));
        let cfg = Config {
            mode: Mode::Subscription,
            subscription: Some(catalog.source),
            node: Some(catalog.nodes[1].clone()),
            ..Default::default()
        };
        assert!(!cfg.public().to_string().contains("secret"));
        assert!(cfg.mihomo().unwrap()["proxies"][0]["password"] == "secret-2");
    }
}
