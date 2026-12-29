//! Read socket inodes from procfs. A running core with a failed bind must not
//! be treated as ready, even if another process already holds that port.
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{BufRead, BufReader},
};

#[derive(Default)]
pub struct Listeners(Vec<(bool, u16, u64)>);

fn listener(tcp: bool, line: &str) -> Option<(bool, u16, u64)> {
    let mut columns = line.split_ascii_whitespace();
    let address = columns.nth(1)?;
    if columns.nth(1)? != if tcp { "0A" } else { "07" } {
        return None;
    }
    let port = u16::from_str_radix(address.rsplit_once(':')?.1, 16).ok()?;
    let inode = columns.nth(5)?.parse().ok()?;
    Some((tcp, port, inode))
}

impl Listeners {
    pub fn read(required: &[u16]) -> Self {
        let mut sockets = Self::default();
        for proto in ["tcp", "tcp6", "udp", "udp6"] {
            let Ok(f) = File::open(format!("/proc/net/{proto}")) else {
                continue;
            };
            for line in BufReader::new(f).lines().map_while(Result::ok) {
                if let Some(entry) = listener(proto.starts_with('t'), &line) {
                    if required.contains(&entry.1) {
                        sockets.0.push(entry);
                    }
                }
            }
        }
        sockets
    }
    pub fn busy(&self) -> bool {
        !self.0.is_empty()
    }
    pub fn owned_by(&self, required: &[u16], pid: u32) -> bool {
        if self.0.len() < required.len() {
            return false;
        }
        let inodes: HashSet<_> = fs::read_dir(format!("/proc/{pid}/fd"))
            .into_iter()
            .flatten()
            .filter_map(|f| fs::read_link(f.ok()?.path()).ok())
            .filter_map(|p| {
                p.to_str()?
                    .strip_prefix("socket:[")?
                    .strip_suffix(']')?
                    .parse::<u64>()
                    .ok()
            })
            .collect();
        required.iter().all(|p| {
            [true, false].into_iter().all(|tcp| {
                if !tcp
                    && matches!(
                        *p,
                        crate::rules::SOCKS | crate::activity::PROBE_PORT | 18141..=18172 | crate::tailnet::FIRST..=crate::tailnet::LAST
                    )
                {
                    return true;
                }
                self.0
                    .iter()
                    .any(|&(t, port, inode)| t == tcp && *p == port && inodes.contains(&inode))
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_kernel_columns() {
        let s = " 0: 00000000:4615 00000000:0000 0A 0:0 0:0 00000000 0 0 144378 1 0000000";
        assert_eq!(listener(true, s), Some((true, 17941, 144378)));
        assert_eq!(listener(false, s), None);
        assert_eq!(
            listener(false, &s.replace(" 0A ", " 07 ")),
            Some((false, 17941, 144378))
        );
        assert_eq!(listener(true, &s.replace(" 0A ", " 01 ")), None);
    }
}
