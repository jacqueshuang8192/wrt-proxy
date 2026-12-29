//! Short-lived connection metadata, kept only in the worker's memory.
//! Never store data packets, credentials, HTTP paths or query strings.
use crate::policy::{Action, Decision, Routing};
use crate::{config::Config, system as sys};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    io::{BufRead, BufReader, Read, Write},
    net::{IpAddr, SocketAddr},
    os::unix::net::UnixStream,
    sync::{
        atomic::{AtomicU16, AtomicU64, AtomicU8, Ordering::Relaxed},
        Arc, Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub const EVENTS: &str = "events.sock";
pub const CONTROL: &str = "/var/run/phoneproxy/live/mihomo.sock";
pub const CONNECTED: u8 = 1;
pub const CLOSED: u8 = 2;
pub const REFUSED: u8 = 3;
pub const TIMEOUT: u8 = 4;
pub const BROKEN: u8 = 5;
pub const LIMIT: u8 = 6;
pub const NO_TARGET: u8 = 7;

const COUNT: usize = 120;
const TTL: u64 = 900;
pub type Journal = Arc<Mutex<Book>>;
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Default)]
pub struct Meter {
    pub outlet: std::sync::OnceLock<(String, String)>,
    pub port: AtomicU16,
    pub tx: AtomicU64,
    pub rx: AtomicU64,
    pub stage: AtomicU8,
    pub last: AtomicU64,
    pub first_tx: AtomicU64,
}
impl Meter {
    pub fn update(&self, up: bool, n: u64) {
        if n == 0 {
            return;
        }
        let t = now();
        self.last.store(t, Relaxed);
        if up {
            if self.tx.fetch_add(n, Relaxed) == 0 {
                self.first_tx.store(t, Relaxed);
            }
        } else {
            self.rx.fetch_add(n, Relaxed);
        }
    }
    pub fn status(&self, t: u64) -> (&'static str, &'static str) {
        // A SOCKS handshake or a matching firewall counter never proves return traffic.
        if self.rx.load(Relaxed) > 0 {
            return ("received", "已收到下行数据");
        }
        match self.stage.load(Relaxed) {
            CLOSED | BROKEN if self.tx.load(Relaxed) == 0 => ("idle", "未发送应用数据即关闭"),
            CLOSED => ("empty", "连接已结束，未收到回传"),
            REFUSED => ("failed", "节点拒绝或无法建立隧道"),
            TIMEOUT => ("failed", "连接代理超时"),
            BROKEN => ("failed", "连接中断，未收到回传"),
            LIMIT => ("failed", "路由器并发连接已满"),
            NO_TARGET => ("failed", "无法读取透明代理目标"),
            _ if self.first_tx.load(Relaxed) > 0
                && t.saturating_sub(self.first_tx.load(Relaxed)) >= 12 =>
            {
                ("waiting", "已发送数据，超过 12 秒无回传")
            }
            CONNECTED => ("pending", "已接入代理，等待回传"),
            _ => ("pending", "正在建立连接"),
        }
    }
}
struct Entry {
    stamp: u64,
    id: u64,
    flow: String,
    mac: String,
    source: IpAddr,
    target: String,
    meter: Arc<Meter>,
    decision: Option<Decision>,
    node: Option<String>,
    group: Option<String>,
}
#[derive(Default)]
pub struct Book {
    pub traffic: crate::traffic::Counters,
    primary_alias: Option<String>,
    previous_udp: HashMap<String, (u64, u64)>,
    groups: HashMap<String, String>,
    policy: Routing,
    private: HashMap<String, Routing>,
    labels: std::collections::BTreeMap<String, String>,
    items: VecDeque<Entry>,
    next: u64,
    cleared_udp: Vec<String>,
}

