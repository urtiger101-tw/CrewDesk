//! `pane ports`: the listening TCP ports owned by the processes in each pane's process tree.
//! Read on request only; nothing polls and nothing is cached.
//!
//! Ownership follows parent links, so a server whose parent has already exited is not
//! attributed to its pane unless that parent was the pane's root process.

use crate::api::{ApiError, ApiResult, Reply, lock, pane_id_str};
use crate::server::{Pane, Shared};
use serde_json::{Value, json};
#[cfg(any(windows, target_os = "linux", test))]
use std::collections::{BTreeMap, BTreeSet};
#[cfg(any(windows, target_os = "linux", test))]
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

#[cfg(any(windows, target_os = "linux", test))]
const UNVERIFIED: &str = "the pane's process identity is unavailable";

/// A listening socket. `owner` is its process id (Windows) or socket inode (Linux).
#[cfg(any(windows, target_os = "linux", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Listener {
    address: IpAddr,
    port: u16,
    owner: u64,
}

/// What identifies one pane's process tree, copied out under the state lock.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
struct Root {
    pane: usize,
    #[cfg(windows)]
    identity: Option<crate::process_tree::Identity>,
    /// Processes last seen under a root that has exited.
    #[cfg(windows)]
    known: Vec<crate::agent_detection::Survivor>,
    #[cfg(target_os = "linux")]
    pid: Option<u32>,
}

impl Root {
    #[cfg_attr(not(any(windows, target_os = "linux")), allow(unused_variables))]
    fn of(pane: usize, p: &Pane) -> Self {
        Self {
            pane,
            #[cfg(windows)]
            identity: p.root_identity.clone(),
            #[cfg(windows)]
            known: match (&p.host_lost, &p.root_exited) {
                (Some(lost), _) => lost.survivors.clone(),
                (None, known) => known.clone().unwrap_or_default(),
            },
            #[cfg(target_os = "linux")]
            pid: p.child.process_id(),
        }
    }
}

/// `pane ports [PANE]`; no pane means every pane.
pub(crate) fn handle(shared: &Shared, pane: Option<usize>) -> ApiResult {
    let roots = {
        let st = lock(shared);
        let mut ids: Vec<usize> = match pane {
            Some(id) => vec![id],
            None => st.panes.keys().copied().collect(),
        };
        ids.sort_unstable();
        ids.into_iter()
            .map(|id| {
                let p = st.panes.get(&id);
                p.map(|p| Root::of(id, p))
                    .ok_or_else(|| ApiError::pane_not_found(id))
            })
            .collect::<Result<Vec<_>, _>>()?
    };
    // The lock is released: reading the system tables must not stall the hub.
    Ok(Reply::Json(json!({ "panes": list(&roots)? })))
}

#[cfg(any(windows, target_os = "linux", test))]
fn pane_value(pane: usize, ports: Vec<Value>, error: Option<&str>) -> Value {
    let mut value = json!({"pane_id": pane_id_str(pane), "ports": ports});
    if let Some(error) = error {
        value["error"] = error.into();
    }
    value
}

/// One entry per port and process: its IPv4 and IPv6 sockets are one listener. `address` is
/// the first of the sorted `addresses` (IPv4 before IPv6, the wildcard before the others).
#[cfg(any(windows, target_os = "linux", test))]
fn merged<'a>(owned: impl IntoIterator<Item = (u32, &'a str, IpAddr, u16)>) -> Vec<Value> {
    let mut rows: BTreeMap<(u16, u32), (&str, BTreeSet<IpAddr>)> = BTreeMap::new();
    for (pid, process, address, port) in owned {
        rows.entry((port, pid))
            .or_insert_with(|| (process, BTreeSet::new()))
            .1
            .insert(address);
    }
    rows.into_iter()
        .map(|((port, pid), (process, addresses))| {
            json!({
                "pid": pid,
                "process": process,
                "address": addresses.first(),
                "addresses": addresses,
                "port": port,
            })
        })
        .collect()
}

