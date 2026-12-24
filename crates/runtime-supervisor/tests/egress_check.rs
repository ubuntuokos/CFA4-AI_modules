//! Tests of `scripts/dev/check-egress.sh` (plan AC-04/AC-10): the script must pass a command that
//! only touches loopback, fail one that tries an external address, and never report a pass when it
//! cannot run (exit 3). Skipped where user namespaces, `strace` or `python3` are unavailable.

use std::{path::PathBuf, process::Command};

fn script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/dev/check-egress.sh")
}

fn run(args: &[&str]) -> (i32, String) {
    let out = Command::new(script()).arg("--").args(args).output().expect("the script starts");
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stderr).into_owned())
}

/// `None` when this machine cannot run the check at all (the script says so with exit 3).
fn probe() -> Option<()> {
    let (code, _) = run(&["true"]);
    (code != 3).then_some(())
}

#[test]
fn loopback_only_passes() {
    if probe().is_none() {
        eprintln!("skipped: namespaces/strace unavailable");
        return;
    }
    let (code, err) = run(&["bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/1 || true"]);
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("OK no non-loopback socket call"), "{err}");
}

#[test]
fn an_external_connect_attempt_fails_the_check() {
    if probe().is_none() {
        eprintln!("skipped: namespaces/strace unavailable");
        return;
    }
    let (code, err) = run(&["bash", "-c", "exec 3<>/dev/tcp/192.0.2.1/80 || true"]);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("192.0.2.1"), "the offending address is listed: {err}");
}

#[test]
fn a_child_process_is_observed_too() {
    if probe().is_none() {
        eprintln!("skipped: namespaces/strace unavailable");
        return;
    }
    let (code, err) = run(&["bash", "-c", "bash -c 'exec 3<>/dev/tcp/198.51.100.7/443' || true"]);
    assert_eq!(code, 1, "{err}");
}

#[test]
fn a_wildcard_bind_is_reported_as_a_warning() {
    if probe().is_none() {
        eprintln!("skipped: namespaces/strace unavailable");
        return;
    }
    let py = "import socket; s=socket.socket(); s.bind(('0.0.0.0',0))";
    let (code, err) = run(&["python3", "-I", "-c", py]);
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("WARNING bind to a wildcard address"), "{err}");
}

#[test]
fn usage_errors_are_exit_2() {
    let out = Command::new(script()).output().expect("the script starts");
    assert_eq!(out.status.code(), Some(2));
}
