//! On-demand checks for one saved device. A router-generated probe never
//! counts as a successful phone connection and has no user-controlled URL.
use crate::{
    activity,
    config::{Config, Dns, Result, Udp},
    devices, egress, engine,
    ports::Listeners,
    system as sys,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    net::UdpSocket,
    time::{Duration, Instant},
};

fn check(label: &str, state: &str, detail: impl AsRef<str>, action: &str) -> Value {
    json!({"label":label,"state":state,"detail":detail.as_ref(),"action":action})
}
fn recent(snapshot: &Value, mac: &str, protocol: &str) -> Value {
    let label = format!("{protocol} 真实回传");
    if snapshot["ok"] != true {
        return check(&label, "skip", "日志服务未就绪。", "检查插件状态。");
    }
    let rows = snapshot["entries"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut proxied = 0;
    let mut direct = 0;
    let mut failed = 0;
    let mut other = 0;
    let mut latest = None;
    for row in rows
        .iter()
        .filter(|r| r["mac"] == mac && r["protocol"] == protocol)
    {
        if row["download"].as_u64().unwrap_or_default() > 0 {
            if row["route"] == "proxy" && row["node"].as_str().is_some_and(|v| !v.is_empty()) {
                proxied += 1;
                if latest.is_none_or(|(t, _)| t < row["last"].as_u64().unwrap_or_default()) {
                    latest = Some((
                        row["last"].as_u64().unwrap_or_default(),
                        row["node"].as_str().unwrap_or_default(),
                    ));
                }
            } else if row["route"] == "direct" {
                direct += 1;
            } else {
                other += 1;
            }
        } else if matches!(row["state"].as_str(), Some("failed" | "empty" | "waiting")) {
            failed += 1;
        }
    }
    let (state, reason, action) = if let Some((_, node)) = latest {
        (
            "ok",
            format!("{proxied} 条代理连接收到数据，最近使用 {node}。"),
            "",
        )
    } else if failed > 0 {
        (
            "warn",
            format!("{failed} 条连接未收到回传，未确认节点成功。"),
            "检查连接日志和节点测速，确认目标规则是否拦截。",
        )
    } else if direct > 0 {
        (
            "info",
            format!("{direct} 条直连有回传，尚无代理回传证据。"),
            "在手机访问应走代理的网站，再检查日志。",
        )
    } else if other > 0 {
        (
            "info",
            "收到回传，但未识别具体节点。".into(),
            "查看连接日志的命中规则。",
        )
    } else {
        (
            "info",
            "日志保留范围内还没有可确认的回传。".into(),
            "在该设备发起新连接后重试。",
        )
    };
    let mut result = check(&label, state, reason, action);
    result["counts"] = json!({"proxy":proxied,"direct":direct,"failed":failed,"unknown":other});
    result["last"] = json!(latest.map(|(ts, _)| ts));
    result
}

fn dns(port: u16, kind: u8) -> Option<bool> {
    let socket = UdpSocket::bind(("127.0.0.1", 0)).ok()?;
    socket.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    socket.connect(("127.0.0.1", port)).ok()?;
    let mut query = b"\x70\x70\x01\0\0\x01\0\0\0\0\0\0\x02cp\x0acloudflare\x03com\0\0".to_vec();
    query.extend_from_slice(&[kind, 0, 1]);
    socket.send(&query).ok()?;
    let mut bytes = [0u8; 4096];
    let size = socket.recv(&mut bytes).ok()?;
    if size < 12 || bytes[..2] != query[..2] || bytes[2] & 128 == 0 || bytes[3] & 15 != 0 {
        return None;
    }
    Some(bytes[6] != 0 || bytes[7] != 0)
}
fn resolution(port: u16, kind: u8) -> Value {
    let label = if kind == 1 { "DNS · A" } else { "DNS · AAAA" };
    let source = if port == 17953 {
        "Mihomo"
    } else {
        "路由器本机"
    };
    match dns(port, kind) {
        Some(true) => check(label, "ok", format!("{source} 解析器返回了应答记录。"), ""),
        Some(false) => check(
            label,
            "info",
            format!("{source} 已响应，未返回记录。"),
            "确认上游解析及 IPv6 设置。",
        ),
        None => check(
            label,
            "warn",
            format!("{source} 解析器未返回有效应答。"),
            "检查 DNS 服务和上游连接。外部指定的 DNS 不在此检测范围内。",
        ),
    }
}
fn https(port: u16, ipv6: bool) -> Value {
    let start = Instant::now();
    let (label, url) = if ipv6 {
        (
            "IPv6 · HTTPS",
            "https://[2606:4700:4700::1111]/cdn-cgi/trace",
        )
    } else {
        ("IPv4 · HTTPS", "https://1.1.1.1/cdn-cgi/trace")
    };
    let response = sys::output(
        "curl",
        &[
            "-q",
            "--silent",
            "--fail",
            "--globoff",
            "--noproxy",
            "",
            "--proxy",
            &format!("socks5h://127.0.0.1:{port}"),
            "--connect-timeout",
            "5",
            "--max-time",
            "8",
            "--max-filesize",
            "8192",
            url,
        ],
    );
    if response.is_some_and(|s| {
        s.lines().any(|l| {
            l.strip_prefix("ip=")
                .is_some_and(|ip| ip.parse::<std::net::IpAddr>().is_ok())
        })
    }) {
        check(
            label,
            "ok",
            format!(
                "通过该设备策略入口收到响应，耗时 {} ms。",
                start.elapsed().as_millis()
            ),
            "",
        )
    } else {
        check(
            label,
            "warn",
            "固定地址测试未通过。",
            if ipv6 {
                "检查节点是否支持 IPv6，失败不影响 IPv4 结果。"
            } else {
                "检查规则、节点及证书时间，单一测试站点也可能不可用。"
            },
        )
    }
}
fn outlet(c: &Config, status: &Value, mac: &str) -> Value {
    let plan = c.egress.as_ref();
    let id = plan.and_then(|p| p.assignments.get(mac));
    let group = if let Some(key) = id {
        if !egress::group_id(key) {
            let name = c
                .snapshots
                .get(key)
                .and_then(|n| n["name"].as_str())
                .unwrap_or("未命名节点");
            return check(
                "默认去向",
                "info",
                format!("固定使用 {name}，另有指定出口的规则优先。"),
                "",
            );
        }
        status["group"]["groups"]
            .as_array()
            .and_then(|g| g.iter().find(|v| v["id"] == *key))
    } else if plan.is_some_and(|p| p.strategy != egress::Strategy::Single) {
        Some(&status["group"])
    } else {
        return check(
            "默认去向",
            "info",
            format!(
                "跟随主节点 {}。",
                c.node
                    .as_ref()
                    .and_then(|n| n["name"].as_str())
                    .unwrap_or("未配置")
            ),
            "",
        );
    };
    let Some(g) = group.filter(|g| g["loaded"] == true) else {
        return check(
            "代理组",
            "warn",
            "未获取代理组运行状态。",
            "确认已保存出口策略，检查服务状态。",
        );
    };
    let members = g["members"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let down = members.iter().filter(|r| r["alive"] == false).count();
    let group_name = g["name"].as_str().unwrap_or("默认组");
    if down > 0 && down == members.len() {
        return check(
            "代理组",
            "warn",
            format!("{group_name} 所有成员最近检查均未通过。"),
            "请复测节点或选择其他可用成员。",
        );
    }
    let current = g["current"]
        .as_str()
        .map(|name| format!("，当前使用 {name}"))
        .unwrap_or_default();
    check(
        "代理组",
        "info",
        format!(
            "{group_name} 共 {} 个成员，{down} 个报告异常{current}。",
            members.len()
        ),
        "",
    )
}
#[derive(Deserialize)]
struct Request {
    mac: String,
    #[serde(default)]
    active: bool,
}

pub fn run(raw: &str) -> Result<Value> {
    let _lock = sys::lock("diagnose.lock", false)?;
    let form: Request = serde_json::from_str(raw).map_err(|_| "请选择需要检查的设备。")?;
    let c = sys::load()?;
    let mac = &form.mac;
    let i = c
        .macs
        .iter()
        .position(|m| m == mac)
        .ok_or("设备未保存，请先在设备管理中选择并应用。")?;
    let status = engine::status();
    let devices = devices::list();
    let row = devices["devices"]
        .as_array()
        .and_then(|v| v.iter().find(|r| r["mac"] == *mac));
    let mut items = vec![];
    let connected = match row {
        Some(d)
            if d["device"]
                .as_str()
                .is_some_and(|v| !v.is_empty() && v != c.device) =>
        {
            check(
                "接入网络",
                "warn",
                "邻居表的入站设备与所选网桥不同。",
                "检查接入的 Wi-Fi 与 LAN 网桥。",
            )
        }
        Some(d) if d["wifi"] == true => {
            check("接入网络", "ok", "路由器确认该设备已关联 Wi-Fi。", "")
        }
        Some(d) if d["reachable"] == true => check("接入网络", "ok", "邻居表显示设备可达。", ""),
        _ => check(
            "接入网络",
            "info",
            "暂时未确认设备在线。",
            "唤醒手机并检查 Wi-Fi 私有地址是否发生变化。",
        ),
    };
    items.push(connected);
    let running = c.enabled && status["state"] == "running";
    items.push(if !c.enabled {
        check("代理服务", "info", "代理尚未启用。", "在概览中启用后保存。")
    } else if running {
        check("代理服务", "ok", "Mihomo 和插件规则表均在运行。", "")
    } else {
        check(
            "代理服务",
            "error",
            "服务或规则未就绪。",
            "请在概览查看故障提示。",
        )
    });
    let paused = c.paused(mac);
    let mut tested = false;
    if paused {
        items.push(check(
            "设备策略",
            "info",
            "已暂停该设备的代理与断线保护。",
            "在设备策略中恢复后应用。",
        ));
    } else if running {
        let port = egress::socks(&c, i);
        let ready = sys::text("pid")
            .parse::<u32>()
            .is_ok_and(|p| Listeners::read(&[port]).owned_by(&[port], p));
        items.push(if ready {
            check(
                "本机入口",
                "ok",
                "已确认策略入口由当前 Mihomo 进程监听。",
                "",
            )
        } else {
            check(
                "本机入口",
                "error",
                "监听端口缺失或属于其他进程。",
                "检查插件端口冲突。",
            )
        });
        items.push(outlet(&c, &status, mac));
        let counts = &status["perDevice"][mac];
        let handled =
            counts["tcp"].as_u64().unwrap_or_default() + counts["udp"].as_u64().unwrap_or_default();
        let rules =
            sys::output("nft", &["list", "table", "inet", crate::rules::TABLE]).unwrap_or_default();
        let selected =
            rules.contains(&format!("\"pp_tcp_{i}\"")) && rules.to_ascii_uppercase().contains(mac);
        items.push(if !selected {
            check(
                "设备规则",
                "error",
                "未找到此设备的 TCP 入口规则。",
                "重新应用设置并检查入站网桥。",
            )
        } else if handled == 0 {
            check(
                "设备规则",
                "info",
                "规则已加载，暂时没有 TCP 或 UDP 转发命中。",
                "从手机开启新连接，检查是否接入指定网络。",
            )
        } else {
            check(
                "设备规则",
                "ok",
                format!(
                    "TCP 命中 {} 次，UDP 命中 {} 次。计数只表示流量被接管。",
                    counts["tcp"], counts["udp"]
                ),
                "",
            )
        });
        let snapshot = activity::read(false);
        items.push(recent(&snapshot, mac, "TCP"));
        items.push(match c.udp_for(mac) {
            Udp::Proxy => recent(&snapshot, mac, "UDP"),
            Udp::Block => check(
                "UDP",
                "info",
                "按设置阻止公网 UDP。部分应用可能改用 TCP。",
                "",
            ),
            Udp::Direct => check(
                "UDP",
                "info",
                "公网 UDP 允许直连。",
                "如需 UDP 代理，请先确认出口支持。",
            ),
        });
        if form.active && ready {
            let dns_port = if c.dns_for(mac) == Dns::Proxy {
                17953
            } else {
                53
            };
            tested = true;
            std::thread::scope(|s| {
                let handles = [
                    s.spawn(|| resolution(dns_port, 1)),
                    s.spawn(|| resolution(dns_port, 28)),
                    s.spawn(|| https(port, false)),
                    s.spawn(|| https(port, true)),
                ];
                for handle in handles {
                    if let Ok(result) = handle.join() {
                        items.push(result);
                    }
                }
            });
        }
    }
    if sys::load()?.revision != c.revision {
        return Err("检测期间设置发生变化，请重新检测。");
    }
    Ok(
        json!({"ok":true,"time":activity::now(),"revision":c.revision,"items":items,"active":tested,"paused":paused}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn evidence_is_scoped_and_excludes_direct_unknown_and_empty() {
        let s = json!({"ok":true,"entries":[
            {"mac":"a","protocol":"TCP","download":7,"route":"direct","target":"private"},
            {"mac":"a","protocol":"TCP","download":9,"route":"proxy"},
            {"mac":"a","protocol":"TCP","download":0,"node":"node","route":"proxy","state":"empty"},
            {"mac":"b","protocol":"TCP","download":44,"node":"node","route":"proxy"},
            {"mac":"a","protocol":"UDP","download":15,"node":"node","route":"proxy"}]});
        let a = recent(&s, "a", "TCP");
        assert_eq!(
            a["counts"],
            json!({"direct":1,"proxy":0,"failed":1,"unknown":1})
        );
        assert_eq!(a["state"], "warn");
        assert!(!a.to_string().contains("private"));
        assert_eq!(recent(&s, "a", "UDP")["state"], "ok");
        assert_eq!(recent(&s, "b", "TCP")["counts"]["proxy"], 1);
    }
}