impl Book {
    pub fn journal(c: &Config) -> Journal {
        let mut b = Self::default();
        b.set_policy(c);
        Arc::new(Mutex::new(b))
    }
    pub fn set_policy(&mut self, c: &Config) {
        self.primary_alias = c.primary_id.as_deref().map(crate::egress::alias);
        self.policy = c.routing.clone().unwrap_or_default();
        self.private = c
            .macs
            .iter()
            .filter(|m| !c.paused(m))
            .filter_map(|m| c.private_rules(m).map(|r| (m.clone(), r.clone())))
            .collect();
        self.labels = crate::egress::names(c);
        self.groups.clear();
        if let Some(p) = &c.egress {
            if p.strategy != crate::egress::Strategy::Single {
                self.groups.insert("PhoneProxy".into(), "默认组".into());
            }
            for g in &p.groups {
                self.groups
                    .insert(crate::egress::target_alias(&g.id), g.name.clone());
            }
        }
        self.traffic.configure(c);
    }
    fn add(&mut self, mac: &str, src: IpAddr, target: String, flow: String) -> Arc<Meter> {
        self.next = self.next.wrapping_add(1);
        let meter = Arc::new(Meter::default());
        self.traffic.watch(meter.clone(), mac, !flow.is_empty());
        let policy = self.private.get(mac).unwrap_or(&self.policy);
        self.items.push_front(Entry {
            stamp: now(),
            id: self.next,
            flow,
            mac: mac.into(),
            source: src,
            target,
            meter: meter.clone(),
            node: None,
            group: None,
            decision: if policy.active() {
                None
            } else {
                policy.decision("Match", "", "PhoneProxy")
            },
        });
        self.items.truncate(COUNT);
        meter
    }
    pub fn tcp(&mut self, mac: &str, source: IpAddr, target: Option<SocketAddr>) -> Arc<Meter> {
        self.add(
            mac,
            source.to_canonical(),
            target.map(|t| t.to_string()).unwrap_or_default(),
            String::new(),
        )
    }
    pub fn prune(&mut self) {
        let t = now();
        self.items
            .retain(|e| t.saturating_sub(e.stamp.max(e.meter.last.load(Relaxed))) < TTL);
    }
    pub fn clear(&mut self) {
        self.cleared_udp.extend(
            self.items
                .iter()
                .filter(|e| !e.flow.is_empty())
                .map(|e| e.flow.clone()),
        );
        self.cleared_udp.truncate(COUNT * 2);
        self.items.clear();
    }
    pub fn snapshot(&mut self) -> Value {
        self.prune();
        let t = now();
        let entries: Vec<_> = self
            .items
            .iter()
            .map(|e| {
                let action = e.decision.as_ref().map(|d| d.action);
                let (state, detail) = if action == Some(Action::Reject) {
                    ("rejected", "分流规则拒绝了该连接")
                } else {
                    e.meter.status(t)
                };
                json!({"id":e.id,"time":e.stamp,"last":e.meter.last.load(Relaxed).max(e.stamp),
            "mac":e.mac,"source":e.source.to_string(),"target":e.target,
            "protocol":if e.flow.is_empty(){"TCP"}else{"UDP"},
            "node":e.node,"group":e.group,"route":action.map(Action::name).unwrap_or("unknown"),
            "rule":e.decision.as_ref().map(|d|&d.label),
            "upload":e.meter.tx.load(Relaxed),"download":e.meter.rx.load(Relaxed),
            "state":state,"detail":detail})
            })
            .collect();
        json!({"ok":true,"time":t,"entries":entries,"limit":COUNT,"seconds":TTL,
            "ruleMode":self.policy.active()})
    }
    fn udp(&mut self, rows: &[Value], ips: &HashMap<IpAddr, String>, selected: &[String]) {
        self.cleared_udp
            .retain(|id| rows.iter().any(|r| r["id"] == *id));
        let mut next = HashMap::new();
        for row in rows.iter().take(512) {
            let meta = &row["metadata"];
            if meta["network"] != "udp" || meta["type"] != "TProxy" {
                continue;
            }
            let Some(src) = meta["sourceIP"]
                .as_str()
                .and_then(|s| s.parse::<IpAddr>().ok())
                .map(|v| v.to_canonical())
            else {
                continue;
            };
            if src.is_loopback() || src.is_unspecified() {
                continue;
            }
            let Some(mac) = ips.get(&src).filter(|m| selected.contains(m)).or_else(|| {
                if selected.len() == 1 {
                    selected.first()
                } else {
                    None
                }
            }) else {
                continue;
            };
            let decision = self.private.get(mac).unwrap_or(&self.policy).decision(
                row["rule"].as_str().unwrap_or_default(),
                row["rulePayload"].as_str().unwrap_or_default(),
                row["chains"][0].as_str().unwrap_or_default(),
            );
            let Some(id) = row["id"]
                .as_str()
                .filter(|i| !i.is_empty() && i.len() <= 80)
            else {
                continue;
            };
            if self.cleared_udp.iter().any(|i| i == id) {
                continue;
            }
            let Some(ip) = meta["destinationIP"]
                .as_str()
                .and_then(|s| s.parse::<IpAddr>().ok())
            else {
                continue;
            };
            let port = meta["destinationPort"]
                .as_str()
                .and_then(|s| s.parse::<u16>().ok())
                .or_else(|| {
                    meta["destinationPort"]
                        .as_u64()
                        .and_then(|p| u16::try_from(p).ok())
                })
                .unwrap_or(0);
            let key = row["chains"][0].as_str().unwrap_or_default();
            let alias = row["chains"]
                .as_array()
                .and_then(|a| a.last())
                .and_then(Value::as_str)
                .unwrap_or(key);
            let group = self.groups.get(alias).cloned();
            let meter = if let Some(entry) = self.items.iter().find(|e| e.flow == id) {
                entry.meter.clone()
            } else {
                let meter = self.add(
                    mac,
                    src,
                    SocketAddr::new(ip, port).to_string(),
                    id.to_owned(),
                );
                if let Some(e) = self.items.front_mut() {
                    e.node = row["chains"][0]
                        .as_str()
                        .and_then(|v| self.labels.get(v))
                        .cloned();
                    e.group = group;
                    e.decision = decision;
                    mark_outlet(
                        &meter,
                        key,
                        e.node.as_deref(),
                        self.primary_alias.as_deref(),
                    );
                }
                meter
            };
            let up = row["upload"].as_u64().unwrap_or_default();
            let down = row["download"].as_u64().unwrap_or_default();
            let (prior_up, prior_down) = self
                .previous_udp
                .get(id)
                .copied()
                .unwrap_or_else(|| (meter.tx.load(Relaxed), meter.rx.load(Relaxed)));
            next.insert(id.to_owned(), (up, down));
            meter.update(true, up.saturating_sub(prior_up));
            meter.update(false, down.saturating_sub(prior_down));
            meter.stage.store(CONNECTED, Relaxed);
        }
        self.previous_udp = next;
    }
}
fn mark_outlet(m: &Meter, key: &str, node: Option<&str>, primary: Option<&str>) {
    let key = if matches!(key, "PhoneProxy" | "PP_MAIN") {
        primary.unwrap_or(key)
    } else {
        key
    };
    let label = match key {
        "DIRECT" => "直连",
        "REJECT" => "拒绝",
        _ => {
            if let Some(label) = node {
                label
            } else {
                return;
            }
        }
    };
    let _ = m.outlet.set((format!("{key}:{label}"), label.to_owned()));
}

