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
    let state = if tail.starts_with("set exit node failed:") {
        "invalid"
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
    let mut result = json!({"ok":true,"busy":busy,"saved":has,"needsLogin":await_auth,
        "approval":event["state"]=="approval"&&fresh(&event,TTL),
        "invalid":event["state"]=="invalid"&&fresh(&event,TTL),
        "time":report["time"],"reachable":report["reachable"],"ms":report["ms"],
        "message":report["message"],"ip":report["ip"]});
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
        if event["state"] == "invalid" && fresh(&event, TTL) {
            return Err("无法使用指定出口，请确认远端已获批且本身份有访问权限。");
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
        if !waiting && retries >= if login { 15 } else { 3 } {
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
