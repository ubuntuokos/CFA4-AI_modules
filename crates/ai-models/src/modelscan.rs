//! The real scanner (MM-F3b, plan §6b, D11, AC-28): ProtectAI modelscan in a closed child process.
//!
//! CFA4 never links Python. The `modelscan` program is installed by the user's one-time approval into
//! a pinned environment (a later step); this module only runs it. The child starts with a cleared
//! environment, no stdin, in its own network namespace (`unshare --net`), so it has no network; if
//! that confinement is not available the scan is an error and never runs unconfined. The run has a
//! time limit and an output cap. The scanner reads the file statically and never loads the model.
//! Exit codes of modelscan: 0 no issue, 1 issues, 3 no supported file; anything else is an error.
//! "No finding" is not a statement that the file is harmless (plan §6b).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::import::{Finding, ScanOutcome, Scanner, Severity};

/// Upper bound of the scanner's report that is read.
const MAX_REPORT: u64 = 4 * 1024 * 1024;

/// How the child is confined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confinement {
    /// A new user and network namespace through `unshare`: no network.
    NoNetwork,
    /// No confinement. Only for tests of the report parsing with a fake program.
    #[cfg(test)]
    None,
}

/// The modelscan runner.
#[derive(Debug, Clone)]
pub struct ModelscanRunner {
    program: PathBuf,
    timeout: Duration,
    confinement: Confinement,
}

impl ModelscanRunner {
    /// `program` is the absolute path of the installed `modelscan` (pinned environment).
    pub fn new(program: PathBuf, timeout: Duration) -> Self {
        Self { program, timeout, confinement: Confinement::NoNetwork }
    }

    #[cfg(test)]
    fn unconfined(program: PathBuf, timeout: Duration) -> Self {
        Self { program, timeout, confinement: Confinement::None }
    }

    fn command(&self, file: &Path) -> Command {
        let mut c = match self.confinement {
            Confinement::NoNetwork => {
                let mut c = Command::new("unshare");
                c.arg("--map-root-user").arg("--net").arg("--").arg(&self.program);
                c
            }
            #[cfg(test)]
            Confinement::None => Command::new(&self.program),
        };
        c.arg("--path").arg(file).arg("--reporting-format").arg("json");
        c.env_clear().env("PATH", "/usr/bin:/bin").env("HOME", "/nonexistent").env("PYTHONNOUSERSITE", "1");
        c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        c
    }
}

fn severity(s: &str) -> Severity {
    match s.to_ascii_uppercase().as_str() {
        "LOW" => Severity::Low,
        "MEDIUM" => Severity::Medium,
        "CRITICAL" => Severity::Critical,
        // HIGH and anything unknown count as high: never milder than reported.
        _ => Severity::High,
    }
}

/// Reads modelscan's JSON report and the exit code into a [`ScanOutcome`].
pub fn parse_report(exit_code: Option<i32>, report: &str) -> ScanOutcome {
    match exit_code {
        Some(3) => return ScanOutcome::Unsupported,
        Some(0) | Some(1) => {}
        other => return ScanOutcome::Error(format!("modelscan exit status {other:?}")),
    }
    let Ok(v) = serde_json::from_str::<Value>(report) else {
        return ScanOutcome::Error("modelscan report is not valid JSON".into());
    };
    let text = |x: &Value, k: &str| x.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let issues: Vec<Finding> = v
        .get("issues")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|i| Finding {
                    id: format!("{}:{}@{}", text(i, "module"), text(i, "operator"), text(i, "source")),
                    severity: severity(&text(i, "severity")),
                    description: text(i, "description"),
                })
                .collect()
        })
        .unwrap_or_default();
    if !issues.is_empty() {
        return ScanOutcome::Issues(issues);
    }
    if exit_code == Some(1) {
        return ScanOutcome::Error("modelscan reported issues but none could be read".into());
    }
    if v.get("errors").and_then(Value::as_array).is_some_and(|e| !e.is_empty()) {
        return ScanOutcome::Error("modelscan could not scan the whole file".into());
    }
    ScanOutcome::Clean
}

