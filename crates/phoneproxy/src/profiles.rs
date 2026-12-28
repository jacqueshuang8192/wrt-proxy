//! Per-MAC policy overrides. A missing field inherits the shared setting.
//! The selector and the original set of selected MACs remain authoritative.
use crate::{
    config::{Config, Dns, Result, Udp},
    policy::{Routing, RoutingMode},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Default, Serialize, Deserialize, PartialEq, Eq, Clone, Debug)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    pub alias: String,
    pub paused: bool,
    pub udp: Option<Udp>,
    pub dns: Option<Dns>,
    pub routing: Option<Routing>,
}
pub type Profiles = BTreeMap<String, Profile>;
impl Config {
    pub fn profile(&self, mac: &str) -> Option<&Profile> {
        self.profiles.as_ref()?.get(mac)
    }
    pub fn paused(&self, mac: &str) -> bool {
        self.profile(mac).is_some_and(|p| p.paused)
    }
    pub fn dns_for(&self, mac: &str) -> Dns {
        self.profile(mac).and_then(|p| p.dns).unwrap_or(self.dns)
    }
    pub fn udp_for(&self, mac: &str) -> Udp {
        self.profile(mac).and_then(|p| p.udp).unwrap_or(self.udp)
    }
    pub fn private_rules(&self, mac: &str) -> Option<&Routing> {
        self.profile(mac)?.routing.as_ref()
    }
    pub fn policy_for(&self, mac: &str) -> Option<&Routing> {
        self.private_rules(mac).or(self.routing.as_ref())
    }
    pub fn any_udp(&self) -> bool {
        self.macs
            .iter()
            .any(|m| !self.paused(m) && self.udp_for(m) == Udp::Proxy)
    }
    pub fn any_dns(&self) -> bool {
        self.macs
            .iter()
            .any(|m| !self.paused(m) && self.dns_for(m) == Dns::Proxy)
    }
    pub fn main_udp(&self) -> Udp {
        if self.macs.is_empty() {
            return self.udp;
        }
        if self.macs.iter().any(|m| {
            !self.paused(m)
                && self.udp_for(m) == Udp::Proxy
                && !self
                    .egress
                    .as_ref()
                    .is_some_and(|e| e.assignments.contains_key(m))
        }) {
            Udp::Proxy
        } else {
            Udp::Block
        }
    }
    pub fn validate_profiles(&mut self) -> Result<()> {
        let profiles = self.profiles.get_or_insert_default();
        profiles.retain(|k, v| self.macs.contains(k) && v != &Profile::default());
        let mut rule_count = 0;
        for p in profiles.values_mut() {
            p.alias = p.alias.trim().to_string();
            if p.alias.chars().count() > 40 || p.alias.chars().any(char::is_control) {
                return Err("设备备注最长 40 个字符。");
            }
            if self.protect && p.udp == Some(Udp::Direct) {
                return Err("断线保护已开启，请取消设备的 UDP 直连。");
            }
            if let Some(r) = &mut p.routing {
                r.validate()?;
                rule_count += r.items.len();
            }
        }
        if rule_count > 512 {
            return Err("设备独立规则总数不能超过 512 条。");
        }
        Ok(())
    }
    // Only the enabling flags and Geo files are shared. Never append device
    // rules to the global evaluation chain. DNS policies use the shared resolver.
    pub fn features(&self) -> Routing {
        let mut combined = self.routing.clone().unwrap_or_default();
        combined.cn_dns = combined.domestic_dns();
        if !combined.active() {
            combined.items.clear();
        }
        for m in &self.macs {
            if self.paused(m) {
                continue;
            }
            if let Some(r) = self.private_rules(m).filter(|r| r.active()) {
                combined.mode = RoutingMode::Rule;
                combined.items.extend_from_slice(&r.items);
            }
        }
        combined
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn partial_inheritance_and_distinct_masks() {
        let mut c = crate::config::tests::sample();
        let first = c.macs[0].clone();
        let second = "02:11:22:33:44:56";
        c.macs.push(second.into());
        c.profiles = Some(
            serde_json::from_value(
                json!({second:{"udp":"proxy","dns":"proxy","routing":{"mode":"rule"}}}),
            )
            .unwrap(),
        );
        let c = c.validate().unwrap();
        let cfg = c.mihomo().unwrap();
        assert_eq!(cfg["sub-rules"]["device1"][0], "GEOSITE,cn,DIRECT");
        assert_eq!(cfg["rules"][0], "MATCH,PhoneProxy");
        assert_eq!(cfg["sniffer"]["enable"], true);
        assert_eq!(c.udp_for(&first), Udp::Block);
        let t = crate::rules::traffic(&c, false);
        assert!(
            t.contains("pp_udp_1")
                && t.contains("pp_dns_1")
                && !t.contains("pp_udp_0")
                && !t.contains("pp_dns_0")
        );
        let mut paused = c;
        paused
            .profiles
            .as_mut()
            .unwrap()
            .get_mut(second)
            .unwrap()
            .paused = true;
        let t = crate::rules::traffic(&paused, false);
        assert!(!t.contains(second) && !t.contains("pp_udp_1"));
    }
}
