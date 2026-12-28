//! Ordered choices for the already-selected clients. None of this module
//! controls the router's default route or creates a new nftables selector.
use crate::config::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs, net::IpAddr, os::unix::fs::symlink, path::Path};

const SITES: &str = include_str!("geosite.txt");
const IPS: &str = include_str!("geoip.txt");
const DATA: &str = "/usr/share/phoneproxy";
const SITE: &str = "GeoSite.dat";
const IP: &str = "Country.mmdb";
const DATA_ERR: &str = "GeoIP 或 GeoSite 数据文件缺失或损坏，请重装完整的插件包。";
pub const MAX_RULES: usize = 64;

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, Clone, Copy, Default)]
#[serde(rename_all = "lowercase")]
pub enum RoutingMode {
    #[default]
    Global,
    Rule,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, Clone, Copy, Default)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    #[default]
    Proxy,
    Direct,
    Reject,
}

impl Action {
    pub fn target(self) -> &'static str {
        match self {
            Self::Direct => "DIRECT",
            Self::Proxy => "PhoneProxy",
            Self::Reject => "REJECT",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Proxy => "proxy",
            Self::Reject => "reject",
        }
    }
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, Clone)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub kind: String,
    pub value: String,
    pub action: Action,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target: String,
    #[serde(default = "enabled")]
    pub enabled: bool,
}

fn enabled() -> bool {
    true
}

fn defaults() -> Vec<Item> {
    [("GEOSITE", "cn"), ("GEOIP", "CN")]
        .into_iter()
        .map(|(kind, value)| Item {
            kind: kind.into(),
            value: value.into(),
            action: Action::Direct,
            target: String::new(),
            enabled: true,
        })
        .collect()
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Routing {
    pub mode: RoutingMode,
    #[serde(default = "defaults")]
    pub items: Vec<Item>,
    #[serde(default)]
    pub fallback: Action,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fallback_target: String,
    #[serde(default = "enabled")]
    pub cn_dns: bool,
}

impl Default for Routing {
    fn default() -> Self {
        Self {
            mode: RoutingMode::Global,
            items: defaults(),
            fallback: Action::Proxy,
            fallback_target: String::new(),
            cn_dns: true,
        }
    }
}

fn normalize_cidr(text: &str, v6: bool) -> Result<String> {
    const ERR: &str = "请填写匹配的 IP 网段和前缀长度，例如 203.0.113.0/24。";
    let (addr, bits) = text.split_once('/').ok_or(ERR)?;
    let ip: IpAddr = addr.parse().map_err(|_| ERR)?;
    let bits = bits.parse::<u32>().map_err(|_| ERR)?;
    // Require network addresses to avoid accidentally broadening a host rule.
    match ip {
        IpAddr::V4(ip) if !v6 && bits <= 32 && u32::from(ip).trailing_zeros() >= 32 - bits => {}
        IpAddr::V6(ip) if v6 && bits <= 128 && u128::from(ip).trailing_zeros() >= 128 - bits => {}
        _ => return Err(ERR),
    }
    Ok(format!("{ip}/{bits}"))
}
impl Item {
    fn validate(&mut self) -> Result<()> {
        if self.action != Action::Proxy {
            self.target.clear();
        }
        if !self.target.is_empty() && !crate::egress::is_ref(&self.target) {
            return Err("规则出口无效，请重新选择。");
        }
        let value = self.value.trim();
        if value.is_empty()
            || value.len() > 253
            || !value.is_ascii()
            || value
                .bytes()
                .any(|b| b <= 32 || b == 127 || matches!(b, b',' | b'(' | b')'))
        {
            return Err("规则条件不能为空或包含空格、逗号等特殊字符。");
        }
        self.value = match self.kind.as_str() {
            "GEOSITE" => SITES
                .lines()
                .find(|v| v.eq_ignore_ascii_case(value))
                .ok_or("未找到 GeoSite 分类，请重新选择。")?
                .into(),
            "GEOIP" => IPS
                .lines()
                .find(|v| v.eq_ignore_ascii_case(value))
                .ok_or("未找到 GeoIP 分类，请重新选择。")?
                .into(),
            "DOMAIN" | "DOMAIN-SUFFIX" => {
                let host = value.trim_end_matches('.');
                if !phoneproxy_common::valid_host(host) || host.parse::<IpAddr>().is_ok() {
                    return Err("请输入域名，不含协议、路径、IP 或通配符。");
                }
                host.to_ascii_lowercase()
            }
            "DOMAIN-KEYWORD"
                if value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) =>
            {
                value.to_ascii_lowercase()
            }
            "IP-CIDR" | "IP-CIDR6" => normalize_cidr(value, self.kind == "IP-CIDR6")?,
            "DST-PORT" => value
                .parse::<u16>()
                .ok()
                .filter(|v| *v > 0)
                .ok_or("目标端口应为 1–65535。")?
                .to_string(),
            "NETWORK" if value.eq_ignore_ascii_case("tcp") || value.eq_ignore_ascii_case("udp") => {
                value.to_ascii_uppercase()
            }
            _ => return Err("不支持此规则类型或条件。"),
        };
        Ok(())
    }
    fn compile(&self, proxy: &str) -> String {
        let option = if matches!(self.kind.as_str(), "IP-CIDR" | "IP-CIDR6" | "GEOIP") {
            ",no-resolve"
        } else {
            ""
        };
        format!(
            "{},{},{}{option}",
            self.kind,
            self.value,
            if self.action != Action::Proxy {
                self.action.target().to_owned()
            } else if self.target.is_empty() {
                proxy.to_owned()
            } else {
                crate::egress::target_alias(&self.target)
            }
        )
    }
}

