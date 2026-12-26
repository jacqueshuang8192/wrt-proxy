//! Common subscription formats. Unknown transports are skipped, never silently
//! downgraded. No global options in a subscription can override the router.
use super::{decode, parse_link, port};
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE},
    Engine,
};
use phoneproxy_common::{valid_host, NODE_LIMIT};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn unbase(raw: &str) -> Option<String> {
    let mut s = raw.split_ascii_whitespace().collect::<String>();
    while !s.len().is_multiple_of(4) {
        s.push('=');
    }
    let bytes = STANDARD.decode(&s).or_else(|_| URL_SAFE.decode(&s)).ok()?;
    String::from_utf8(bytes).ok()
}

fn authority(raw: &str) -> Option<(&str, u16)> {
    let (host, num) = raw.rsplit_once(':')?;
    let host = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    valid_host(host).then_some((host, port(num)?))
}

fn transport(v: &mut Value, net: &str, host: &str, path: &str, service: &str) -> Option<()> {
    match net {
        "" | "tcp" | "raw" => {}
        "ws" => {
            v["network"] = json!("ws");
            v["ws-opts"] = json!({"path":if path.is_empty(){"/"}else{path}});
            if !host.is_empty() {
                v["ws-opts"]["headers"] = json!({"Host":host});
            }
        }
        "grpc" => {
            v["network"] = json!("grpc");
            v["grpc-opts"] =
                json!({"grpc-service-name": if service.is_empty() {path}else{service}});
        }
        "httpupgrade" => {
            v["network"] = json!("ws");
            v["ws-opts"] = json!({"path":path,"headers":{"Host":host},"v2ray-http-upgrade":true});
        }
        _ => return None,
    }
    Some(())
}

fn vmess(data: &str) -> Option<Value> {
    let obj: Value = serde_json::from_str(&unbase(data)?).ok()?;
    let get = |k: &str| obj[k].as_str().unwrap_or("");
    let p = obj["port"]
        .as_u64()
        .and_then(|n| u16::try_from(n).ok())
        .or_else(|| port(get("port")))?;
    if !valid_host(get("add")) || p == 0 || get("id").is_empty() {
        return None;
    }
    let mut v = json!({"type":"vmess","server":get("add"),"port":p,"uuid":get("id"),
        "name":get("ps"),"udp":true,"cipher":if get("scy").is_empty(){"auto"}else{get("scy")},
        "alterId":obj["aid"].as_u64().or_else(||get("aid").parse().ok()).unwrap_or(0)});
    transport(
        &mut v,
        get("net"),
        get("host"),
        get("path"),
        get("serviceName"),
    )?;
    if get("tls") == "tls" {
        v["tls"] = json!(true);
        let name = if !get("sni").is_empty() {
            get("sni")
        } else {
            get("host")
        };
        if !name.is_empty() {
            v["servername"] = json!(name);
        }
        if !get("fp").is_empty() {
            v["client-fingerprint"] = json!(get("fp"));
        }
    }
    Some(v)
}

