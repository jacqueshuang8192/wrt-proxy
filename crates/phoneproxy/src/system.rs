//! Unix integration. No user input is interpolated into a shell program.
use crate::config::{Config, Result};
use flate2::read::GzDecoder;
use std::{
    fs::{self, DirBuilder, File, OpenOptions, Permissions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

pub const RUN: &str = "/var/run/phoneproxy";
pub const CONFIG: &str = "/etc/phoneproxy/config.json";
const ARCHIVE: &str = "/usr/lib/phoneproxy/mihomo.gz";
const CORES: [&str; 5] = [
    "/usr/lib/phoneproxy/mihomo",
    "/usr/bin/mihomo",
    "/usr/sbin/mihomo",
    "/etc/openclash/core/clash_meta",
    "/etc/mihomo/mihomo",
];
pub const WRITE_ERROR: &str = "写入配置失败，请检查剩余空间和权限。";
pub const CORE_ERROR: &str = "找不到可用的 Mihomo 内核，或解压空间不足。请检查安装包和架构。";
pub const TEST_ERROR: &str = "Mihomo 校验未通过，请检查节点参数和内核版本。";

pub fn path(file: &str) -> PathBuf {
    Path::new(RUN).join(file)
}

pub fn private_dir(dir: &Path) -> Result<()> {
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(dir)
        .map_err(|_| WRITE_ERROR)?;
    let md = fs::symlink_metadata(dir).map_err(|_| WRITE_ERROR)?;
    if !md.is_dir() {
        return Err(WRITE_ERROR);
    }
    if md.permissions().mode() & 0o077 != 0 {
        fs::set_permissions(dir, Permissions::from_mode(0o700)).map_err(|_| WRITE_ERROR)?;
    }
    Ok(())
}

pub fn remove(file: &str) {
    let _ = fs::remove_file(path(file));
}
pub fn text(file: &str) -> String {
    fs::read_to_string(path(file))
        .unwrap_or_default()
        .trim()
        .to_owned()
}

pub fn lock(file: &str, wait: bool) -> Result<File> {
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path(file))
        .map_err(|_| WRITE_ERROR)?;
    if wait {
        f.lock().map_err(|_| WRITE_ERROR)?;
    } else {
        f.try_lock().map_err(|_| "正在应用设置，请稍后重试。")?;
    }
    Ok(f)
}

/// Write, close and atomically rename in the destination directory. No partial
/// settings or executable can be observed by a concurrent status request.
fn replace(file: &Path, mode: u32, write: impl FnOnce(&mut File) -> io::Result<()>) -> Result<()> {
    let tmp = file.with_extension(format!("{}.new", std::process::id()));
    let mut f = OpenOptions::new()
        .create_new(true)
        .mode(mode)
        .write(true)
        .open(&tmp)
        .map_err(|_| WRITE_ERROR)?;
    let result = write(&mut f).and_then(|_| f.sync_all());
    drop(f);
    if result.and_then(|_| fs::rename(&tmp, file)).is_err() {
        let _ = fs::remove_file(tmp);
        return Err(WRITE_ERROR);
    }
    Ok(())
}
pub fn write(file: &Path, bytes: &[u8]) -> Result<()> {
    replace(file, 0o600, |f| f.write_all(bytes))
}
pub fn state(s: &str) -> Result<()> {
    write(&path("state"), s.as_bytes())
}
pub fn load() -> Result<Config> {
    const ERR: &str = "无法读取已保存的设置，请检查 /etc/phoneproxy/config.json。";
    let raw = match fs::read(CONFIG) {
        Ok(data) => data,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(_) => return Err(ERR),
    };
    let config: Config = serde_json::from_slice(&raw).map_err(|_| ERR)?;
    config.validate()
}
pub fn store(c: &Config) -> Result<()> {
    let config = Path::new(CONFIG);
    private_dir(config.parent().ok_or(WRITE_ERROR)?)?;
    write(config, &serde_json::to_vec(c).map_err(|_| WRITE_ERROR)?)
}

pub fn command(name: &str) -> Command {
    let mut c = Command::new(name);
    c.env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    c
}
pub fn exec(name: &str, args: &[&str]) -> bool {
    command(name).args(args).status().is_ok_and(|s| s.success())
}
pub fn output(name: &str, args: &[&str]) -> Option<String> {
    let result = command(name)
        .args(args)
        .stdout(Stdio::piped())
        .output()
        .ok()?;
    result
        .status
        .success()
        .then(|| String::from_utf8_lossy(&result.stdout).into_owned())
}

pub fn core_path() -> Option<PathBuf> {
    CORES
        .iter()
        .map(PathBuf::from)
        .find(|f| {
            f.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
        .or_else(|| Path::new(ARCHIVE).is_file().then(|| path("mihomo")))
}

pub fn ensure_core() -> Result<PathBuf> {
    let target = core_path().ok_or(CORE_ERROR)?;
    if target != path("mihomo") {
        return Ok(target);
    }
    let _lock = lock("unpack.lock", true)?;
    if let (Ok(current), Ok(archive)) = (
        target.metadata().and_then(|m| m.modified()),
        fs::metadata(ARCHIVE).and_then(|m| m.modified()),
    ) {
        if current >= archive {
            return Ok(target);
        }
    }
    let free = output("df", &["-k", RUN]).and_then(|s| {
        s.lines()
            .last()?
            .split_whitespace()
            .rev()
            .nth(2)?
            .parse::<u64>()
            .ok()
    });
    if free.is_some_and(|n| n < 62000) {
        return Err("内存盘无法容纳 60.2 MiB 的 Mihomo 内核。请释放空间或使用已安装的内核文件。");
    }
    replace(&target, 0o700, |file| {
        let mut gz = GzDecoder::new(File::open(ARCHIVE)?);
        io::copy(&mut gz, file)?;
        Ok(())
    })
    .map_err(|_| CORE_ERROR)?;
    Ok(target)
}

pub fn core_command(core: &Path, dir: &Path) -> Command {
    let mut cmd = command(core.to_str().expect("static executable path"));
    // Mihomo 1.19.36 resolves a fixed exit only on tsnet's first Running
    // notification. A disk netmap may announce Running with zero peers,
    // before the live map is available. Wait for live peer discovery for
    // both forwarding and standalone tests. Keep login state untouched.
    cmd.env("TS_USE_CACHED_NETMAP", "false")
        .env("SAFE_PATHS", crate::tailnet::ROOT)
        .env("GOMEMLIMIT", "40MiB")
        .env("GOGC", "60")
        .env("GOMAXPROCS", "2")
        .arg("-d")
        .arg(dir)
        .arg("-f")
        .arg(dir.join("config.yaml"));
    cmd
}

pub fn test_core(core: &Path, dir: &Path) -> Result<()> {
    let mut child = core_command(core, dir)
        .arg("-t")
        .spawn()
        .map_err(|_| TEST_ERROR)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return if status.success() {
                    Ok(())
                } else {
                    Err(TEST_ERROR)
                }
            }
            Ok(None) if Instant::now() < deadline => sleep(Duration::from_millis(40)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(TEST_ERROR);
            }
        }
    }
}

pub fn read_request() -> Result<String> {
    let mut data = String::new();
    io::stdin()
        .take(200_001)
        .read_to_string(&mut data)
        .map_err(|_| "读取 RPC 请求失败。")?;
    if data.len() > 200_000 {
        return Err("请求过大。");
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_plugin_cores_wait_for_a_live_network_map() {
        for subdir in ["live", "tail-check", "check", "probe"] {
            let cmd = core_command(Path::new("mihomo"), &path(subdir));
            let cache = cmd
                .get_envs()
                .find(|(k, _)| *k == "TS_USE_CACHED_NETMAP")
                .and_then(|(_, v)| v);
            assert_eq!(cache, Some(std::ffi::OsStr::new("false")));
            assert!(!cmd.get_envs().any(|(k, _)| k == "TSNET_FORCE_LOGIN"));
        }
    }
    #[test]
    fn atomic_and_private() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.json");
        write(&p, b"old").unwrap();
        assert!(replace(&p, 0o600, |_| Err(io::Error::other("error"))).is_err());
        assert_eq!(fs::read(&p).unwrap(), b"old");
        write(&p, b"new").unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"new");
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
