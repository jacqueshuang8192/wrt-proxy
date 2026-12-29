//! Compile a validated plan to an atomic nftables transaction. Packet
//! selectors are restricted to an ingress device and exact unicast MACs.
use crate::config::{Config, Dns, Udp};
use serde_json::{json, Value};

pub const TABLE: &str = "phoneproxy";
pub const LOCK: &str = "phoneproxy_lock";
pub const MARK: &str = "0x40000000/0x40000000";
pub const ROUTE: &str = "163";
pub const PRIORITY: &str = "10942";

const LOCAL: &str = r#"
        fib daddr type { local, broadcast, multicast } return
        ip daddr { 0.0.0.0/8, 10.0.0.0/8, 100.64.0.0/10, 127.0.0.0/8, 169.254.0.0/16, 172.16.0.0/12, 192.168.0.0/16, 224.0.0.0/4, 240.0.0.0/4 } return
        ip6 daddr { ::/128, ::1/128, fc00::/7, fe80::/10, ff00::/8 } return"#;

pub fn ports(c: &Config) -> Vec<u16> {
    let mut p = vec![SOCKS];
    p.extend(crate::tailnet::active(c).iter().map(|e| e.port()));
    for i in 0..c.macs.len() {
        if crate::egress::overrides(c, i) {
            p.push(crate::egress::socks(c, i));
            if c.udp_for(&c.macs[i]) == Udp::Proxy {
                p.push(crate::egress::udp(c, i));
            }
        }
    }
    if c.any_udp() {
        p.push(17942);
    }
    if c.any_dns() {
        p.push(17953);
    }
    p
}

fn begin(c: &Config, table: &str) -> String {
    let mut macs = c
        .macs
        .iter()
        .filter(|m| !c.paused(m))
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if !macs.is_empty() {
        macs = format!("elements = {{ {macs} }};");
    }
    format!("add table inet {table}\ndelete table inet {table}\ntable inet {table} {{\n    set clients {{ type ether_addr; {macs} }}\n")
}

fn selector(c: &Config) -> String {
    format!("iifname \"{}\" ether saddr @clients", c.device)
}

/// The guard exists before the wildcard listeners. Install redirect rules
/// only after every required socket inode belongs to our child process.
pub const SOCKS: u16 = 17940;
// A port per MAC keeps attribution exact for IPv4, IPv6 privacy addresses
// and DHCP changes, even when the station table is incomplete.
pub fn ingress(index: usize) -> u16 {
    if index == 0 {
        17941
    } else {
        18040 + index as u16
    }
}

pub fn traffic(c: &Config, only_guard: bool) -> String {
    let mut s = begin(c, TABLE);
    let who = selector(c);
    s.push_str(&format!(
        r#"    chain protect {{
        type filter hook input priority -10; policy accept;
        iifname "lo" return
        {who} ct status dnat return
"#
    ));
    for port in ports(c) {
        s.push_str(&format!(
            "        fib daddr type local meta l4proto {{ tcp, udp }} th dport {port} drop\n"
        ));
    }
    let ports = c
        .macs
        .iter()
        .enumerate()
        .map(|(i, _)| ingress(i).to_string())
        .collect::<Vec<_>>()
        .join(", ");
    s.push_str(&format!(
        "        fib daddr type local tcp dport {{ {ports} }} drop\n    }}\n"
    ));
    if only_guard {
        s.push_str("}\n");
        return s;
    }
    s.push_str("    chain selected_nat {\n");
    for (i, m) in c.macs.iter().enumerate() {
        if !c.paused(m) && c.dns_for(m) == Dns::Proxy {
            s.push_str(&format!("        ether saddr {m} meta l4proto {{ tcp, udp }} th dport 53 counter redirect to :17953 comment \"pp_dns_{i}\"\n"));
        }
    }
    s.push_str("        meta l4proto { tcp, udp } th dport 53 return\n");
    s.push_str(LOCAL);
    for (i, m) in c.macs.iter().enumerate() {
        if c.paused(m) {
            continue;
        }
        let p = ingress(i);
        s.push_str(&format!("\n        ether saddr {m} meta l4proto tcp counter redirect to :{p} comment \"pp_tcp_{i}\""));
    }
    s.push_str(&format!("\n    }}\n    chain preroute {{\n        type nat hook prerouting priority -105; policy accept;\n        {who} jump selected_nat\n    }}\n"));
    if c.any_udp() {
        s.push_str(&format!(
            "    chain proxy_udp {{\n        udp dport 53 return\n{LOCAL}\n"
        ));
        for (i, m) in c.macs.iter().enumerate() {
            if c.paused(m) || c.udp_for(m) != Udp::Proxy {
                continue;
            }
            let port = crate::egress::udp(c, i);
            s.push_str(&format!("        ether saddr {m} meta l4proto udp counter tproxy to :{port} meta mark set meta mark | 0x40000000 accept comment \"pp_udp_{i}\"\n"));
        }
        s.push_str(&format!("    }}\n    chain pp_mark {{\n        type filter hook prerouting priority -145; policy accept;\n        {who} meta l4proto udp jump proxy_udp\n    }}\n"));
    }
    if c.macs
        .iter()
        .any(|m| !c.paused(m) && c.udp_for(m) != Udp::Direct)
    {
        s.push_str(&format!(
            "    chain block_udp {{\n        udp dport 53 return\n{LOCAL}\n"
        ));
        for (i, m) in c.macs.iter().enumerate() {
            if c.paused(m) || c.udp_for(m) == Udp::Direct {
                continue;
            }
            s.push_str(&format!("        ether saddr {m} counter reject with icmpx type port-unreachable comment \"pp_block_{i}\"\n"));
        }
        s.push_str(&format!("    }}\n    chain forward {{\n        type filter hook forward priority -10; policy accept;\n        {who} meta l4proto udp jump block_udp\n    }}\n"));
    }
    s.push_str("}\n");
    s
}

