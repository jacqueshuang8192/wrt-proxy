//! The procd worker owns its table, its child and exactly the policy routes
//! recorded in the private runtime directory. Never flush fw4 or other PBR.
use crate::config::{valid_device, Config, Result};
use crate::ports::Listeners;
use crate::rules::{self, MARK, PRIORITY, ROUTE};
use crate::system::{self as sys, exec, output, path, write};
use serde_json::{json, Value};
use signal_hook::{
    consts::{SIGCHLD, SIGINT, SIGTERM},
    iterator::Signals,
};
use std::{
    fs,
    path::Path,
    process::Child,
    thread::sleep,
    time::{Duration, Instant},
};

const NFT_ERR: &str = "无法加载 nftables 规则，请检查 firewall4、nft-nat 和 nft-fib。";
const TPROXY_ERR: &str =
    "当前固件无法使用 UDP TProxy。请安装与内核匹配的 kmod-nft-tproxy，或改为阻止 UDP。";
const ROUTE_ERR: &str = "无法创建 UDP 策略路由，请检查路由表 163 和优先级 10942 是否冲突。";
const LOCK_ERR: &str = "断线保护未能加载，请检查 nftables 和同名的 phoneproxy_lock 表。";
const PORT_ERR: &str = "代理端口已被占用，请检查 17940、17942 和 17953。";
const BIND_ERR: &str = "Mihomo 未能绑定所有监听端口，请检查内核、内存和端口。";
const EXIT_ERR: &str = "Mihomo 已退出，等待服务恢复。";
const INIT: &str = "/etc/init.d/phoneproxy";

fn nft(file: &Path, check: bool) -> bool {
    let Some(name) = file.to_str() else {
        return false;
    };
    if check {
        exec("nft", &["-c", "-f", name])
    } else {
        exec("nft", &["-f", name])
    }
}
fn table(name: &str) -> bool {
    exec("nft", &["list", "table", "inet", name])
}
fn delete_owned(marker: &str, name: &str) -> bool {
    if !path(marker).exists() {
        return true;
    }
    if !exec("nft", &["delete", "table", "inet", name]) && table(name) {
        return false;
    }
    sys::remove(marker);
    true
}

fn install_owned(marker: &str, name: &str, file: &Path) -> Result<()> {
    if !path(marker).exists() && table(name) {
        return Err("同名防火墙表已存在，未覆盖现有规则。");
    }
    if !nft(file, false) {
        return Err(NFT_ERR);
    }
    if let Err(e) = write(&path(marker), b"owned\n") {
        exec("nft", &["delete", "table", "inet", name]);
        return Err(e);
    }
    Ok(())
}
pub fn unprotect() -> Result<()> {
    if !delete_owned("owns_lock", rules::LOCK) {
        return Err(LOCK_ERR);
    }
    for f in ["block.nft", "mihomo"] {
        sys::remove(f);
    }
    Ok(())
}
pub fn protect() -> Result<()> {
    let c = sys::load()?;
    if !c.enabled || !c.protect {
        if !delete_owned("owns_lock", rules::LOCK) {
            return Err(LOCK_ERR);
        }
        return Ok(());
    }
    let file = path("block.nft");
    write(&file, rules::protection(&c).as_bytes())?;
    install_owned("owns_lock", rules::LOCK, &file).map_err(|_| LOCK_ERR)
}

fn prepare(c: &Config, dir: &Path) -> Result<std::path::PathBuf> {
    sys::private_dir(dir)?;
    crate::tailnet::prepare(c)?;
    c.features().link_data(dir)?;
    write(
        &dir.join("config.yaml"),
        &serde_json::to_vec(&c.mihomo()?).map_err(|_| sys::WRITE_ERROR)?,
    )?;
    let guard = dir.join("guard.nft");
    let active = dir.join("active.nft");
    write(&guard, rules::traffic(c, true).as_bytes())?;
    write(&active, rules::traffic(c, false).as_bytes())?;
    if !nft(&guard, true) {
        return Err(NFT_ERR);
    }
    if !nft(&active, true) {
        return Err(if c.any_udp() { TPROXY_ERR } else { NFT_ERR });
    }
    if c.protect {
        let lock = dir.join("block.nft");
        write(&lock, rules::protection(c).as_bytes())?;
        if !nft(&lock, true) {
            return Err(LOCK_ERR);
        }
    }
    sys::ensure_core()
}

