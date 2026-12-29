//! Keep the on-disk schema and the LuCI RPC contract compatible with 1.1.x.
use phoneproxy_common::{normalize_mac, valid_host, NODE_LIMIT};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub type Result<T> = std::result::Result<T, &'static str>;

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Tailscale,
    Subscription,
    Mihomo,
    Socks5,
    Http,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Udp {
    Block,
    Proxy,
    Direct,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Dns {
    Router,
    Proxy,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Config {
    pub enabled: bool,
    pub device: String,
    pub macs: Vec<String>,
    #[serde(default)]
    pub profiles: Option<crate::profiles::Profiles>,
    pub mode: Mode,
    pub udp: Udp,
    pub dns: Dns,
    #[serde(default)]
    pub protect: bool,
    pub revision: u64,
    #[serde(default)]
    pub routing: Option<crate::policy::Routing>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<Value>,
    #[serde(default, rename = "keepPassword", skip_serializing)]
    pub keep_password: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subscription: Option<crate::subscription::Source>,
    #[serde(default, skip_serializing)]
    pub selection: Option<crate::subscription::Selection>,
    #[serde(default)]
    pub egress: Option<crate::egress::Plan>,
    #[serde(default, rename = "primaryId", skip_serializing_if = "Option::is_none")]
    pub primary_id: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub snapshots: std::collections::BTreeMap<String, Value>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            device: "br-lan".into(),
            macs: Vec::new(),
            profiles: Some(Default::default()),
            mode: Mode::Mihomo,
            udp: Udp::Block,
            dns: Dns::Router,
            protect: false,
            revision: 0,
            routing: Some(crate::policy::Routing::default()),
            node: None,
            keep_password: false,
            subscription: None,
            selection: None,
            egress: Some(Default::default()),
            primary_id: None,
            snapshots: Default::default(),
        }
    }
}

pub fn valid_device(dev: &str) -> bool {
    let base = dev.trim_end_matches(|c: char| c.is_ascii_digit());
    (1..=15).contains(&dev.len())
        && dev != "lo"
        && !matches!(base, "wan" | "pppoe-wan")
        && dev.bytes().enumerate().all(|(i, b)| {
            b.is_ascii_alphanumeric() || b == b'_' || i != 0 && matches!(b, b'.' | b'-')
        })
}

fn string(s: &Value, max: usize) -> Option<&str> {
    s.as_str()
        .filter(|s| s.len() <= max && !s.chars().any(char::is_control))
}

fn credential<'a>(v: &'a Value, key: &str, limit: usize) -> Result<&'a str> {
    match v.get(key) {
        Some(value) => string(value, limit).ok_or("请检查用户名和密码的格式与长度。"),
        None => Ok(""),
    }
}

pub(crate) fn clean_node(mode: Mode, udp: Udp, mut v: Value) -> Result<Value> {
    if !v.is_object() || serde_json::to_vec(&v).map_or(true, |b| b.len() > NODE_LIMIT) {
        return Err("请填写代理或选择小于 24 KiB 的节点。");
    }
    if !v["server"].as_str().is_some_and(valid_host) {
        return Err("代理服务器应为主机名或 IP 地址，不含协议和端口。");
    }
    if !matches!(v["port"].as_u64(), Some(1..=65535)) {
        return Err("代理端口范围是 1 到 65535。");
    }
    if matches!(mode, Mode::Mihomo | Mode::Subscription) {
        if string(&v["name"], 240).is_none_or(|s| s.trim().is_empty()) {
            return Err("节点缺少有效名称。");
        }
        if !matches!(
            v["type"].as_str(),
            Some(
                "ss" | "ssr"
                    | "vmess"
                    | "vless"
                    | "trojan"
                    | "socks5"
                    | "http"
                    | "snell"
                    | "hysteria"
                    | "hysteria2"
                    | "tuic"
                    | "wireguard"
                    | "anytls"
                    | "mieru"
                    | "ssh"
                    | "sudoku"
                    | "naive"
            )
        ) {
            return Err("请使用带 server 和 port 的独立 Mihomo 出站节点。");
        }
        for key in [
            "dialer-proxy",
            "interface-name",
            "routing-mark",
            "private-key-path",
            "certificate",
            "ca",
            "ca-str",
            "client-cert",
            "client-key",
            "iptables",
            "listeners",
            "tun",
            "external-controller",
        ] {
            if v.get(key).is_some() {
                return Err("请移除链式代理、路由覆盖、入站或外部证书文件设置。");
            }
        }
    } else {
        let mut out = json!({"name":if mode==Mode::Http {"HTTP"} else {"SOCKS5"},
            "type":mode,"server":v["server"],"port":v["port"]});
        let user = credential(&v, "username", 255)?;
        let pass = credential(&v, "password", 1024)?;
        if !pass.is_empty() && user.is_empty() {
            return Err("使用密码时必须同时填写用户名。");
        }
        if !user.is_empty() {
            out["username"] = json!(user);
            out["password"] = json!(pass);
        }
        if v["tls"] == true {
            out["tls"] = json!(true);
        }
        if mode == Mode::Socks5 {
            out["udp"] = json!(udp == Udp::Proxy);
        }
        v = out;
    }
    if udp == Udp::Proxy
        && (matches!(v["type"].as_str(), Some("http" | "ssh")) || v["udp"] == false)
    {
        return Err("该节点不支持 UDP 转发，请选择阻止或直连 UDP。");
    }
    Ok(v)
}

