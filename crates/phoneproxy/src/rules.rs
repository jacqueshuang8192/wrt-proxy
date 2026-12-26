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
    let mut p = vec![17941];
    if c.udp == Udp::Proxy {
        p.push(17942);
    }
    if c.dns == Dns::Proxy {
        p.push(17953);
    }
    p
}

fn begin(c: &Config, table: &str) -> String {
    let macs = c.macs.join(", ");
    format!("add table inet {table}\ndelete table inet {table}\ntable inet {table} {{\n    set clients {{ type ether_addr; elements = {{ {macs} }}; }}\n")
}

fn selector(c: &Config) -> String {
    format!("iifname \"{}\" ether saddr @clients", c.device)
}

/// The guard exists before the wildcard listeners. Install redirect rules
/// only after every required socket inode belongs to our child process.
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
    s.push_str("    }\n");
    if only_guard {
        s.push_str("}\n");
        return s;
    }
    let dns = if c.dns == Dns::Proxy {
        r#"counter redirect to :17953 comment "pp_dns""#
    } else {
        "return"
    };
    s.push_str(&format!(
        r#"    chain selected_nat {{
        meta l4proto {{ tcp, udp }} th dport 53 {dns}
{LOCAL}
        meta l4proto tcp counter redirect to :17941 comment "pp_tcp"
    }}
    chain preroute {{
        type nat hook prerouting priority -105; policy accept;
        {who} jump selected_nat
    }}
"#
    ));
    if c.udp == Udp::Proxy {
        s.push_str(&format!(r#"    chain proxy_udp {{
        udp dport 53 return
{LOCAL}
        meta l4proto udp counter tproxy to :17942 meta mark set meta mark | 0x40000000 accept comment "pp_udp"
    }}
    chain pp_mark {{
        type filter hook prerouting priority -145; policy accept;
        {who} meta l4proto udp jump proxy_udp
    }}
"#));
    }
    if c.udp != Udp::Direct {
        s.push_str(&format!(
            r#"    chain block_udp {{
        udp dport 53 return
{LOCAL}
        counter reject with icmpx type port-unreachable comment "pp_block"
    }}
    chain forward {{
        type filter hook forward priority -10; policy accept;
        {who} meta l4proto udp jump block_udp
    }}
"#
        ));
    }
    s.push_str("}\n");
    s
}

/// This table stays active across process exits and in-place restarts.
pub fn protection(c: &Config) -> String {
    let mut s = begin(c, LOCK);
    let who = selector(c);
    let allow_dns = if c.dns == Dns::Router {
        "th dport 53 return"
    } else {
        ""
    };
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
    if c.dns == Dns::Proxy {
        s.push_str(&format!(
            r#"    chain input {{
        type filter hook input priority -15; policy accept;
        {who} meta l4proto {{ tcp, udp }} th dport 53 counter reject
    }}
"#
        ));
    }
    s.push_str("}\n");
    s
}

pub fn counts(list: &str) -> Value {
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
        if result.get(key).is_some() {
            result[key] = json!(num);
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
            }
        }
    }
    #[test]
    fn reads_only_own_counters() {
        let c=counts("counter packets 182 bytes 45233 redirect to :17941 comment \"pp_tcp\"\ncounter packets 4 bytes 120 reject comment \"pp_block\"\ncounter packets 5 bytes 6 comment \"pp_other\"");
        assert_eq!(c, json!({"tcp":182,"udp":0,"dns":0,"block":4}));
    }
}