/// This table stays active across process exits and in-place restarts.
pub fn protection(c: &Config) -> String {
    let mut s = begin(c, LOCK);
    let who = selector(c);
    let allow_dns = c
        .macs
        .iter()
        .filter(|m| !c.paused(m) && c.dns_for(m) == Dns::Router)
        .map(|m| format!("ether saddr {m} th dport 53 return"))
        .collect::<Vec<_>>()
        .join("\n        ");
    s.push_str(&format!(
        r#"    chain outgoing {{
{LOCAL}
        {allow_dns}
        counter reject with icmpx type port-unreachable comment "pp_lock"
    }}
    chain forward {{
        type filter hook forward priority -5; policy accept;
        {who} meta l4proto {{ tcp, udp }} jump outgoing
    }}
"#
    ));
    if c.any_dns() {
        let macs = c
            .macs
            .iter()
            .filter(|m| !c.paused(m) && c.dns_for(m) == Dns::Proxy)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        s.push_str(&format!("    chain input {{\n        type filter hook input priority -15; policy accept;\n        iifname \"{}\" ether saddr {{ {macs} }} meta l4proto {{ tcp, udp }} th dport 53 counter reject\n    }}\n",c.device));
    }
    s.push_str("}\n");
    s
}

/// Recovery must be create-only, even if another service creates a table
/// between listing tables and applying this transaction.
pub fn recovery(c: &Config, lock: bool) -> String {
    let (name, plan) = if lock {
        (LOCK, protection(c))
    } else {
        (TABLE, traffic(c, false))
    };
    let definition = plan.splitn(3, '\n').nth(2).expect("table definition");
    format!("create table inet {name}\n{definition}")
}

pub fn counts(list: &str, index: Option<usize>) -> Value {
    let mut result = json!({"tcp":0,"udp":0,"dns":0,"block":0});
    for line in list.lines() {
        let Some((_, rest)) = line.split_once("counter packets ") else {
            continue;
        };
        let Some(num) = rest
            .split_whitespace()
            .next()
            .and_then(|n| n.parse::<u64>().ok())
        else {
            continue;
        };
        let Some((_, label)) = rest.split_once("comment \"pp_") else {
            continue;
        };
        let key = label.split('"').next().unwrap_or_default();
        let (key, id) = key
            .split_once('_')
            .map_or((key, None), |(k, i)| (k, i.parse::<usize>().ok()));
        if index.is_some() && id != index {
            continue;
        }
        if let Some(prev) = result.get(key).and_then(Value::as_u64) {
            result[key] = json!(prev.saturating_add(num));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn always_scoped() {
        let mut cfg = Config {
            macs: vec!["02:54:00:22:01:03".into()],
            ..Config::default()
        };
        let sel = "iifname \"br-lan\" ether saddr @clients";
        for udp in [Udp::Block, Udp::Proxy, Udp::Direct] {
            cfg.udp = udp;
            for dns in [Dns::Router, Dns::Proxy] {
                cfg.dns = dns;
                let text = traffic(&cfg, false);
                assert!(text.contains(sel));
                assert!(text.contains("02:54:00:22:01:03"));
                assert!(text.contains("fc00::/7") && text.contains("192.168.0.0/16"));
                for l in text.lines().filter(|l| l.contains("jump ")) {
                    assert!(l.contains(sel));
                }
                assert!(!text.contains("fw4") && !text.contains("hook output"));
                assert_eq!(text.contains("pp_udp"), udp == Udp::Proxy);
                assert_eq!(text.contains("pp_block"), udp != Udp::Direct);
                assert_eq!(text.contains("pp_dns"), dns == Dns::Proxy);
                assert!(!traffic(&cfg, true).contains("redirect"));
                let lock = protection(&cfg);
                assert!(lock.contains("phoneproxy_lock") && lock.contains(sel));
                assert_eq!(lock.contains("chain input"), dns == Dns::Proxy);
                for guard in [true, false] {
                    let plan = recovery(&cfg, guard);
                    assert!(plan.starts_with("create table inet ") && plan.contains(sel));
                    assert!(!plan.contains("delete ") && !plan.contains("flush "));
                }
            }
        }
    }
    #[test]
    fn reads_only_own_counters() {
        let c=counts("counter packets 182 bytes 45233 redirect to :17941 comment \"pp_tcp\"\ncounter packets 4 bytes 120 reject comment \"pp_block\"\ncounter packets 5 bytes 6 comment \"pp_other\"",None);
        assert_eq!(c, json!({"tcp":182,"udp":0,"dns":0,"block":4}));
    }
}
