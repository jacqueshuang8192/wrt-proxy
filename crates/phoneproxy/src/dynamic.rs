//! Derive optional group membership from saved public node attributes and
//! recent measurements. A shortage must never change the fallback policy.
use crate::{
    activity, bench,
    config::{Config, Result},
    egress::Strategy,
    engine, subscription, system as sys,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;

const DIRTY: &str = "dynamic-dirty";
const REPORT: &str = "dynamic-report.json";
const AGE: u64 = 86400;
const EMPTY: &str = "候选节点不足，已保留原成员。";
const INVALID: &str = "请检查筛选条件、排序和成员数量。";

#[derive(Clone, Serialize, Deserialize, Default, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Sort {
    #[default]
    Source,
    Delay,
    Speed,
    Score,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Filter {
    pub source: String,
    include: String,
    exclude: String,
    protocol: String,
    favorite: bool,
    udp: bool,
    max_ms: u32,
    min_kbps: u32,
    min_score: u8,
    sort: Sort,
    limit: u8,
}
impl Default for Filter {
    fn default() -> Self {
        Self {
            source: String::new(),
            include: String::new(),
            exclude: String::new(),
            protocol: String::new(),
            favorite: false,
            udp: false,
            max_ms: 0,
            min_kbps: 0,
            min_score: 0,
            sort: Sort::Source,
            limit: 4,
        }
    }
}

struct Candidate {
    id: String,
    name: String,
    protocol: String,
    feed: String,
    favorite: bool,
    udp: bool,
    identity: Vec<u8>,
    failed: bool,
    delay: Option<u64>,
    speed: Option<u64>,
    score: Option<u64>,
}
fn pool() -> Result<Vec<Candidate>> {
    let mut nodes = Vec::new();
    let ts = activity::now();
    subscription::visit(|c| {
        let history = bench::history(&c.keys);
        for (id, n) in c.keys.iter().zip(&c.nodes) {
            let t = &history[id];
            let fresh = |k: &str| {
                t[k].as_u64()
                    .is_some_and(|time| time <= ts && ts - time <= AGE)
            };
            let current = fresh("time");
            let live = current && t["alive"] == true;
            nodes.push(Candidate {
                id: id.clone(),
                name: n["name"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(96)
                    .collect(),
                protocol: n["type"].as_str().unwrap_or_default().into(),
                feed: c.source_id().into(),
                favorite: c.favorite(id),
                udp: n["udp"] != false && !matches!(n["type"].as_str(), Some("http" | "ssh")),
                identity: subscription::identity(n),
                failed: current && t["alive"] == false,
                delay: t["ms"].as_u64().filter(|_| live),
                speed: t["mbps"]
                    .as_f64()
                    .filter(|_| live && fresh("sampleTime"))
                    .map(|n| (n * 1000.).round() as u64),
                score: t["score"].as_u64().filter(|_| live),
            });
        }
    })?;
    Ok(nodes)
}

fn words(s: &str) -> Vec<String> {
    s.split([',', '，', '|'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect()
}
fn enough(strategy: Strategy) -> usize {
    if strategy == Strategy::Single {
        1
    } else {
        2
    }
}
impl Filter {
    pub fn validate(&self, strategy: Strategy) -> Result<()> {
        if (!self.source.is_empty() && !subscription::valid_id(&self.source))
            || [&self.include, &self.exclude, &self.protocol]
                .into_iter()
                .any(|s| {
                    s.chars().count() > 120
                        || s.chars().any(char::is_control)
                        || words(s).len() > 16
                })
            || self.max_ms > 60000
            || self.min_kbps > 10_000_000
            || self.min_score > 100
            || self.limit > 16
            || (self.limit as usize) < enough(strategy)
            || (strategy == Strategy::Single && self.limit != 1)
        {
            return Err(INVALID);
        }
        Ok(())
    }
    fn pick<'a>(&self, pool: &'a [Candidate]) -> Vec<&'a Candidate> {
        let include = words(&self.include);
        let exclude = words(&self.exclude);
        let protocols = words(&self.protocol);
        let mut selected = pool
            .iter()
            .filter(|n| {
                let name = n.name.to_lowercase();
                !n.failed
                    && (!self.favorite || n.favorite)
                    && (!self.udp || n.udp)
                    && (self.source.is_empty() || self.source == n.feed)
                    && (include.is_empty() || include.iter().any(|s| name.contains(s)))
                    && !exclude.iter().any(|s| name.contains(s))
                    && (protocols.is_empty() || protocols.contains(&n.protocol))
                    && (self.max_ms == 0 || n.delay.is_some_and(|v| v <= self.max_ms as u64))
                    && (self.min_kbps == 0 || n.speed.is_some_and(|v| v >= self.min_kbps as u64))
                    && (self.min_score == 0 || n.score.is_some_and(|v| v >= self.min_score as u64))
            })
            .collect::<Vec<_>>();
        use std::cmp::Reverse;
        match self.sort {
            Sort::Delay => selected.sort_by_key(|n| n.delay.unwrap_or(u64::MAX)),
            Sort::Speed => selected.sort_by_key(|n| Reverse(n.speed)),
            Sort::Score => {
                selected.sort_by_key(|n| (Reverse(n.score), n.delay.unwrap_or(u64::MAX)))
            }
            Sort::Source => (),
        }
        let mut unique = BTreeSet::new();
        selected.retain(|n| unique.insert(&n.identity));
        selected
    }
    fn members(&self, pool: &[Candidate], strategy: Strategy) -> Result<Vec<String>> {
        self.validate(strategy)?;
        let ids = self
            .pick(pool)
            .into_iter()
            .take(self.limit as usize)
            .map(|n| n.id.clone())
            .collect::<Vec<_>>();
        if ids.len() < enough(strategy) {
            Err(EMPTY)
        } else {
            Ok(ids)
        }
    }
}
pub fn preview(raw: &str) -> Result<Value> {
    #[derive(Deserialize)]
    struct Request {
        strategy: Strategy,
        filter: String,
    }
    let request: Request = serde_json::from_str(raw).map_err(|_| INVALID)?;
    let f: Filter = serde_json::from_str(&request.filter).map_err(|_| INVALID)?;
    f.validate(request.strategy)?;
    let pool = pool()?;
    let matched = f.pick(&pool);
    let rows=matched.iter().take(f.limit as usize).map(|n|json!({"id":n.id,"name":n.name,"type":n.protocol,"ms":n.delay,"score":n.score,"kbps":n.speed})).collect::<Vec<_>>();
    Ok(
        json!({"ok":true,"matched":matched.len(),"ready":rows.len()>=enough(request.strategy),"members":rows}),
    )
}
// The router checks a new or edited selector against the exact preview.
// Unrelated saves can keep an existing group through a temporary shortage.
pub fn check_drafts(next: &Config, old: &Config) -> Result<()> {
    let Some(plan) = &next.egress else {
        return Ok(());
    };
    let mut loaded = None;
    for g in &plan.groups {
        let Some(f) = &g.dynamic else { continue };
        if old.egress.as_ref().is_some_and(|p| {
            p.groups.iter().any(|v| {
                v.id == g.id
                    && v.strategy == g.strategy
                    && v.dynamic == g.dynamic
                    && v.members == g.members
            })
        }) {
            continue;
        }
        if loaded.is_none() {
            loaded = Some(pool()?);
        }
        if g.members != f.members(loaded.as_deref().unwrap_or_default(), g.strategy)? {
            return Err("动态组的候选已变化，请重新预览分组后再保存。");
        }
    }
    Ok(())
}
pub fn queue() {
    let _ = sys::write(&sys::path(DIRTY), activity::now().to_string().as_bytes());
}
pub fn status() -> Value {
    serde_json::from_str(&sys::text(REPORT)).unwrap_or_default()
}
fn update(next: &mut Config, pool: &[Candidate]) -> Result<(usize, Vec<String>)> {
    let mut held = Vec::new();
    let mut count = 0;
    if let Some(plan) = &mut next.egress {
        for g in &mut plan.groups {
            let Some(f) = &g.dynamic else {
                continue;
            };
            match f.members(pool, g.strategy) {
                Ok(members) if members != g.members => {
                    g.members = members;
                    count += 1;
                }
                Ok(_) => (),
                Err(EMPTY) => held.push(g.id.clone()),
                Err(e) => return Err(e),
            }
        }
    }
    Ok((count, held))
}

fn apply(old: &Config, mut next: Config) -> Result<()> {
    crate::egress::hydrate(&mut next, old)?;
    next.revision = old.revision.checked_add(1).ok_or("版本号无效。")?;
    let next = next.validate()?;
    if old.enabled {
        if !engine::same_topology(old, &next) || sys::text("state") != "running" {
            return Err("代理未就绪，未更改分组。");
        }
        engine::preflight(&next)?;
    }
    sys::store(&next)?;
    if next.enabled && engine::reload(&next).is_err() {
        sys::store(old)?;
        engine::reload(old).map_err(|_| "分组更新失败，原配置已保存，请检查服务状态。")?;
        return Err("热更新失败，已恢复原分组。");
    }
    Ok(())
}
pub fn sync() -> Result<Value> {
    let _feeds = sys::lock("subscribe.lock", false)?;
    let _idle = crate::tailnet::available()?;
    let _lock = sys::lock("config.lock", false)?;
    let old = sys::load()?;
    let mut next = old.clone();
    let has_groups = old
        .egress
        .as_ref()
        .is_some_and(|p| p.groups.iter().any(|g| g.dynamic.is_some()));
    let (changed, held) = if has_groups {
        update(&mut next, &pool()?)?
    } else {
        (0, vec![])
    };
    let result = if changed > 0 {
        apply(&old, next)
    } else {
        Ok(())
    };
    let report = json!({
        "ok":result.is_ok(),"changed":if result.is_ok(){changed}else{0},
        "held":held,"error":result.err(),"time":activity::now(),
        "from":old.revision,"revision":old.revision+u64::from(result.is_ok()&&changed>0)
    });
    sys::write(&sys::path(REPORT), report.to_string().as_bytes())?;
    sys::remove(DIRTY);
    Ok(report)
}
// The normal relay timer launches a separate short-lived process. Its
// download or preflight never blocks forwarding or the UDP sampler.
pub fn maintenance() -> Result<()> {
    let _tick = sys::lock("schedule.lock", false)?;
    if sys::text("state") != "running" {
        return Ok(());
    }
    crate::tailnet::expire();
    let _ = subscription::tick();
    if sys::text(DIRTY)
        .parse::<u64>()
        .is_ok_and(|t| activity::now().saturating_sub(t) >= 45)
    {
        sync()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn node(name: &str, score: u64) -> Candidate {
        Candidate {
            id: name.into(),
            name: name.into(),
            protocol: "socks5".into(),
            feed: "a".repeat(24),
            favorite: true,
            udp: true,
            identity: name.as_bytes().to_vec(),
            failed: false,
            delay: Some(90),
            speed: Some(1000),
            score: Some(score),
        }
    }
    #[test]
    fn typed_filter_omits_unknown_measurements_and_failed_nodes() {
        let f = Filter {
            include: "港,Tokyo".into(),
            exclude: "试用".into(),
            protocol: "SOCKS5，tuic".into(),
            min_kbps: 900,
            max_ms: 100,
            min_score: 50,
            limit: 2,
            sort: Sort::Score,
            ..Default::default()
        };
        let mut p = vec![
            node("香港", 80),
            node("试用港", 100),
            node("tokyo", 96),
            node("Tokyo 2", 95),
            node("Tokyo 3", 100),
            node("Tokyo 4", 97),
        ];
        p[3].delay = None;
        p[4].failed = true;
        p[5].identity = p[0].identity.clone();
        assert_eq!(
            f.members(&p, Strategy::Fallback).unwrap(),
            vec!["Tokyo 4", "tokyo"]
        );
        p[2].speed = None;
        assert_eq!(f.members(&p, Strategy::Fallback), Err(EMPTY));
        assert!(f.validate(Strategy::Single).is_err());
    }
    #[test]
    fn shortage_keeps_prior_members() {
        let mut cfg = Config::default();
        let id = format!("group-{}", "a".repeat(24));
        let g=serde_json::from_value(json!({"id":id,"name":"Smart","strategy":"fallback","members":["a","b"],"interval":120,"dynamic":{}})).unwrap();
        cfg.egress.as_mut().unwrap().groups.push(g);
        let old = cfg.egress.clone();
        assert_eq!(
            update(&mut cfg, &[node("only", 80)]).unwrap(),
            (0, vec![id])
        );
        assert_eq!(cfg.egress, old);
        assert_eq!(
            update(&mut cfg, &[node("one", 80), node("two", 75)]).unwrap(),
            (1, vec![])
        );
    }
}
