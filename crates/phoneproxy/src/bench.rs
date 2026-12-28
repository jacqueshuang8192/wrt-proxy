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
const SECOND_URL: &str = "https://www.gstatic.com/generate_204";
const HISTORY: &str = "speed.json";
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Test {
    Standard,
    Quick,
    Deep,
    Verify,
}
impl Test {
    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "" | "standard" => Ok(Self::Standard),
            "quick" => Ok(Self::Quick),
            "deep" => Ok(Self::Deep),
            "verify" => Ok(Self::Verify),
            _ => Err("不支持此测速方式。"),
        }
    }
}
fn transfer(port: u16, url: &str, size: u64, seconds: u8) -> Option<(u64, u64)> {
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
            &seconds.to_string(),
            "--connect-timeout",
            "5",
            "--max-filesize",
            &size.max(4096).to_string(),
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
    let bytes = parts.next()?.parse().ok()?;
    if (size == 0 && code == "204") || (size > 0 && code == "200" && bytes == size) {
        Some((ms.max(1), bytes))
    } else {
        None
    }
}

// Each operation tests one node through a private, disposable core. A failed
// download sample alone is never sufficient evidence for a cleanup.
pub fn measure(port: u16, mode: Test) -> Value {
    let start = std::time::Instant::now();
    let mut timings = vec![];
    let mut attempts = 0;
    for _ in 0..if mode == Test::Deep { 3 } else { 1 } {
        attempts += 1;
        if let Some((ms, _)) = transfer(port, CHECK_URL, 0, if mode == Test::Deep { 3 } else { 6 })
        {
            timings.push(ms);
        }
    }
    let first_ok = !timings.is_empty();
    if !first_ok || mode == Test::Verify {
        attempts += 1;
        if let Some((ms, _)) = transfer(port, SECOND_URL, 0, 5) {
            timings.push(ms);
        }
    }
    timings.sort_unstable();
    let ping = timings.get(timings.len() / 2).copied();
    let jitter = if timings.len() > 1 {
        Some(timings[timings.len() - 1] - timings[0])
    } else {
        None
    };
    let download = ping.is_some() && matches!(mode, Test::Standard | Test::Deep);
    let (sample, ip) = if download {
        let size = if mode == Test::Deep { 1048576 } else { 262144 };
        let url = format!("https://speed.cloudflare.com/__down?bytes={size}");
        std::thread::scope(|s| {
            let h = s.spawn(|| activity::trace(true, port).ok());
            (transfer(port, &url, size, 10), h.join().ok().flatten())
        })
    } else {
        (None, None)
    };
    let mbps = sample.map(|(ms, n)| ((n as f64 * 0.8 / ms as f64).round()) / 100.0);
    json!({"ok":true,"alive":ping.is_some(),"ms":ping,"mbps":mbps,"exit":ip,
        "verified":mode==Test::Verify,"passed":timings.len(),"attempts":attempts,"jitter":jitter,
        "bytes":sample.map(|(_,n)|n),"time":activity::now(),"duration":start.elapsed().as_millis() as u64,
        "detail":if ping.is_none(){"两个检测地址均未通过"}else if !first_ok{"备用检测地址通过"}else if download&&sample.is_none(){"可连接，下载样本未完成"}else{"已完成"}})
}
// Twenty compact samples per opaque node id, in tmpfs only. One sample
// represents one completed test, not the number of HTTP requests it made.
fn score(report: &mut Value, previous: Option<&Value>) {
    let mut samples = previous
        .and_then(|v| v["_runs"].as_array())
        .cloned()
        .unwrap_or_default();
    let ok = report["alive"] == true;
    samples.push(if ok {
        json!([report["ms"], report["jitter"]])
    } else {
        Value::Null
    });
    if samples.len() > 20 {
        samples.drain(..samples.len() - 20);
    }
    let mut delay = Vec::new();
    let mut variations = Vec::new();
    for s in &samples {
        if let Some(ms) = s[0].as_u64() {
            if let Some(&last) = delay.last() {
                variations.push(ms.abs_diff(last));
            }
            if let Some(j) = s[1].as_u64() {
                variations.push(j);
            }
            delay.push(ms);
        }
    }
    let n = samples.len() as u64;
    let successes = delay.len() as u64;
    let average = |v: &[u64]| v.iter().sum::<u64>().checked_div(v.len() as u64);
    let mean = average(&delay);
    let jitter = average(&variations);
    let stability = if successes == 0 {
        0
    } else {
        let latency = 1500_u64.saturating_sub(mean.unwrap_or_default());
        let smooth = 300_u64.saturating_sub(jitter.unwrap_or_default());
        (600 * successes / n + 250 * latency / 1500 + 150 * smooth / 300 + 5) / 10
    };
    report["samples"] = json!(n);
    report["successRate"] = json!((100 * successes + n / 2) / n);
    report["meanMs"] = json!(mean);
    report["variation"] = json!(jitter);
    report["score"] = json!(stability);
    report["_runs"] = json!(samples);
}