pub fn preflight(c: &Config) -> Result<()> {
    if !Path::new("/sys/class/net").join(&c.device).is_dir() {
        return Err("所选入站设备不存在，请刷新列表。");
    }
    // Validate before stopping an existing service. The new process loads
    // its own configuration during startup, so running another "-t" there
    // would build the entire GeoSite matcher a third time on every apply.
    let check = path("check");
    let result = prepare(c, &check).and_then(|core| sys::test_core(&core, &check));
    sys::remove("check/config.yaml");
    result
}

fn ip_rule(af: &str, op: &str, dev: &str) -> bool {
    exec(
        "ip",
        &[
            af, "rule", op, "pref", PRIORITY, "iif", dev, "fwmark", MARK, "table", ROUTE,
        ],
    )
}
fn ip_route(af: &str, op: &str) -> bool {
    exec(
        "ip",
        &[
            af, "route", op, "local", "default", "dev", "lo", "table", ROUTE,
        ],
    )
}
fn conflict(rules: &str) -> bool {
    rules.lines().any(|line| {
        let words: Vec<_> = line.split_whitespace().collect();
        words.first().and_then(|p| p.strip_suffix(':')) == Some(PRIORITY)
            || words
                .windows(2)
                .any(|w| matches!(w[0], "lookup" | "table") && w[1] == ROUTE)
    })
}
fn add_routes(dev: &str) -> Result<()> {
    for f in ["4", "6"] {
        if f == "6" && !Path::new("/proc/net/if_inet6").exists() {
            continue;
        }
        let af = format!("-{f}");
        if output("ip", &[&af, "route", "show", "table", ROUTE])
            .is_some_and(|r| !r.trim().is_empty())
            || conflict(&output("ip", &[&af, "rule", "show"]).ok_or(ROUTE_ERR)?)
        {
            return Err(ROUTE_ERR);
        }
        if !ip_route(&af, "add") {
            return Err(ROUTE_ERR);
        }
        if write(&path(&format!("route{f}")), b"lo").is_err() {
            ip_route(&af, "del");
            return Err(sys::WRITE_ERROR);
        }
        if !ip_rule(&af, "add", dev) {
            return Err(ROUTE_ERR);
        }
        if write(&path(&format!("rule{f}")), dev.as_bytes()).is_err() {
            ip_rule(&af, "del", dev);
            return Err(sys::WRITE_ERROR);
        }
    }
    Ok(())
}
// Netifd may remove rules bound to an interface while rebuilding a bridge.
// Only recreate entries previously installed by this instance. Never flush
// routes, restart the core or rewrite persistent settings on a reconnect.
fn missing_rule(lines: &str, device: &str) -> Result<bool> {
    let mut present = false;
    let pref = format!("{PRIORITY}:");
    let expected = [
        pref.as_str(),
        "from",
        "all",
        "fwmark",
        MARK,
        "iif",
        device,
        "lookup",
        ROUTE,
    ];
    for line in lines.lines().filter(|line| conflict(line)) {
        if present || !line.split_whitespace().eq(expected) {
            return Err(ROUTE_ERR);
        }
        present = true;
    }
    Ok(!present)
}
fn repair_routes(device: &str) -> Result<bool> {
    let mut changed = false;
    for f in ["4", "6"] {
        if !path(&format!("route{f}")).exists() || sys::text(&format!("rule{f}")) != device {
            continue;
        }
        let af = format!("-{f}");
        let rules = output("ip", &[&af, "rule", "show"]).ok_or(ROUTE_ERR)?;
        let missing = missing_rule(&rules, device)?;
        let route = output("ip", &[&af, "route", "show", "table", ROUTE]).unwrap_or_default();
        if route.trim().is_empty() {
            // "add" fails if a competing route has appeared in the meantime.
            if !ip_route(&af, "add") {
                return Err(ROUTE_ERR);
            }
            changed = true;
        } else if route.trim().lines().count() != 1
            || !route
                .split_whitespace()
                .take(4)
                .eq(["local", "default", "dev", "lo"])
        {
            return Err(ROUTE_ERR);
        }
        if missing {
            if !ip_rule(&af, "add", device) {
                return Err(ROUTE_ERR);
            }
            changed = true;
        }
    }
    Ok(changed)
}
fn reconcile(c: &Config) -> Result<bool> {
    if sys::text("state") != "running" || core_pid().is_none() {
        return Ok(false);
    }
    let tables = output("nft", &["list", "tables"]).ok_or(NFT_ERR)?;
    let mut changed = false;
    for (name, owned, lock) in [
        (rules::LOCK, "owns_lock", true),
        (rules::TABLE, "owns_table", false),
    ] {
        if (lock && !c.protect)
            || !path(owned).exists()
            || tables
                .lines()
                .any(|line| line.split_whitespace().eq(["table", "inet", name]))
        {
            continue;
        }
        let plan = path("live/restore.nft");
        write(&plan, rules::recovery(c, lock).as_bytes())?;
        if !nft(&plan, false) {
            return Err(if lock { LOCK_ERR } else { NFT_ERR });
        }
        changed = true;
    }
    if !Path::new("/sys/class/net").join(&c.device).is_dir() {
        return Err("正在等待入站设备恢复，请检查 LAN 网桥。");
    }
    if c.any_udp() && repair_routes(&c.device)? {
        changed = true;
    }
    Ok(changed)
}

