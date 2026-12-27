//! Bounded in-memory accounting. The ring of visible connection details may
//! expire or be cleared independently. Never collect DNS names or payloads.
use crate::{
    activity::{self, Journal, Meter},
    config::Config,
    egress::{self, Strategy},
    system as sys,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, VecDeque},
    io::{Read, Write},
    os::unix::net::UnixStream,
    sync::{atomic::Ordering::Relaxed, Arc},
    time::{Duration, Instant},
};

#[derive(Default, Serialize)]
struct Volume {
    up: u64,
    down: u64,
    #[serde(rename = "upRate")]
    up_rate: u64,
    #[serde(rename = "downRate")]
    down_rate: u64,
    active: u32,
    #[serde(skip)]
    tick_up: u64,
    #[serde(skip)]
    tick_down: u64,
}
impl Volume {
    fn add(&mut self, up: u64, down: u64, active: bool) {
        self.up = self.up.saturating_add(up);
        self.down = self.down.saturating_add(down);
        self.tick_up = self.tick_up.saturating_add(up);
        self.tick_down = self.tick_down.saturating_add(down);
        self.active += u32::from(active);
    }
    fn finish(&mut self, ms: u64) {
        self.up_rate = self.tick_up.saturating_mul(1000) / ms;
        self.down_rate = self.tick_down.saturating_mul(1000) / ms;
        self.tick_up = 0;
        self.tick_down = 0;
    }
}
struct Watch {
    meter: Arc<Meter>,
    mac: String,
    up: u64,
    down: u64,
    udp: bool,
    created: Instant,
}
#[derive(Serialize)]
struct Rate {
    time: u64,
    up: u64,
    down: u64,
}
#[derive(Serialize)]
struct Change {
    time: u64,
    group: String,
    from: String,
    to: String,
    reason: &'static str,
}
struct Group {
    alias: String,
    label: String,
    mode: Strategy,
}
#[derive(Serialize, Default)]
struct Node {
    name: String,
    #[serde(flatten)]
    volume: Volume,
}
pub struct Counters {
    started: u64,
    last: Instant,
    flows: Vec<Watch>,
    total: Volume,
    clients: BTreeMap<String, Volume>,
    nodes: BTreeMap<String, Node>,
    samples: VecDeque<Rate>,
    changes: VecDeque<Change>,
    groups: Vec<Group>,
    selected: BTreeMap<String, (String, String)>,
    labels: BTreeMap<String, String>,
}
impl Default for Counters {
    fn default() -> Self {
        Self {
            started: activity::now(),
            last: Instant::now(),
            flows: vec![],
            total: Volume::default(),
            clients: BTreeMap::new(),
            nodes: BTreeMap::new(),
            samples: VecDeque::new(),
            changes: VecDeque::new(),
            groups: vec![],
            selected: BTreeMap::new(),
            labels: BTreeMap::new(),
        }
    }
}
impl Counters {
    pub fn configure(&mut self, c: &Config) {
        self.labels = egress::names(c);
        self.groups.clear();
        for mac in &c.macs {
            self.clients.entry(mac.clone()).or_default();
        }
        let Some(p) = &c.egress else {
            return;
        };
        let mut track = |alias: String, label: String, mode: Strategy| {
            if matches!(mode, Strategy::Fallback | Strategy::UrlTest) {
                self.groups.push(Group { alias, label, mode });
            }
        };
        track("PhoneProxy".into(), "默认出口".into(), p.strategy);
        for g in &p.groups {
            track(egress::target_alias(&g.id), g.name.clone(), g.strategy);
        }
        self.selected
            .retain(|k, _| self.groups.iter().any(|g| &g.alias == k));
    }
    pub fn watch(&mut self, meter: Arc<Meter>, mac: &str, udp: bool) {
        if self.flows.len() >= 2048 {
            self.collect(true);
        }
        self.flows.push(Watch {
            meter,
            mac: mac.into(),
            up: 0,
            down: 0,
            udp,
            created: Instant::now(),
        });
    }
    fn collect(&mut self, flush: bool) {
        let t = activity::now();
        self.flows.retain_mut(|w| {
            let stage = w.meter.stage.load(Relaxed);
            let alive = if w.udp {
                Arc::strong_count(&w.meter) > 1
            } else {
                stage <= activity::CONNECTED && Arc::strong_count(&w.meter) > 1
            };
            let last = w.meter.last.load(Relaxed);
            let active = alive && (!w.udp || t.saturating_sub(last) <= 6);
            let dest = w.meter.outlet.get();
            if dest.is_none() && alive && !flush && w.created.elapsed() < Duration::from_secs(3) {
                return true;
            }
            let tx = w.meter.tx.load(Relaxed);
            let rx = w.meter.rx.load(Relaxed);
            let up = tx.saturating_sub(w.up);
            let down = rx.saturating_sub(w.down);
            w.up = tx;
            w.down = rx;
            if up > 0 || down > 0 || active {
                let (mut k, mut name) = dest
                    .map(|(id, n)| (id.as_str(), n.as_str()))
                    .unwrap_or(("unknown", "未确定出口"));
                if self.nodes.len() >= 128 && !self.nodes.contains_key(k) {
                    k = "other";
                    name = "其他历史出口";
                }
                self.total.add(up, down, !flush && active);
                self.clients
                    .entry(w.mac.clone())
                    .or_default()
                    .add(up, down, !flush && active);
                self.nodes
                    .entry(k.to_owned())
                    .or_insert_with(|| Node {
                        name: name.to_owned(),
                        ..Default::default()
                    })
                    .volume
                    .add(up, down, !flush && active);
            }
            alive && !(flush && w.udp && t.saturating_sub(last) > 120)
        });
    }
    pub fn tick(&mut self) {
        let elapsed = self.last.elapsed().as_millis().max(1) as u64;
        self.last = Instant::now();
        self.total.active = 0;
        for v in self.clients.values_mut() {
            v.active = 0;
        }
        for n in self.nodes.values_mut() {
            n.volume.active = 0;
        }
        self.collect(false);
        self.total.finish(elapsed);
        for v in self.clients.values_mut() {
            v.finish(elapsed);
        }
        for n in self.nodes.values_mut() {
            n.volume.finish(elapsed);
        }
        self.samples.push_back(Rate {
            time: activity::now(),
            up: self.total.up_rate,
            down: self.total.down_rate,
        });
        if self.samples.len() > 30 {
            self.samples.pop_front();
        }
    }
    fn changed(&mut self, proxies: &Value) {
        for group in &self.groups {
            let Some(alias) = proxies[&group.alias]["now"].as_str() else {
                continue;
            };
            let Some(name) = self.labels.get(alias) else {
                continue;
            };
            let Some((prev, old_name)) = self
                .selected
                .insert(group.alias.clone(), (alias.into(), name.clone()))
            else {
                continue;
            };
            if old_name == *name && prev == alias {
                continue;
            }
            let reason = if proxies[alias]["alive"] == false {
                "当前候选未通过检测"
            } else if proxies[&prev]["alive"] == false {
                "原节点不可用"
            } else if old_name != *name && prev == alias {
                "主节点已更换"
            } else if group.mode == Strategy::UrlTest {
                "延迟择优"
            } else {
                "优先节点可用"
            };
            self.changes.push_front(Change {
                group: group.label.clone(),
                time: activity::now(),
                from: old_name,
                to: name.clone(),
                reason,
            });
            self.changes.truncate(50);
        }
    }
    pub fn snapshot(&self) -> Value {
        json!({"ok":true,"started":self.started,"time":activity::now(),"total":self.total,"devices":self.clients,
            "nodes":self.nodes.values().collect::<Vec<_>>(),"samples":self.samples,"changes":self.changes})
    }
}
pub fn observe(book: &Journal) {
    if !book.lock().is_ok_and(|b| !b.traffic.groups.is_empty()) {
        return;
    }
    if let Some((200, status)) = activity::control(activity::CONTROL, "/proxies", 1) {
        if let Ok(mut b) = book.lock() {
            b.traffic.changed(&status["proxies"]);
        }
    }
}
pub fn read() -> Value {
    let get = || -> Option<Value> {
        let mut socket = UnixStream::connect(sys::path(activity::EVENTS)).ok()?;
        socket.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
        socket.write_all(b"T").ok()?;
        let mut data = Vec::new();
        socket.take(192 * 1024).read_to_end(&mut data).ok()?;
        serde_json::from_slice(&data).ok()
    };
    get().unwrap_or_else(|| json!({"ok":false,"error":"代理未运行或统计尚未就绪。"}))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counts_deltas_far_beyond_log_capacity() {
        let mut c = Counters::default();
        for _ in 0..2500 {
            let meter = Arc::new(Meter::default());
            meter
                .outlet
                .set(("proxy".to_owned(), "test".to_owned()))
                .unwrap();
            meter.update(true, 12);
            meter.update(false, 100);
            c.watch(meter, "client", false);
        }
        c.tick();
        c.tick();
        assert_eq!(c.total.down, 250000);
        assert_eq!(c.nodes["proxy"].volume.up, 30000);
        assert_eq!(c.clients["client"].down, 250000);
        assert!(c.flows.is_empty());
    }
    #[test]
    fn logs_changes_not_duplicate_polls() {
        let mut c = Counters::default();
        c.groups.push(Group {
            alias: "PhoneProxy".into(),
            label: "default".into(),
            mode: Strategy::Fallback,
        });
        c.labels.insert("A".into(), "first".into());
        c.labels.insert("B".into(), "second".into());
        for alias in ["A", "A", "B", "B", "A"] {
            c.changed(
                &json!({"PhoneProxy":{"now":alias},"A":{"alive":alias=="A"},"B":{"alive":true}}),
            );
        }
        assert_eq!(c.changes.len(), 2);
        assert_eq!(c.changes[1].reason, "原节点不可用");
        assert_eq!(c.changes[0].to, "first");
    }
}
