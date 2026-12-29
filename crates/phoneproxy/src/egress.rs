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
    UrlTest,
    ConsistentHashing,
    RoundRobin,
    StickySessions,
}
fn tolerance_default() -> u16 {
    80
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Group {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dynamic: Option<crate::dynamic::Filter>,
    pub id: String,
    pub name: String,
    pub strategy: Strategy,
    pub members: Vec<String>,
    pub interval: u16,
    #[serde(default = "tolerance_default")]
    pub tolerance: u16,
}
pub fn group_id(id: &str) -> bool {
    id.strip_prefix("group-")
        .is_some_and(subscription::valid_id)
}
pub fn target_alias(id: &str) -> String {
    if let Some(group) = id.strip_prefix("group-") {
        format!("PPG_{group}")
    } else {
        alias(id)
    }
}
fn node_id(id: &str) -> bool {
    subscription::valid_id(id) || crate::tailnet::valid(id)
}
pub fn is_ref(id: &str) -> bool {
    group_id(id) || node_id(id)
}
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Plan {
    pub strategy: Strategy,
    pub members: Vec<String>,
    pub assignments: BTreeMap<String, String>,
    pub interval: u16,
    pub tolerance: u16,
    pub groups: Vec<Group>,
}
impl Default for Plan {
    fn default() -> Self {
        Self {
            strategy: Strategy::Single,
            members: Vec::new(),
            assignments: BTreeMap::new(),
            interval: 120,
            tolerance: tolerance_default(),
            groups: vec![],
        }
    }
}

impl Plan {
    // Keep disabled rules' references for later, but don't start health
    // probes or require UDP capability for inactive targets.
    fn active_targets(&self, c: &Config) -> BTreeSet<String> {
        let mut ids = self
            .assignments
            .iter()
            .filter(|(mac, _)| !c.paused(mac))
            .map(|(_, id)| id.clone())
            .collect::<BTreeSet<_>>();
        for r in c
            .routing
            .iter()
            .chain(c.profiles.iter().flat_map(|ps| {
                ps.values()
                    .filter(|p| !p.paused)
                    .filter_map(|p| p.routing.as_ref())
            }))
            .filter(|r| r.active())
        {
            ids.extend(
                r.items
                    .iter()
                    .filter(|i| i.enabled && !i.target.is_empty())
                    .map(|i| i.target.clone()),
            );
            if !r.fallback_target.is_empty() {
                ids.insert(r.fallback_target.clone());
            }
        }
        ids
    }
    fn targets<'a>(&'a self, c: &'a Config) -> impl Iterator<Item = &'a String> {
        self.assignments.values().chain(
            c.routing
                .iter()
                .chain(
                    c.profiles
                        .iter()
                        .flat_map(|ps| ps.values().filter_map(|p| p.routing.as_ref())),
                )
                .flat_map(|r| {
                    r.items
                        .iter()
                        .map(|i| &i.target)
                        .chain(std::iter::once(&r.fallback_target))
                })
                .filter(|k| !k.is_empty()),
        )
    }
    fn references(&self, c: &Config) -> BTreeSet<String> {
        self.members
            .iter()
            .chain(self.groups.iter().flat_map(|g| g.members.iter()))
            .chain(self.targets(c).filter(|x| !group_id(x)))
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
            return Err("默认组最多包含 15 个不同的额外成员。");
        }
        if !(30..=3600).contains(&self.interval) || self.tolerance > 2000 {
            return Err("检测间隔应为 30–3600 秒，切换阈值不能高于 2000 毫秒。");
        }
        if self.assignments.keys().any(|m| !c.macs.contains(m)) {
            return Err("只可为已选择的设备指定出口。");
        }
        if self.groups.len() > 16 {
            return Err("最多创建 16 个自定义代理组。");
        }
        let mut ids = BTreeSet::new();
        let mut names = BTreeSet::new();
        for g in &self.groups {
            if !group_id(&g.id)
                || !ids.insert(&g.id)
                || g.name.trim().is_empty()
                || g.name != g.name.trim()
                || g.name.chars().count() > 36
                || g.name.chars().any(char::is_control)
                || g.name.contains("://")
                || !names.insert(g.name.to_lowercase())
            {
                return Err("代理组名称或标识无效，请使用不重复的 1–36 字名称。");
            }
            if !(30..=3600).contains(&g.interval) || g.tolerance > 2000 {
                return Err("代理组检测间隔或切换阈值无效。");
            }
            if let Some(filter) = &g.dynamic {
                filter.validate(g.strategy)?;
            }
            let valid_count = if g.strategy == Strategy::Single {
                g.members.len() == 1
            } else {
                (2..=16).contains(&g.members.len())
            };
            if !valid_count || g.members.iter().collect::<BTreeSet<_>>().len() != g.members.len() {
                return Err("单节点组需要 1 个成员，其余代理组需要 2–16 个不同节点。");
            }
        }
        for target in self.targets(c) {
            if group_id(target) && !ids.contains(target) {
                return Err("仍有设备或规则引用已删除的代理组，请先更改出口。");
            }
        }
        let references = self.references(c);
        if references.len() > 64 {
            return Err("运行配置最多引用 64 个不同的订阅节点。");
        }
        for id in references {
            if !node_id(&id) || !c.snapshots.contains_key(&id) {
                return Err("所选节点不存在，请重新选择。");
            }
            if self.members.contains(&id) && c.node.as_ref() == c.snapshots.get(&id) {
                return Err("主节点已在默认组中，请勿重复选择。");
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
    let ids = plan.references(next);
    if ids.len() > 64 || ids.iter().any(|id| !node_id(id)) {
        return Err("请选择有效的出口节点，最多 64 个。");
    }
    let extra = ids
        .iter()
        .filter(|id| !crate::tailnet::valid(id) && !old.snapshots.contains_key(*id))
        .cloned()
        .collect::<Vec<_>>();
    let mut snapshots = subscription::lookup_many(&extra)?;
    for id in ids {
        if crate::tailnet::valid(&id) {
            let exit = crate::tailnet::lookup(&id)?;
            snapshots.insert(id, exit);
        } else if let Some(node) = old.snapshots.get(&id) {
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
    let ids = plan.references(c);
    let mut used = BTreeSet::new();
    let mut default_udp = false;
    for m in &c.macs {
        if c.paused(m) || c.udp_for(m) != Udp::Proxy {
            continue;
        }
        if let Some(id) = plan.assignments.get(m) {
            used.insert(id.clone());
        } else {
            default_udp = true;
        }
        if let Some(r) = c.policy_for(m).filter(|r| r.active()) {
            used.extend(
                r.items
                    .iter()
                    .filter(|i| i.enabled && !i.target.is_empty())
                    .map(|i| i.target.clone()),
            );
            if !r.fallback_target.is_empty() {
                used.insert(r.fallback_target.clone());
            }
        }
    }
    for g in &plan.groups {
        if used.contains(&g.id) {
            used.extend(g.members.iter().cloned());
        }
    }
    if default_udp && plan.strategy != Strategy::Single {
        used.extend(plan.members.iter().cloned());
    }
    c.snapshots.retain(|k, _| ids.contains(k));
    for (id, node) in &mut c.snapshots {
        let udp = if used.contains(id) {
            Udp::Proxy
        } else {
            Udp::Block
        };
        if crate::tailnet::valid(id) {
            crate::tailnet::snapshot(id, node)?;
        } else {
            *node = clean_node(Mode::Subscription, udp, node.take())?;
        }
    }
    Ok(())
}

pub fn overrides(c: &Config, index: usize) -> bool {
    c.macs.get(index).is_some_and(|mac| {
        !c.paused(mac)
            && (c.private_rules(mac).is_some()
                || c.egress
                    .as_ref()
                    .is_some_and(|p| p.assignments.contains_key(mac)))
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
        if let Some(id) = c.primary_id.as_ref().filter(|id| crate::tailnet::valid(id)) {
            out.insert(alias(id), node_name(n));
        }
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

fn group_config(
    name: &str,
    strategy: Strategy,
    members: Vec<String>,
    interval: u16,
    tolerance: u16,
) -> Value {
    if strategy == Strategy::Single {
        return json!({"name":name,"type":"select","proxies":members});
    }
    let mut out = json!({"name":name,"type":"fallback","proxies":members,"url":crate::bench::CHECK_URL,
        "interval":interval,"lazy":false,"timeout":5000,"max-failed-times":2,"expected-status":"204"});
    match strategy {
        Strategy::UrlTest => {
            out["type"] = json!("url-test");
            out["tolerance"] = json!(tolerance);
        }
        Strategy::Fallback => {}
        _ => {
            out["type"] = json!("load-balance");
            out["strategy"] = json!(strategy);
        }
    }
    out
}

pub fn used_nodes(c: &Config) -> BTreeSet<String> {
    let Some(p) = &c.egress else {
        return BTreeSet::new();
    };
    let mut used = p.active_targets(c);
    if p.strategy != Strategy::Single {
        used.extend(p.members.iter().cloned());
    }
    for g in &p.groups {
        if used.contains(&g.id) {
            used.extend(g.members.iter().cloned());
        }
    }
    used
}
fn primary_name(c: &Config) -> String {
    c.primary_id
        .as_deref()
        .filter(|v| crate::tailnet::valid(v))
        .map(alias)
        .unwrap_or_else(|| "PP_MAIN".into())
}
pub fn configure(c: &Config, v: &mut Value) {
    let Some(plan) = &c.egress else { return };
    let mut proxies = vec![v["proxies"][0].clone()];
    let mut groups = Vec::new();
    let used = used_nodes(c);
    // A single tsnet identity must never be opened twice by different aliases.
    if plan.strategy != Strategy::Single || c.mode == Mode::Tailscale {
        let primary = primary_name(c);
        proxies[0]["name"] = json!(primary);
        let mut members = vec![primary];
        if plan.strategy != Strategy::Single {
            members.extend(plan.members.iter().map(|id| alias(id)));
        }
        groups.push(group_config(
            "PhoneProxy",
            plan.strategy,
            members,
            plan.interval,
            plan.tolerance,
        ));
    }
    for g in &plan.groups {
        // Unassigned groups are just definitions. They do not cause background traffic.
        if !used.contains(&g.id) {
            continue;
        }
        groups.push(group_config(
            &target_alias(&g.id),
            g.strategy,
            g.members.iter().map(|k| alias(k)).collect(),
            g.interval,
            g.tolerance,
        ));
    }
    if !groups.is_empty() {
        v["proxy-groups"] = Value::Array(groups);
    }
    for id in used.iter().filter(|k| !group_id(k)) {
        if c.mode == Mode::Tailscale && c.primary_id.as_ref() == Some(id) {
            continue;
        }
        let mut node = c.snapshots[id].clone();
        node["name"] = json!(alias(id));
        if c.any_udp() && node["udp"].is_null() {
            node["udp"] = json!(true);
        }
        proxies.push(node);
    }
    v["proxies"] = Value::Array(proxies);
    let routing = c.routing.as_ref().cloned().unwrap_or_else(Routing::default);
    let mut subrules = serde_json::Map::new();
    let mut listeners = vec![v["listeners"][0].clone()];
    for (i, mac) in c.macs.iter().enumerate() {
        if !overrides(c, i) {
            continue;
        }
        let outlet = plan
            .assignments
            .get(mac)
            .map(|id| target_alias(id))
            .unwrap_or_else(|| "PhoneProxy".to_string());
        let routing = c.private_rules(mac).unwrap_or(&routing);
        let rule = format!("device{i}");
        subrules.insert(rule.clone(), json!(routing.compile_rules(&outlet)));
        listeners.push(json!({"name":format!("pp-tcp-{i}"),"type":"socks","listen":"127.0.0.1","port":socks(c,i),"udp":false,"rule":rule}));
        if c.udp_for(mac) == Udp::Proxy {
            listeners.push(json!({"name":format!("pp-udp-{i}"),"type":"tproxy","listen":"::","port":udp(c,i),"udp":true,"rule":rule}));
        }
    }
    if !subrules.is_empty() {
        v["sub-rules"] = Value::Object(subrules);
    }
    v["listeners"] = Value::Array(listeners);
}

pub fn group_status(c: &Config, proxies: &Value) -> Value {
    let Some(plan) = &c.egress else {
        return Value::Null;
    };
    let labels = names(c);
    let summary = |name: &str, strategy: Strategy, members: Vec<(String, String)>| {
        let active = proxies[name]["now"].as_str().unwrap_or_default();
        let rows: Vec<_> = members
            .into_iter()
            .map(|(id, n)| {
                let p = &proxies[&n];
                let last = p["history"].as_array().and_then(|h| h.last());
                json!({"id":id,"name":labels.get(&n),"current":active==n,"alive":p["alive"],
                "delay":last.map(|item|&item["delay"])})
            })
            .collect();
        json!({"strategy":strategy,"members":rows,"current":labels.get(active),"loaded":!proxies[name].is_null()})
    };
    let mut base = if plan.strategy == Strategy::Single {
        json!({"strategy":"single"})
    } else {
        let mut members = vec![("primary".to_owned(), primary_name(c))];
        members.extend(plan.members.iter().map(|id| (id.clone(), alias(id))));
        summary("PhoneProxy", plan.strategy, members)
    };
    let groups = plan
        .groups
        .iter()
        .map(|g| {
            let mut v = summary(
                &target_alias(&g.id),
                g.strategy,
                g.members.iter().map(|k| (k.clone(), alias(k))).collect(),
            );
            v["id"] = json!(g.id);
            v["name"] = json!(g.name);
            v
        })
        .collect::<Vec<_>>();
    base["groups"] = json!(groups);
    base
}
pub fn status(c: &Config) -> Value {
    if c.egress
        .as_ref()
        .is_none_or(|p| p.strategy == Strategy::Single && p.groups.is_empty())
    {
        return json!({"strategy":"single","groups":[]});
    }
    let Some((200, data)) = crate::activity::control(crate::activity::CONTROL, "/proxies", 1)
    else {
        return Value::Null;
    };
    group_status(c, &data["proxies"])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn explicit_targets_override_devices_and_disabled_rules_do_not_probe() {
        let a = "a".repeat(24);
        let b = "b".repeat(24);
        let id = format!("group-{}", "c".repeat(24));
        let mut c = crate::config::tests::sample().validate().unwrap();
        for (k, port) in [(&a, 1080), (&b, 1081)] {
            c.snapshots.insert(
                k.clone(),
                json!({"type":"socks5","name":"test","server":"198.51.100.2","port":port}),
            );
        }
        let mut plan = Plan::default();
        plan.groups.push(Group {
            dynamic: None,
            id: id.clone(),
            name: "test".into(),
            strategy: Strategy::UrlTest,
            members: vec![a.clone(), b.clone()],
            interval: 60,
            tolerance: 80,
        });
        plan.assignments.insert(c.macs[0].clone(), b.clone());
        c.egress = Some(plan);
        c.routing = Some(
            serde_json::from_value(json!({"mode":"rule","items":[
            {"kind":"GEOSITE","value":"youtube","action":"proxy","target":id},
            {"kind":"GEOIP","value":"US","action":"proxy","target":a}]}))
            .unwrap(),
        );
        let live = c.clone().validate().unwrap().mihomo().unwrap();
        let rules = &live["sub-rules"]["device0"];
        assert_eq!(rules[0], format!("GEOSITE,youtube,{}", target_alias(&id)));
        assert_eq!(rules[1], format!("GEOIP,US,{},no-resolve", alias(&a)));
        assert_eq!(rules[2], format!("MATCH,{}", alias(&b)));
        assert_eq!(live["proxy-groups"][0]["type"], "url-test");
        assert_eq!(live["proxy-groups"][0]["tolerance"], 80);
        c.routing.as_mut().unwrap().items[0].enabled = false;
        assert!(c.clone().validate().unwrap().mihomo().unwrap()["proxy-groups"].is_null());
        c.egress.as_mut().unwrap().groups.clear();
        assert!(c.validate().is_err());
    }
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