// Read private stdout continuously so short-lived TCP flows are included.
// Keep only normalized rule names and actions, matched by local SOCKS port.
pub fn observe_decisions(stdout: impl Read, book: Journal) {
    let mut input = BufReader::new(stdout);
    let mut buf = Vec::with_capacity(512);
    let mut skip = false;
    loop {
        buf.clear();
        match input.by_ref().take(4096).read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            _ => {}
        }
        if buf.last() != Some(&b'\n') {
            skip = true;
            continue;
        }
        if skip {
            skip = false;
            continue;
        }
        let Ok(line) = std::str::from_utf8(&buf) else {
            continue;
        };
        if line.contains("[Tailscale](") {
            crate::tailnet::observe(line);
            continue;
        }
        if !line.contains("[TCP] ") {
            continue;
        }
        let Ok(mut b) = book.lock() else { break };
        let Some(port) = line
            .split_once(" --> ")
            .and_then(|(head, _)| head.rsplit_once("127.0.0.1:"))
            .and_then(|(_, p)| p.parse::<u16>().ok())
            .filter(|p| *p != 0)
        else {
            continue;
        };
        let Some(index) = b
            .items
            .iter()
            .position(|e| e.flow.is_empty() && e.meter.port.load(Relaxed) == port)
        else {
            continue;
        };
        let policy = b.private.get(&b.items[index].mac).unwrap_or(&b.policy);
        let Some((_, decision)) = policy.tcp_decision(line).filter(|(p, _)| *p == port) else {
            continue;
        };
        let key = line
            .rsplit_once(" using ")
            .map(|(_, key)| key.trim().trim_end_matches('"'))
            .or_else(|| {
                line.split_once("[TCP] dial ")
                    .and_then(|(_, s)| s.split_whitespace().next())
            })
            .unwrap_or_default();
        let (outer, key) = key
            .split_once('[')
            .and_then(|(g, n)| n.strip_suffix(']').map(|v| (g, v)))
            .unwrap_or((key, key));
        let node = b.labels.get(key).cloned();
        let group = b.groups.get(outer).cloned();
        let primary = b.primary_alias.clone();
        {
            let row = &mut b.items[index];
            row.decision = Some(decision);
            mark_outlet(&row.meter, key, node.as_deref(), primary.as_deref());
            row.node = node;
            row.group = group;
        }
    }
}

