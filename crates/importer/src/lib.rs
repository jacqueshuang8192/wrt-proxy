//! Offline LuCI import logic. The WASM module has no networking or filesystem imports.
mod links;
use percent_encoding::percent_decode_str;
use phoneproxy_common::{normalize_mac, valid_host, NODE_LIMIT};
use serde_json::{json, Value};
use std::net::Ipv6Addr;

const INPUT_LIMIT: usize = 2 * 1024 * 1024;
const BAD_YAML: &str = "无法解析配置，请检查 YAML 缩进、重复项、锚点及文件大小。";
const BAD_LINK: &str = "请检查服务器、端口和账号，密码中的特殊字符可使用 URL 编码。";
type Result<T> = std::result::Result<T, &'static str>;

fn port(value: &str) -> Option<u16> {
    if value.is_empty() || value.len() > 5 || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse::<u16>().ok().filter(|p| *p != 0)
}

fn parse_nodes(source: &str) -> Result<Value> {
    if source.trim().is_empty() {
        return Err("请粘贴配置或选择 YAML 文件。");
    }
    if source.len() > INPUT_LIMIT {
        return Err("配置超过 2 MiB，请只粘贴节点部分。");
    }
    if let Some(list) = links::list(source) {
        if list.is_empty() {
            return Err("未找到支持的节点链接。可尝试使用 Clash Meta 格式订阅。");
        }
        return Ok(Value::Array(list));
    }
    let mut budget = serde_saphyr::budget::Budget::default();
    budget.max_depth = 48;
    budget.max_events = 300_000;
    budget.max_nodes = 150_000;
    budget.max_total_scalar_bytes = 8 * 1024 * 1024;
    budget.max_aliases = 1024;
    budget.max_documents = 1;
    let options = serde_saphyr::options! {
        budget: Some(budget),
        leading_zero_numbers_as_strings:true,
        allow_numeric_underscores:false,
    };
    // Parser errors can contain source snippets. Never expose them to the UI.
    let mut doc: Value =
        serde_saphyr::from_str_with_options(source, options).map_err(|_| BAD_YAML)?;
    let mut candidates = Vec::new();
    if let Some(a) = doc.as_array_mut() {
        candidates.append(a);
    } else if let Some(a) = doc.get_mut("proxies").and_then(Value::as_array_mut) {
        candidates.append(a);
    } else if doc.get("type").is_some() && doc.get("server").is_some() {
        candidates.push(doc.take());
    }
    if let Some(providers) = doc
        .get_mut("proxy-providers")
        .and_then(Value::as_object_mut)
    {
        for provider in providers.values_mut() {
            if let Some(a) = provider.get_mut("payload").and_then(Value::as_array_mut) {
                candidates.append(a);
            }
        }
    }
    let mut nodes = Vec::new();
    for mut n in candidates {
        let Some(host) = n["server"].as_str().filter(|s| valid_host(s)) else {
            continue;
        };
        let label = n["name"]
            .as_str()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or(host)
            .to_owned();
        let Some(protocol) = n["type"].as_str().map(str::to_ascii_lowercase) else {
            continue;
        };
        let number = match &n["port"] {
            Value::String(s) => port(s),
            Value::Number(p) => port(&p.to_string()),
            _ => None,
        };
        let Some(p) = number else { continue };
        n["name"] = json!(label);
        n["type"] = json!(protocol);
        n["port"] = json!(p);
        for k in ["username", "password", "uuid"] {
            if let Some(Value::Number(value)) = n.get(k) {
                if !value.is_i64() && !value.is_u64() {
                    return Err("请给数字形式的账号或密码加引号后再导入。");
                }
                n[k] = Value::String(value.to_string());
            }
        }
        if serde_json::to_vec(&n).is_ok_and(|s| s.len() <= NODE_LIMIT) {
            nodes.push(n);
        }
    }
    if nodes.is_empty() {
        return Err("没有找到可用节点。请提供含 server 和 port 的节点或 proxies 列表。远程订阅引用需先展开。");
    }
    Ok(Value::Array(nodes))
}

fn decode(raw: &str) -> Result<String> {
    let b = raw.as_bytes();
    for (i, &c) in b.iter().enumerate() {
        if c == b'%'
            && (!b.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
                || !b.get(i + 2).is_some_and(u8::is_ascii_hexdigit))
        {
            return Err(BAD_LINK);
        }
    }
    let out = percent_decode_str(raw)
        .decode_utf8()
        .map_err(|_| BAD_LINK)?;
    if out.chars().any(char::is_control) {
        return Err(BAD_LINK);
    }
    Ok(out.into_owned())
}