impl Routing {
    pub fn validate(&mut self) -> Result<()> {
        if self.fallback != Action::Proxy {
            self.fallback_target.clear();
        }
        if !self.fallback_target.is_empty() && !crate::egress::is_ref(&self.fallback_target) {
            return Err("默认规则出口无效。");
        }
        if self.items.len() > MAX_RULES {
            return Err("最多可添加 64 条分流规则。");
        }
        let mut seen = std::collections::HashSet::new();
        for item in &mut self.items {
            item.validate()?;
            if item.enabled && !seen.insert((&item.kind, &item.value)) {
                return Err("有重复的已启用条件，请修改或停用其中一条。");
            }
        }
        Ok(())
    }
    pub fn active(&self) -> bool {
        self.mode == RoutingMode::Rule
    }
    fn enabled(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|r| r.enabled && self.active())
    }
    fn uses(&self, kind: &str) -> bool {
        self.enabled().any(|r| r.kind == kind)
    }
    pub(crate) fn domestic_dns(&self) -> bool {
        self.cn_dns
            && self
                .enabled()
                .any(|r| r.kind == "GEOSITE" && r.value == "cn" && r.action == Action::Direct)
    }
    pub fn compile_rules(&self, proxy: &str) -> Vec<String> {
        let mut rules: Vec<_> = self.enabled().map(|item| item.compile(proxy)).collect();
        // Use a pinned outbound for global mode. Mihomo's own GLOBAL group
        // can default to DIRECT, which would silently defeat the selection.
        let fallback = if self.active() {
            self.fallback
        } else {
            Action::Proxy
        };
        let target = if fallback != Action::Proxy {
            fallback.target().to_owned()
        } else if self.active() && !self.fallback_target.is_empty() {
            crate::egress::target_alias(&self.fallback_target)
        } else {
            proxy.into()
        };
        rules.push(format!("MATCH,{target}"));
        if fallback == Action::Proxy {
            rules.push("MATCH,REJECT".into());
        }
        rules
    }
    pub fn configure(&self, v: &mut Value) {
        v["rules"] = json!(self.compile_rules("PhoneProxy"));
        if !self.active() {
            return;
        }
        v["log-level"] = json!("info");
        v["geodata-mode"] = json!(false);
        v["geodata-loader"] = json!("memconservative");
        v["geo-auto-update"] = json!(false);
        // These are signed, local inputs. Never silently fetch replacements.
        v["geox-url"] = json!({"mmdb":"disabled:","geosite":"disabled:"});
        if self
            .enabled()
            .any(|r| r.kind == "GEOSITE" || r.kind.starts_with("DOMAIN"))
        {
            v["sniffer"] = json!({"enable":true,"force-dns-mapping":true,"parse-pure-ip":true,
                "override-destination":false,"sniff":{
                    "HTTP":{"ports":["80","8080-8880"]},
                    "TLS":{"ports":["443","8443"]},
                    "QUIC":{"ports":["443","8443"]}}});
        }
        if v["dns"]["enable"] == true && self.domestic_dns() {
            v["dns"]["nameserver-policy"]["geosite:cn"] = json!("system");
        }
    }

    pub fn link_data(&self, dir: &Path) -> Result<()> {
        for (kind, name, size) in [("GEOSITE", SITE, 4396850), ("GEOIP", IP, 7663924)] {
            let link = dir.join(name);
            if link.is_symlink() {
                fs::remove_file(&link).map_err(|_| DATA_ERR)?;
            }
            if !self.uses(kind) {
                continue;
            }
            let source = Path::new(DATA).join(name);
            if !fs::metadata(&source).is_ok_and(|f| f.is_file() && f.len() == size) {
                return Err(DATA_ERR);
            }
            symlink(source, link).map_err(|_| DATA_ERR)?;
        }
        Ok(())
    }
}