pub(crate) fn control(socket: &str, request: &str, seconds: u64) -> Option<(u16, Value)> {
    let mut s = UnixStream::connect(socket).ok()?;
    let deadline = Some(Duration::from_secs(seconds));
    s.set_read_timeout(deadline).ok()?;
    s.set_write_timeout(deadline).ok()?;
    write!(
        s,
        "GET {request} HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\n\r\n"
    )
    .ok()?;
    let mut response = Vec::new();
    s.take(2 * 1024 * 1024).read_to_end(&mut response).ok()?;
    let raw = std::str::from_utf8(&response).ok()?;
    let (headers, body) = raw.split_once("\r\n\r\n")?;
    let code = headers.split_whitespace().nth(1)?.parse().ok()?;
    Some((code, serde_json::from_str(body).ok()?))
}

pub fn sample_udp(book: &Journal, selected: &[String]) {
    let Some((200, report)) = control(CONTROL, "/connections", 2) else {
        return;
    };
    let rows = report["connections"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut ips = HashMap::new();
    if selected.len() > 1 && rows.iter().any(|v| v["metadata"]["network"] == "udp") {
        for l in sys::output("ip", &["neigh", "show"])
            .unwrap_or_default()
            .lines()
        {
            let a: Vec<_> = l.split_whitespace().collect();
            if let [addr, "dev", _, "lladdr", mac, ..] = a.as_slice() {
                if let Ok(ip) = addr.parse() {
                    ips.insert(ip, mac.to_ascii_uppercase());
                }
            }
        }
    }
    if let Ok(mut b) = book.lock() {
        b.udp(rows, &ips, selected);
    }
}

pub fn read(clear: bool) -> Value {
    let get = || -> Option<Value> {
        let mut s = UnixStream::connect(sys::path(EVENTS)).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
        s.write_all(if clear { b"C" } else { b"R" }).ok()?;
        let mut raw = Vec::new();
        s.take(200 * 1024).read_to_end(&mut raw).ok()?;
        serde_json::from_slice(&raw).ok()
    };
    let Some(mut report) = get() else {
        return json!({"ok":false,"entries":[],"error":"日志服务尚未就绪，启用代理后再试。"});
    };
    if report["ruleMode"] == true {
        if let Some((200, data)) = control(CONTROL, "/rules", 1) {
            if let Some(rows) = data["rules"].as_array() {
                report["hits"] = json!(rows
                    .iter()
                    .take(crate::policy::MAX_RULES + 1)
                    .map(|r| r["extra"]["hitCount"].as_u64())
                    .collect::<Vec<_>>());
            }
        }
    }
    report
}

// Only fixed endpoints are probed. Neither the current subscription nor
// a caller-provided URL can become a connectivity test target.
pub(crate) fn trace(via: bool, port: u16) -> std::result::Result<IpAddr, &'static str> {
    let mut cmd = sys::command("curl");
    cmd.args([
        "-q",
        "--fail",
        "--silent",
        "--max-time",
        "8",
        "--connect-timeout",
        "6",
        "--max-filesize",
        "8192",
    ]);
    if via {
        cmd.args([
            "--proxy",
            &format!("socks5h://127.0.0.1:{port}"),
            "--noproxy",
            "",
        ]);
    } else {
        cmd.args(["-4", "--noproxy", "*"]);
    }
    let result = cmd
        .arg("https://www.cloudflare.com/cdn-cgi/trace")
        .stdout(std::process::Stdio::piped())
        .output()
        .map_err(|_| "缺少 curl")?;
    if !result.status.success() {
        return Err(match result.status.code() {
            Some(28) => "请求超时，未收到 HTTPS 响应",
            Some(35 | 60) => "HTTPS 握手或证书验证失败",
            Some(6) => "域名解析失败",
            Some(7 | 97) => "无法通过节点建立连接",
            _ => "未取得出口响应",
        });
    }
    String::from_utf8_lossy(&result.stdout)
        .lines()
        .find_map(|l| l.strip_prefix("ip=")?.trim().parse().ok())
        .ok_or("出口返回格式异常")
}
const PROBE_SOCKET: &str = "/var/run/phoneproxy/probe/check.sock";
pub const PROBE_PORT: u16 = 17939;