fn parse_link(raw: &str) -> Result<Value> {
    let (scheme, remaining) = raw.trim().split_once("://").ok_or(BAD_LINK)?;
    let (protocol, tls, default_port) = match scheme.to_ascii_lowercase().as_str() {
        "socks5" | "socks5h" => ("socks5", false, 1080),
        "http" => ("http", false, 80),
        "https" => ("http", true, 443),
        _ => return Err("请使用 socks5://、http:// 或 https:// 代理地址。"),
    };
    let remaining = remaining.strip_suffix('/').unwrap_or(remaining);
    if remaining.contains(['/', '?', '#']) || remaining.chars().any(char::is_whitespace) {
        return Err(BAD_LINK);
    }
    let (auth, addr) = remaining.rsplit_once('@').unwrap_or(("", remaining));
    let (username, password) = auth.split_once(':').unwrap_or((auth, ""));
    let (server, port) = if let Some(literal) = addr.strip_prefix('[') {
        let (ip, suffix) = literal.split_once(']').ok_or(BAD_LINK)?;
        if ip.parse::<Ipv6Addr>().is_err() {
            return Err(BAD_LINK);
        }
        (
            ip,
            if suffix.is_empty() {
                default_port
            } else {
                port(suffix.strip_prefix(':').ok_or(BAD_LINK)?).ok_or(BAD_LINK)?
            },
        )
    } else if let Some((host, n)) = addr.split_once(':') {
        (host, port(n).ok_or(BAD_LINK)?)
    } else {
        (addr, default_port)
    };
    if !valid_host(server) {
        return Err(BAD_LINK);
    }
    Ok(
        json!({"type":protocol, "server":server, "port":port, "tls":tls, "username":decode(username)?, "password":decode(password)?}),
    )
}

pub fn parse(kind: u32, source: &str) -> Result<Value> {
    match kind {
        0 => parse_nodes(source),
        1 => parse_link(source),
        2 => normalize_mac(source)
            .map(Value::String)
            .ok_or("请输入有效的手机 MAC 地址，例如 02:11:22:33:44:55。"),
        _ => Err("不支持的导入格式。"),
    }
}

// An instance belongs to one import. JS supplies only the byte count and
// writes to storage allocated here. No incoming pointers are dereferenced.
#[cfg(target_arch = "wasm32")]
mod wasm {
    use super::*;
    use std::cell::RefCell;
    thread_local! {
        static BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }

    #[no_mangle]
    pub extern "C" fn reserve(len: usize) -> *mut u8 {
        if len > INPUT_LIMIT {
            return std::ptr::null_mut();
        }
        BUF.with_borrow_mut(|b| {
            b.resize(len, 0);
            b.as_mut_ptr()
        })
    }
    #[no_mangle]
    pub extern "C" fn convert(kind: u32) -> usize {
        BUF.with_borrow_mut(|b| {
            let mut result = match std::str::from_utf8(b)
                .map_err(|_| BAD_YAML)
                .and_then(|s| parse(kind, s))
            {
                Ok(v) => serde_json::to_vec(&v).unwrap_or_default(),
                Err(msg) => json!({"error":msg}).to_string().into_bytes(),
            };
            b.fill(0);
            std::mem::swap(b, &mut result);
            b.len()
        })
    }
    #[no_mangle]
    pub extern "C" fn output() -> *const u8 {
        BUF.with_borrow(|b| b.as_ptr())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn merges_outbound_only() {
        let data = r#"
mode: global
tun: {enable: true}
external-controller: "0.0.0.0:9000"
defaults: &d {type: socks5, server: 192.0.2.1, port: "1080", udp: true}
proxies:
  - {<<: *d, name: 手机节点, password: "00123"}
  - {name: 第二个, type: http, server: example.test, port: 3128}
rules: [MATCH,DIRECT]"#;
        let ns = parse(0, data).unwrap();
        assert_eq!(
            ns[0],
            json!({"type":"socks5","server":"192.0.2.1","port":1080,"udp":true,"name":"手机节点","password":"00123"})
        );
        assert_eq!(ns[1]["type"], "http");
        assert!(!ns.to_string().contains("global"));
    }
    #[test]
    fn single_list_and_provider() {
        let node = json!({"name":"test","type":"http","server":"2001:db8::1","port":8080});
        for v in [
            node.clone(),
            json!([node]),
            json!({"proxy-providers":{"lab":{"payload":[node]}}}),
        ] {
            assert_eq!(parse(0, &v.to_string()).unwrap(), json!([node]));
        }
    }
    #[test]
    fn bad_data_is_redacted() {
        for raw in [
            "",
            "proxies: [broken:SECRET",
            "proxies: []\nproxies: []",
            "proxy-providers: {remote: {type: http, url: 'https://test.invalid/SECRET'}}",
            "{type: http, port: 65536, server: x}",
        ] {
            assert!(!parse(0, raw).unwrap_err().contains("SECRET"));
        }
        assert!(parse(0, &"x".repeat(INPUT_LIMIT + 1)).is_err());
    }
    #[test]
    fn urls() {
        let result = parse(1, "socks5://demo:p%40ss%3Aword@[2001:db8::1]:1081").unwrap();
        assert_eq!(
            result,
            json!({"type":"socks5","server":"2001:db8::1","port":1081,"username":"demo","password":"p@ss:word","tls":false})
        );
        assert_eq!(parse(1, "https://example.test:80/").unwrap()["port"], 80);
        assert_eq!(parse(1, "https://example.test/").unwrap()["tls"], true);
        for bad in [
            "http://foo:0",
            "http://x:65536",
            "https://foo/sub?token=xxx",
            "ftp://x",
            "socks5://[::x]",
            "http://foo:%2@proxy",
        ] {
            assert!(parse(1, bad).is_err());
        }
    }
}
