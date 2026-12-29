//! Both rpcd's exec plugin and the procd supervisor use this executable.
mod activity;
mod bench;
mod config;
mod devices;
mod diagnosis;
mod dynamic;
mod egress;
mod engine;
mod policy;
mod ports;
mod preview;
mod profiles;
mod relay;
mod rules;
mod subscription;
mod system;
mod tailnet;
mod traffic;

use config::Config;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{env, path::Path, process::ExitCode};

#[derive(Deserialize)]
struct SaveRequest {
    config: String,
}

fn parse_save(raw: &str, old: &Config) -> config::Result<Config> {
    const ERR: &str = "配置不是有效的 JSON 或超过 128 KiB。";
    let req: SaveRequest = serde_json::from_str(raw).map_err(|_| ERR)?;
    if req.config.len() > 131072 {
        return Err(ERR);
    }
    let next = serde_json::from_str::<Config>(&req.config)
        .map_err(|_| ERR)?
        .next(old)?;
    tailnet::require_authorized(&next, old)?;
    dynamic::check_drafts(&next, old)?;
    Ok(next)
}

fn save(old: &Config, next: &Config) -> Result<Value, String> {
    let mut current = old.clone();
    current.revision = next.revision;
    if serde_json::to_value(&current).ok() == serde_json::to_value(next).ok()
        && (!next.enabled || engine::status()["state"] == "running")
    {
        return Ok(
            json!({"ok":true,"config":old.public(),"status":engine::status(),"applied":"unchanged"}),
        );
    }
    let _idle = if next.enabled {
        Some(tailnet::available()?)
    } else {
        None
    };
    if next.enabled {
        if let Err(msg) = engine::preflight(next) {
            if !old.enabled {
                system::remove("mihomo");
            }
            return Err(msg.into());
        }
    }
    system::store(next)?;
    if engine::same_topology(old, next) && engine::reload(next).is_ok() {
        return Ok(
            json!({"ok":true,"config":next.public(),"status":engine::status(),"applied":"hot"}),
        );
    }
    if let Err(error) = engine::activate(next) {
        system::store(old)?;
        let tail = if engine::activate(old).is_ok() {
            "已恢复原设置。"
        } else {
            "恢复原设置失败，请检查服务状态。"
        };
        return Err(format!("{error} {tail}"));
    }
    Ok(json!({"ok":true,"config":next.public(),"status":engine::status(),"applied":"restart"}))
}

fn rpc(method: &str) -> Result<Value, String> {
    match method {
        "tailscale" => Ok(tailnet::inspect(&system::read_request()?)?),
        "tailop" => Ok(tailnet::change(&system::read_request()?)?),
        "candidates" => Ok(dynamic::preview(&system::read_request()?)?),
        "sync" => Ok(dynamic::sync()?),
        "diagnose" => Ok(diagnosis::run(&system::read_request()?)?),
        "traffic" => Ok(traffic::read()),
        "activity" => Ok(activity::read(false)),
        "clear" => Ok(activity::read(true)),
        "probe" => Ok(activity::probe(&system::load()?, &system::read_request()?)?),
        "nodes" => Ok(subscription::nodes(&system::read_request()?)?),
        "manage" => Ok(subscription::manage(&system::read_request()?)?),
        "benchmark" => Ok(bench::run(&system::read_request()?)?),
        "match" => Ok(preview::run(&system::read_request()?)?),
        "subscribe" => Ok(subscription::pull(&system::read_request()?)?),
        "devices" => Ok(devices::list()),
        "status" => Ok(engine::status()),
        "get" => Ok(
            json!({"config":system::load()?.public(),"status":engine::status(),"geo":policy::catalog(),"tailscale":tailnet::entries().unwrap_or_else(|_|json!([])),"feeds":subscription::summaries().unwrap_or_else(|_|json!([]))}),
        ),
        "save" | "disable" => {
            let _lock = system::lock("config.lock", false)?;
            let old = system::load()?;
            let next = if method == "save" {
                parse_save(&system::read_request()?, &old)?
            } else {
                let mut c = old.clone();
                c.enabled = false;
                c.revision = c.revision.checked_add(1).ok_or("配置版本号无效。")?;
                c
            };
            save(&old, &next)
        }
        _ => Err("未知操作。".into()),
    }
}