impl Config {
    /// Always revalidate persisted values before writing any nft expression.
    pub fn validate(mut self) -> Result<Self> {
        self.routing.get_or_insert_default().validate()?;
        if !valid_device(&self.device) {
            return Err("请选择手机接入的 LAN 设备，例如 br-lan。");
        }
        if self.macs.len() > 32 {
            return Err("设备列表不正确，最多可选择 32 台。");
        }
        let mut unique = Vec::new();
        for raw in self.macs {
            let mac = normalize_mac(&raw).ok_or("请填写有效的单播 MAC 地址。")?;
            if !unique.contains(&mac) {
                unique.push(mac);
            }
        }
        self.macs = unique;
        self.validate_profiles()?;
        if self.enabled && self.macs.is_empty() {
            return Err("至少选择一台设备后才能启用。");
        }
        if self.protect && self.udp == Udp::Direct {
            return Err("启用断线保护时不能允许 UDP 直连。");
        }
        if self.mode == Mode::Tailscale {
            let id = self
                .primary_id
                .as_deref()
                .ok_or("请选择一个 Tailscale 主出口。")?;
            let n = self.node.as_ref().ok_or("缺少 Tailscale 出口。")?;
            crate::tailnet::snapshot(id, n)?;
        } else if let Some(n) = self.node.take() {
            self.node = Some(clean_node(self.mode, self.main_udp(), n)?);
        } else if self.enabled {
            return Err("请填写代理或选择一个 Mihomo 节点。");
        }
        crate::egress::validate(&mut self)?;
        crate::tailnet::validate(&self)?;
        self.keep_password = false;
        Ok(self)
    }

    pub fn next(mut self, old: &Self) -> Result<Self> {
        if self.revision != old.revision {
            return Err("设置已更新，请刷新页面后再保存。");
        }
        self.revision = self.revision.checked_add(1).ok_or("配置版本号无效。")?;
        // Old browser tabs don't submit this field. Keep the saved policy.
        if self.routing.is_none() {
            self.routing.clone_from(&old.routing);
        }
        if self.profiles.is_none() {
            self.profiles.clone_from(&old.profiles);
        }
        crate::subscription::resolve(&mut self, old)?;
        if self.node.is_none() && self.mode == old.mode {
            self.node.clone_from(&old.node);
        }
        if self.keep_password {
            let fail = "目标或账号有变更，请重新输入密码。";
            let (Some(n), Some(prev)) = (self.node.as_mut(), old.node.as_ref()) else {
                return Err(fail);
            };
            if matches!(
                self.mode,
                Mode::Mihomo | Mode::Subscription | Mode::Tailscale
            ) || self.mode != old.mode
                || !n.is_object()
                || ["server", "port", "username"]
                    .iter()
                    .any(|k| n[*k] != prev[*k])
                || (n["tls"] == true) != (prev["tls"] == true)
                || prev["password"].as_str().unwrap_or_default().is_empty()
            {
                return Err(fail);
            }
            n["password"] = prev["password"].clone();
        }
        crate::egress::hydrate(&mut self, old)?;
        self.validate()
    }

    pub fn public(&self) -> Value {
        let mut result = json!(self);
        result.as_object_mut().unwrap().remove("snapshots");
        result["savedNodes"]=json!(self.snapshots.iter().map(|(id,n)|json!({"id":id,"name":n["name"],"type":n["type"],"udp":n["udp"]!=false&&!matches!(n["type"].as_str(),Some("http"|"ssh"))})).collect::<Vec<_>>());
        if let Some(sub) = &self.subscription {
            result["subscription"] = sub.public();
        }
        if let Some(n) = &self.node {
            let mut visible = json!({"name":n["name"],"type":n["type"]});
            if matches!(
                self.mode,
                Mode::Mihomo | Mode::Subscription | Mode::Tailscale
            ) {
                if n["udp"] == false {
                    visible["udp"] = json!(false);
                }
            } else {
                visible["server"] = n["server"].clone();
                visible["port"] = n["port"].clone();
                visible["username"] = json!(n["username"].as_str().unwrap_or_default());
                visible["hasPassword"] =
                    json!(n["password"].as_str().is_some_and(|p| !p.is_empty()));
                visible["tls"] = json!(n["tls"] == true);
            }
            result["node"] = visible;
        }
        result
    }

