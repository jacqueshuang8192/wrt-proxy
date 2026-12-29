//! Native Mihomo / tsnet exits. Only opaque local IDs are selectable.
//! The router's own tailscaled is an optional read-only discovery source.
//! No subscription, imported YAML or RPC payload can supply a state path,
//! control server, authentication key or arbitrary Mihomo configuration.
mod session;
use crate::{
    activity,
    config::{Config, Mode, Result},
    egress, subscription, system as sys,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
pub use session::{available, observe, worker};
use std::{collections::BTreeSet, fs, io::Read, net::IpAddr, path::Path, process::Stdio};

pub const ROOT: &str = "/etc/phoneproxy/tailscale";
const INDEX: &str = "/etc/phoneproxy/tailscale/exits.json";
const INVALID: &str = "请选择本地已保存的 Tailscale 出口。";
const BAD: &str = "请检查 Tailscale 出口名称和地址。";
const FILE: &str = "无法读取 Tailscale 出口，请检查目录权限。";
const LIMIT: usize = 4;
pub const FIRST: u16 = 18341;
pub const LAST: u16 = FIRST + LIMIT as u16 - 1;
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Exit {
    pub id: String,
    pub name: String,
    pub exit: String,
    slot: u16,
}
pub fn valid(id: &str) -> bool {
    id.strip_prefix("ts-").is_some_and(|raw| {
        subscription::valid_id(raw) && !raw.bytes().any(|v| v.is_ascii_uppercase())
    })
}
fn valid_ip(addr: IpAddr) -> bool {
    match addr {
        IpAddr::V4(v) => {
            let [a, b, _, _] = v.octets();
            a == 100 && (64..=127).contains(&b) && v.octets() != [100, 100, 100, 100]
        }
        IpAddr::V6(v) => {
            v.segments()[..3] == [0xfd7a, 0x115c, 0xa1e0]
                && v.segments() != [0xfd7a, 0x115c, 0xa1e0, 0, 0, 0, 0, 0x53]
        }
    }
}
fn address(raw: &str) -> Result<String> {
    if raw == "auto:any" {
        return Ok(raw.into());
    }
    raw.parse::<IpAddr>()
        .ok()
        .filter(|a| valid_ip(*a))
        .map(|v| v.to_string())
        .ok_or("填写已获批出口的 Tailscale IP，或选择自动出口。")
}
fn safe_label(label: &str) -> bool {
    !label.trim().is_empty()
        && label == label.trim()
        && label.chars().count() <= 40
        && !label.chars().any(char::is_control)
        && !label.contains("://")
}
impl Exit {
    fn validate(&self) -> Result<()> {
        if !valid(&self.id)
            || !safe_label(&self.name)
            || self.slot >= LIMIT as u16
            || address(&self.exit)? != self.exit
        {
            return Err(BAD);
        }
        Ok(())
    }
    fn hostname(&self) -> String {
        format!("phoneproxy-{}", &self.id[3..11])
    }
    pub fn port(&self) -> u16 {
        FIRST + self.slot
    }
    fn state(&self) -> String {
        format!("{ROOT}/{}", self.id)
    }
    fn summary(&self) -> Value {
        json!({"id":self.id,"name":self.name,"udp":true,"type":"tailscale","exit":self.exit,"hostname":self.hostname()})
    }
    // This is a credential-free internal reference, never an untrusted node.
    pub fn node(&self) -> Value {
        json!({"id":self.id,"name":self.name,"type":"tailscale","exit":self.exit,"slot":self.slot})
    }
    pub fn mihomo(&self) -> Value {
        json!({"type":"tailscale","name":egress::alias(&self.id),"hostname":self.hostname(),
            "state-dir":self.state(),"exit-node":self.exit,"udp":true,"accept-routes":false,
            "ephemeral":false,"exit-node-allow-lan-access":false})
    }
    fn used(&self, c: &Config) -> bool {
        c.primary_id.as_ref() == Some(&self.id) || c.snapshots.contains_key(&self.id)
    }
}
pub fn snapshot(id: &str, n: &Value) -> Result<Exit> {
    let mut data = n.clone();
    if data["type"] != "tailscale" || data["id"] != id {
        return Err(INVALID);
    }
    data.as_object_mut().ok_or(INVALID)?.remove("type");
    let entry: Exit = serde_json::from_value(data).map_err(|_| INVALID)?;
    entry.validate()?;
    Ok(entry)
}
fn load() -> Result<Vec<Exit>> {
    let bytes = match fs::read(INDEX) {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        _ => return Err(FILE),
    };
    let list: Vec<Exit> = serde_json::from_slice(&bytes).map_err(|_| FILE)?;
    let mut slots = BTreeSet::new();
    let mut ids = BTreeSet::new();
    for e in &list {
        e.validate()?;
        if !slots.insert(e.slot) || !ids.insert(&e.id) {
            return Err(FILE);
        }
    }
    Ok(list)
}
fn save(list: &[Exit]) -> Result<()> {
    sys::private_dir(Path::new("/etc/phoneproxy"))?;
    sys::private_dir(Path::new(ROOT))?;
    sys::write(
        Path::new(INDEX),
        &serde_json::to_vec(list).map_err(|_| sys::WRITE_ERROR)?,
    )
}
fn find(id: &str) -> Result<Exit> {
    if !valid(id) {
        return Err(INVALID);
    }
    load()?.into_iter().find(|e| e.id == id).ok_or(INVALID)
}
pub fn lookup(id: &str) -> Result<Value> {
    Ok(find(id)?.node())
}
pub fn active(c: &Config) -> Vec<Exit> {
    let mut out = vec![];
    let used = egress::used_nodes(c);
    if c.mode == Mode::Tailscale {
        if let (Some(id), Some(n)) = (&c.primary_id, &c.node) {
            if let Ok(e) = snapshot(id, n) {
                out.push(e);
            }
        }
    }
    for (id, n) in &c.snapshots {
        if valid(id) && used.contains(id) && c.primary_id.as_ref() != Some(id) {
            if let Ok(e) = snapshot(id, n) {
                out.push(e);
            }
        }
    }
    out.sort_by_key(|e| e.slot);
    out
}
pub fn validate(c: &Config) -> Result<()> {
    let exits = active(c);
    if exits.windows(2).any(|w| w[0].slot == w[1].slot) {
        return Err("Tailscale 出口占用了相同的测试端口。");
    }
    Ok(())
}
pub fn require_authorized(c: &Config, old: &Config) -> Result<()> {
    if !c.enabled {
        return Ok(());
    }
    let previous = if old.enabled { active(old) } else { vec![] };
    for entry in active(c) {
        if !previous.contains(&entry)
            && (!session::has_state(&entry) || session::status(&entry, false)["needsLogin"] == true)
        {
            return Err("此 Tailscale 出口尚未授权。请先在 Tailscale 页面完成登录，再应用分流。");
        }
    }
    Ok(())
}
pub fn expire() {
    if let Ok(list) = load() {
        for entry in list {
            session::expire(&entry.id);
        }
    }
}
pub fn prepare(c: &Config) -> Result<()> {
    for e in active(c) {
        if find(&e.id)? != e {
            return Err(INVALID);
        }
        sys::private_dir(Path::new(ROOT))?;
        sys::private_dir(Path::new(&e.state()))?;
    }
    Ok(())
}
pub fn configure(c: &Config, v: &mut Value) -> Result<()> {
    for e in active(c) {
        let rule = format!("pp_tail_{}", e.slot);
        let alias = egress::alias(&e.id);
        let nodes = v["proxies"].as_array_mut().ok_or(INVALID)?;
        let node = nodes
            .iter_mut()
            .find(|n| n["name"] == alias)
            .ok_or(INVALID)?;
        *node = e.mihomo();
        // This listener only accepts loopback traffic and always tests this
        // exact outbound, independently of the user's global rules or group.
        v["sub-rules"][&rule] = json!([format!("MATCH,{alias}"), "MATCH,REJECT"]);
        v["listeners"].as_array_mut().ok_or(INVALID)?.push(json!({
            "name":rule,"type":"socks","listen":"127.0.0.1","port":e.port(),"udp":false,"rule":rule}));
    }
    Ok(())
}
pub fn entries() -> Result<Value> {
    Ok(json!(load()?.iter().map(Exit::summary).collect::<Vec<_>>()))
}
fn short_name(peer: &Value, addr: &str) -> String {
    peer["HostName"]
        .as_str()
        .filter(|s| safe_label(s))
        .unwrap_or(addr)
        .to_owned()
}
fn discovery(report: &Value) -> Value {
    let mut nodes = vec![];
    if let Some(peers) = report["Peer"].as_object() {
        for peer in peers
            .values()
            .filter(|p| p["ExitNodeOption"] == true || p["ExitNode"] == true)
        {
            let Some(ips) = peer["TailscaleIPs"].as_array() else {
                continue;
            };
            let Some(ip) = ips
                .iter()
                .filter_map(Value::as_str)
                .filter_map(|addr| addr.parse::<IpAddr>().ok())
                .filter(|v| valid_ip(*v))
                .min_by_key(|v| v.is_ipv6())
            else {
                continue;
            };
            let ip = ip.to_string();
            nodes.push(json!({"name":short_name(peer,&ip),"ip":ip,"online":peer["Online"]==true,"selected":peer["ExitNode"]==true}));
            if nodes.len() >= 128 {
                break;
            }
        }
    }
    nodes.sort_by_key(|v| {
        (
            v["online"] != true,
            v["name"].as_str().unwrap_or_default().to_lowercase(),
        )
    });
    json!({"installed":true,"connected":report["BackendState"]=="Running","peers":nodes})
}
fn discover() -> Value {
    // Whitelist fields before sending a status response to LuCI. No user,
    // peer key, private DNS suffix, AuthURL or raw status is returned.
    let mut child = match sys::command("tailscale")
        .args(["status", "--json"])
        .stdout(Stdio::piped())
        .spawn()
    {
        Ok(p) => p,
        Err(_) => return json!({"installed":false,"peers":[]}),
    };
    let pipe = child.stdout.take();
    let read = std::thread::spawn(move || {
        let mut data = vec![];
        pipe?.take(4 * 1024 * 1024).read_to_end(&mut data).ok()?;
        serde_json::from_slice::<Value>(&data).ok()
    });
    let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while matches!(child.try_wait(), Ok(None)) && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    let _ = child.kill();
    let _ = child.wait();
    discovery(&read.join().ok().flatten().unwrap_or(Value::Null))
}
pub fn inspect(raw: &str) -> Result<Value> {
    let query: Value = serde_json::from_str(raw).map_err(|_| BAD)?;
    let c = sys::load()?;
    let active = active(&c);
    let running = c.enabled && sys::text("state") == "running";
    let mut rows = vec![];
    for entry in load()? {
        let mut item = entry.summary();
        item["used"] = json!(entry.used(&c));
        item["loaded"] = json!(running && active.contains(&entry));
        item["session"] = session::status(&entry, false);
        rows.push(item);
    }
    let mut reply = json!({"ok":true,"nodes":rows,"limit":LIMIT});
    if query["discover"] == true {
        reply["system"] = discover();
    }
    Ok(reply)
}
pub fn change(raw: &str) -> Result<Value> {
    #[derive(Deserialize, Default)]
    #[serde(default, deny_unknown_fields)]
    struct Request {
        // rpcd attaches the authenticated LuCI session id to web requests.
        // Authorization is still enforced by the method's write ACL.
        #[serde(rename = "ubus_rpc_session")]
        _session: Option<String>,
        op: String,
        id: String,
        name: String,
        exit: String,
    }
    let q: Request = serde_json::from_str(raw).map_err(|_| "Tailscale 管理请求格式不正确。")?;
    if q.op == "session" {
        return Ok(session::status(&find(&q.id)?, true));
    }
    if q.op == "cancel" {
        return session::cancel(&find(&q.id)?);
    }
    let _lock = sys::lock("config.lock", false)?;
    let mut list = load()?;
    if q.op == "add" {
        let name = q.name.trim().to_string();
        let exit = address(q.exit.trim())?;
        let slot = (0..LIMIT as u16)
            .find(|s| !list.iter().any(|e| e.slot == *s))
            .ok_or("最多保存 4 个 Tailscale 出口。")?;
        if list
            .iter()
            .any(|e| e.exit == exit || e.name.to_lowercase() == name.to_lowercase())
        {
            return Err("出口名称或 Tailscale 地址已经存在。");
        }
        let e = Exit {
            id: format!("ts-{}", subscription::random_id()?),
            name,
            exit,
            slot,
        };
        e.validate()?;
        let node = e.summary();
        list.push(e);
        save(&list)?;
        return Ok(json!({"ok":true,"node":node}));
    }
    let entry = find(&q.id)?;
    let config = sys::load()?;
    match q.op.as_str() {
        "remove" => {
            let _idle = available()?;
            if entry.used(&config) {
                return Err("主节点、设备、代理组或规则正在引用此出口，请先解除引用并保存。");
            }
            // Remove only this generated, private tsnet identity. Revocation
            // at the tailnet admin console is a separate owner action.
            let state = entry.state();
            if Path::new(&state).exists() {
                fs::remove_dir_all(&state).map_err(|_| sys::WRITE_ERROR)?;
            }
            list.retain(|e| e.id != entry.id);
            save(&list)?;
            session::clear(&entry.id);
            Ok(json!({"ok":true}))
        }
        "login" | "probe" => session::launch(&entry, &q.op),
        _ => Err(BAD),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn local_exit() -> Exit {
        Exit {
            id: format!("ts-{}", "b".repeat(24)),
            name: "Home".into(),
            exit: "100.64.0.8".into(),
            slot: 0,
        }
    }
    #[test]
    fn approved_alias_is_shared_by_primary_device_rules_and_group() {
        let e = local_exit();
        let id = e.id.clone();
        let group = format!("group-{}", "a".repeat(24));
        let mut c = crate::config::tests::sample();
        c.primary_id = Some(id.clone());
        c.node = Some(e.node());
        c.mode = Mode::Tailscale;
        c.snapshots.insert(id.clone(), e.node());
        c.egress = Some(
            serde_json::from_value(json!({"assignments":{&c.macs[0]:group},
            "groups":[{"id":group,"name":"TV","strategy":"single","members":[id],"interval":120}]}))
            .unwrap(),
        );
        c.routing = Some(
            serde_json::from_value(json!({"mode":"rule","items":[
            {"kind":"GEOSITE","value":"openai","action":"proxy","target":id}]}))
            .unwrap(),
        );
        let c = c.validate().unwrap();
        let core = c.mihomo().unwrap();
        assert_eq!(core["proxies"].as_array().unwrap().len(), 1);
        let p = &core["proxies"][0];
        assert_eq!(p["name"], egress::alias(&id));
        assert_eq!(p["type"], "tailscale");
        assert_eq!(p["exit-node"], "100.64.0.8");
        assert_eq!(p["state-dir"], e.state());
        assert_eq!(p["accept-routes"], false);
        assert_eq!(p["exit-node-allow-lan-access"], false);
        assert_eq!(
            core["proxy-groups"][0]["proxies"],
            json!([egress::alias(&id)])
        );
        assert_eq!(
            core["sub-rules"]["device0"][0],
            format!("GEOSITE,openai,{}", egress::alias(&id))
        );
        assert_eq!(
            core["sub-rules"]["device0"][1],
            format!("MATCH,{}", egress::target_alias(&group))
        );
        assert_eq!(
            core["sub-rules"]["pp_tail_0"],
            json!([format!("MATCH,{}", egress::alias(&id)), "MATCH,REJECT"])
        );
        let checker = core["listeners"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["port"] == FIRST)
            .unwrap();
        assert_eq!(checker["listen"], "127.0.0.1");
        assert!(crate::rules::ports(&c).contains(&FIRST));
        assert!(!c.public().to_string().contains("state-dir"));
        assert!(!core.to_string().contains("auth-key"));
    }
    #[test]
    fn mixed_group_retains_order_and_does_not_fall_back_to_direct() {
        let e = local_exit();
        let other = "d".repeat(24);
        let group = format!("group-{}", "a".repeat(24));
        let mut c = crate::config::tests::sample();
        c.snapshots.insert(e.id.clone(), e.node());
        c.snapshots.insert(
            other.clone(),
            json!({"type":"socks5","name":"other","server":"198.51.100.2","port":1080}),
        );
        c.egress=Some(serde_json::from_value(json!({"assignments":{&c.macs[0]:group},
            "groups":[{"id":group,"name":"Family","strategy":"fallback","members":[e.id,other],"interval":60}]})).unwrap());
        let mut c = c.validate().unwrap();
        let core = c.mihomo().unwrap();
        assert_eq!(
            core["proxy-groups"][0]["proxies"],
            json!([egress::alias(&e.id), egress::alias(&other)])
        );
        assert_eq!(core["proxy-groups"][0]["type"], "fallback");
        assert_eq!(core["sub-rules"]["device0"][1], "MATCH,REJECT");
        c.egress.as_mut().unwrap().assignments.clear();
        let dormant = c.mihomo().unwrap();
        assert_eq!(dormant["proxies"].as_array().unwrap().len(), 1);
        assert!(active(&c).is_empty());
        assert!(!crate::rules::ports(&c).contains(&FIRST));
    }
    #[test]
    fn state_aliases_cannot_be_chosen_by_imported_proxies() {
        let e = local_exit();
        for key in [
            "auth-key",
            "control-url",
            "state-dir",
            "extra",
            "advertise-tags",
        ] {
            let mut n = e.node();
            n[key] = json!("untrusted value");
            assert!(snapshot(&e.id, &n).is_err());
        }
        assert!(snapshot("ts-000000000000000000000000", &e.node()).is_err());
        let raw = json!({"name":"Injected","type":"tailscale","server":"example.com","port":443,"auth-key":"bad"});
        for mode in [Mode::Subscription, Mode::Mihomo] {
            assert!(
                crate::config::clean_node(mode, crate::config::Udp::Block, raw.clone()).is_err()
            );
        }
        let mut c = crate::config::tests::sample();
        c.mode = Mode::Tailscale;
        c.primary_id = Some(e.id);
        c.node = Some(raw);
        assert!(c.validate().is_err());
    }
    #[test]
    fn scope_and_metadata_boundaries() {
        for bad in [
            "",
            "100.63.1.1",
            "100.128.0.1",
            "100.100.100.100",
            "10.1.2.3",
            "fd00::abcd",
            "1.1.1.1",
            "node.example",
            "auto:bad",
            "100.64.0.1/24",
        ] {
            assert!(address(bad).is_err());
        }
        for good in [
            "100.64.0.1",
            "100.127.255.254",
            "fd7a:115c:a1e0::1234",
            "auto:any",
        ] {
            assert!(address(good).is_ok());
        }
        assert!(!valid("ts-../../bad"));
        let report = json!({"BackendState":"Running","AuthURL":"private-url","User":{"u":"private"},"Peer":{
            "private-key":{"TailscaleIPs":["100.64.1.2"],"HostName":"Lab","ExitNodeOption":true,"Online":true,"DNSName":"private.dns"},
            "other":{"TailscaleIPs":["100.64.1.3"],"HostName":"Other"},
            "offline":{"TailscaleIPs":["100.66.1.4"],"HostName":"Spare","ExitNodeOption":true,"Online":false}
        }});
        let visible = discovery(&report);
        assert_eq!(visible["peers"].as_array().unwrap().len(), 2);
        assert_eq!(visible["peers"][0]["ip"], "100.64.1.2");
        assert!(!visible.to_string().contains("private"));
    }
}