#[cfg(windows)]
fn list(roots: &[Root]) -> Result<Vec<Value>, ApiError> {
    let walk: Vec<_> = roots
        .iter()
        .filter_map(|root| Some((root.identity.clone()?, root.known.clone())))
        .collect();
    // The tables are read while the processes are pinned: a pid found in both is one process.
    crate::agent_detection::with_listing_trees(&walk, |trees| {
        let listeners = listeners().map_err(|error| {
            ApiError::new("internal", format!("cannot read the TCP table: {error}"))
        })?;
        let mut trees = trees.into_iter();
        Ok(roots
            .iter()
            .map(|root| {
                let tree = root.identity.as_ref().and_then(|_| trees.next().flatten());
                let Some(tree) = tree else {
                    return pane_value(root.pane, Vec::new(), Some(UNVERIFIED));
                };
                let owned = tree.iter().flat_map(|process| {
                    let pid = process.identity.pid;
                    listeners
                        .iter()
                        .filter(move |l| l.owner == u64::from(pid))
                        .map(move |l| (pid, process.executable.as_str(), l.address, l.port))
                });
                pane_value(root.pane, merged(owned), None)
            })
            .collect())
    })
    .unwrap_or_else(|| {
        Err(ApiError::new(
            "internal",
            "cannot list the running processes",
        ))
    })
}