pub(crate) fn maintain(c: &Config) {
    let message = match reconcile(c) {
        Ok(repaired) => {
            if repaired {
                let _ = write(
                    &path("repaired"),
                    crate::activity::now().to_string().as_bytes(),
                );
            }
            ""
        }
        Err(e) => e,
    };
    if sys::text("repair-error") != message {
        if message.is_empty() {
            sys::remove("repair-error");
        } else {
            let _ = write(&path("repair-error"), message.as_bytes());
        }
    }
}

fn clear_routes() {
    for f in ["4", "6"] {
        let af = format!("-{f}");
        let rule = format!("rule{f}");
        let route = format!("route{f}");
        let dev = sys::text(&rule);
        if valid_device(&dev) {
            ip_rule(&af, "del", &dev);
            sys::remove(&rule);
        }
        if path(&route).exists() {
            ip_route(&af, "del");
            sys::remove(&route);
        }
    }
}

fn is_core(pid: u32) -> bool {
    if pid <= 1 {
        return false;
    }
    let expected = path("live/config.yaml");
    fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|argv| {
        argv.split(|b| *b == 0)
            .any(|arg| arg == expected.as_os_str().as_encoded_bytes())
    })
}
fn core_pid() -> Option<u32> {
    sys::text("pid").parse().ok().filter(|&pid| is_core(pid))
}
fn terminate(pid: u32) {
    if pid > 1 && pid <= i32::MAX as u32 {
        // SAFETY: this is a positive PID of our child or a verified orphan.
        unsafe {
            libc::kill(pid as i32, SIGTERM);
        }
    }
}
fn cleanup() -> Result<()> {
    if let Some(pid) = core_pid() {
        terminate(pid);
        for _ in 0..30 {
            if !is_core(pid) {
                break;
            }
            sleep(Duration::from_millis(50));
        }
        if is_core(pid) {
            return Err("旧版代理进程仍在运行，请稍后重试。");
        }
    }
    let gone = delete_owned("owns_table", rules::TABLE);
    clear_routes();
    for f in [
        "pid",
        "repair-error",
        "repaired",
        "live/restore.nft",
        "live/GeoSite.dat",
        "live/Country.mmdb",
        "live/config.yaml",
        "live/active.nft",
        "live/mihomo.sock",
        "events.sock",
        "live/guard.nft",
        "live/block.nft",
    ] {
        sys::remove(f);
    }
    if !gone {
        return Err(NFT_ERR);
    }
    Ok(())
}

pub fn stopped() -> Result<()> {
    let _lock = sys::lock("worker.lock", true)?;
    cleanup()?;
    sys::state("stopped")
}