pub(crate) fn temporary(
    c: &Config,
    benchmark: Option<crate::bench::Test>,
) -> crate::config::Result<Value> {
    use crate::ports::Listeners;
    if Listeners::read(&[PROBE_PORT]).busy() {
        return Err("本机检测端口 17939 正在使用。");
    }
    let dir = sys::path("probe");
    sys::private_dir(&dir)?;
    let mut test_config = c.clone();
    // The exit test must traverse the chosen node even if the user's
    // ordinary rules would select DIRECT or REJECT for this hostname.
    test_config.routing = None;
    test_config.profiles = None;
    test_config.egress = None;
    test_config.snapshots.clear();
    let mut cfg = test_config.mihomo()?;
    let map = cfg.as_object_mut().ok_or("检测配置无效。")?;
    for key in ["tproxy-port", "redir-port", "dns"] {
        map.remove(key);
    }
    cfg["listeners"][0]["port"] = json!(PROBE_PORT);
    cfg["allow-lan"] = json!(false);
    cfg["external-controller-unix"] = json!(PROBE_SOCKET);
    sys::remove("probe/check.sock");
    sys::write(
        &dir.join("config.yaml"),
        &serde_json::to_vec(&cfg).map_err(|_| sys::WRITE_ERROR)?,
    )?;
    let core = sys::ensure_core()?;
    let mut child = sys::core_command(&core, &dir)
        .spawn()
        .map_err(|_| sys::CORE_ERROR)?;
    let until = Instant::now() + Duration::from_secs(4);
    let result = loop {
        if child.try_wait().map_or(true, |p| p.is_some()) || Instant::now() >= until {
            break Err("节点参数不兼容，临时检测实例启动失败。");
        }
        if Listeners::read(&[PROBE_PORT]).owned_by(&[PROBE_PORT], child.id()) {
            break Ok(if let Some(mode) = benchmark {
                crate::bench::measure(PROBE_PORT, mode)
            } else {
                measure(c, PROBE_PORT, PROBE_SOCKET)
            });
        }
        std::thread::sleep(Duration::from_millis(80));
    };
    crate::engine::stop_child(&mut child);
    result
}

