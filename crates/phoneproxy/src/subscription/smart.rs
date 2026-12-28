//! Subscription metadata stays beside the private catalog. Only bounded
//! summaries and opaque identifiers cross the rpcd boundary.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

const PENDING: &str = "pending-feed.json";
const PENDING_TTL: u64 = 900;
const INVALID: &str = "订阅预览已失效，请重新检查更新。";
const WAKE: &str = "next-feed-check";

#[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
pub(super) struct Quota {
    upload: Option<u64>,
    download: Option<u64>,
    total: Option<u64>,
    expire: Option<u64>,
}
pub(super) fn quota(value: &str) -> Option<Quota> {
    let mut out = Quota::default();
    for field in value.split(';') {
        let Some((key, val)) = field.split_once('=') else {
            continue;
        };
        let Ok(n) = val.trim().parse::<u64>() else {
            continue;
        };
        if n > 9_007_199_254_740_991 {
            continue;
        }
        match key.trim().to_ascii_lowercase().as_str() {
            "upload" => out.upload = Some(n),
            "download" => out.download = Some(n),
            "total" if n > 0 => out.total = Some(n),
            "expire" if (1..=253_402_300_799).contains(&n) => out.expire = Some(n),
            _ => (),
        }
    }
    (out != Quota::default()).then_some(out)
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub(super) struct Metadata {
    pub(super) favorites: BTreeSet<String>,
    pub(super) hours: u16,
    http_consent: bool,
    pub(super) quota: Option<Quota>,
    pub(super) diff: Option<Value>,
}

fn attempt_file(id: &str) -> String {
    format!("attempt-{id}.json")
}
fn last_attempt(id: &str) -> Value {
    serde_json::from_str(&sys::text(&attempt_file(id))).unwrap_or(Value::Null)
}
impl Catalog {
    pub fn source_id(&self) -> &str {
        &self.source.id
    }
    pub fn favorite(&self, id: &str) -> bool {
        self.meta.favorites.contains(id)
    }
    pub(super) fn inherit(&mut self, old: &Self) {
        self.meta.hours = old.meta.hours;
        self.meta.http_consent = old.meta.http_consent;
        self.meta.favorites = old
            .meta
            .favorites
            .iter()
            .filter(|id| self.keys.contains(id))
            .cloned()
            .collect();
    }
    pub(super) fn description(&self) -> Value {
        let mut out = self.source.public();
        out["quota"] = json!(self.meta.quota);
        out["hours"] = json!(self.meta.hours);
        out["diff"] = json!(self.meta.diff);
        if self.meta.hours != 0 {
            let attempt = last_attempt(&self.source.id);
            out["nextUpdate"] = json!(self.due(&attempt));
            out["lastAttempt"] = attempt;
        }
        out
    }
    fn due(&self, last: &Value) -> Option<u64> {
        if self.meta.hours == 0 {
            return None;
        }
        let base = self
            .source
            .updated
            .saturating_add(3600 * u64::from(self.meta.hours));
        let retry = last["time"]
            .as_u64()
            .unwrap_or_default()
            .saturating_add(3600);
        Some(base.max(retry))
    }
    fn schedule(&mut self, hours: u16, allowed: bool) -> Result<()> {
        if !matches!(hours, 0 | 6 | 12 | 24 | 48 | 168) {
            return Err("请选择支持的更新间隔。");
        }
        let plain = hours != 0 && authority(&self.source.url)?.scheme == "http";
        if plain && !allowed {
            return Err("请单独确认允许定时明文 HTTP 拉取。");
        }
        self.meta.hours = hours;
        self.meta.http_consent = plain;
        Ok(())
    }
    pub(super) fn diff(&self, old: &Self, cfg: &Config) -> Value {
        let mut new_names = BTreeMap::<&str, usize>::new();
        let mut gone = BTreeSet::<usize>::new();
        let mut affected = 0;
        let mut stars = 0;
        for (i, key) in old.keys.iter().enumerate() {
            if !self.keys.contains(key) {
                gone.insert(i);
                if old.bound(i, cfg) {
                    affected += 1;
                }
                if old.favorite(key) {
                    stars += 1;
                }
            }
        }
        for &i in &gone {
            *new_names
                .entry(old.nodes[i]["name"].as_str().unwrap_or_default())
                .or_default() += 1;
        }
        let mut added = 0;
        let mut changed = 0;
        let mut examples = vec![];
        for (i, key) in self.keys.iter().enumerate() {
            if old.keys.contains(key) {
                continue;
            }
            let name = self.nodes[i]["name"].as_str().unwrap_or_default();
            let change = if let Some(n) = new_names.get_mut(name).filter(|n| **n > 0) {
                *n -= 1;
                changed += 1;
                "changed"
            } else {
                added += 1;
                "added"
            };
            if examples.len() < 8 {
                examples
                    .push(json!({"kind":change,"name":name.chars().take(64).collect::<String>()}));
            }
        }
        for (name, n) in new_names {
            if n > 0 && examples.len() < 8 {
                examples.push(
                    json!({"kind":"removed","name":name.chars().take(64).collect::<String>()}),
                );
            }
        }
        json!({"added":added,"changed":changed,"removed":gone.len()-changed,"affected":affected,"stars":stars,"examples":examples,"total":self.keys.len(),"skipped":self.skipped})
    }

    // Older tombstones store indices in the order of their removal. Rebuild
    // that order before moving the still-hidden entries back out of view.
    pub(super) fn restore_one(&mut self, id: &str) -> Result<()> {
        let mut hidden = self
            .trash
            .iter()
            .map(|e| e.key.clone())
            .collect::<BTreeSet<_>>();
        if !hidden.remove(id) {
            return Err(EXPIRED);
        }
        self.restore();
        self.partition(&hidden);
        Ok(())
    }
}

// Only the display name may differ. Compare the full canonical JSON,
// including authentication, transport and TLS settings, in local memory.
pub(crate) fn identity(node: &Value) -> Vec<u8> {
    let mut n = node.clone();
    if let Some(m) = n.as_object_mut() {
        m.remove("name");
    }
    serde_json::to_vec(&n).unwrap_or_default()
}
pub(super) fn duplicates(
    dir: &Path,
    feed: &Catalog,
    c: &Config,
    skip: &[String],
) -> Result<BTreeSet<String>> {
    let mut winners = BTreeMap::<Vec<u8>, (bool, String, usize, String)>::new();
    let mut candidates = Vec::new();
    for (i, k) in feed.keys.iter().enumerate() {
        let protected = feed.protected(i, c) || skip.contains(k);
        let signature = identity(&feed.nodes[i]);
        let entry = (!protected, feed.source.id.clone(), i, k.clone());
        if !protected {
            candidates.push((signature.clone(), k.clone()));
        }
        winners
            .entry(signature)
            .and_modify(|v| {
                if entry < *v {
                    v.clone_from(&entry)
                }
            })
            .or_insert(entry);
    }
    for id in ids(dir)? {
        if id == feed.source.id {
            continue;
        }
        let other = load_catalog(dir, &id)?;
        for (i, k) in other.keys.iter().enumerate() {
            if let Some(win) = winners.get_mut(&identity(&other.nodes[i])) {
                let entry = (
                    !(other.protected(i, c) || skip.contains(k)),
                    id.clone(),
                    i,
                    k.clone(),
                );
                if entry < *win {
                    *win = entry;
                }
            }
        }
    }
    let mut result = candidates
        .into_iter()
        .filter(|(signature, k)| winners[signature].3 != *k)
        .map(|(_, k)| k)
        .collect::<BTreeSet<_>>();
    // Never turn a saved source into an empty, unreadable catalog.
    if result.len() == feed.nodes.len() {
        result.remove(&feed.keys[0]);
    }
    Ok(result)
}

#[derive(Serialize, Deserialize)]
struct Preview {
    base: String,
    candidate: Catalog,
}
impl Preview {
    fn valid(&self, current: &Catalog, token: &str, ts: u64) -> bool {
        let next = &self.candidate;
        self.base == current.token
            && next.source.id == current.source.id
            && next.source.url == current.source.url
            && next.token == token
            && ts >= next.source.updated
            && ts - next.source.updated <= PENDING_TTL
    }
}

fn refreshed(old: &Catalog, allow: bool) -> Result<Catalog> {
    let (raw, info) = fetch(&old.source.url, allow)?;
    let mut candidate = Catalog::parse(old.source.url.clone(), &raw, random_id()?)?;
    candidate.meta.quota = info;
    candidate.replace_metadata(old);
    if candidate.nodes.is_empty() {
        return Err("更新后没有可用的未清理节点，已保留原列表。");
    }
    candidate.meta.diff = Some(candidate.diff(old, &sys::load()?));
    Ok(candidate)
}
pub(super) fn preview(c: Catalog) -> Result<Value> {
    let reply = json!({"ok":true,"preview":true,"id":c.source.id,"candidate":c.token,"delta":c.meta.diff,"quota":c.meta.quota});
    let old = load_catalog(Path::new(LIBRARY), &c.source.id)?;
    let pending = Preview {
        base: old.token,
        candidate: c,
    };
    sys::write(
        &sys::path(PENDING),
        &serde_json::to_vec(&pending).map_err(|_| sys::WRITE_ERROR)?,
    )?;
    Ok(reply)
}
pub(super) fn preview_action(c: &Catalog, op: &str, key: &str) -> Result<Value> {
    let p: Preview = serde_json::from_slice(&fs::read(sys::path(PENDING)).map_err(|_| INVALID)?)
        .map_err(|_| INVALID)?;
    if !p.valid(c, key, now()) {
        return Err(INVALID);
    }
    if op == "cancel" {
        sys::remove(PENDING);
        return Ok(json!({"ok":true}));
    }
    let mut next = p.candidate;
    next.source.label.clone_from(&c.source.label);
    next.inherit(c);
    next.meta.diff = Some(next.diff(c, &sys::load()?));
    commit(&next)?;
    sys::remove(PENDING);
    Ok(next.response())
}

pub(super) fn commit(c: &Catalog) -> Result<()> {
    save_catalog(Path::new(LIBRARY), c)?;
    sys::remove(&attempt_file(&c.source.id));
    sys::remove(WAKE);
    crate::dynamic::queue();
    Ok(())
}
pub(super) fn configure(c: &mut Catalog, form: &Value) -> Result<()> {
    let hours = form["hours"]
        .as_u64()
        .and_then(|v| u16::try_from(v).ok())
        .ok_or(BAD)?;
    c.schedule(hours, form["allowHttp"] == true)?;
    save_catalog(Path::new(LIBRARY), c)?;
    sys::remove(WAKE);
    Ok(())
}

pub(super) fn manage_nodes(c: &mut Catalog, form: &Value, op: &str) -> Result<Value> {
    let key = form["label"].as_str().unwrap_or_default();
    let mut changed = 1;
    match op {
        "favorite" => {
            if !c.keys.iter().any(|k| k == key) {
                return Err(EXPIRED);
            }
            if !c.meta.favorites.remove(key) {
                c.meta.favorites.insert(key.into());
            }
        }
        "recover" => {
            c.restore_one(key)?;
            c.token = random_id()?;
        }
        "duplicates" | "dedup" => {
            let skip: Vec<String> =
                serde_json::from_str(form["skip"].as_str().unwrap_or("[]")).map_err(|_| BAD)?;
            let ids = duplicates(Path::new(LIBRARY), c, &sys::load()?, &skip)?;
            changed = ids.len();
            if op == "duplicates" || changed == 0 {
                return Ok(json!({"ok":true,"ids":ids,"changed":changed}));
            }
            let expected: BTreeSet<String> = serde_json::from_str(key).map_err(|_| INVALID)?;
            if expected != ids {
                return Err("重复节点已变化，请重新检查后再去重。");
            }
            c.partition(&ids);
            c.token = random_id()?;
        }
        _ => return Err(BAD),
    }
    save_catalog(Path::new(LIBRARY), c)?;
    crate::dynamic::queue();
    Ok(json!({"ok":true,"changed":changed}))
}

// Called by the running plugin only. Each pass handles at most one source,
// defaults to no network access, and backs off an hour after a failed pull.
pub(crate) fn tick() -> Result<()> {
    let _lock = sys::lock("subscribe.lock", false)?;
    let ts = now();
    if sys::path(PENDING)
        .metadata()
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|d| d.as_secs() > PENDING_TTL))
    {
        sys::remove(PENDING);
    }
    if sys::text(WAKE)
        .parse::<u64>()
        .is_ok_and(|t| t > ts && t - ts <= 604800)
    {
        return Ok(());
    }
    let dir = Path::new(LIBRARY);
    let mut wake = ts + 604800;
    for id in ids(dir)? {
        let old = load_catalog(dir, &id)?;
        let Some(due) = old.due(&last_attempt(&id)) else {
            continue;
        };
        if due <= ts {
            let result = refreshed(&old, old.meta.http_consent).and_then(|next| commit(&next));
            if let Err(message) = result {
                sys::write(
                    &sys::path(&attempt_file(&id)),
                    json!({"time":ts,"error":message}).to_string().as_bytes(),
                )?;
            }
            sys::write(&sys::path("feed-event"), random_id()?.as_bytes())?;
            return Ok(());
        }
        wake = wake.min(due);
    }
    sys::write(&sys::path(WAKE), wake.to_string().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn feed(port: u16) -> Catalog {
        Catalog::parse("http://feed.example/link".into(),&format!("[{{name: A,type: http,server: test.example,port: {port}}},{{name: B,type: http,server: test.example,port: 3128}}]"),random_id().unwrap()).unwrap()
    }
    #[test]
    fn metadata_limits_and_http_opt_in() {
        assert_eq!(quota("foo=1; random=demo; total=-4; expire=0"), None);
        let q = quota("upload=1; download = 8; Total=100;expire=2000000000").unwrap();
        assert_eq!(q.download, Some(8));
        assert_eq!(q.total, Some(100));
        let mut c = feed(3129);
        assert_eq!(c.due(&Value::Null), None);
        assert!(c.schedule(6, false).is_err());
        assert!(c.schedule(4, true).is_err());
        c.schedule(6, true).unwrap();
        let due = c.source.updated + 21600;
        assert_eq!(c.due(&Value::Null), Some(due));
        assert_eq!(c.due(&json!({"time":due})), Some(due + 3600));
        c.schedule(0, false).unwrap();
        assert!(!c.meta.http_consent);
    }
    #[test]
    fn replacing_stale_previews_never_moves_bindings() {
        let mut old = feed(3129);
        old.meta.favorites.insert(old.keys[1].clone());
        let mut next = feed(3130);
        next.replace_metadata(&old);
        let cfg = Config {
            primary_id: Some(old.keys[0].clone()),
            ..Default::default()
        };
        let d = next.diff(&old, &cfg);
        assert_eq!(d["changed"], 1);
        assert_eq!(d["affected"], 1);
        assert_eq!(d["removed"], 0);
        assert!(next.favorite(&old.keys[1]));
        let token = next.token.clone();
        let ts = next.source.updated;
        let p = Preview {
            base: old.token.clone(),
            candidate: next,
        };
        assert!(p.valid(&old, &token, ts));
        assert!(!p.valid(&old, &token, ts + PENDING_TTL + 1));
        old.token = random_id().unwrap();
        assert!(!p.valid(&old, &token, ts));
    }
    #[test]
    fn dedup_respects_secrets_favorites_and_reversible_removal() {
        let tmp = tempfile::tempdir().unwrap();
        let mut c = feed(3128);
        let a = c.keys[0].clone();
        let b = c.keys[1].clone();
        c.meta.favorites.insert(b.clone());
        let cfg = Config::default();
        let remove = duplicates(tmp.path(), &c, &cfg, &[]).unwrap();
        assert_eq!(remove, BTreeSet::from([a.clone()]));
        assert!(duplicates(tmp.path(), &c, &cfg, std::slice::from_ref(&a))
            .unwrap()
            .is_empty());
        c.partition(&remove);
        c.restore_one(&a).unwrap();
        assert_eq!(c.keys, vec![a, b]);
        c.nodes[1]["password"] = json!("test-only");
        assert!(duplicates(tmp.path(), &c, &cfg, &[]).unwrap().is_empty());
        let mut other = feed(3128);
        other.meta.favorites.insert(other.keys[0].clone());
        save_catalog(tmp.path(), &other).unwrap();
        assert_eq!(duplicates(tmp.path(), &c, &cfg, &[]).unwrap().len(), 1);
    }
}