/// Only keep an action and an exact configured condition. Neither free-form
/// core messages nor the inspected request hostname are returned to LuCI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub action: Action,
    pub label: String,
}

impl Routing {
    pub fn decision(&self, rule: &str, value: &str, target: &str) -> Option<Decision> {
        let target = if target.starts_with("PP_")
            || target.starts_with("PPG_")
            || target.starts_with("PhoneProxy[PP_")
        {
            "PhoneProxy"
        } else {
            target
        };
        let fallback = if self.active() {
            self.fallback
        } else {
            Action::Proxy
        };
        if rule.eq_ignore_ascii_case("match") && (target == fallback.target() || target == "REJECT")
        {
            return Some(Decision {
                action: if target == "REJECT" {
                    Action::Reject
                } else {
                    fallback
                },
                label: "MATCH".to_owned(),
            });
        }
        let item = self.enabled().find(|r| {
            r.action.target() == target
                && r.value.eq_ignore_ascii_case(value)
                && (r.kind.replace('-', "").eq_ignore_ascii_case(rule)
                    || (r.kind == "IP-CIDR6" && rule.eq_ignore_ascii_case("ipcidr"))
                    || (r.kind == "DST-PORT" && rule.eq_ignore_ascii_case("DstPort")))
        })?;
        Some(Decision {
            action: item.action,
            label: format!("{},{}", item.kind, item.value),
        })
    }
    pub fn tcp_decision(&self, line: &str) -> Option<(u16, Decision)> {
        let (_, message) = line.split_once("[TCP] ")?;
        let message = message.trim_end().trim_end_matches('"');
        let (source, kind, condition, adapter) = if let Some(error) = message.strip_prefix("dial ")
        {
            let (out, tail) = error.split_once(" (match ")?;
            let (rule, source) = tail.split_once(") ")?;
            let (name, value) = rule.split_once('/')?;
            (source.split_once(" --> ")?.0, name, value, out)
        } else {
            let (source, rest) = message.split_once(" --> ")?;
            let (_, rule) = rest.rsplit_once(" match ")?;
            let (rule, target) = rule.split_once(" using ")?;
            let (name, value) = if let Some((kind, arg)) = rule.split_once('(') {
                (kind, arg.strip_suffix(')')?)
            } else {
                (rule, "")
            };
            (source, name, value, target)
        };
        let port = source
            .strip_prefix("127.0.0.1:")?
            .parse::<u16>()
            .ok()
            .filter(|p| *p != 0)?;
        Some((port, self.decision(kind, condition, adapter)?))
    }
}