pub(crate) fn stop_child(child: &mut Child) {
    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }
    terminate(child.id());
    for _ in 0..40 {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn supervise(
    signals: &mut Signals,
    c: &Config,
    required: &[u16],
    child: &mut Child,
    book: crate::activity::Journal,
) -> Result<()> {
    write(&path("pid"), child.id().to_string().as_bytes())?;
    let until = Instant::now() + Duration::from_secs(13);
    loop {
        if signals.pending().any(|s| s == SIGTERM || s == SIGINT) {
            return Ok(());
        }
        if child.try_wait().map_err(|_| BIND_ERR)?.is_some() || Instant::now() > until {
            return Err(BIND_ERR);
        }
        if Listeners::read(required).owned_by(required, child.id()) {
            break;
        }
        sleep(Duration::from_millis(90));
    }
    let _relay = crate::relay::Relay::start(c, book)?;
    if !nft(&path("live/active.nft"), false) {
        return Err(NFT_ERR);
    }
    sys::state("running")?;
    // The relay owns the periodic network checks. Wait for procd or our child.
    for sig in signals.forever() {
        if sig == SIGTERM || sig == SIGINT {
            return Ok(());
        }
        if child.try_wait().map_err(|_| EXIT_ERR)?.is_some() {
            return Err(EXIT_ERR);
        }
    }
    Err(EXIT_ERR)
}

fn launch(signals: &mut Signals) -> Result<()> {
    let c = sys::load()?;
    if !c.enabled {
        return Ok(());
    }
    let live = path("live");
    let core = prepare(&c, &live)?;
    let ports = rules::ports(&c);
    if Listeners::read(&ports).busy() {
        return Err(PORT_ERR);
    }
    if c.any_udp() {
        add_routes(&c.device)?;
    }
    install_owned("owns_table", rules::TABLE, &live.join("guard.nft"))?;
    if signals.pending().any(|s| s == SIGTERM || s == SIGINT) {
        return Ok(());
    }
    let book = crate::activity::Book::journal(&c);
    let mut cmd = sys::core_command(&core, &live);
    cmd.stdout(std::process::Stdio::piped());
    let mut child = cmd.spawn().map_err(|_| sys::CORE_ERROR)?;
    let log_thread = if let Some(pipe) = child.stdout.take() {
        let logbook = book.clone();
        match std::thread::Builder::new()
            .name("pp-routes".into())
            .spawn(move || crate::activity::observe_decisions(pipe, logbook))
        {
            Ok(t) => Some(t),
            Err(_) => {
                stop_child(&mut child);
                return Err("无法启动分流日志。");
            }
        }
    } else {
        None
    };
    let result = supervise(signals, &c, &ports, &mut child, book);
    stop_child(&mut child);
    if let Some(thread) = log_thread {
        let _ = thread.join();
    }
    result
}

pub fn worker() -> Result<()> {
    let mut signals = Signals::new([SIGTERM, SIGINT, SIGCHLD]).map_err(|_| "无法注册进程信号。")?;
    let _lock = sys::lock("worker.lock", false)?;
    sys::state("starting")?;
    cleanup()?;
    let result = launch(&mut signals);
    cleanup()?;
    if result.is_ok() {
        sys::state("stopped")?;
    }
    result
}

pub fn failure(message: &str) {
    let _ = write(&path("last-error"), message.as_bytes());
    let _ = sys::state("error");
    eprintln!("phoneproxy: {message}");
}
pub fn activate(c: &Config) -> std::result::Result<(), String> {
    if !c.enabled {
        if !exec(INIT, &["stop"]) {
            return Err("无法停止代理服务。".into());
        }
        return Ok(());
    }
    if !exec(INIT, &["enable"]) || !exec(INIT, &["restart"]) {
        return Err("无法启动 procd 服务。".into());
    }
    let until = Instant::now() + Duration::from_secs(16);
    while Instant::now() < until {
        sleep(Duration::from_millis(100));
        match sys::text("state").as_str() {
            "running" => return Ok(()),
            "error" => return Err(sys::text("last-error")),
            _ => {}
        }
    }
    Err("等待 Mihomo 启动超时。".into())
}

// Topology changes require new nftables selectors or new sockets. Everything
// else can be replaced inside the same Mihomo instance on its private API.
pub fn same_topology(old: &Config, next: &Config) -> bool {
    old.enabled
        && next.enabled
        && old.macs == next.macs
        && old.device == next.device
        && old.udp == next.udp
        && old.dns == next.dns
        && old.protect == next.protect
        && crate::tailnet::active(old) == crate::tailnet::active(next)
        && rules::ports(old) == rules::ports(next)
        && rules::traffic(old, false) == rules::traffic(next, false)
}

pub fn reload(c: &Config) -> Result<()> {
    use std::{
        io::{Read, Write},
        os::unix::net::UnixStream,
    };
    const ERR: &str = "无法热更新，正在重新加载服务。";
    let pid = core_pid().ok_or(ERR)?;
    if sys::text("state") != "running" || !table(rules::TABLE) || c.protect && !table(rules::LOCK) {
        return Err(ERR);
    }
    let dir = path("live");
    c.features().link_data(&dir)?;
    write(
        &dir.join("config.yaml"),
        &serde_json::to_vec(&c.mihomo()?).map_err(|_| sys::WRITE_ERROR)?,
    )?;
    let mut sock = UnixStream::connect(crate::activity::CONTROL).map_err(|_| ERR)?;
    let timeout = Some(Duration::from_secs(8));
    sock.set_read_timeout(timeout).map_err(|_| ERR)?;
    sock.set_write_timeout(timeout).map_err(|_| ERR)?;
    sock.write_all(b"PUT /configs?force=false HTTP/1.0\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").map_err(|_|ERR)?;
    let mut response = Vec::new();
    sock.take(8192)
        .read_to_end(&mut response)
        .map_err(|_| ERR)?;
    if !matches!(
        std::str::from_utf8(&response)
            .ok()
            .and_then(|s| s.split_whitespace().nth(1)),
        Some("204")
    ) {
        return Err(ERR);
    }
    let ports = rules::ports(c);
    if core_pid() != Some(pid) || !Listeners::read(&ports).owned_by(&ports, pid) {
        return Err(ERR);
    }
    let mut event = UnixStream::connect(path(crate::activity::EVENTS)).map_err(|_| ERR)?;
    event
        .set_read_timeout(Some(Duration::from_secs(3)))
        .map_err(|_| ERR)?;
    event.write_all(b"U").map_err(|_| ERR)?;
    let mut ok = [0u8];
    event.read_exact(&mut ok).map_err(|_| ERR)?;
    if ok[0] != b'1' {
        return Err(ERR);
    }
    Ok(())
}

fn tproxy() -> bool {
    if Path::new("/sys/module/nft_tproxy").exists() {
        return true;
    }
    fs::read_dir("/lib/modules")
        .into_iter()
        .flatten()
        .flatten()
        .any(|dir| {
            [
                "nft_tproxy.ko",
                "nft_tproxy.ko.gz",
                "nft_tproxy.ko.zst",
                "nft_tproxy.ko.xz",
            ]
            .iter()
            .any(|p| dir.path().join(p).is_file())
        })
}

pub fn status() -> Value {
    let mut state = sys::text("state");
    if state.is_empty() {
        state = "stopped".into();
    }
    let mut error = if state == "error" {
        sys::text("last-error")
    } else {
        String::new()
    };
    let want_lock = path("owns_lock").is_file();
    let protected = want_lock && table(rules::LOCK);
    let mut ruleset = String::new();
    if state == "running" {
        ruleset = output("nft", &["list", "table", "inet", rules::TABLE]).unwrap_or_default();
        if core_pid().is_none()
            || !ruleset.contains("chain selected_nat")
            || want_lock && !protected
        {
            state = "lost".into();
            error = "代理进程或规则已丢失，正在等待恢复。".into();
        } else {
            error = sys::text("repair-error");
        }
    }
    let mut clients = serde_json::Map::new();
    let mut group = Value::Null;
    let mut revision = None;
    if let Ok(cfg) = sys::load() {
        revision = Some(cfg.revision);
        if state == "running" {
            group = crate::egress::status(&cfg);
        }
        for (i, mac) in cfg.macs.iter().enumerate() {
            clients.insert(mac.clone(), rules::counts(&ruleset, Some(i)));
        }
    }
    json!({"state":state,"revision":revision,"feedEvent":sys::text("feed-event"),"dynamic":crate::dynamic::status(),"group":group,"error":error,"core":sys::core_path().unwrap_or_default(),
        "counts":rules::counts(&ruleset,None),"perDevice":clients,"protected":protected,"tproxy":tproxy(),
        "lastRepair":sys::text("repaired").parse::<u64>().ok(),
        "backend":"rust","version":env!("CARGO_PKG_VERSION")})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restore_only_missing_rules() {
        let good = "10942: from all fwmark 0x40000000/0x40000000 iif br-lan lookup 163";
        assert_eq!(missing_rule(good, "br-lan"), Ok(false));
        assert_eq!(
            missing_rule("32766: from all lookup main", "br-lan"),
            Ok(true)
        );
        assert!(missing_rule(good, "other").is_err());
        assert!(missing_rule(&format!("{good}\n{good}"), "br-lan").is_err());
        assert!(missing_rule("10942: from all lookup 12", "br-lan").is_err());
    }
    #[test]
    fn do_not_borrow_existing_rules() {
        assert!(conflict("10942: from all lookup main"));
        assert!(conflict("2000: from all lookup 163 "));
        assert!(!conflict(
            "109420: from all lookup 1630\\n32766: from all lookup main"
        ));
    }
}