fn schema() -> Value {
    json!({
        "tailscale":{"discover":false},"tailop":{"op":"","id":"","name":"","exit":""},
        "diagnose":{"mac":"","active":false},
        "candidates":{"strategy":"","filter":""},
        "sync":{},"traffic":{},"activity":{},"clear":{},
        "probe":{"token":"","index":0},
        "subscribe":{"url":"","cached":false,"allowHttp":false,"id":"","preview":false},
        "nodes":{"id":""},
        "manage":{"id":"","op":"","label":"","token":"","batch":"","skip":"","hours":0,"allowHttp":false},
        "benchmark":{"token":"","index":0,"mode":"","batch":""},
        "match":{"target":"","ip":"","port":0,"network":"","mac":"","routing":"","options":""},
        "get":{},"devices":{},"status":{},"save":{"config":""},"disable":{}
    })
}

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let action = args.next().unwrap_or_default();
    if action == "list" {
        println!("{}", schema());
        return ExitCode::SUCCESS;
    }
    if action == "--version" {
        println!("phoneproxy {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if action == "check-subscription" {
        let allow_http = args.next().as_deref() == Some("--allow-http");
        return match system::read_request().and_then(|raw| subscription::check(&raw, allow_http)) {
            Ok(reply) => {
                println!("{reply}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                println!("{}", json!({"ok":false,"error":error}));
                ExitCode::FAILURE
            }
        };
    }
    if let Err(msg) = system::private_dir(Path::new(system::RUN)) {
        eprintln!("{msg}");
        return ExitCode::FAILURE;
    }
    let result = match action.as_str() {
        "call" => {
            let reply = rpc(&args.next().unwrap_or_default())
                .unwrap_or_else(|e| json!({"ok":false,"error":e}));
            println!("{reply}");
            return ExitCode::SUCCESS;
        }
        "enabled" => {
            return if system::load().is_ok_and(|c| c.enabled) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        "tail-worker" => {
            return if tailnet::worker(&args.next().unwrap_or_default()).is_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        "maintenance" => {
            return if dynamic::maintenance().is_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        "protect" => engine::protect(),
        "unprotect" => engine::unprotect(),
        "run" => engine::worker(),
        "stopped" => engine::stopped(),
        _ => return ExitCode::from(2),
    };
    if let Err(e) = result {
        engine::failure(e);
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn acl_and_rpc_expose_no_command_runner() {
        let acl: Value = serde_json::from_str(include_str!(
            "../../../root/usr/share/rpcd/acl.d/luci-app-phoneproxy.json"
        ))
        .unwrap();
        let acl = &acl["luci-app-phoneproxy"];
        assert_eq!(
            acl["read"],
            json!({"ubus":{"phoneproxy":["get","devices","status","activity","nodes","match","traffic","candidates","tailscale"]}})
        );
        assert_eq!(
            acl["write"],
            json!({"ubus":{"phoneproxy":["save","disable","subscribe","probe","clear","manage","benchmark","sync","diagnose","tailop"]}})
        );
        assert_eq!(schema().as_object().unwrap().len(), 19);
        assert_eq!(schema()["subscribe"]["allowHttp"], false);
    }
    #[test]
    fn request_size_and_payload_errors_do_not_echo_credentials() {
        let raw = json!({"config":"sensitive".repeat(9000)}).to_string();
        assert!(parse_save(&raw, &Config::default()).is_err());
        let raw = json!({"config":"sensitive"}).to_string();
        assert!(parse_save(&raw, &Config::default()).is_err());
    }
}
