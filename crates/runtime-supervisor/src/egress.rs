//! Egress enforcement for the supervised service (AC-10, plan S3): the service may hold
//! loopback sockets only. `socket_violations` reads the kernel's tables for the sockets in
//! `/proc/<pid>/fd`; [`crate::RunningService::enforce_egress`] kills the service when one of them
//! is bound to or connected to a non-loopback address.
//!
//! This is detection followed by a kill, not prevention: a packet can leave between two checks.
//! Prevention needs an OS mechanism (a network namespace or a cgroup firewall) that cannot be
//! verified on the service's real runs yet; that part stays a physical test
//! (`docs/development/deferred-physical-tests.md`). `scripts/dev/check-egress.sh` is the
//! complementary `strace` check of what one whole run attempted.

use std::collections::HashSet;

/// One socket of the service that is not loopback-only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressViolation {
    pub protocol: String,
    pub local: String,
    pub remote: String,
}

const TABLES: [&str; 6] = ["tcp", "tcp6", "udp", "udp6", "raw", "raw6"];
/// Fewer descriptors than this are read; a service holding more is not ours.
const MAX_FDS: usize = 65_536;

/// Inode numbers of the sockets among the descriptors of `pid`.
fn socket_inodes(pid: u32) -> Result<HashSet<String>, String> {
    let dir = std::fs::read_dir(format!("/proc/{pid}/fd")).map_err(|e| e.to_string())?;
    let mut inodes = HashSet::new();
    for e in dir.flatten().take(MAX_FDS) {
        let Ok(t) = std::fs::read_link(e.path()) else { continue };
        if let Some(i) = t.to_string_lossy().strip_prefix("socket:[").and_then(|r| r.strip_suffix(']')) {
            inodes.insert(i.to_owned());
        }
    }
    Ok(inodes)
}

/// A `/proc/net` address `HEXIP:PORT` is loopback: 127.0.0.0/8, `::1`, or `::ffff:127.0.0.0/8`.
fn is_loopback(addr: &str) -> bool {
    let ip = addr.split(':').next().unwrap_or("");
    match ip.len() {
        8 => ip.ends_with("7F"),
        32 => ip == "00000000000000000000000001000000" || (ip.starts_with("0000000000000000FFFF0000") && ip.ends_with("7F")),
        _ => false,
    }
}

/// `0.0.0.0` / `::` (an unset remote, or a wildcard local address).
fn is_unset(addr: &str) -> bool {
    addr.split(':').next().is_some_and(|ip| !ip.is_empty() && ip.chars().all(|c| c == '0'))
}

/// The rows of one `/proc/net/<protocol>` table (`text`) whose inode is in `inodes` and that break
/// the loopback-only rule. A wildcard local address is a violation too (reachable from outside);
/// an unset remote is fine for a listener, a non-loopback remote is not. Pure: tested on fixtures.
pub fn table_violations(protocol: &str, text: &str, inodes: &HashSet<String>) -> Vec<EgressViolation> {
    let mut out = Vec::new();
    for line in text.lines().skip(1) {
        let f: Vec<&str> = line.split_whitespace().collect();
        let (Some(local), Some(remote), Some(inode)) = (f.get(1), f.get(2), f.get(9)) else { continue };
        if !inodes.contains(*inode) {
            continue;
        }
        let local_ok = is_loopback(local);
        let remote_ok = is_unset(remote) || is_loopback(remote);
        if !(local_ok && remote_ok) {
            out.push(EgressViolation { protocol: protocol.to_owned(), local: (*local).to_owned(), remote: (*remote).to_owned() });
        }
    }
    out
}

/// Every socket of process `pid` that is not loopback-only. `Err` when `/proc` cannot be read
/// (for example the process is gone): never reported as "clean".
pub fn socket_violations(pid: u32) -> Result<Vec<EgressViolation>, String> {
    let inodes = socket_inodes(pid)?;
    let mut out = Vec::new();
    let mut readable = false;
    for proto in TABLES {
        if let Ok(text) = std::fs::read_to_string(format!("/proc/net/{proto}")) {
            readable = true;
            out.extend(table_violations(proto, &text, &inodes));
        }
    }
    if readable { Ok(out) } else { Err("/proc/net is not readable".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n";
    fn row(local: &str, remote: &str, inode: &str) -> String {
        format!("   0: {local} {remote} 0A 00000000:00000000 00:00000000 00000000  1000        0 {inode} 1 0000000000000000 100 0 0 10 0\n")
    }
    fn set(i: &[&str]) -> HashSet<String> {
        i.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn loopback_listener_and_loopback_peer_are_clean() {
        let t = format!("{HEAD}{}{}", row("0100007F:1F90", "00000000:0000", "11"), row("0100007F:1F90", "0100007F:D2F0", "12"));
        assert!(table_violations("tcp", &t, &set(&["11", "12"])).is_empty());
    }

    #[test]
    fn an_external_peer_a_wildcard_bind_and_other_sockets_are_told_apart() {
        // 192.0.2.1:443 = 010200C0:01BB, 0.0.0.0 bind, 127.0.0.1 socket of another process.
        let t = format!(
            "{HEAD}{}{}{}",
            row("0100007F:D2F0", "010200C0:01BB", "21"),
            row("00000000:1F90", "00000000:0000", "22"),
            row("0100007F:1F90", "00000000:0000", "23")
        );
        let v = table_violations("tcp", &t, &set(&["21", "22", "23"]));
        assert_eq!(v.len(), 2, "{v:?}");
        assert!(v.iter().any(|x| x.remote == "010200C0:01BB"));
        assert!(v.iter().any(|x| x.local == "00000000:1F90"), "a wildcard bind is reachable from outside");
        // a socket that is not the service's is ignored
        assert!(table_violations("tcp", &t, &set(&["99"])).is_empty());
    }

    #[test]
    fn ipv6_loopback_and_mapped_loopback_are_clean_global_is_not() {
        let lo6 = "00000000000000000000000001000000:1F90";
        let mapped = "0000000000000000FFFF00000100007F:1F90";
        let global = "20010DB8000000000000000000000001:01BB";
        let unset = "00000000000000000000000000000000:0000";
        let t = format!("{HEAD}{}{}{}", row(lo6, unset, "31"), row(mapped, unset, "32"), row(lo6, global, "33"));
        let v = table_violations("tcp6", &t, &set(&["31", "32", "33"]));
        assert_eq!(v.len(), 1, "{v:?}");
        assert_eq!(v[0].remote, global);
    }

    #[test]
    fn hostile_tables_never_panic() {
        let inodes = set(&["1"]);
        for t in ["", "x", "a\nb\nc d e f g h i j k l m", &"9 ".repeat(5000), "h\n 0: :: :: 0 0 0 0 0 0 1"] {
            let _ = table_violations("tcp", t, &inodes);
        }
    }

    #[test]
    fn this_test_process_with_a_loopback_listener_is_clean_and_a_gone_pid_is_an_error() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        assert!(socket_violations(std::process::id()).unwrap().is_empty());
        drop(l);
        // pid 0x7fff_fffe does not exist: unreadable is an error, never "clean".
        assert!(socket_violations(0x7fff_fffe).is_err());
    }
}
