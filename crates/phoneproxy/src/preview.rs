//! Offline rule preview. Never resolve user input, send a packet to the
//! supplied target, or substitute an address returned by a remote service.
use crate::{
    config::{Config, Result, Udp},
    policy::{Action, Routing},
    system as sys,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashSet, net::IpAddr};
const DATA: &str = "地理数据库不可用，无法预览这条规则。";
const INPUT: &str = "请输入域名或 IP、有效端口和协议。";
fn varint(data: &mut &[u8]) -> Option<usize> {
    let mut n = 0usize;
    for shift in (0..usize::BITS).step_by(7) {
        let (a, b) = data.split_first()?;
        *data = b;
        n |= ((a & 127) as usize) << shift;
        if a & 128 == 0 {
            return Some(n);
        }
    }
    None
}
fn bytes<'a>(data: &mut &'a [u8]) -> Option<&'a [u8]> {
    let len = varint(data)?;
    let (value, tail) = data.split_at_checked(len)?;
    *data = tail;
    Some(value)
}
fn suffix(host: &str, base: &str) -> bool {
    host == base || host.strip_suffix(base).is_some_and(|s| s.ends_with('.'))
}
fn domain_entry(mut data: &[u8], host: &str) -> Option<bool> {
    let mut kind = 0;
    while !data.is_empty() {
        match varint(&mut data)? {
            8 => kind = varint(&mut data)?,
            18 => {
                let p = std::str::from_utf8(bytes(&mut data)?).ok()?;
                return Some(match kind {
                    0 => host.contains(p),
                    1 => regex_lite::Regex::new(p).is_ok_and(|r| r.is_match(host)),
                    2 => suffix(host, p),
                    3 => host == p,
                    _ => false,
                });
            }
            _ => return None,
        }
    }
    Some(false)
}
fn sites(mut data: &[u8], wanted: &HashSet<&str>, host: &str) -> Option<HashSet<String>> {
    let mut matches = HashSet::new();
    while !data.is_empty() {
        if varint(&mut data)? != 10 {
            return None;
        }
        let mut set = bytes(&mut data)?;
        if varint(&mut set)? != 10 {
            return None;
        }
        let name = std::str::from_utf8(bytes(&mut set)?)
            .ok()?
            .to_ascii_lowercase();
        if !wanted.contains(name.as_str()) {
            continue;
        }
        while !set.is_empty() {
            if varint(&mut set)? != 18 {
                return None;
            }
            if domain_entry(bytes(&mut set)?, host)? {
                matches.insert(name);
                break;
            }
        }
    }
    Some(matches)
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Request {
    target: String,
    ip: String,
    port: u16,
    network: String,
    mac: String,
    routing: String,
    options: String,
}

fn local(ip: IpAddr) -> bool {
    const BYPASS: &[&str] = &[
        "0.0.0.0/8",
        "10.0.0.0/8",
        "100.64.0.0/10",
        "127.0.0.0/8",
        "169.254.0.0/16",
        "172.16.0.0/12",
        "192.168.0.0/16",
        "224.0.0.0/4",
        "240.0.0.0/4",
        "::/128",
        "::1/128",
        "fc00::/7",
        "fe80::/10",
        "ff00::/8",
    ];
    BYPASS.iter().any(|s| {
        s.parse::<ipnet::IpNet>()
            .is_ok_and(|net| net.contains(&ip.to_canonical()))
    })
}
fn evaluate(req: Request, c: &Config) -> Result<Value> {
    let mut routing: Routing = if req.routing.is_empty() {
        c.policy_for(&req.mac).cloned().unwrap_or_default()
    } else {
        serde_json::from_str(&req.routing).map_err(|_| INPUT)?
    };
    routing.validate()?;
    let target = req.target.trim().trim_end_matches('.').to_ascii_lowercase();
    if !phoneproxy_common::valid_host(&target)
        || req.port == 0
        || !matches!(req.network.as_str(), "TCP" | "UDP")
    {
        return Err(INPUT);
    }
    let ip = target.parse::<IpAddr>().ok();
    let host = if ip.is_some() { "" } else { target.as_str() };
    let ip = if ip.is_none() && !req.ip.is_empty() {
        Some(req.ip.parse::<IpAddr>().map_err(|_| INPUT)?)
    } else {
        ip
    };
    let reply = |action: Action, rule: &str, rank: usize| json!({"ok":true,"action":action.name(),"rule":rule,"rank":rank,"ipKnown":ip.is_some()});
    #[derive(Deserialize)]
    struct Options {
        dns: crate::config::Dns,
        udp: Udp,
        paused: bool,
    }
    let options: Options = if req.options.is_empty() {
        Options {
            dns: c.dns_for(&req.mac),
            udp: c.udp_for(&req.mac),
            paused: c.paused(&req.mac),
        }
    } else {
        serde_json::from_str(&req.options).map_err(|_| INPUT)?
    };
    if !req.mac.is_empty() && !c.macs.contains(&req.mac) && req.options.is_empty() {
        return Ok(reply(Action::Direct, "未选设备", 0));
    }
    if options.paused {
        return Ok(reply(Action::Direct, "已暂停代理", 0));
    }
    if req.port == 53 {
        return Ok(
            json!({"ok":true,"action":if options.dns==crate::config::Dns::Proxy{"dns"}else{"direct"},"rank":0,"rule":"普通 DNS"}),
        );
    }
    if ip.is_some_and(local) {
        return Ok(reply(Action::Direct, "局域网例外", 0));
    }
    if req.network == "UDP" && options.udp != Udp::Proxy {
        return Ok(reply(
            if options.udp == Udp::Block {
                Action::Reject
            } else {
                Action::Direct
            },
            "UDP 处理",
            0,
        ));
    }
    if !routing.active() {
        return Ok(reply(Action::Proxy, "全局代理", 0));
    }
    let mut matched = None;
    let mut country = None;
    for (i, item) in routing.items.iter().enumerate().filter(|(_, r)| r.enabled) {
        let v = &item.value;
        let hit = match item.kind.as_str() {
            "GEOSITE" if !host.is_empty() => {
                if matched.is_none() {
                    let wanted = routing
                        .items
                        .iter()
                        .filter(|r| r.enabled && r.kind == "GEOSITE")
                        .map(|r| r.value.as_str())
                        .collect();
                    let data =
                        std::fs::read("/usr/share/phoneproxy/GeoSite.dat").map_err(|_| DATA)?;
                    matched = Some(sites(&data, &wanted, host).ok_or(DATA)?);
                }
                matched.as_ref().is_some_and(|s| s.contains(v))
            }
            "GEOIP" if ip.is_some() => {
                if country.is_none() {
                    let db = maxminddb::Reader::open_readfile("/usr/share/phoneproxy/Country.mmdb")
                        .map_err(|_| DATA)?;
                    let record = db
                        .lookup::<Value>(ip.ok_or(INPUT)?)
                        .map_err(|_| DATA)?
                        .unwrap_or(Value::Null);
                    country = Some(
                        record["country"]["iso_code"]
                            .as_str()
                            .unwrap_or("")
                            .to_owned(),
                    );
                }
                country.as_ref().is_some_and(|s| s.eq_ignore_ascii_case(v))
            }
            "DOMAIN" => host == v,
            "DOMAIN-SUFFIX" => suffix(host, v),
            "DOMAIN-KEYWORD" => host.contains(v),
            "IP-CIDR" | "IP-CIDR6" => {
                ip.is_some_and(|ip| v.parse::<ipnet::IpNet>().is_ok_and(|n| n.contains(&ip)))
            }
            "NETWORK" => req.network == *v,
            "DST-PORT" => req.port.to_string() == *v,
            _ => false,
        };
        if hit {
            let mut result = reply(item.action, &format!("{},{}", item.kind, v), i + 1);
            result["outlet"] = json!(item.target);
            return Ok(result);
        }
    }
    let mut result = reply(routing.fallback, "MATCH", 0);
    result["outlet"] = json!(routing.fallback_target);
    Ok(result)
}
pub fn run(raw: &str) -> Result<Value> {
    let _guard = sys::lock("preview.lock", false)?;
    evaluate(serde_json::from_str(raw).map_err(|_| INPUT)?, &sys::load()?)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn per_device_and_draft_network_settings() {
        let mut c = crate::config::tests::sample();
        let m = c.macs[0].clone();
        c.profiles=Some(serde_json::from_value(json!({&m:{"udp":"direct","dns":"proxy","routing":{"mode":"rule","fallback":"reject","items":[]}}})).unwrap());
        for (port, network, options, expected) in [
            (443, "TCP", "", "reject"),
            (443, "UDP", "", "direct"),
            (53, "UDP", "", "dns"),
            (
                443,
                "TCP",
                r#"{"dns":"router","udp":"block","paused":true}"#,
                "direct",
            ),
        ] {
            let r = Request {
                mac: m.clone(),
                target: "example.com".into(),
                network: network.into(),
                port,
                options: options.into(),
                ..Default::default()
            };
            assert_eq!(evaluate(r, &c).unwrap()["action"], expected);
        }
    }
    #[test]
    fn domain_boundaries_and_modes() {
        assert!(suffix("a.example.com", "example.com"));
        assert!(!suffix("badexample.com", "example.com"));
        let c = Config::default();
        for (target, kind, want) in [
            ("192.168.1.8", "TCP", "direct"),
            ("example.com", "TCP", "proxy"),
            ("example.com", "UDP", "reject"),
        ] {
            let req = Request {
                target: target.into(),
                network: kind.into(),
                port: 443,
                ..Default::default()
            };
            assert_eq!(evaluate(req, &c).unwrap()["action"], want);
        }
        assert_eq!(
            domain_entry(b"\x08\x02\x12\x06foo.cn", "a.foo.cn"),
            Some(true)
        );
        assert_eq!(
            domain_entry(b"\x08\x03\x12\x06foo.cn", "a.foo.cn"),
            Some(false)
        );
    }
}
