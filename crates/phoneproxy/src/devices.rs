//! Discover wireless stations, DHCP clients and neighbours with the native
//! OpenWrt command-line API. Names and SSIDs are data, never shell fragments.
use crate::config::valid_device;
use crate::system::output;
use phoneproxy_common::normalize_mac;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default, Serialize)]
struct Device {
    mac: String,
    ip: String,
    name: String,
    wifi: bool,
    reachable: bool,
    ssid: String,
    device: String,
}
#[derive(Default)]
struct Inventory {
    rows: BTreeMap<String, Device>,
    own: HashSet<String>,
    interfaces: BTreeMap<String, String>,
    lan: String,
}

fn field<'a>(v: &'a Value, name: &str) -> &'a str {
    v[name].as_str().unwrap_or_default()
}
fn items<'a>(v: &'a Value, name: &str) -> &'a [Value] {
    v[name].as_array().map(Vec::as_slice).unwrap_or_default()
}
fn ubus(object: &str, method: &str, data: Value) -> Value {
    let args = data.to_string();
    output("ubus", &["-t", "3", "call", object, method, &args])
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null)
}

impl Inventory {
    fn row(&mut self, raw: &str) -> Option<&mut Device> {
        let mac = normalize_mac(raw)?;
        if self.own.contains(&mac) {
            return None;
        }
        Some(self.rows.entry(mac.clone()).or_insert_with(|| Device {
            mac,
            ..Device::default()
        }))
    }
    fn lease(&mut self, mac: &str, ip: &str, name: &str) {
        if let Some(row) = self.row(mac) {
            if !ip.is_empty() && (row.ip.is_empty() || !ip.contains(':')) {
                row.ip = ip.into();
            }
            if !name.is_empty() && name != "*" {
                row.name = name.chars().take(96).collect();
            }
        }
    }
    fn station(&mut self, mac: &str, ssid: &str) {
        if let Some(row) = self.row(mac) {
            row.wifi = true;
            row.reachable = true;
            if !ssid.is_empty() {
                row.ssid = ssid.chars().take(96).collect();
            }
        }
    }
    fn neighbours(&mut self, lines: &str) {
        for line in lines.lines() {
            if line.contains("FAILED") || line.contains("INCOMPLETE") {
                continue;
            }
            let parts: Vec<_> = line.split_whitespace().collect();
            if let [ip, "dev", dev, "lladdr", mac, ..] = parts.as_slice() {
                if !self.interfaces.contains_key(*dev) {
                    continue;
                }
                self.lease(mac, ip, "");
                if let Some(row) = self.row(mac) {
                    row.device = (*dev).to_string();
                    row.reachable |= parts
                        .iter()
                        .any(|s| matches!(*s, "REACHABLE" | "PERMANENT"));
                }
            }
        }
    }
    fn discover(&mut self) {
        if let Ok(files) = fs::read_dir("/sys/class/net") {
            for f in files.flatten() {
                if let Some(mac) = fs::read_to_string(f.path().join("address"))
                    .ok()
                    .and_then(|s| normalize_mac(&s))
                {
                    self.own.insert(mac);
                }
            }
        }
        let nets = ubus("network.interface", "dump", json!({}));
        for n in items(&nets, "interface") {
            let alias = field(n, "interface");
            let dev = n["l3_device"]
                .as_str()
                .unwrap_or_else(|| field(n, "device"));
            if !valid_device(dev) || alias.starts_with("wan") || alias == "loopback" {
                continue;
            }
            if alias == "lan" {
                self.lan = dev.into();
            }
            self.interfaces.insert(dev.into(), alias.into());
        }
        if self.lan.is_empty() {
            self.lan = "br-lan".into();
        }
        if self.interfaces.is_empty() {
            self.interfaces.insert(self.lan.clone(), "lan".into());
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if let Ok(leases) = fs::read_to_string("/tmp/dhcp.leases") {
            for line in leases.lines().take(4096) {
                let parts: Vec<_> = line.split_whitespace().collect();
                if let [expiry, mac, ip, name, ..] = parts.as_slice() {
                    if expiry.parse::<u64>().is_ok_and(|t| t == 0 || t > now) {
                        self.lease(mac, ip, name);
                    }
                }
            }
        }
        let leases = ubus("luci-rpc", "getDHCPLeases", json!({}));
        for group in ["dhcp_leases", "dhcp6_leases"] {
            for l in items(&leases, group) {
                self.lease(
                    field(l, "macaddr"),
                    l["ipaddr"].as_str().unwrap_or_else(|| field(l, "ip6addr")),
                    field(l, "hostname"),
                );
            }
        }
        self.neighbours(&output("ip", &["neigh", "show"]).unwrap_or_default());
        let wifi = ubus("iwinfo", "devices", json!({}));
        for dev in items(&wifi, "devices").iter().filter_map(Value::as_str) {
            let clients = ubus("iwinfo", "assoclist", json!({"device":dev}));
            if items(&clients, "results").is_empty() {
                continue;
            }
            let info = ubus("iwinfo", "info", json!({"device":dev}));
            if !matches!(
                field(&info, "mode").to_lowercase().as_str(),
                "" | "master" | "ap"
            ) {
                continue;
            }
            for st in items(&clients, "results") {
                self.station(field(st, "mac"), field(&info, "ssid"));
            }
        }
        for name in output("ubus", &["list", "hostapd.*"])
            .unwrap_or_default()
            .lines()
            .filter(|s| s.starts_with("hostapd."))
        {
            let ap = ubus(name, "get_clients", json!({}));
            if let Some(map) = ap["clients"].as_object() {
                for (mac, st) in map {
                    if st["assoc"] == true || st["authorized"] == true {
                        self.station(mac, field(&ap, "ssid"));
                    }
                }
            }
        }
        let hints = ubus("luci-rpc", "getHostHints", json!({}));
        for (mac, device) in &mut self.rows {
            let hint = hints.get(mac).unwrap_or(&hints[mac.to_ascii_lowercase()]);
            if device.name.is_empty() {
                device.name = field(hint, "name").chars().take(96).collect();
            }
            if device.ip.is_empty() || device.ip.contains(':') {
                if let Some(ip) = items(hint, "ipaddrs").first().and_then(Value::as_str) {
                    device.ip = ip.into();
                }
            }
        }
    }
}

pub fn list() -> Value {
    let mut inv = Inventory::default();
    inv.discover();
    json!({"devices":inv.rows.into_values().collect::<Vec<_>>(),"interfaces":inv.interfaces,"lan":inv.lan})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn merges_wifi_with_neighbours_and_excludes_router() {
        let mut inv = Inventory::default();
        inv.interfaces.insert("br-lan".into(), "lan".into());
        inv.own.insert("02:11:22:33:44:99".into());
        inv.lease("02:11:22:33:44:99", "192.168.1.1", "router");
        inv.lease("02:11:22:33:44:55", "fd00::2", "phone");
        inv.station("02:11:22:33:44:55", "lab");
        inv.neighbours("192.168.1.2 dev br-lan lladdr 02:11:22:33:44:55 REACHABLE\n10.0.0.2 dev eth1 lladdr 02:11:22:33:44:66 STALE");
        assert_eq!(inv.rows.len(), 1);
        let d = &inv.rows["02:11:22:33:44:55"];
        assert!(d.wifi && d.name == "phone" && d.ip == "192.168.1.2" && d.ssid == "lab");
    }
}