pub fn probe(c: &Config, raw: &str) -> crate::config::Result<Value> {
    let _lock = sys::lock("probe.lock", false)?;
    let request: Value = serde_json::from_str(raw).map_err(|_| "检测参数错误。")?;
    let candidate = request["token"].as_str().is_some_and(|s| !s.is_empty());
    if !candidate && c.mode == crate::config::Mode::Tailscale {
        let id = c.primary_id.as_ref().ok_or("请选择 Tailscale 出口。")?;
        let entry = crate::tailnet::active(c)
            .into_iter()
            .find(|e| &e.id == id)
            .ok_or("请检查 Tailscale 出口。")?;
        if !c.enabled || sys::text("state") != "running" {
            return Err("请到 Tailscale 页面检测未启用的出口。");
        }
        return Ok(measure(c, entry.port(), CONTROL));
    }
    if !candidate
        && c.enabled
        && !c.routing.as_ref().is_some_and(|p| p.active())
        && sys::text("state") == "running"
    {
        return Ok(measure(c, crate::rules::SOCKS, CONTROL));
    }
    let _guard = sys::lock("config.lock", false)?;
    let cfg = if candidate {
        let mut draft = c.clone();
        draft.mode = crate::config::Mode::Subscription;
        draft.egress = Some(Default::default());
        draft.profiles = Some(Default::default());
        draft.routing = Some(Default::default());
        draft.enabled = false;
        draft.udp = crate::config::Udp::Block;
        draft.selection =
            Some(serde_json::from_value(request).map_err(|_| "请从订阅列表选择节点。")?);
        draft.next(c)?
    } else {
        c.clone()
    };
    if cfg.node.is_none() {
        return Err("请先保存节点或从订阅中选择节点。");
    }
    let recycle = !c.enabled && !sys::path("mihomo").exists();
    let mut test = temporary(&cfg, None);
    // The check never changes the saved config, firewall, or active core.
    cleanup_probe(recycle);
    if let Ok(report) = test.as_mut() {
        report["revision"] = json!(c.revision);
        report["preview"] = json!(candidate);
    }
    test
}

fn measure(c: &Config, port: u16, controller: &str) -> Value {
    let (direct, proxied, elapsed) = std::thread::scope(|s| {
        let h = s.spawn(|| trace(false, port));
        let start = Instant::now();
        let via = trace(true, port);
        let elapsed = start.elapsed().as_millis() as u64;
        (h.join().ok().and_then(|d| d.ok()), via, elapsed)
    });
    let mut report =
        json!({"ok":true,"time":now(),"revision":c.revision,"direct":direct,"ms":elapsed});
    match proxied {
        Ok(ip) => {
            report["proxy"] = json!(ip);
            report["outcome"] = json!(match direct {
                Some(d) if d == ip => "same",
                Some(_) => "different",
                None => "received",
            });
        }
        Err(reason) => {
            report["reason"] = json!(reason);
            report["outcome"] = json!("failed");
            if c.mode == crate::config::Mode::Tailscale {
                return report;
            }
            if let Some((200,r))=control(controller,"/proxies/PhoneProxy/delay?timeout=4500&url=https%3A%2F%2Fwww.gstatic.com%2Fgenerate_204",6){
                if let Some(delay)=r["delay"].as_u64(){report["outcome"]=json!("received");report["ms"]=json!(delay);report["reason"]=json!("备用 HTTPS 测试成功，未获取出口 IP");}
            }
        }
    }
    report
}
use std::time::Instant;

