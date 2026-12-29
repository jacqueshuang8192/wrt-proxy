//! On-demand authorization and exit checks. The registered identity lives in
//! private persistent storage. Link URLs and reports only exist in tmpfs.
use super::*;
use crate::{engine, ports::Listeners};
use std::{
    fs::File,
    io::{BufRead, BufReader},
    process::Child,
    thread,
    time::{Duration, Instant},
};

const JOB: &str = "tail-job.json";
const LOCK: &str = "tail-worker.lock";
const BUSY: &str = "Tailscale 正在授权或检测。请等待完成或先取消。";
const START: &str = "Tailscale 检测未能启动，请检查内核、空间和监听端口。";
const TTL: u64 = 300;
fn file(id: &str, kind: &str) -> String {
    format!("tail-{kind}-{id}.json")
}
fn read(name: &str) -> Value {
    serde_json::from_str(&sys::text(name)).unwrap_or_default()
}
fn write(name: &str, value: Value) -> Result<()> {
    sys::write(&sys::path(name), value.to_string().as_bytes())
}
fn fresh(item: &Value, max: u64) -> bool {
    item["time"].as_u64().is_some_and(|t| {
        let now = activity::now();
        now >= t && now - t <= max
    })
}
fn auth_link(url: &str) -> bool {
    // Never present a link received from an arbitrary log line, the system
    // daemon, a provider or a third-party redirect.
    url.strip_prefix("https://login.tailscale.com/a/")
        .is_some_and(|s| {
            (4..=256).contains(&s.len())
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
}
// Only pass bounded reason codes to the UI. A status lookup can fail
// for several reasons unrelated to approval. Never echo a core log line.
fn classify_exit(error: &str) -> &'static str {
    if error.contains("no node found in netmap") {
        "peerMissing"
    } else if error.contains("not advertising an exit node") {
        "notOffering"
    } else if error.contains("is a local IP address") {
        "ownAddress"
    } else if error.contains("deadline exceeded") || error.contains("timed out") {
        "syncTimeout"
    } else if error.contains("exit node cannot be changed") || error.contains("policy") {
        "policy"
    } else {
        "exitSetup"
    }
}
fn explain(code: &str) -> Option<&'static str> {
    Some(match code{
        "peerMissing"=>"插件当前的设备列表中没有这个地址。请刷新并重新检测，若持续失败，请核对出口 IP 和插件身份的可见范围。",
        "notOffering"=>"插件能看到这台设备，但当前无法将它用作出口。请检查出口路由发布、审批和访问权限。",
        "ownAddress"=>"所填地址属于插件自身，请选择另一台提供出口的设备。",
        "syncTimeout"=>"等待 Tailscale 同步超时，请检查路由器网络、系统时间并重新检测。",
        "policy"=>"当前 Tailscale 策略限制了出口选择，请检查管理策略。",
        "exitSetup"|"invalid"=>"设置 Tailscale 出口时发生错误，请重新检测。",
        _=>return None,
    })
}
fn current_issue<'a>(event: &'a Value, report: &'a Value) -> Option<&'a str> {
    // Keep the last completed failure visible after a temporary core exits.
    // A newer success or new login must supersede a stale warning.
    let event_time = event["time"].as_u64().unwrap_or_default();
    let report_time = report["time"].as_u64().unwrap_or_default();
    if event_time > report_time && fresh(event, TTL) {
        return event["state"].as_str().filter(|v| explain(v).is_some());
    }
    if report["reachable"] == false {
        return report["issue"].as_str().filter(|v| explain(v).is_some());
    }
    None
}
fn parse(line: &str) -> Option<(&str, &str, Option<&str>)> {
    let line = line.trim_end();
    let msg = if let Some((prefix, text)) = line.split_once(" msg=\"") {
        if !prefix.starts_with("time=")
            || !(prefix.ends_with("level=info") || prefix.ends_with("level=warning"))
        {
            return None;
        }
        text.strip_suffix('"')?
    } else {
        line
    };
    let (id, tail) = msg.strip_prefix("[Tailscale](PP_")?.split_once(") ")?;
    if !valid(id) {
        return None;
    }
    if let Some((_, url)) = tail.split_once("or go to: ") {
        if tail.starts_with("To start this tsnet server,") && auth_link(url) {
            return Some((id, "login", Some(url)));
        }
        return None;
    }
    let state = if let Some(reason) = tail.strip_prefix("set exit node failed:") {
        classify_exit(reason)
    } else if tail.starts_with("AuthLoop: state is NeedsMachineAuth") {
        "approval"
    } else if tail.starts_with("AuthLoop: state is Running") {
        "connected"
    } else if tail.starts_with("AuthLoop: state is Starting")
        || tail.starts_with("tsnet starting with hostname")
    {
        "starting"
    } else {
        return None;
    };
    Some((id, state, None))
}
pub fn observe(line: &str) {
    if let Some((id, state, url)) = parse(line) {
        let _ = write(
            &file(id, "event"),
            json!({"state":state,"time":activity::now(),"url":url}),
        );
    }
}
pub fn clear(id: &str) {
    for kind in ["event", "report", "cancel"] {
        sys::remove(&file(id, kind));
    }
}
fn running(id: &str) -> bool {
    let job = read(JOB);
    job["id"] == id && fresh(&job, TTL + 25)
}
pub(super) fn has_state(e: &Exit) -> bool {
    // Read no key values. A stored profile is not proof of connectivity.
    let path = Path::new(&e.state()).join("tailscaled.state");
    fs::symlink_metadata(&path)
        .is_ok_and(|m| m.is_file() && (1..=4 * 1024 * 1024).contains(&m.len()))
        && fs::read(&path)
            .ok()
            .and_then(|raw| {
                serde_json::from_slice::<std::collections::BTreeMap<String, serde::de::IgnoredAny>>(
                    &raw,
                )
                .ok()
            })
            .is_some_and(|m| {
                m.keys()
                    .any(|k| k.starts_with("profile-") || k == "_current-profile")
            })
}
pub(super) fn status(e: &Exit, admin: bool) -> Value {
    let busy = running(&e.id);
    let event = read(&file(&e.id, "event"));
    let report = read(&file(&e.id, "report"));
    let has = has_state(e);
    let await_auth = event["state"] == "login" && fresh(&event, TTL);
    let issue = current_issue(&event, &report);
    let mut result = json!({"ok":true,"busy":busy,"saved":has,"needsLogin":await_auth,
        "approval":event["state"]=="approval"&&fresh(&event,TTL),
        "issue":issue, "syncing":busy&&event["state"]=="starting"&&fresh(&event,TTL),
        "time":report["time"],"reachable":report["reachable"],"ms":report["ms"],
        "message":report["message"],"ip":report["ip"]});
    if let Some(text) = issue.and_then(explain) {
        result["message"] = json!(text);
        result["reachable"] = json!(false);
        result["ip"] = Value::Null;
        result["ms"] = Value::Null;
    }
    if admin
        && busy
        && await_auth
        && read(JOB)["op"] == "login"
        && event["url"].as_str().is_some_and(auth_link)
    {
        result["url"] = event["url"].clone();
    }
    result
}
pub fn available() -> Result<File> {
    let lock = sys::lock(LOCK, false).map_err(|_| BUSY)?;
    // Covers the brief gap between spawning the helper and its first lock.
    if fresh(&read(JOB), 4) {
        return Err(BUSY);
    }
    Ok(lock)
}
pub(super) fn cancel(entry: &Exit) -> Result<Value> {
    if running(&entry.id) {
        write(&file(&entry.id, "cancel"), read(JOB)["key"].clone())?;
    }
    Ok(json!({"ok":true}))
}
pub(super) fn launch(e: &Exit, op: &str) -> Result<Value> {
    let _idle = available()?;
    let _probe = sys::lock("probe.lock", false)?;
    let key = subscription::random_id()?;
    write(
        JOB,
        json!({"id":e.id,"op":op,"key":key,"time":activity::now()}),
    )?;
    sys::remove(&file(&e.id, "cancel"));
    sys::remove(&file(&e.id, "report"));
    let worker = sys::command("/usr/libexec/rpcd/phoneproxy")
        .arg("tail-worker")
        .arg(&key)
        .spawn();
    if worker.is_err() {
        sys::remove(JOB);
        return Err(START);
    }
    Ok(json!({"ok":true,"started":true}))
}
struct Session {
    child: Child,
    reader: Option<thread::JoinHandle<()>>,
    recycle: bool,
}
impl Drop for Session {
    fn drop(&mut self) {
        engine::stop_child(&mut self.child);
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        sys::remove("tail-check/config.yaml");
        sys::remove("tail-check/cache.db");
        if self.recycle && sys::load().is_ok_and(|c| !c.enabled) {
            sys::remove("mihomo");
        }
    }
}
fn owns(port: u16, pid: u32) -> bool {
    Listeners::read(&[port]).owned_by(&[port], pid)
}
fn bring_up(e: &Exit, c: &Config) -> Result<Option<Session>> {
    if c.enabled && active(c).contains(e) {
        let pid = sys::text("pid").parse().map_err(|_| START)?;
        return if sys::text("state") == "running" && owns(e.port(), pid) {
            Ok(None)
        } else {
            Err("正在使用此身份的代理服务尚未就绪。")
        };
    }
    if Listeners::read(&[e.port()]).busy() {
        return Err("Tailscale 回环检测端口已被占用。");
    }
    let dir = sys::path("tail-check");
    sys::private_dir(&dir)?;
    sys::private_dir(Path::new(ROOT))?;
    sys::private_dir(Path::new(&e.state()))?;
    sys::remove(&file(&e.id, "event"));
    let cfg = json!({
        "listeners":[{"name":"pp-check","listen":"127.0.0.1","port":e.port(),"type":"socks","udp":false}],
        "allow-lan":false,"log-level":"info","ipv6":true,"mode":"rule","find-process-mode":"off",
        "proxies":[e.mihomo()],"rules":[format!("MATCH,{}",egress::alias(&e.id)),"MATCH,REJECT"]
    });
    let recycle = !c.enabled && !sys::path("mihomo").exists();
    sys::write(&dir.join("config.yaml"), cfg.to_string().as_bytes())?;
    let core = sys::ensure_core()?;
    let mut child = sys::core_command(&core, &dir)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| START)?;
    let pipe = child.stdout.take().ok_or(START)?;
    let mut task = Session {
        child,
        reader: None,
        recycle,
    };
    task.reader = Some(
        thread::Builder::new()
            .name("pp-ts-auth".into())
            .spawn(move || {
                for line in BufReader::new(pipe)
                    .lines()
                    .map_while(std::result::Result::ok)
                {
                    if line.len() < 4096 {
                        observe(&line);
                    }
                }
            })
            .map_err(|_| START)?,
    );
    let until = Instant::now() + Duration::from_secs(6);
    while Instant::now() < until {
        if task.child.try_wait().map_err(|_| START)?.is_some() {
            break;
        }
        if owns(e.port(), task.child.id()) {
            return Ok(Some(task));
        }
        thread::sleep(Duration::from_millis(80));
    }
    Err(START)
}
fn check(e: &Exit, op: &str, key: &str) -> Result<Value> {
    let _probe = sys::lock("probe.lock", false)?;
    let cfg = sys::load()?;
    let session = bring_up(e, &cfg)?;
    let login = op == "login";
    let until = Instant::now() + Duration::from_secs(if login { TTL } else { 24 });
    let mut retries = 0;
    let mut last = "出口未返回有效响应。";
    while Instant::now() < until {
        if read(&file(&e.id, "cancel")) == key {
            return Err("操作已取消。");
        }
        let event = read(&file(&e.id, "event"));
        if let Some(issue) = event["state"]
            .as_str()
            .filter(|code| fresh(&event, TTL) && explain(code).is_some())
        {
            return Ok(json!({"reachable":false,"issue":issue,"message":explain(issue)}));
        }
        let pending =
            fresh(&event, TTL) && matches!(event["state"].as_str(), Some("login" | "approval"));
        if pending && !login {
            return Err("此身份需要登录或等待管理员批准。");
        }
        // tsnet stops reporting AuthLoop changes in NeedsMachineAuth. Test
        // again after approval, even when no second event arrives.
        if pending && event["state"] == "login" {
            thread::sleep(Duration::from_millis(500));
            continue;
        }
        let pid = if let Some(task) = &session {
            task.child.id()
        } else {
            sys::text("pid").parse().map_err(|_| START)?
        };
        if !owns(e.port(), pid) {
            return Err(START);
        }
        let start = Instant::now();
        match activity::trace(true, e.port()) {
            Ok(ip) => {
                if read(&file(&e.id, "cancel")) == key {
                    return Err("操作已取消。");
                }
                write(
                    &file(&e.id, "event"),
                    json!({"state":"connected","time":activity::now()}),
                )?;
                return Ok(
                    json!({"reachable":true,"ip":ip,"ms":start.elapsed().as_millis()as u64,"message":"已通过该出口收到 HTTPS 响应。"}),
                );
            }
            Err(reason) => last = reason,
        }
        retries += 1;
        let current = read(&file(&e.id, "event"));
        let waiting = matches!(current["state"].as_str(), Some("login" | "approval"));
        // A DNS lookup may fail immediately during the first live sync.
        // Allow the startup window, even if three quick attempts fail.
        let syncing = current["state"] == "starting" && fresh(&current, 15);
        if !waiting && !syncing && retries >= if login { 15 } else { 3 } {
            break;
        }
        thread::sleep(Duration::from_secs(if current["state"] == "approval" {
            4
        } else {
            1
        }));
    }
    if login && read(&file(&e.id, "event"))["state"] == "login" {
        return Err("授权已超时，请重新登录。");
    }
    Err(last)
}
pub(super) fn expire(id: &str) {
    let name = file(id, "event");
    let event = read(&name);
    if event["url"].is_string() && !fresh(&event, TTL) {
        sys::remove(&name);
    }
}