impl Scanner for ModelscanRunner {
    fn scan(&self, path: &Path) -> ScanOutcome {
        // A freshly installed program can be briefly "busy" (ETXTBSY) while another thread still
        // holds the write handle; a few short retries cover that.
        let mut tries = 0;
        let mut child = loop {
            match self.command(path).spawn() {
                Ok(c) => break c,
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 20 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(e) => return ScanOutcome::Error(format!("cannot start the scanner: {e}")),
            }
        };
        let Some(out) = child.stdout.take() else {
            let _ = child.kill();
            return ScanOutcome::Error("no scanner output".into());
        };
        let reader = std::thread::spawn(move || {
            let mut buf = String::new();
            let _ = out.take(MAX_REPORT).read_to_string(&mut buf);
            buf
        });
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) if start.elapsed() < self.timeout => std::thread::sleep(Duration::from_millis(20)),
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return ScanOutcome::Error("the scan timed out".into());
                }
                Err(e) => return ScanOutcome::Error(format!("scanner wait failed: {e}")),
            }
        };
        let report = reader.join().unwrap_or_default();
        parse_report(status.code(), &report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    const ISSUES: &str = r#"{"summary":{"total_issues":1},"issues":[{"description":"Use of unsafe operator 'system' from module 'posix'","operator":"system","module":"posix","source":"m.pkl","scope":"Unsafe","severity":"CRITICAL"}],"errors":[]}"#;
    const CLEAN: &str = r#"{"summary":{"total_issues":0},"issues":[],"errors":[]}"#;

    fn fake(body: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!("fake-modelscan-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn exit_codes_and_reports_map_to_outcomes() {
        assert_eq!(parse_report(Some(0), CLEAN), ScanOutcome::Clean);
        assert_eq!(parse_report(Some(3), ""), ScanOutcome::Unsupported);
        assert!(matches!(parse_report(Some(2), ""), ScanOutcome::Error(_)));
        assert!(matches!(parse_report(None, CLEAN), ScanOutcome::Error(_)));
        assert!(matches!(parse_report(Some(0), "not json"), ScanOutcome::Error(_)));
        // Exit 1 with an unreadable report is never "clean".
        assert!(matches!(parse_report(Some(1), CLEAN), ScanOutcome::Error(_)));
        // Scan errors without findings are not "clean" either.
        assert!(matches!(parse_report(Some(0), r#"{"issues":[],"errors":[{"x":1}]}"#), ScanOutcome::Error(_)));
        let ScanOutcome::Issues(f) = parse_report(Some(1), ISSUES) else { panic!("no issues") };
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].severity, Severity::Critical);
        assert_eq!(f[0].id, "posix:system@m.pkl");
        // An unknown severity is treated as high.
        let ScanOutcome::Issues(f) = parse_report(Some(1), r#"{"issues":[{"severity":"???","module":"a","operator":"b","source":"c","description":"d"}]}"#)
        else {
            panic!()
        };
        assert_eq!(f[0].severity, Severity::High);
    }

    #[test]
    fn runs_the_program_and_reads_its_report() {
        let clean = ModelscanRunner::unconfined(fake(&format!("echo '{CLEAN}'")), Duration::from_secs(10));
        assert_eq!(clean.scan(Path::new("/tmp/x")), ScanOutcome::Clean);
        let bad = ModelscanRunner::unconfined(fake(&format!("echo '{ISSUES}'; exit 1")), Duration::from_secs(10));
        assert!(matches!(bad.scan(Path::new("/tmp/x")), ScanOutcome::Issues(_)));
        let none = ModelscanRunner::unconfined(fake("exit 3"), Duration::from_secs(10));
        assert_eq!(none.scan(Path::new("/tmp/x")), ScanOutcome::Unsupported);
    }

    #[test]
    fn child_has_a_clean_environment() {
        // Prints a clean report only when the parent's variables are gone.
        let body = format!("if [ -z \"$CARGO_MANIFEST_DIR\" ] && [ \"$HOME\" = /nonexistent ]; then echo '{CLEAN}'; else exit 2; fi");
        let r = ModelscanRunner::unconfined(fake(&body), Duration::from_secs(10));
        assert_eq!(r.scan(Path::new("/tmp/x")), ScanOutcome::Clean);
    }

    #[test]
    fn a_hanging_scanner_is_killed() {
        let r = ModelscanRunner::unconfined(fake("sleep 30"), Duration::from_millis(200));
        let t = Instant::now();
        assert!(matches!(r.scan(Path::new("/tmp/x")), ScanOutcome::Error(m) if m.contains("timed out")));
        assert!(t.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn missing_program_is_an_error_not_a_panic() {
        let r = ModelscanRunner::unconfined(PathBuf::from("/nonexistent/modelscan"), Duration::from_secs(1));
        assert!(matches!(r.scan(Path::new("/tmp/x")), ScanOutcome::Error(_)));
    }

    #[test]
    fn confined_run_has_no_network() {
        // Needs user namespaces; skip where the host forbids them.
        if Command::new("unshare").args(["--map-root-user", "--net", "true"]).status().map(|s| !s.success()).unwrap_or(true) {
            return;
        }
        // The fake "modelscan" reports clean only if it sees no non-loopback interface.
        let body = format!("if [ \"$(tail -n +3 /proc/net/dev | grep -vc '^ *lo:')\" = 0 ]; then echo '{CLEAN}'; else exit 2; fi");
        let r = ModelscanRunner::new(fake(&body), Duration::from_secs(10));
        assert_eq!(r.scan(Path::new("/tmp/x")), ScanOutcome::Clean);
    }
}
