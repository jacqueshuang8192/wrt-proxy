//! The saved plan refers only to opaque IDs. Private copies keep the last
//! working routes usable even if a provider changes a node or disappears.
use crate::{
    config::{clean_node, Config, Mode, Result, Udp},
    policy::Routing,
    subscription,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Strategy {
    #[default]
    Single,
    Fallback,
    ConsistentHashing,
    RoundRobin,
    StickySessions,
}
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Plan {
    pub strategy: Strategy,
    pub members: Vec<String>,
    pub assignments: BTreeMap<String, String>,
    pub interval: u16,
}
impl Default for Plan {
    fn default() -> Self {
        Self {
            strategy: Strategy::Single,
            members: Vec::new(),
            assignments: BTreeMap::new(),
            interval: 120,
        }
    }
}
impl Plan {
    fn references(&self) -> BTreeSet<String> {
        self.members
            .iter()
            .chain(self.assignments.values())
            .cloned()
            .collect()
    }
    fn validate(&self, c: &Config) -> Result<()> {
        if self.strategy != Strategy::Single && (self.members.is_empty() || c.node.is_none()) {
            return Err("请在主节点之外至少选择 1 个成员。");
        }
        if self.members.len() > 15
            || self.members.iter().collect::<BTreeSet<_>>().len() != self.members.len()
        {
            return Err("节点组最多包含 15 个不同的额外成员。");
        }
        if !(30..=3600).contains(&self.interval) {
            return Err("检测间隔范围是 30–3600 秒。");
        }
        if self.assignments.keys().any(|mac| !c.macs.contains(mac)) {
            return Err("只可为已选择的设备单独指定出口。");
        }
        for id in self.references() {
            if !subscription::valid_id(&id) || !c.snapshots.contains_key(&id) {
                return Err("所选节点不存在，请重新选择。");
            }
            if self.members.contains(&id) && c.node.as_ref() == c.snapshots.get(&id) {
                return Err("主节点已加入出口组，请勿重复选择。");
            }
        }
        Ok(())
    }
}
pub fn hydrate(next: &mut Config, old: &Config) -> Result<()> {
    let mut plan = next
        .egress
        .take()
        .or_else(|| old.egress.clone())
        .unwrap_or_default();
    plan.assignments.retain(|mac, _| next.macs.contains(mac));
    if let Some(id) = next.primary_id.as_ref() {
        plan.members.retain(|m| m != id);
    }
    let ids = plan.references();
    if ids.len() > 47 || ids.iter().any(|id| !subscription::valid_id(id)) {
        return Err("请选择有效的出口节点。");
    }
    let extra = ids
        .iter()
        .filter(|k| !old.snapshots.contains_key(*k))
        .cloned()
        .collect::<Vec<_>>();
    let mut snapshots = subscription::lookup_many(&extra)?;
    for id in ids {
        if let Some(node) = old.snapshots.get(&id) {
            snapshots.insert(id, node.clone());
        }
    }
    next.snapshots = snapshots;
    next.egress = Some(plan);
    Ok(())
}
pub fn validate(c: &mut Config) -> Result<()> {
    let plan = c.egress.get_or_insert_default().clone();
    plan.validate(c)?;
    let ids = plan.references();
    c.snapshots.retain(|k, _| ids.contains(k));
    for (id, node) in &mut c.snapshots {
        let udp =
            if plan.strategy == Strategy::Single && !plan.assignments.values().any(|v| v == id) {
                Udp::Block
            } else {
                c.udp
            };
        *node = clean_node(Mode::Subscription, udp, node.take())?;
    }
    Ok(())
}

pub fn overrides(c: &Config, index: usize) -> bool {
    c.macs.get(index).is_some_and(|mac| {
        c.egress
            .as_ref()
            .is_some_and(|p| p.assignments.contains_key(mac))
    })
}
pub fn socks(c: &Config, i: usize) -> u16 {
    if overrides(c, i) {
        18141 + i as u16
    } else {
        crate::rules::SOCKS
    }
}
pub fn udp(c: &Config, i: usize) -> u16 {
    if overrides(c, i) {
        18241 + i as u16
    } else {
        17942
    }
}
pub fn alias(id: &str) -> String {
    format!("PP_{id}")
}
fn node_name(n: &Value) -> String {
    n["name"]
        .as_str()
        .unwrap_or("节点")
        .chars()
        .take(96)
        .collect()
}
pub fn names(c: &Config) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Some(n) = &c.node {
        out.insert("PP_MAIN".into(), node_name(n));
        if c.egress
            .as_ref()
            .is_none_or(|p| p.strategy == Strategy::Single)
        {
            out.insert("PhoneProxy".into(), node_name(n));
        }
    }
    for (id, node) in &c.snapshots {
        out.insert(alias(id), node_name(node));
    }
    out
}