pub fn worker(key: &str) -> Result<()> {
    let _lock = sys::lock(LOCK, true)?;
    let job = read(JOB);
    if !subscription::valid_id(key) || job["key"] != key || !fresh(&job, 15) {
        return Err(START);
    }
    let id = job["id"].as_str().ok_or(BAD)?;
    let result = find(id).and_then(|e| check(&e, job["op"].as_str().unwrap_or_default(), key));
    let mut report = result.unwrap_or_else(|reason| json!({"reachable":false,"message":reason}));
    report["time"] = json!(activity::now());
    let done = write(&file(id, "report"), report);
    if sys::text("state") != "running"
        || !sys::load().is_ok_and(|c| active(&c).iter().any(|e| e.id == id))
    {
        sys::remove(&file(id, "event"));
    }
    sys::remove(JOB);
    sys::remove(&file(id, "cancel"));
    done
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distinguishes_exit_lookup_failures_without_logging_target_addresses() {
        let id = "ts-111111111111111111111111";
        for (reason, code) in [
            ("no node found in netmap with IP 100.80.2.3", "peerMissing"),
            (
                "node 100.80.2.3 is not advertising an exit node",
                "notOffering",
            ),
            (
                "cannot use 100.80.2.3 as an exit node as it is a local IP address to this machine",
                "ownAddress",
            ),
            ("context deadline exceeded", "syncTimeout"),
            ("exit node cannot be changed: policy", "policy"),
            ("unknown 100.80.2.3", "exitSetup"),
        ] {
            let line=format!("time=\"now\" level=warning msg=\"[Tailscale](PP_{id}) set exit node failed: {reason}\"");
            let (_, state, url) = parse(&line).unwrap();
            assert_eq!(state, code);
            assert_eq!(url, None);
            assert!(!explain(state).unwrap().contains("100.80.2.3"));
        }
    }
    #[test]
    fn a_new_success_clears_cached_failures_and_detached_cores_keep_specific_reasons() {
        let now = activity::now();
        let event = json!({"time":now-1,"state":"peerMissing"});
        assert_eq!(current_issue(&event, &Value::Null), Some("peerMissing"));
        assert_eq!(
            current_issue(&event, &json!({"time":now,"reachable":true})),
            None
        );
        assert_eq!(
            current_issue(
                &Value::Null,
                &json!({"time":now,"reachable":false,"issue":"notOffering"})
            ),
            Some("notOffering")
        );
        assert_eq!(
            current_issue(
                &json!({"time":now,"state":"connected"}),
                &json!({"time":now-3,"reachable":false,"issue":"peerMissing"})
            ),
            None
        );
        assert_eq!(
            current_issue(&json!({"time":now,"state":"login"}), &Value::Null),
            None
        );
    }
    #[test]
    fn allow_only_native_login_messages() {
        let id = "ts-111111111111111111111111";
        let prefix=format!("[Tailscale](PP_{id}) To start this tsnet server, restart with TS_AUTHKEY set, or go to: ");
        let link = "https://login.tailscale.com/a/example";
        assert_eq!(
            parse(&format!("{prefix}{link}")),
            Some((id, "login", Some(link)))
        );
        assert!(parse(&format!("time=\"now\" level=info msg=\"{prefix}{link}\"")).is_some());
        for bad in [
            "https://login.tailscale.com.evil/a/example",
            "https://login.tailscale.com/a/../",
            "https://evil.invalid/",
            "javascript:alert(0)",
            "http://login.tailscale.com/a/example",
        ] {
            assert!(parse(&format!("{prefix}{bad}")).is_none());
        }
        assert!(parse(&format!("[TCP] x {prefix}{link}")).is_none());
        assert!(parse(&format!(
            "[Tailscale](PP_{id}) set exit node failed: reason"
        ))
        .is_some());
    }
}
