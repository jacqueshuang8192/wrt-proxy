//! Bounded, on-demand tests via a separate loopback-only core. No arbitrary
//! download targets, forwarding changes, saved credentials or automatic pulls.
use crate::{
    activity,
    config::{Config, Mode, Result, Udp},
    subscription, system as sys,
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, process::Stdio};

pub const CHECK_URL: &str = "https://cp.cloudflare.com/generate_204";
const SAMPLE: &str = "https://speed.cloudflare.com/__down?bytes=262144";
const HISTORY: &str = "speed.json";

fn transfer(port: u16, sample: bool) -> Option<(u64, u64)> {
    let url = if sample { SAMPLE } else { CHECK_URL };
    let proxy = format!("socks5h://127.0.0.1:{port}");
    let reply = sys::command("curl")
        .args([
            "-q",
            "--silent",
            "--fail",
            "--noproxy",
            "",
            "--proxy",
            &proxy,
            "--max-time",
            if sample { "10" } else { "7" },
            "--connect-timeout",
            "6",
            "--max-filesize",
            "262144",
            "--output",
            "/dev/null",
            "--write-out",
            "%{http_code} %{time_total} %{size_download}",
            url,
        ])
        .stdout(Stdio::piped())
        .output()
        .ok()?;
    if !reply.status.success() {
        return None;
    }
    let text = std::str::from_utf8(&reply.stdout).ok()?;
    let mut parts = text.split_whitespace();
    let code = parts.next()?;
    let ms = (parts.next()?.parse::<f64>().ok()? * 1000.0).ceil() as u64;
    let bytes = parts.next()?.parse::<u64>().ok()?;
    if (!sample && code == "204") || (sample && code == "200" && bytes == 262144) {
        Some((ms.max(1), bytes))
    } else {
        None
    }
}
pub fn measure(port: u16) -> Value {
    // A single test at a time on small routers. Keep latency separate
    // from throughput; the latter includes DNS and TLS setup.
    let start = std::time::Instant::now();
    let ping = transfer(port, false).map(|v| v.0);
    let (sample, ip) = if ping.is_some() {
        std::thread::scope(|s| {
            let h = s.spawn(|| activity::trace(true, port).ok());
            (transfer(port, true), h.join().ok().flatten())
        })
    } else {
        (None, None)
    };
    let mbps = sample.map(|(ms, n)| ((n as f64 * 0.8 / ms as f64).round()) / 100.0);
    json!({"ok":true,"alive":ping.is_some(),"ms":ping,"mbps":mbps,"exit":ip,
        "bytes":sample.map(|(_,n)|n),"time":activity::now(),"duration":start.elapsed().as_millis() as u64,
        "detail":if ping.is_none(){"HTTPS 健康检查未通过"}else if sample.is_none(){"可连接，下载样本未完成"}else{"已完成"}})
}

fn load() -> BTreeMap<String, Value> {
    serde_json::from_str(&sys::text(HISTORY)).unwrap_or_default()
}
pub fn history(ids: &[String]) -> Value {
    let mut history = load();
    history.retain(|k, _| ids.contains(k));
    json!(history)
}
pub fn run(raw: &str) -> Result<Value> {
    let _lock = sys::lock("probe.lock", false)?;
    let _guard = sys::lock("config.lock", false)?;
    let req: subscription::Selection =
        serde_json::from_str(raw).map_err(|_| "请先选择测速节点。")?;
    let catalog = subscription::by_token(&req.token)?;
    let key = catalog
        .keys
        .get(req.index)
        .ok_or("节点已更新，请刷新。")?
        .clone();
    let candidate = Config {
        mode: Mode::Mihomo,
        node: Some(
            catalog
                .nodes
                .into_iter()
                .nth(req.index)
                .ok_or("节点不存在。")?,
        ),
        udp: Udp::Block,
        ..Default::default()
    }
    .validate()?;
    let recycle = !sys::path("mihomo").exists() && !sys::load()?.enabled;
    let result = activity::temporary(&candidate, true);
    activity::cleanup_probe(recycle);
    let mut report = match result {
        Ok(v) => v,
        Err(e) => json!({"ok":true,"alive":false,"time":activity::now(),"detail":e}),
    };
    report["id"] = json!(key);
    let mut tests = load();
    tests.insert(key, report.clone());
    if tests.len() > 4096 {
        tests.retain(|_, v| {
            activity::now().saturating_sub(v["time"].as_u64().unwrap_or_default()) < 86400
        });
    }
    let _ = sys::write(
        &sys::path(HISTORY),
        &serde_json::to_vec(&tests).unwrap_or_default(),
    );
    Ok(report)
}