    pub fn mihomo(&self) -> Result<Value> {
        let mut out = self
            .node
            .clone()
            .filter(Value::is_object)
            .ok_or("节点缺失。")?;
        out["name"] = json!("PhoneProxy");
        if self.main_udp() == Udp::Proxy && out["udp"].is_null() {
            out["udp"] = json!(true);
        }
        let mut v = json!({
            "external-controller-unix":crate::activity::CONTROL,
            "listeners":[{"name":"phoneproxy-local","type":"socks","listen":"127.0.0.1","port":crate::rules::SOCKS,"udp":false}],"allow-lan":true,"bind-address":"*","log-level":"error",
            "find-process-mode":"off","ipv6":true,"mode":"rule","profile":{"store-selected":false},
            "proxies":[out]
        });
        if self.any_udp() {
            v["tproxy-port"] = json!(17942);
        }
        if self.any_dns() {
            v["dns"] = json!({
                "enable":true, "listen":":17953","ipv6":true,"enhanced-mode":"redir-host",
                "respect-rules":true,"proxy-server-nameserver":["system"],
                "nameserver":["https://1.1.1.1/dns-query"],
                "nameserver-policy":{"+.lan":"system","+.home.arpa":"system","+.local":"system"}
            });
        }
        self.features().configure(&mut v);
        v["rules"] = json!(self
            .routing
            .clone()
            .unwrap_or_default()
            .compile_rules("PhoneProxy"));
        crate::egress::configure(self, &mut v);
        crate::tailnet::configure(self, &mut v)?;
        v["log-level"] = json!("info");
        Ok(v)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    pub fn sample() -> Config {
        Config {
            enabled: true,
            macs: vec!["02:11:22:33:44:55".into()],
            mode: Mode::Socks5,
            node: Some(
                json!({"server":"192.0.2.1","port":1080,"username":"demo","password":"demo-data",
                "routing-mark":22,"tun":{"enable":true}}),
            ),
            ..Default::default()
        }
    }
    #[test]
    fn manual_only_allows_proxy_fields() {
        let c = sample().validate().unwrap();
        assert!(c.mihomo().unwrap()["proxies"][0]
            .get("routing-mark")
            .is_none());
        assert!(!c.public().to_string().contains("demo-data"));
        assert_eq!(c.public()["node"]["hasPassword"], true);
    }
    #[test]
    fn secret_and_revision_guards() {
        let c = sample().validate().unwrap();
        let mut change: Config = serde_json::from_value(c.public()).unwrap();
        change.keep_password = true;
        let next = change.clone().next(&c).unwrap();
        assert_eq!(next.node.as_ref().unwrap()["password"], "demo-data");
        assert!(change.clone().next(&next).is_err());
        change.node.as_mut().unwrap()["port"] = json!(3128);
        assert!(change.next(&c).is_err());
    }
    #[test]
    fn no_empty_wildcard_or_wan() {
        for d in [
            "lo",
            "wan6",
            "pppoe-wan",
            "br-lan\\n",
            "br-lan\"",
            "*",
            "a/b",
        ] {
            assert!(!valid_device(d));
        }
        let mut c = sample();
        c.macs.clear();
        assert!(c.validate().is_err());
        let mut c = sample();
        c.macs.push("ff:ff:ff:ff:ff:ff".into());
        assert!(c.validate().is_err());
    }
    #[test]
    fn no_udp_through_http() {
        let mut c = sample();
        c.udp = Udp::Proxy;
        c.mode = Mode::Http;
        assert!(c.validate().is_err());
        let mut c = sample();
        c.udp = Udp::Direct;
        c.protect = true;
        assert!(c.validate().is_err());
    }
    #[test]
    fn old_config_roundtrip() {
        let c: Config = serde_json::from_value(
            json!({"enabled":true,"device":"br-lan","macs":["02:11:22:33:44:55"],
            "mode":"mihomo","udp":"proxy","dns":"proxy","revision":9,"node":{"type":"socks5",
            "name":"实验室出口","server":"example.invalid","port":1080,"password":"never-shown"}}),
        )
        .unwrap();
        let c = c.validate().unwrap();
        assert_eq!(c.revision, 9);
        assert!(!c.public().to_string().contains("never-shown"));
        let v = c.mihomo().unwrap();
        assert_eq!(v["tproxy-port"], 17942);
        assert_eq!(v["dns"]["respect-rules"], true);
        assert!(v["proxies"][0]["udp"] == true);
    }
}