pub(crate) fn cleanup_probe(recycle: bool) {
    for path in ["probe/config.yaml", "probe/check.sock", "probe/cache.db"] {
        sys::remove(path);
    }
    if recycle {
        sys::remove("mihomo");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closed_without_payload_and_group_names() {
        let m = Meter::default();
        m.stage.store(CLOSED, Relaxed);
        assert_eq!(m.status(now()).0, "idle");
        m.update(true, 12);
        assert_eq!(m.status(now()).0, "empty");
        let journal = Book::journal(&Config::default());
        let meter = {
            let mut book = journal.lock().unwrap();
            book.labels
                .insert("PP_MAIN".to_string(), "primary".to_string());
            book.tcp("test", "192.168.1.4".parse().unwrap(), None)
        };
        meter.port.store(41023, Relaxed);
        observe_decisions(&b"[TCP] 127.0.0.1:41023 --> hidden.example:443 match Match using PhoneProxy[PP_MAIN]\n"[..],journal.clone());
        let record = journal.lock().unwrap().snapshot();
        assert_eq!(record["entries"][0]["node"], "primary");
        assert_eq!(record["entries"][0]["route"], "proxy");
        assert!(!record.to_string().contains("hidden.example"));
    }
    #[test]
    fn private_rules_apply_to_tcp_and_udp_logs() {
        let mut c = crate::config::tests::sample();
        let mac = c.macs[0].clone();
        c.profiles =
            Some(serde_json::from_value(json!({&mac:{"routing":{"mode":"rule"}}})).unwrap());
        let journal = Book::journal(&c);
        let meter = journal
            .lock()
            .unwrap()
            .tcp(&mac, "192.168.1.4".parse().unwrap(), None);
        meter.port.store(41022, Relaxed);
        observe_decisions(
            &b"[TCP] 127.0.0.1:41022 --> hidden.example:443 match GeoSite(cn) using DIRECT\n"[..],
            journal.clone(),
        );
        let mut b = journal.lock().unwrap();
        b.udp(&[json!({"metadata":{"network":"udp","type":"TProxy","sourceIP":"192.168.1.4","destinationIP":"198.51.100.2"},"id":"udp1","rule":"GeoSite","rulePayload":"cn","chains":["DIRECT"]})],&HashMap::new(),&[mac]);
        for e in b.snapshot()["entries"].as_array().unwrap() {
            assert_eq!(e["route"], "direct");
            assert_eq!(e["rule"], "GEOSITE,cn");
        }
    }
    #[test]
    fn no_false_positive() {
        let mut book = Book::default();
        let meter = book.tcp(
            "aa",
            "192.168.1.15".parse().unwrap(),
            Some("198.51.100.2:80".parse().unwrap()),
        );
        meter.stage.store(CONNECTED, Relaxed);
        meter.update(true, 512);
        assert_eq!(meter.status(now()).0, "pending");
        assert_eq!(meter.status(now() + 20).0, "waiting");
        meter.stage.store(CLOSED, Relaxed);
        assert_eq!(meter.status(now()).0, "empty");
        meter.update(false, 6);
        assert_eq!(book.snapshot()["entries"][0]["state"], "received");
        book.clear();
        assert!(book.items.is_empty());
    }
    #[test]
    fn expiry_and_limit() {
        let mut book = Book::default();
        for _ in 0..COUNT + 4 {
            book.tcp("aa", "192.168.1.15".parse().unwrap(), None);
        }
        assert_eq!(book.items.len(), COUNT);
        book.items.front_mut().unwrap().stamp = 1;
        book.prune();
        assert_eq!(book.items.len(), COUNT - 1);
    }
}