fn link(line: &str) -> Option<Value> {
    if line.len() > NODE_LIMIT {
        return None;
    }
    let (rest, label) = line.split_once('#').unwrap_or((line, ""));
    let (scheme, rest) = rest.split_once("://")?;
    let (body, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut params = BTreeMap::new();
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            params.insert(k, decode(v).ok()?);
        }
    }
    let q = |k: &str| params.get(k).map(String::as_str).unwrap_or("");
    let (kind, body) = match scheme {
        "hy2" => ("hysteria2", body),
        _ => (scheme, body),
    };
    let mut v = match kind {
        "vmess" => vmess(body)?,
        "socks5" | "socks5h" | "http" | "https" => parse_link(line.split('#').next()?).ok()?,
        "ss" => {
            if !q("plugin").is_empty() {
                return None;
            }
            let plain = if body.contains('@') {
                body.to_owned()
            } else {
                unbase(body)?
            };
            let (cred, server) = plain.rsplit_once('@')?;
            let (host, p) = authority(server.trim_end_matches('/'))?;
            let cred = decode(cred).ok()?;
            let cred = if cred.contains(':') {
                cred
            } else {
                unbase(&cred)?
            };
            let (cipher, pass) = cred.split_once(':')?;
            json!({"type":"ss","server":host,"port":p,"cipher":cipher,"password":pass,"udp":true})
        }
        "vless" | "trojan" | "hysteria2" | "anytls" => {
            let (user, addr) = body.rsplit_once('@')?;
            let user = decode(user).ok()?;
            if user.is_empty() {
                return None;
            }
            let (host, p) = authority(addr.trim_end_matches('/'))?;
            let mut node = json!({"type":kind,"server":host,"port":p,"udp":true});
            if kind == "vless" {
                node["uuid"] = json!(user);
                if !matches!(q("encryption"), "" | "none") {
                    return None;
                }
                if !q("flow").is_empty() {
                    node["flow"] = json!(q("flow"));
                }
                match q("security") {
                    "tls" => node["tls"] = json!(true),
                    "reality" => {
                        if q("pbk").is_empty() {
                            return None;
                        }
                        node["tls"] = json!(true);
                        node["reality-opts"] = json!({"public-key":q("pbk"),"short-id":q("sid")});
                        node["client-fingerprint"] = json!("chrome");
                    }
                    "" | "none" => {}
                    _ => return None,
                }
            } else {
                node["password"] = json!(user);
                if kind == "hysteria2" && !q("obfs").is_empty() {
                    node["obfs"] = json!(q("obfs"));
                    node["obfs-password"] = json!(q("obfs-password"));
                }
            }
            if !q("sni").is_empty() {
                node[if kind == "vless" { "servername" } else { "sni" }] = json!(q("sni"));
            }
            if !q("fp").is_empty() {
                node["client-fingerprint"] = json!(q("fp"));
            }
            if !q("alpn").is_empty() {
                node["alpn"] = json!(q("alpn").split(',').collect::<Vec<_>>());
            }
            if matches!(kind, "vless" | "trojan") {
                transport(&mut node, q("type"), q("host"), q("path"), q("serviceName"))?;
            }
            node
        }
        _ => return None,
    };
    let name = decode(label).ok()?;
    if !name.is_empty() {
        v["name"] = json!(name);
    }
    if v["name"].as_str().is_none_or(|s| s.is_empty()) {
        v["name"] = json!(format!(
            "{} · {}:{}",
            kind,
            v["server"].as_str()?,
            v["port"]
        ));
    }
    Some(v)
}

pub fn list(text: &str) -> Option<Vec<Value>> {
    let input = text.trim_start_matches('\u{feff}').trim();
    let decoded;
    let list = if !input.contains(':') {
        decoded = unbase(input)?;
        decoded.trim()
    } else {
        input
    };
    let mut lines = list
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'));
    if !lines
        .clone()
        .next()?
        .split_once("://")?
        .0
        .bytes()
        .all(|c| c.is_ascii_alphanumeric())
    {
        return None;
    }
    Some(lines.by_ref().filter_map(link).take(2048).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reality_and_uri() {
        let plain="vless://123@edge.example:443?security=reality&type=tcp&flow=xtls-rprx-vision&pbk=test&sid=ac&sni=site.test&fp=chrome#%E6%B5%8B%E8%AF%95\ntrojan://demo@edge.example:443?type=ws&path=%2Ftest#WS";
        for s in [
            plain.to_string(),
            STANDARD.encode(plain),
            URL_SAFE.encode(plain),
        ] {
            let nodes = list(&s).unwrap();
            assert_eq!(nodes.len(), 2);
            assert_eq!(nodes[0]["name"], "测试");
            assert_eq!(nodes[0]["reality-opts"]["short-id"], "ac");
            assert_eq!(nodes[0]["flow"], "xtls-rprx-vision");
            assert_eq!(nodes[1]["ws-opts"]["path"], "/test");
        }
    }
    #[test]
    fn parse_legacy_and_modern() {
        let ss = format!(
            "ss://{}@demo.test:1080#One",
            STANDARD.encode("aes-128-gcm:fixture")
        );
        assert_eq!(link(&ss).unwrap()["cipher"], "aes-128-gcm");
        let m=STANDARD.encode(r#"{"add":"edge.test","port":"443","id":"test","ps":"Mock","net":"grpc","tls":"tls","path":"service"}"#);
        assert_eq!(
            link(&format!("vmess://{m}")).unwrap()["grpc-opts"]["grpc-service-name"],
            "service"
        );
        assert!(link("vless://user@host:443?security=reality").is_none());
        assert!(link("vless://user@host:443?type=unsupported").is_none());
        assert!(link("https://sub.example/real-subscription?token=x").is_none());
    }
}
