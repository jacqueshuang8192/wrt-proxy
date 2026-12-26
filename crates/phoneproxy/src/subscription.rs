//! Pull a public subscription into a private preview. HTTP requires explicit
//! consent for each pull and TLS must never be downgraded by a redirect.
use crate::{
    config::{self, Config, Mode, Result, Udp},
    system as sys,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs,
    io::{Read, Write},
    net::{IpAddr, ToSocketAddrs},
    process::Stdio,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const MAX: usize = 2 * 1024 * 1024;
const BAD: &str = "请输入完整的公网 HTTP 或 HTTPS 订阅链接，不包含账号、片段或空格。";
const PRIVATE: &str = "订阅地址必须指向公网服务，内网和本机地址不可用。";
const CONSENT: &str = "HTTP 会明文传输订阅链接和节点信息，请先确认允许本次 HTTP 拉取。";
const DOWNGRADE: &str = "已阻止从 HTTPS 跳转到明文 HTTP，请检查订阅链接。";
const DOWNLOAD: &str = "拉取失败，请检查订阅链接和路由器网络。已保留原设置。";
const EXPIRED: &str = "订阅预览已更新或过期，请重新拉取并选择节点。";
const CACHE: &str = "catalog.json";
const TTL: u64 = 30 * 60;

#[derive(Serialize, Deserialize, Clone)]
pub struct Source {
    #[serde(default)]
    url: String,
    pub updated: u64,
    pub count: usize,
}
#[derive(Deserialize, Clone)]
pub struct Selection {
    pub token: String,
    pub index: usize,
}
#[derive(Serialize, Deserialize)]
struct Catalog {
    source: Source,
    token: String,
    nodes: Vec<Value>,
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
        json!({"host":host,"scheme":scheme,"port":port,"updated":self.updated,"count":self.count})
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
fn fetch(url: &str, allow_http: bool) -> Result<String> {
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
                "\n%{http_code}\t%{redirect_url}",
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
        let (code, next) = trailer.split_once('\t').ok_or(DOWNLOAD)?;
        match code {
            "200" => {
                if pos > MAX {
                    return Err("订阅内容大于 2 MiB。");
                }
                bytes.truncate(pos);
                return String::from_utf8(bytes).map_err(|_| "订阅内容不是 UTF-8 格式。");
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
            source: Source {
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
        let nodes:Vec<_>=self.nodes.iter().enumerate().map(|(i,n)|json!({
        "index":i,"type":n["type"],"name":n["name"].as_str().unwrap_or("").chars().take(64).collect::<String>(),
        "udp":n["udp"]!=false&&!matches!(n["type"].as_str(),Some("http"|"ssh"))
    })).collect();
        json!({"ok":true,"source":self.source.public(),"token":self.token,"nodes":nodes,"skipped":self.skipped})
    }
    fn cached() -> Result<Self> {
        let value = fs::read(sys::path(CACHE)).map_err(|_| EXPIRED)?;
        let catalog: Self = serde_json::from_slice(&value).map_err(|_| EXPIRED)?;
        if now().saturating_sub(catalog.source.updated) > TTL {
            sys::remove(CACHE);
            return Err(EXPIRED);
        }
        Ok(catalog)
    }
}
pub fn pull(raw: &str) -> Result<Value> {
    #[derive(Deserialize)]
    struct Request {
        #[serde(default)]
        url: String,
        #[serde(default)]
        cached: bool,
        #[serde(default, rename = "allowHttp")]
        allow_http: bool,
    }
    let form: Request = serde_json::from_str(raw).map_err(|_| BAD)?;
    let _lock = sys::lock("subscribe.lock", false)?;
    let url = if form.url.trim().is_empty() {
        sys::load()?.subscription.ok_or("请先输入订阅链接。")?.url
    } else {
        form.url.trim().to_owned()
    };
    if form.cached {
        let c = Catalog::cached()?;
        if c.source.url != url {
            return Err(EXPIRED);
        }
        return Ok(c.response());
    }
    let raw = fetch(&url, form.allow_http)?;
    let id = fs::read_to_string("/proc/sys/kernel/random/uuid").map_err(|_| DOWNLOAD)?;
    let c = Catalog::parse(url, &raw, id.trim().to_owned())?;
    sys::write(
        &sys::path(CACHE),
        &serde_json::to_vec(&c).map_err(|_| DOWNLOAD)?,
    )?;
    Ok(c.response())
}

/// A local, read-only diagnostic. Do not generate a token, use or replace
/// the preview cache, return node details, or open a connection to any node.
pub fn check(url: &str, allow_http: bool) -> Result<Value> {
    let url = url.trim();
    let raw = fetch(url, allow_http)?;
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
    if next.mode != Mode::Subscription {
        return Ok(());
    }
    if let Some(sel) = next.selection.take() {
        let catalog = Catalog::cached()?;
        if sel.token.is_empty() || sel.token != catalog.token {
            return Err(EXPIRED);
        }
        next.node = Some(catalog.nodes.into_iter().nth(sel.index).ok_or(EXPIRED)?);
        next.subscription = Some(catalog.source);
    } else if old.mode == Mode::Subscription {
        next.node.clone_from(&old.node);
        next.subscription.clone_from(&old.subscription);
    } else {
        return Err("请拉取订阅并选择节点。");
    }
    Ok(())
}
pub fn expire() {
    if sys::path(CACHE)
        .metadata()
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age.as_secs() > TTL)
    {
        sys::remove(CACHE);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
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
            url: url.into(),
            updated: 10,
            count: 3,
        };
        assert_eq!(
            source.public(),
            json!({"host":"1.1.1.1","port":11111,"scheme":"http","updated":10,"count":3})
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