fn load() -> BTreeMap<String, Value> {
    serde_json::from_str(&sys::text(HISTORY)).unwrap_or_default()
}
pub fn history(ids: &[String]) -> Value {
    let mut history = load();
    history.retain(|k, v| {
        if let Some(row) = v.as_object_mut() {
            row.remove("_runs");
        }
        ids.contains(k)
    });
    json!(history)
}
pub fn run(raw: &str) -> Result<Value> {
    let _lock = sys::lock("probe.lock", false)?;
    let _guard = sys::lock("config.lock", false)?;
    let form: Value = serde_json::from_str(raw).map_err(|_| "测速参数无效。")?;
    let mode = Test::parse(form["mode"].as_str().unwrap_or_default())?;
    let batch = form["batch"].as_str().unwrap_or_default();
    if mode == Test::Verify && !subscription::valid_id(batch) {
        return Err("请重新发起清理。");
    }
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
    let result = activity::temporary(&candidate, Some(mode));
    activity::cleanup_probe(recycle);
    let mut report = match result {
        Ok(v) => v,
        Err(e) => json!({"ok":true,"alive":false,"time":activity::now(),"detail":e}),
    };
    report["id"] = json!(key);
    let mut tests = load();
    if mode == Test::Verify {
        report["batch"] = json!(batch);
        report["version"] = json!(req.token);
    }
    if matches!(mode, Test::Quick | Test::Verify) && report["alive"] == true {
        if let Some(old) = tests.get(&key).filter(|t| t["mbps"].is_number()) {
            for field in ["mbps", "exit", "bytes", "sampleTime"] {
                report[field] = old[field].clone();
            }
        }
    } else if report["mbps"].is_number() {
        report["sampleTime"] = report["time"].clone();
    }
    // A local startup/configuration error is not proof of a failed network test.
    if report["attempts"].is_number() {
        score(&mut report, tests.get(&key));
    } else {
        return Ok(report);
    }
    tests.insert(key, report.clone());
    report.as_object_mut().unwrap().remove("_runs");
    if tests.len() > 4096 {
        tests.retain(|_, v| {
            activity::now().saturating_sub(v["time"].as_u64().unwrap_or_default()) < 86400
        });
    }
    sys::write(
        &sys::path(HISTORY),
        &serde_json::to_vec(&tests).unwrap_or_default(),
    )?;
    crate::dynamic::queue();
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_score_tracks_both_loss_and_jitter() {
        let mut fast = json!({"alive":true,"ms":30,"jitter":4});
        score(&mut fast, None);
        assert_eq!(fast["samples"], 1);
        let mut failed = json!({"alive":false});
        score(&mut failed, Some(&fast));
        assert_eq!(failed["successRate"], 50);
        assert!(failed["score"].as_u64() < fast["score"].as_u64());
        let mut slow = json!({"alive":true,"ms":1500,"jitter":300});
        score(&mut slow, Some(&fast));
        assert!(slow["score"].as_u64() < fast["score"].as_u64());
        for _ in 0..24 {
            let mut report = json!({"alive":false});
            score(&mut report, Some(&failed));
            failed = report;
        }
        assert_eq!(failed["samples"], 20);
        assert_eq!(failed["score"], 0);
    }
}
