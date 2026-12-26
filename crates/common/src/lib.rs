//! Validation shared by the browser WASM and the native OpenWrt backend.
#![forbid(unsafe_code)]

use std::net::IpAddr;

pub const NODE_LIMIT: usize = 24 * 1024;

pub fn valid_host(raw: &str) -> bool {
    if raw.is_empty() || raw.len() > 253 {
        return false;
    }
    if raw.contains(':') || raw.bytes().all(|c| c.is_ascii_digit() || c == b'.') {
        return raw.parse::<IpAddr>().is_ok();
    }
    raw.strip_suffix('.')
        .unwrap_or(raw)
        .split('.')
        .all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        })
}

pub fn normalize_mac(raw: &str) -> Option<String> {
    let input = raw.trim();
    if !input.is_ascii() {
        return None;
    }
    let hex = match input.len() {
        12 => input.to_owned(),
        17 => {
            let mut parts = input.split([':', '-']);
            if !parts.clone().all(|s| s.len() == 2) {
                return None;
            }
            parts.by_ref().collect::<String>()
        }
        _ => return None,
    };
    if hex.len() != 12
        || !hex.bytes().all(|c| c.is_ascii_hexdigit())
        || u8::from_str_radix(&hex[..2], 16).ok()? & 1 != 0
        || hex == "000000000000"
    {
        return None;
    }
    Some(
        (0..12)
            .step_by(2)
            .map(|n| hex[n..n + 2].to_ascii_uppercase())
            .collect::<Vec<_>>()
            .join(":"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical_unicast_only() {
        for v in ["02-AA-BB-CC-DD-EE", "02aabbccddee", "02:aa:bb:cc:dd:ee"] {
            assert_eq!(normalize_mac(v).as_deref(), Some("02:AA:BB:CC:DD:EE"));
        }
        for v in [
            "",
            "all",
            "00:00:00:00:00:00",
            "01:00:00:00:00:01",
            "ff:ff:ff:ff:ff:ff",
            "12:3:456:78:9a:bc",
            "02:00:00:00:00:0*",
            "00000000中1",
        ] {
            assert_eq!(normalize_mac(v), None, "{v}");
        }
    }
    #[test]
    fn host_must_not_embed_a_port_or_url() {
        for v in ["example.test", "192.0.2.1", "2001:db8::1", "node-5.home."] {
            assert!(valid_host(v));
        }
        for v in [
            "",
            "http://server",
            "proxy:3128",
            "999.999.999.999",
            "localhost;echo",
            "a..b",
            "-x",
        ] {
            assert!(!valid_host(v));
        }
    }
}
