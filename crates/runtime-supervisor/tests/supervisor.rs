//! Supervisor tests against a fake service (a shell script that speaks the managed-launch protocol).

use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, time::Duration};

use cfa4_runtime_supervisor::*;

fn dir(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("cfa4-sup-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

/// `ready_extra` is spliced into the ready JSON; `origin_host` lets a test lie about the origin.
fn fake(d: &std::path::Path, body: &str) -> PathBuf {
    let p = d.join("magnitude-inference");
    fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    p
}

const GOOD: &str = r#"
# $1=serve $2=--bind $3=127.0.0.1:PORT $4=--instance-id $5=ID
export -p > "$HOME/env.txt"
printf 'noise before ready\n'
printf 'MAGNITUDE_ICN_READY {"type":"icn_ready","protocolVersion":1,"origin":"http://%s","instanceId":"%s","pid":%s,"apiVersion":2,"nativeBuild":"fake-build"}\n' "$3" "$5" "$$"
while read -r line; do :; done
"#;

fn config(d: &std::path::Path) -> SupervisorConfig {
    SupervisorConfig {
        installation: d.join("installation.json"),
        data_dir: d.join("data"),
        instance_id: "cfa4-test".into(),
        startup_timeout: Duration::from_secs(5),
        shutdown_timeout: Duration::from_secs(5),
        gpus: None,
    }
}

#[test]
fn starts_checks_the_ready_record_and_shuts_down() {
    let d = dir("ok");
    let bin = fake(&d, GOOD);
    let mut s = start(&bin, &config(&d)).unwrap();
    assert!(s.origin().starts_with("http://127.0.0.1:"));
    assert_eq!(s.native_build(), "fake-build");
    assert_eq!(s.token().expose().len(), 64);
    assert!(s.is_alive().unwrap());
    assert!(s.shutdown(), "the fake exits on stdin EOF by itself");
    assert!(!s.is_alive().unwrap());
}

#[test]
fn the_child_sees_only_the_allowed_gpus() {
    for (name, uuids, vulkan, cuda_value, vulkan_value) in
        [("gpus", vec!["GPU-a", "GPU-b"], vec![0, 2], "GPU-a,GPU-b", "0,2"), ("nogpu", vec![], vec![], "", "")]
    {
        let d = dir(name);
        let bin = fake(&d, GOOD);
        let mut cfg = config(&d);
        cfg.gpus = Some(GpuAllowance { cuda_uuids: uuids.into_iter().map(str::to_owned).collect(), vulkan_devices: vulkan });
        let mut s = start(&bin, &cfg).unwrap();
        let env = fs::read_to_string(cfg.data_dir.join("env.txt")).unwrap();
        s.shutdown();
        for (variable, value) in [("CUDA_VISIBLE_DEVICES", cuda_value), ("GGML_VK_VISIBLE_DEVICES", vulkan_value)] {
            let quoted = [format!("export {variable}='{value}'"), format!("export {variable}=\"{value}\"")];
            assert!(env.lines().any(|l| quoted.iter().any(|q| l == q)), "{variable} is not {value:?}: {env}");
        }
    }
}

#[test]
fn the_child_gets_a_clean_environment_and_only_the_token_secret() {
    let d = dir("env");
    let bin = fake(&d, GOOD);
    let cfg = config(&d);
    let mut s = start(&bin, &cfg).unwrap();
    let env = fs::read_to_string(cfg.data_dir.join("env.txt")).unwrap();
    assert!(env.contains("MAGNITUDE_ICN_AUTH_TOKEN"));
    assert!(env.contains(s.token().expose()));
    // The shell may add its own default PATH, but nothing of the parent's environment arrives.
    for (name, _) in std::env::vars() {
        if name.starts_with("HTTP") || name.contains("PROXY") || name.contains("TOKEN") || name == "USER" {
            assert!(!env.contains(&format!("{name}=")), "{name} leaked into the child: {env}");
        }
    }
    assert!(env.contains("HOME="));
    s.shutdown();
}

#[test]
fn the_token_is_never_printed_and_differs_per_start() {
    let d = dir("tok");
    let a = SessionToken::generate().unwrap();
    let b = SessionToken::generate().unwrap();
    assert_ne!(a.expose(), b.expose());
    assert!(!format!("{a:?} {a}").contains(a.expose()));
    let bin = fake(&d, GOOD);
    let s = start(&bin, &config(&d)).unwrap();
    assert!(!format!("{s:?}").contains(s.token().expose()));
}

#[test]
fn a_ready_record_that_is_not_ours_is_refused_and_the_child_is_killed() {
    let d = dir("lie");
    // Wrong origin (not the loopback address we chose).
    let bin = fake(
        &d,
        r#"printf 'MAGNITUDE_ICN_READY {"type":"icn_ready","protocolVersion":1,"origin":"http://0.0.0.0:9","instanceId":"%s","pid":%s,"apiVersion":2,"nativeBuild":"x"}\n' "$5" "$$"
sleep 30"#,
    );
    assert!(matches!(start(&bin, &config(&d)), Err(SupervisorError::BadReadyRecord(_))));
    // Wrong API version.
    let bin = fake(
        &d,
        r#"printf 'MAGNITUDE_ICN_READY {"type":"icn_ready","protocolVersion":1,"origin":"http://%s","instanceId":"%s","pid":%s,"apiVersion":9,"nativeBuild":"x"}\n' "$3" "$5" "$$"
sleep 30"#,
    );
    assert!(matches!(start(&bin, &config(&d)), Err(SupervisorError::BadReadyRecord(_))));
    // Malformed JSON.
    let bin = fake(&d, "printf 'MAGNITUDE_ICN_READY nope\\n'\nsleep 30");
    assert!(matches!(start(&bin, &config(&d)), Err(SupervisorError::BadReadyRecord(_))));
}

#[test]
fn exit_before_ready_and_startup_timeout_are_errors() {
    let d = dir("fail");
    let bin = fake(&d, "exit 3");
    assert!(matches!(start(&bin, &config(&d)), Err(SupervisorError::ExitedEarly(_))));
    let bin = fake(&d, "sleep 30");
    let mut cfg = config(&d);
    cfg.startup_timeout = Duration::from_millis(300);
    assert!(matches!(start(&bin, &cfg), Err(SupervisorError::StartupTimeout)));
    assert!(matches!(start(&d.join("missing"), &config(&d)), Err(SupervisorError::Spawn(_))));
}

#[test]
fn a_child_that_ignores_shutdown_is_killed_after_the_timeout() {
    let d = dir("stubborn");
    let bin = fake(
        &d,
        r#"printf 'MAGNITUDE_ICN_READY {"type":"icn_ready","protocolVersion":1,"origin":"http://%s","instanceId":"%s","pid":%s,"apiVersion":2,"nativeBuild":"x"}\n' "$3" "$5" "$$"
trap '' TERM
while :; do sleep 1; done"#,
    );
    let mut cfg = config(&d);
    cfg.shutdown_timeout = Duration::from_millis(300);
    let mut s = start(&bin, &cfg).unwrap();
    assert!(!s.shutdown(), "it did not stop by itself, so it was killed");
    assert!(!s.is_alive().unwrap());
}

#[test]
fn hostile_configuration_is_refused() {
    let d = dir("cfg");
    let ok = config(&d);
    let mut c = ok.clone();
    c.installation = PathBuf::from("relative/installation.json");
    assert!(c.validate().is_err());
    let mut c = ok.clone();
    c.installation = d.join("other.json");
    assert!(c.validate().is_err());
    let mut c = ok.clone();
    c.instance_id = "a b".into();
    assert!(c.validate().is_err());
    let mut c = ok.clone();
    c.instance_id = String::new();
    assert!(c.validate().is_err());
    let mut c = ok.clone();
    c.startup_timeout = Duration::ZERO;
    assert!(c.validate().is_err());
    assert!(start(std::path::Path::new("relative-binary"), &ok).is_err());
}

#[test]
fn an_endless_stdout_line_cannot_grow_memory() {
    let d = dir("flood");
    // A huge single line without newline, then a timeout: bounded reads, no ready record.
    let bin = fake(&d, "yes aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa | tr -d '\\n' | head -c 5000000\nsleep 30");
    let mut cfg = config(&d);
    cfg.startup_timeout = Duration::from_secs(2);
    assert!(start(&bin, &cfg).is_err());
}

/// A service whose process (same pid: `exec`) holds one listening socket on `bind`.
fn holding(d: &std::path::Path, bind: &str) -> PathBuf {
    fake(
        d,
        &format!(
            r#"printf 'MAGNITUDE_ICN_READY {{"type":"icn_ready","protocolVersion":1,"origin":"http://%s","instanceId":"%s","pid":%s,"apiVersion":2,"nativeBuild":"fake-build"}}\n' "$3" "$5" "$$"
exec python3 -I -c 'import socket,sys; s=socket.socket(); s.bind(("{bind}",0)); s.listen(); sys.stdin.read()'"#
        ),
    )
}

fn have_python() -> bool {
    std::process::Command::new("python3").arg("-V").output().is_ok()
}

#[test]
fn enforce_egress_keeps_a_loopback_only_service() {
    if !have_python() {
        eprintln!("skipped: python3 is unavailable");
        return;
    }
    let d = dir("egress-ok");
    let mut s = start(&holding(&d, "127.0.0.1"), &config(&d)).unwrap();
    std::thread::sleep(Duration::from_millis(500)); // let the fake bind first
    s.enforce_egress().expect("a loopback listener is allowed");
    assert!(s.is_alive().unwrap());
    assert!(s.shutdown());
}

#[test]
fn enforce_egress_kills_a_service_that_listens_on_every_interface() {
    if !have_python() {
        eprintln!("skipped: python3 is unavailable");
        return;
    }
    let d = dir("egress-bad");
    let mut s = start(&holding(&d, "0.0.0.0"), &config(&d)).unwrap();
    // The fake prints its ready line before python has bound: poll for the socket to appear.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let err = loop {
        match s.enforce_egress() {
            Err(e) => break e,
            Ok(()) if std::time::Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            Ok(()) => panic!("a wildcard bind is reachable from outside and must be refused"),
        }
    };
    assert!(matches!(err, SupervisorError::EgressViolation(_)), "{err}");
    assert!(!s.is_alive().unwrap(), "the service must be stopped");
}