#[cfg(target_os = "linux")]
fn list(roots: &[Root]) -> Result<Vec<Value>, ApiError> {
    let roots: Vec<_> = roots.iter().map(|root| (root.pane, root.pid)).collect();
    procfs::list(std::path::Path::new("/proc"), &roots)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn list(_roots: &[Root]) -> Result<Vec<Value>, ApiError> {
    Err(ApiError::new(
        "not_supported",
        "listening port detection is not supported on this platform",
    ))
}

/// Every listening TCP socket with its owning process.
#[cfg(windows)]
fn listeners() -> std::io::Result<Vec<Listener>> {
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
    let mut found = parse_tcp4(&tcp_table(u32::from(AF_INET))?);
    found.extend(parse_tcp6(&tcp_table(u32::from(AF_INET6))?));
    Ok(found)
}

/// The raw `MIB_TCP(6)TABLE_OWNER_PID` of listening sockets for one address family.
#[cfg(windows)]
fn tcp_table(family: u32) -> std::io::Result<Vec<u8>> {
    use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, TCP_TABLE_OWNER_PID_LISTENER,
    };
    const MAX_BYTES: u32 = 16 * 1024 * 1024;
    // u32 elements give the alignment of the table.
    let mut buffer = vec![0u32; 4096];
    // The table can grow between the call that sizes it and the one that fills it.
    for _ in 0..8 {
        let mut size = (buffer.len() * 4) as u32;
        // SAFETY: the pointer refers to `size` writable bytes of `buffer`, and `size` is writable.
        let status = unsafe {
            GetExtendedTcpTable(
                buffer.as_mut_ptr().cast(),
                &mut size,
                0,
                family,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        match status {
            NO_ERROR => return Ok(buffer.iter().flat_map(|word| word.to_ne_bytes()).collect()),
            ERROR_INSUFFICIENT_BUFFER if size <= MAX_BYTES => {
                buffer = vec![0u32; (size as usize + 1024).div_ceil(4)];
            }
            error => return Err(std::io::Error::from_raw_os_error(error as i32)),
        }
    }
    Err(std::io::Error::other("the TCP table kept growing"))
}

/// The rows of a table: a `u32` count, then `size` bytes each. Never reads past the buffer.
#[cfg(any(windows, test))]
fn rows(table: &[u8], size: usize) -> impl Iterator<Item = &[u8]> {
    let count = u32_at(table, 0).unwrap_or(0) as usize;
    table
        .get(4..)
        .unwrap_or_default()
        .chunks_exact(size)
        .take(count)
}

#[cfg(any(windows, test))]
fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_ne_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// The port is in network byte order in the first two bytes of its field.
#[cfg(any(windows, test))]
fn port_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

#[cfg(any(windows, test))]
const MIB_TCP_STATE_LISTEN: u32 = 2;

/// `MIB_TCPROW_OWNER_PID`: state, local address, local port, remote pair, owning pid.
#[cfg(any(windows, test))]
fn parse_tcp4(table: &[u8]) -> Vec<Listener> {
    rows(table, 24)
        .filter(|row| u32_at(row, 0) == Some(MIB_TCP_STATE_LISTEN))
        .filter_map(|row| {
            let address: [u8; 4] = row.get(4..8)?.try_into().ok()?;
            Some(Listener {
                address: IpAddr::V4(Ipv4Addr::from(address)),
                port: port_at(row, 8)?,
                owner: u32_at(row, 20)?.into(),
            })
        })
        .collect()
}

/// `MIB_TCP6ROW_OWNER_PID`: local address, scope, port, remote triple, state, owning pid.
#[cfg(any(windows, test))]
fn parse_tcp6(table: &[u8]) -> Vec<Listener> {
    rows(table, 56)
        .filter(|row| u32_at(row, 48) == Some(MIB_TCP_STATE_LISTEN))
        .filter_map(|row| {
            let address: [u8; 16] = row.get(..16)?.try_into().ok()?;
            Some(Listener {
                address: IpAddr::V6(Ipv6Addr::from(address)),
                port: port_at(row, 20)?,
                owner: u32_at(row, 52)?.into(),
            })
        })
        .collect()
}

/// The Linux reader. Plain file reads only, so it also compiles and is tested elsewhere.
#[cfg(any(target_os = "linux", test))]
mod procfs {
    use super::*;
    use std::path::Path;

    #[derive(Debug, PartialEq, Eq)]
    pub(super) struct Stat {
        pub name: String,
        pub parent: u32,
        pub started: u64,
    }

    /// `/proc/<pid>/stat`; the name is in parentheses and may itself contain any character.
    pub(super) fn stat(text: &str) -> Option<Stat> {
        let (head, tail) = text.rsplit_once(')')?;
        let name = head.split_once('(')?.1.to_owned();
        let mut fields = tail.split_whitespace();
        let parent = fields.nth(1)?.parse().ok()?;
        let started = fields.nth(17)?.parse().ok()?;
        Some(Stat {
            name,
            parent,
            started,
        })
    }

    /// The kernel prints each 32-bit word of an address in host byte order.
    fn address(hex: &str) -> Option<IpAddr> {
        let word = |i: usize| {
            u32::from_str_radix(hex.get(i * 8..i * 8 + 8)?, 16)
                .ok()
                .map(u32::to_ne_bytes)
        };
        match hex.len() {
            8 => Some(IpAddr::V4(Ipv4Addr::from(word(0)?))),
            32 => {
                let mut bytes = [0u8; 16];
                for (i, part) in bytes.chunks_exact_mut(4).enumerate() {
                    part.copy_from_slice(&word(i)?);
                }
                Some(IpAddr::V6(Ipv6Addr::from(bytes)))
            }
            _ => None,
        }
    }

    /// The listening rows of `/proc/net/tcp` or `tcp6`.
    pub(super) fn tcp(text: &str) -> Vec<Listener> {
        text.lines()
            .skip(1)
            .filter_map(|line| {
                let mut fields = line.split_whitespace();
                let (host, port) = fields.nth(1)?.split_once(':')?;
                // 0A is TCP_LISTEN.
                if fields.nth(1)? != "0A" {
                    return None;
                }
                Some(Listener {
                    address: address(host)?,
                    port: u16::from_str_radix(port, 16).ok()?,
                    owner: fields.nth(5)?.parse().ok()?,
                })
            })
            .collect()
    }

    /// `root` and its descendants, nearest first. A child older than its parent was left by
    /// an earlier holder of the parent's pid.
    pub(super) fn tree(root: u32, processes: &BTreeMap<u32, Stat>) -> Vec<u32> {
        let mut members = vec![root];
        let mut next = 0;
        while let Some(&parent) = members.get(next) {
            let born = processes.get(&parent).map_or(0, |p| p.started);
            let children: Vec<u32> = processes
                .iter()
                .filter(|(pid, p)| {
                    p.parent == parent && p.started >= born && !members.contains(pid)
                })
                .map(|(&pid, _)| pid)
                .collect();
            members.extend(children);
            next += 1;
        }
        members
    }

    fn stat_of(proc: &Path, pid: u32) -> Option<Stat> {
        stat(&std::fs::read_to_string(proc.join(pid.to_string()).join("stat")).ok()?)
    }

    /// Inodes of the sockets `pid` holds; none when another user owns the process.
    fn sockets(proc: &Path, pid: u32) -> BTreeSet<u64> {
        let Ok(open) = std::fs::read_dir(proc.join(pid.to_string()).join("fd")) else {
            return BTreeSet::new();
        };
        open.filter_map(Result::ok)
            .filter_map(|entry| {
                let target = std::fs::read_link(entry.path()).ok()?;
                let inode = target.to_str()?.strip_prefix("socket:[")?;
                inode.strip_suffix(']')?.parse().ok()
            })
            .collect()
    }

    pub(super) fn list(
        proc: &Path,
        roots: &[(usize, Option<u32>)],
    ) -> Result<Vec<Value>, ApiError> {
        let unreadable = |error: std::io::Error| {
            ApiError::new("internal", format!("cannot read the TCP table: {error}"))
        };
        let mut listeners =
            tcp(&std::fs::read_to_string(proc.join("net/tcp")).map_err(unreadable)?);
        // Absent when IPv6 is disabled.
        if let Ok(text) = std::fs::read_to_string(proc.join("net/tcp6")) {
            listeners.extend(tcp(&text));
        }
        let processes: BTreeMap<u32, Stat> = std::fs::read_dir(proc)
            .map_err(unreadable)?
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let pid = entry.file_name().to_str()?.parse().ok()?;
                Some((pid, stat_of(proc, pid)?))
            })
            .collect();
        Ok(roots
            .iter()
            .map(|&(pane, root)| {
                let Some(root) = root.filter(|pid| processes.contains_key(pid)) else {
                    return pane_value(pane, Vec::new(), Some(UNVERIFIED));
                };
                // Forked workers share a socket: it belongs to the holder nearest the root.
                let mut claimed = BTreeSet::new();
                let mut owned = Vec::new();
                for pid in tree(root, &processes) {
                    let held = sockets(proc, pid);
                    let Some(process) = processes.get(&pid) else {
                        continue;
                    };
                    // The pid must still be the process the tree was built from.
                    if stat_of(proc, pid).is_none_or(|now| now.started != process.started) {
                        continue;
                    }
                    for l in listeners.iter().filter(|l| held.contains(&l.owner)) {
                        if claimed.insert(l.owner) {
                            owned.push((pid, process.name.as_str(), l.address, l.port));
                        }
                    }
                }
                pane_value(pane, merged(owned), None)
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Request;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn table(rows: &[Vec<u8>]) -> Vec<u8> {
        let mut bytes = (rows.len() as u32).to_ne_bytes().to_vec();
        rows.iter().for_each(|row| bytes.extend_from_slice(row));
        bytes
    }

    fn row4(state: u32, address: [u8; 4], port: u16, pid: u32) -> Vec<u8> {
        let mut row = vec![0u8; 24];
        row[0..4].copy_from_slice(&state.to_ne_bytes());
        row[4..8].copy_from_slice(&address);
        row[8..10].copy_from_slice(&port.to_be_bytes());
        row[20..24].copy_from_slice(&pid.to_ne_bytes());
        row
    }

    fn row6(state: u32, address: &str, port: u16, pid: u32) -> Vec<u8> {
        let mut row = vec![0u8; 56];
        let address: Ipv6Addr = address.parse().unwrap();
        row[0..16].copy_from_slice(&address.octets());
        row[20..22].copy_from_slice(&port.to_be_bytes());
        row[48..52].copy_from_slice(&state.to_ne_bytes());
        row[52..56].copy_from_slice(&pid.to_ne_bytes());
        row
    }

    #[test]
    fn windows_tables_are_parsed_and_only_listeners_kept() {
        let v4 = table(&[
            row4(2, [127, 0, 0, 1], 8080, 41),
            row4(5, [10, 0, 0, 2], 50000, 41),
            row4(2, [0, 0, 0, 0], 443, 7),
        ]);
        assert_eq!(
            parse_tcp4(&v4),
            [
                Listener {
                    address: ip("127.0.0.1"),
                    port: 8080,
                    owner: 41
                },
                Listener {
                    address: ip("0.0.0.0"),
                    port: 443,
                    owner: 7
                },
            ]
        );
        let v6 = table(&[row6(2, "::1", 8080, 41), row6(5, "fe80::1", 9, 41)]);
        assert_eq!(
            parse_tcp6(&v6),
            [Listener {
                address: ip("::1"),
                port: 8080,
                owner: 41
            }]
        );
        // A count larger than the buffer, a truncated row and no table at all.
        let mut lying = table(&[row4(2, [1, 2, 3, 4], 1, 1)]);
        lying[..4].copy_from_slice(&u32::MAX.to_ne_bytes());
        assert_eq!(parse_tcp4(&lying).len(), 1);
        assert!(parse_tcp4(&lying[..20]).is_empty());
        assert!(parse_tcp6(&[]).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn row_sizes_match_the_system_structures() {
        use windows_sys::Win32::NetworkManagement::IpHelper::{
            MIB_TCP6ROW_OWNER_PID as V6, MIB_TCPROW_OWNER_PID as V4,
        };
        assert_eq!(std::mem::size_of::<V4>(), 24);
        assert_eq!(std::mem::offset_of!(V4, dwOwningPid), 20);
        assert_eq!(std::mem::size_of::<V6>(), 56);
        assert_eq!(std::mem::offset_of!(V6, dwLocalPort), 20);
        assert_eq!(std::mem::offset_of!(V6, dwState), 48);
        assert_eq!(std::mem::offset_of!(V6, dwOwningPid), 52);
    }

    #[cfg(windows)]
    #[test]
    fn the_live_table_names_this_process_as_the_owner_of_its_listeners() {
        let v4 = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let v6 = std::net::TcpListener::bind("[::1]:0").unwrap();
        let found = listeners().unwrap();
        for socket in [v4, v6] {
            let local = socket.local_addr().unwrap();
            assert!(
                found.contains(&Listener {
                    address: local.ip(),
                    port: local.port(),
                    owner: std::process::id().into(),
                }),
                "{local}"
            );
        }
    }

    #[test]
    fn ipv4_and_ipv6_of_one_pid_and_port_are_one_entry() {
        let rows = merged([
            (41, "node.exe", ip("::"), 3000),
            (41, "node.exe", ip("0.0.0.0"), 3000),
            (41, "node.exe", ip("0.0.0.0"), 3000),
            (9, "python.exe", ip("127.0.0.1"), 3000),
            (41, "node.exe", ip("::1"), 80),
        ]);
        assert_eq!(
            rows,
            [
                json!({"pid": 41, "process": "node.exe", "address": "::1", "addresses": ["::1"], "port": 80}),
                json!({"pid": 9, "process": "python.exe", "address": "127.0.0.1", "addresses": ["127.0.0.1"], "port": 3000}),
                json!({"pid": 41, "process": "node.exe", "address": "0.0.0.0", "addresses": ["0.0.0.0", "::"], "port": 3000}),
            ]
        );
    }

    const HEADER: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n";

    fn line(local: &str, state: &str, inode: u64) -> String {
        format!(
            "   0: {local} 00000000:0000 {state} 00000000:00000000 00:00000000 00000000  1000        0 {inode} 1 0000000000000000 100 0 0 10 0\n"
        )
    }

    #[cfg(target_endian = "little")]
    #[test]
    fn linux_tables_are_parsed_and_only_listeners_kept() {
        let text = format!(
            "{HEADER}{}{}{}",
            line("0100007F:1F90", "0A", 555),
            line("0100007F:C350", "01", 556),
            line("00000000000000000000000001000000:0050", "0A", 557),
        );
        assert_eq!(
            procfs::tcp(&text),
            [
                Listener {
                    address: ip("127.0.0.1"),
                    port: 8080,
                    owner: 555
                },
                Listener {
                    address: ip("::1"),
                    port: 80,
                    owner: 557
                },
            ]
        );
        assert!(procfs::tcp("header\ngarbage\n 0: xx:yy z 0A\n").is_empty());
    }

    fn stat_line(pid: u32, name: &str, parent: u32, started: u64) -> String {
        format!("{pid} ({name}) S {parent} 1 1 0 -1 4194304 0 0 0 0 0 0 0 0 20 0 1 0 {started} 0 0")
    }

    #[test]
    fn linux_tree_follows_parents_and_rejects_reused_pids() {
        let processes: BTreeMap<u32, procfs::Stat> = [
            (10, "bash", 1, 100),
            (11, "a) (b", 10, 110),
            (12, "server", 11, 120),
            // Older than pid 10: its parent was an earlier holder of that pid.
            (13, "stranger", 10, 50),
            (14, "other", 1, 130),
        ]
        .into_iter()
        .map(|(pid, name, parent, started)| {
            (
                pid,
                procfs::stat(&stat_line(pid, name, parent, started)).unwrap(),
            )
        })
        .collect();
        assert_eq!(processes[&11].name, "a) (b");
        assert_eq!(processes[&12].started, 120);
        assert_eq!(procfs::tree(10, &processes), [10, 11, 12]);
    }

    /// A stand-in `/proc`; the descriptor links need Unix symlinks.
    #[cfg(target_endian = "little")]
    #[test]
    fn linux_listing_attributes_sockets_to_the_pane_tree() {
        let proc = std::env::temp_dir().join(format!("crewdesk-procfs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&proc);
        std::fs::create_dir_all(proc.join("net")).unwrap();
        let table = format!("{HEADER}{}", line("0100007F:1F90", "0A", 555));
        std::fs::write(proc.join("net/tcp"), table).unwrap();
        for (pid, parent) in [(10, 1), (11, 10)] {
            std::fs::create_dir_all(proc.join(format!("{pid}/fd"))).unwrap();
            let stat = stat_line(pid, "server", parent, 100);
            std::fs::write(proc.join(format!("{pid}/stat")), stat).unwrap();
        }
        #[cfg(unix)]
        for pid in [10, 11] {
            // Both hold it, as after a fork: reported once, for the one nearest the root.
            std::os::unix::fs::symlink("socket:[555]", proc.join(format!("{pid}/fd/3"))).unwrap();
        }
        let panes = procfs::list(&proc, &[(1, Some(10)), (2, Some(99))]).unwrap();
        let ports = panes[0]["ports"].as_array().unwrap();
        if cfg!(unix) {
            assert_eq!(ports.len(), 1);
            assert_eq!(ports[0]["pid"], 10);
            assert_eq!(ports[0]["port"], 8080);
        } else {
            assert!(ports.is_empty());
        }
        assert_eq!(panes[1]["error"], UNVERIFIED);
        let _ = std::fs::remove_dir_all(&proc);
    }

    #[test]
    fn pane_ports_parses_like_other_pane_commands() {
        let parse = |words: &[&str]| {
            let args: Vec<String> = words.iter().map(|w| w.to_string()).collect();
            crate::api::cli::parse(&args, Some(3))
        };
        // No target means every pane, even inside a pane.
        assert_eq!(
            parse(&["pane", "ports"]),
            Ok(Request::PanePorts { pane: None })
        );
        for words in [
            &["pane", "ports", "p7"][..],
            &["pane", "ports", "--pane", "p7"],
        ] {
            assert_eq!(parse(words), Ok(Request::PanePorts { pane: Some(7) }));
        }
        assert_eq!(
            parse(&["pane", "ports", "--current"]),
            Ok(Request::PanePorts { pane: Some(3) })
        );
        assert!(parse(&["pane", "ports", "p1", "p2"]).is_err());
        assert!(parse(&["pane", "ports", "x"]).is_err());
    }
}