pub fn configure(c: &Config, v: &mut Value) {
    let Some(plan) = &c.egress else { return };
    let group = plan.strategy != Strategy::Single;
    let mut used: BTreeSet<&String> = plan.assignments.values().collect();
    if group {
        used.extend(plan.members.iter());
    }
    let mut proxies = vec![v["proxies"][0].clone()];
    if group {
        proxies[0]["name"] = json!("PP_MAIN");
        let mut members = vec!["PP_MAIN".to_string()];
        members.extend(plan.members.iter().map(|id| alias(id)));
        let mut group = json!({"name":"PhoneProxy","type":"fallback","proxies":members,
            "url":crate::bench::CHECK_URL,"interval":plan.interval,
            "lazy":false,"timeout":5000,"max-failed-times":2,"expected-status":"204"});
        if plan.strategy != Strategy::Fallback {
            group["type"] = json!("load-balance");
            group["strategy"] = json!(plan.strategy);
        }
        v["proxy-groups"] = json!([group]);
    }
    for id in used {
        let mut node = c.snapshots[id].clone();
        node["name"] = json!(alias(id));
        if c.udp == Udp::Proxy && node["udp"].is_null() {
            node["udp"] = json!(true);
        }
        proxies.push(node);
    }
    v["proxies"] = Value::Array(proxies);
    let routing = c.routing.as_ref().cloned().unwrap_or_else(Routing::default);
    let mut subrules = serde_json::Map::new();
    let mut listeners = vec![v["listeners"][0].clone()];
    for (i, mac) in c.macs.iter().enumerate() {
        let Some(id) = plan.assignments.get(mac) else {
            continue;
        };
        let rule = format!("device{i}");
        subrules.insert(rule.clone(), json!(routing.compile_rules(&alias(id))));
        listeners.push(json!({"name":format!("pp-tcp-{i}"),"type":"socks","listen":"127.0.0.1","port":socks(c,i),"udp":false,"rule":rule}));
        if c.udp == Udp::Proxy {
            listeners.push(json!({"name":format!("pp-udp-{i}"),"type":"tproxy","listen":"::","port":udp(c,i),"udp":true,"rule":rule}));
        }
    }
    if !subrules.is_empty() {
        v["sub-rules"] = Value::Object(subrules);
    }
    v["listeners"] = Value::Array(listeners);
}

pub fn status(c: &Config) -> Value {
    let Some(plan) = &c.egress else {
        return Value::Null;
    };
    if plan.strategy == Strategy::Single {
        return json!({"strategy":"single"});
    }
    let Some((200, report)) = crate::activity::control(crate::activity::CONTROL, "/proxies", 1)
    else {
        return Value::Null;
    };
    let proxies = &report["proxies"];
    let active = proxies["PhoneProxy"]["now"].as_str().unwrap_or_default();
    let mut members = vec![("primary".to_owned(), "PP_MAIN".to_owned())];
    members.extend(plan.members.iter().map(|id| (id.clone(), alias(id))));
    let labels = names(c);
    let rows:Vec<_>=members.into_iter().map(|(id,n)|{
        let p=&proxies[&n];
        let last=p["history"].as_array().and_then(|h|h.last());
        json!({"id":id,"name":labels.get(&n),"current":active==n,"alive":p["alive"],"delay":last.map(|item|&item["delay"])})
    }).collect();
    json!({"strategy":plan.strategy,"members":rows,"current":labels.get(active)})
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn balance_fallback_overrides_and_direct_are_independent() {
        let id = "000000000000000000000001".to_string();
        let mut c = crate::config::tests::sample().validate().unwrap();
        c.macs.push("02:11:22:33:44:58".into());
        c.snapshots.insert(
            id.clone(),
            json!({"type":"socks5","name":"test","server":"198.51.100.2","port":1080}),
        );
        let mut plan = Plan {
            members: vec![id.clone()],
            ..Default::default()
        };
        plan.assignments.insert(c.macs[1].clone(), id.clone());
        c.routing.as_mut().unwrap().mode = crate::policy::RoutingMode::Rule;
        for s in [
            Strategy::Fallback,
            Strategy::ConsistentHashing,
            Strategy::RoundRobin,
            Strategy::StickySessions,
        ] {
            plan.strategy = s;
            c.egress = Some(plan.clone());
            let m = c.clone().validate().unwrap().mihomo().unwrap();
            assert_eq!(
                m["proxy-groups"][0]["proxies"],
                json!(["PP_MAIN", alias(&id)])
            );
            assert_eq!(m["sub-rules"]["device1"][0], "GEOSITE,cn,DIRECT");
            assert_eq!(
                m["sub-rules"]["device1"][2],
                format!("MATCH,{}", alias(&id))
            );
            assert_eq!(m["listeners"][1]["port"], 18142);
            assert_eq!(socks(&c, 0), crate::rules::SOCKS);
        }
        c.egress.as_mut().unwrap().members.clear();
        assert!(c.validate().is_err());
    }
}