pub fn catalog() -> Value {
    json!({"date":"2026-12-26","geosite":SITES.lines().collect::<Vec<_>>(),
        "geoip":IPS.lines().collect::<Vec<_>>(),"maxRules":MAX_RULES,
        "ready":Path::new(DATA).join(SITE).is_file()&&Path::new(DATA).join(IP).is_file()})
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(raw: Value) -> Result<Routing> {
        let mut policy: Routing = serde_json::from_value(raw).map_err(|_| "invalid")?;
        policy.validate()?;
        Ok(policy)
    }
    #[test]
    fn global_and_rule_order() {
        let mut v = json!({"dns":{"enable":true}});
        Routing::default().configure(&mut v);
        assert_eq!(v["rules"], json!(["MATCH,PhoneProxy", "MATCH,REJECT"]));
        assert!(v.get("sniffer").is_none());
        let mut r = parse(json!({"mode":"rule"})).unwrap();
        r.configure(&mut v);
        assert_eq!(
            v["rules"],
            json!([
                "GEOSITE,cn,DIRECT",
                "GEOIP,CN,DIRECT,no-resolve",
                "MATCH,PhoneProxy",
                "MATCH,REJECT"
            ])
        );
        assert_eq!(v["dns"]["nameserver-policy"]["geosite:cn"], "system");
        assert_eq!(v["sniffer"]["override-destination"], false);
        r.items[0].enabled = false;
        let mut v = json!({"dns":{"enable":true}});
        r.configure(&mut v);
        assert_eq!(v["rules"][0], "GEOIP,CN,DIRECT,no-resolve");
        assert!(v["dns"]["nameserver-policy"].is_null());
    }
    #[test]
    fn only_correlate_recognized_private_core_decisions() {
        let policy = parse(json!({"mode":"rule"})).unwrap();
        for (line, action, label) in [
            ("[TCP] 127.0.0.1:32455 --> hidden.example:443 match GeoSite(cn) using DIRECT",Action::Direct,"GEOSITE,cn"),
            ("[TCP] 127.0.0.1:32455 --> 198.51.100.2:443 match GeoIP(cn) using DIRECT",Action::Direct,"GEOIP,CN"),
            ("[TCP] 127.0.0.1:32455 --> 198.51.100.2:443 match Match using PhoneProxy",Action::Proxy,"MATCH"),
            ("[TCP] dial PhoneProxy (match Match/) 127.0.0.1:32455 --> 198.51.100.2:80 error: private",Action::Proxy,"MATCH"),
        ]{
            let (port,d)=policy.tcp_decision(line).unwrap();
            assert_eq!(port,32455);
            assert_eq!(d,Decision{action,label:label.into()});
        }
        for line in [
            "[TCP] 192.168.1.2:32455 --> host:443 match GeoIP(cn) using DIRECT",
            "[TCP] 127.0.0.1:32455 --> host:443 match GeoIP(us) using DIRECT",
            "[TCP] 127.0.0.1:32455 --> host:443 match GeoIP(cn) using PhoneProxy",
            "[TCP] 127.0.0.1:32455 --> host:443 match Match using DIRECT",
            "[TCP] 127.0.0.1:32455 --> host:443 match Domain(private) using DIRECT",
        ] {
            assert_eq!(policy.tcp_decision(line), None);
        }
    }
    #[test]
    fn legacy_saves_keep_policy_and_private_node() {
        let old = crate::config::Config {
            routing: Some(parse(json!({"mode":"rule"})).unwrap()),
            node: Some(
                json!({"name":"test","type":"socks5","server":"198.51.100.2","port":1080,"password":format!("fixture-{}",1080)}),
            ),
            ..Default::default()
        };
        let mut raw = old.public();
        raw.as_object_mut().unwrap().remove("routing");
        raw.as_object_mut().unwrap().remove("node");
        let next: crate::config::Config = serde_json::from_value(raw).unwrap();
        let next = next.next(&old).unwrap();
        assert_eq!(next.routing, old.routing);
        assert_eq!(next.node, old.node);
    }
    #[test]
    fn graphical_rules_are_typed_and_ordered() {
        let r = parse(json!({"mode":"rule","fallback":"direct","items":[
            {"kind":"DOMAIN-SUFFIX","value":"News.Example","action":"proxy"},
            {"kind":"GEOSITE","value":"YouTube","action":"reject"},
            {"kind":"GEOIP","value":"us","action":"direct"},
            {"kind":"IP-CIDR6","value":"2001:db8::/32","action":"reject"},
            {"kind":"NETWORK","value":"tcp","action":"direct","enabled":false}
        ]}))
        .unwrap();
        let mut v = json!({});
        r.configure(&mut v);
        assert_eq!(
            v["rules"],
            json!([
                "DOMAIN-SUFFIX,news.example,PhoneProxy",
                "GEOSITE,youtube,REJECT",
                "GEOIP,US,DIRECT,no-resolve",
                "IP-CIDR6,2001:db8::/32,REJECT,no-resolve",
                "MATCH,DIRECT"
            ])
        );
    }
    #[test]
    fn rejects_rule_injection_and_bad_groups() {
        for (kind, value) in [
            ("GEOIP", "CN,DIRECT"),
            ("GEOSITE", "missing-group-xxyy"),
            ("GEOIP", "XXINVALID"),
            ("DOMAIN", "foo\nMATCH"),
            ("DOMAIN-KEYWORD", "*"),
            ("DST-PORT", "0"),
            ("IP-CIDR", "10.0.0.3/8"),
            ("IP-CIDR6", "10.0.0.0/8"),
            ("MATCH", "any"),
            ("NETWORK", "icmp"),
        ] {
            assert!(parse(
                json!({"mode":"rule","items":[{"kind":kind,"value":value,"action":"proxy"}]})
            )
            .is_err());
        }
        assert!(parse(json!({"mode":"other"})).is_err());
        assert!(parse(json!({"mode":"rule","items":vec![json!({"kind":"GEOIP","value":"CN","action":"direct"});65]})).is_err());
    }
}
