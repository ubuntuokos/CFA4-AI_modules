//! Starts `python -m cfa4_devtools.skillqa <verb> ... --json` and returns its checked envelope.
//!
//! The entry point runs in its own process group with a cleared environment (only what the
//! [`RunnerSpec`] lists), no stdin and no stderr. Its output is read on a helper thread, up to
//! `max_output` bytes; a timeout or an oversized answer kills the whole group. The caller waits at
//! most `timeout`; the engine calls this on a command thread, never on the UI thread.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use rustix::process::{Pid, Signal, kill_process_group};

use crate::envelope::{Envelope, SkillsError};

/// Largest answer accepted (the report of a large skill is a few hundred KiB).
pub const DEFAULT_MAX_OUTPUT: usize = 8 * 1024 * 1024;

/// How to start the entry point.
#[derive(Clone, Debug)]
pub struct RunnerSpec {
    /// The Python of the project environment (`.venv/bin/python`); never looked up on `PATH`.
    pub python: PathBuf,
    /// Where `cfa4_devtools` is importable from (`PYTHONPATH`), when it is not installed.
    pub python_path: Option<PathBuf>,
    /// Extra environment variables (`CFA4_SKILLS_HOME`, `HOME`, `XDG_DATA_HOME`…); the rest is cleared.
    pub env: Vec<(String, String)>,
    pub timeout: Duration,
    pub max_output: usize,
}

impl RunnerSpec {
    pub fn new(python: impl Into<PathBuf>) -> Self {
        Self { python: python.into(), python_path: None, env: Vec::new(), timeout: Duration::from_secs(120), max_output: DEFAULT_MAX_OUTPUT }
    }

    /// The spec from the environment: `CFA4_SKILLQA_PYTHON`, `CFA4_SKILLQA_PYTHONPATH`, and the registry
    /// location variables. Without them: an installed package's system `/usr/bin/python3` with
    /// `cfa4_devtools` in `<exe dir>/../lib/cfa4/python` (deb, tar, AppImage and Flatpak all keep `bin/`
    /// and `lib/cfa4/python/` side by side, PK-1); only without such a package, a checkout's `.venv/bin/python`.
    pub fn from_env() -> Result<Self, SkillsError> {
        let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
        Self::resolve(
            std::env::var_os("CFA4_SKILLQA_PYTHON").filter(|p| !p.is_empty()).map(PathBuf::from),
            std::env::var_os("CFA4_SKILLQA_PYTHONPATH").filter(|p| !p.is_empty()).map(PathBuf::from),
            std::env::current_dir().ok(),
            exe_dir,
            Path::new("/usr/bin/python3"),
        )
    }

    /// The choice behind [`Self::from_env`], with its inputs given (so it is testable).
    fn resolve(
        python: Option<PathBuf>,
        python_path: Option<PathBuf>,
        cwd: Option<PathBuf>,
        exe_dir: Option<PathBuf>,
        system_python: &Path,
    ) -> Result<Self, SkillsError> {
        let venv = cwd.map(|c| c.join(".venv/bin/python")).filter(|p| p.is_file());
        let packaged = exe_dir.map(|d| d.join("../lib/cfa4/python")).filter(|p| p.join("cfa4_devtools").is_dir());
        // An installed package never takes a Python from the current directory: whoever can write
        // `<cwd>/.venv/bin/python` would run code as the user.
        let python = match (python, &packaged, venv) {
            (Some(p), _, _) => p,
            (None, Some(_), _) if system_python.is_file() => system_python.to_path_buf(),
            (None, None, Some(v)) => v,
            _ => {
                return Err(SkillsError::Crashed("no Python for the skill entry point (set CFA4_SKILLQA_PYTHON; a checkout needs .venv/bin/python)".into()));
            }
        };
        if !python.is_file() {
            return Err(SkillsError::Crashed(format!("the project Python is not at {} (set CFA4_SKILLQA_PYTHON)", python.display())));
        }
        let mut spec = Self::new(python);
        spec.python_path = python_path.or(packaged);
        for key in FORWARDED_ENV {
            if let Ok(v) = std::env::var(key) {
                spec.env.push((key.to_string(), v));
            }
        }
        Ok(spec)
    }
}

/// What of the caller's environment the entry point gets: the registry and scanner locations, and the audit
/// database (without it every changing verb fails closed with `AUDIT_UNAVAILABLE`).
const FORWARDED_ENV: [&str; 5] = ["HOME", "XDG_DATA_HOME", "CFA4_SKILLS_HOME", "CFA4_SKILLSPECTOR_HOME", "CFA4_DB_CONNINFO"];

fn signal_group(child: &Child, sig: Signal) {
    if let Some(pid) = Pid::from_raw(child.id().cast_signed()) {
        let _ = kill_process_group(pid, sig);
    }
}

/// Runs one verb. `args` is the argument vector after `skillqa` (no shell, no interpolation);
/// `--json` is added here.
pub fn run(spec: &RunnerSpec, args: &[String]) -> Result<Envelope, SkillsError> {
    let mut cmd = Command::new(&spec.python);
    // -P: the current directory is not put on sys.path either
    cmd.args(["-P", "-s", "-B", "-m", "cfa4_devtools.skillqa"]).args(args).arg("--json");
    cmd.env_clear().env("PATH", "/usr/bin:/bin").env("LANG", "C.UTF-8").env("PYTHONIOENCODING", "utf-8");
    if let Some(p) = &spec.python_path {
        cmd.env("PYTHONPATH", p);
    }
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).process_group(0);
    let mut child = cmd.spawn().map_err(|e| SkillsError::Crashed(format!("cannot start the entry point: {e}")))?;
    let Some(mut out) = child.stdout.take() else {
        signal_group(&child, Signal::KILL);
        let _ = child.wait();
        return Err(SkillsError::Crashed("no output pipe".into()));
    };
    let limit = spec.max_output;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let r = out.by_ref().take(limit as u64 + 1).read_to_end(&mut buf).map(|_| buf);
        let _ = tx.send(r);
    });
    let result = match rx.recv_timeout(spec.timeout) {
        Ok(Ok(bytes)) if bytes.len() > limit => Err(SkillsError::OutputInvalid(format!("the answer is larger than {limit} bytes"))),
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(e)) => Err(SkillsError::Crashed(format!("cannot read the answer: {e}"))),
        Err(RecvTimeoutError::Timeout) => Err(SkillsError::Timeout(spec.timeout.as_secs())),
        Err(RecvTimeoutError::Disconnected) => Err(SkillsError::Crashed("the reader stopped".into())),
    };
    // Whatever happened, the group ends here: no leftover scanner process.
    signal_group(&child, Signal::KILL);
    let status = child.wait();
    let bytes = result?;
    // Contract (P-terv 2.2): exit code 0 = the envelope is valid (`ok` may be false); anything else = the entry broke.
    match status {
        Ok(s) if s.success() => Envelope::parse(&bytes),
        Ok(s) => Err(SkillsError::Crashed(format!("the entry point stopped ({s})"))),
        Err(e) => Err(SkillsError::Crashed(format!("cannot wait for the entry point: {e}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// `super::run`, retried while the freshly written fake script is still "busy": a parallel test
    /// may fork while the script's write handle is open, so the first exec can fail with ETXTBSY.
    fn run(spec: &RunnerSpec, args: &[String]) -> Result<Envelope, SkillsError> {
        let mut r = super::run(spec, args);
        for _ in 0..40 {
            match &r {
                Err(SkillsError::Crashed(m)) if m.contains("Text file busy") => {
                    std::thread::sleep(Duration::from_millis(50));
                    r = super::run(spec, args);
                }
                _ => break,
            }
        }
        r
    }

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
    }

    #[test]
    fn resolve_prefers_the_explicit_python_then_the_package_then_the_checkout_venv() {
        let t = tempfile::tempdir().unwrap();
        let (cwd, exe, sys) = (t.path().join("cwd"), t.path().join("usr/bin"), t.path().join("sys-python3"));
        touch(&sys);
        touch(&exe.join("../lib/cfa4/python/cfa4_devtools/__init__.py"));
        let explicit = t.path().join("explicit-python");
        touch(&explicit);
        // 1. explicit
        let s = RunnerSpec::resolve(Some(explicit.clone()), None, Some(cwd.clone()), Some(exe.clone()), &sys).unwrap();
        assert_eq!(s.python, explicit);
        // 2. no env, no venv, installed package: system python and the packaged library
        let s = RunnerSpec::resolve(None, None, Some(cwd.clone()), Some(exe.clone()), &sys).unwrap();
        assert_eq!(s.python, sys);
        assert_eq!(s.python_path, Some(exe.join("../lib/cfa4/python")));
        // 3. an installed package ignores a venv in the current directory
        touch(&cwd.join(".venv/bin/python"));
        let s = RunnerSpec::resolve(None, None, Some(cwd.clone()), Some(exe.clone()), &sys).unwrap();
        assert_eq!(s.python, sys);
        // ... also when the system python is missing: fail closed
        let r = RunnerSpec::resolve(None, None, Some(cwd.clone()), Some(exe.clone()), &t.path().join("no-python"));
        assert!(matches!(r, Err(SkillsError::Crashed(_))));
        // 4. a checkout (nothing packaged next to the binary) uses its venv
        let s = RunnerSpec::resolve(None, None, Some(cwd.clone()), Some(t.path().join("target/release")), &sys).unwrap();
        assert_eq!(s.python, cwd.join(".venv/bin/python"));
        assert_eq!(s.python_path, None);
        // an explicit PYTHONPATH replaces the packaged one
        let s = RunnerSpec::resolve(None, Some(PathBuf::from("/x")), Some(cwd), Some(exe), &sys).unwrap();
        assert_eq!(s.python_path, Some(PathBuf::from("/x")));
    }

    #[test]
    fn resolve_fails_closed_without_any_python_or_package() {
        let t = tempfile::tempdir().unwrap();
        let sys = t.path().join("sys-python3");
        touch(&sys);
        // a system python alone (no packaged cfa4_devtools next to the binary) is not enough
        let r = RunnerSpec::resolve(None, None, Some(t.path().join("cwd")), Some(t.path().join("bin")), &sys);
        assert!(matches!(r, Err(SkillsError::Crashed(_))));
        let r = RunnerSpec::resolve(Some(t.path().join("missing")), None, None, None, &sys);
        assert!(matches!(r, Err(SkillsError::Crashed(_))));
    }

    #[test]
    fn the_audit_database_reaches_the_entry_point() {
        assert!(super::FORWARDED_ENV.contains(&"CFA4_DB_CONNINFO"));
    }

    #[test]
    fn the_scanner_location_reaches_the_entry_point() {
        // skillqa/scan.py reads this name
        assert!(super::FORWARDED_ENV.contains(&"CFA4_SKILLSPECTOR_HOME"));
    }

    /// A fake "python": a shell script that ignores the module arguments and runs `body`.
    fn fake(dir: &std::path::Path, body: &str) -> RunnerSpec {
        let path = dir.join("python");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut spec = RunnerSpec::new(path);
        spec.timeout = Duration::from_secs(5);
        spec
    }

    const OK: &str = r#"echo '{"schema":"cfa4.skillqa.result/1","ok":true,"code":null,"detail":null,"data":{"args":"'"$*"'"}}'"#;

    #[test]
    fn returns_the_envelope_and_passes_arguments_without_a_shell() {
        let d = tempfile::tempdir().unwrap();
        let e = run(&fake(d.path(), OK), &["list".into(), "$(touch pwned)".into()]).unwrap();
        assert!(e.ok);
        assert!(e.data["args"].as_str().unwrap().ends_with("list $(touch pwned) --json"));
        assert!(!d.path().join("pwned").exists());
    }

    #[test]
    fn the_current_directory_stays_off_the_python_path() {
        let d = tempfile::tempdir().unwrap();
        let e = run(&fake(d.path(), OK), &["list".into()]).unwrap();
        assert!(e.data["args"].as_str().unwrap().starts_with("-P "));
    }

    #[test]
    fn the_environment_is_cleared() {
        let d = tempfile::tempdir().unwrap();
        // HOME is not in the spec, so it must be absent.
        let body = r#"echo '{"schema":"cfa4.skillqa.result/1","ok":true,"data":{"home":"'"${HOME:-none}"'"}}'"#;
        let e = run(&fake(d.path(), body), &[]).unwrap();
        assert_eq!(e.data["home"], "none");
    }

    #[test]
    fn nonzero_exit_is_a_crash_even_with_output() {
        let d = tempfile::tempdir().unwrap();
        let body = format!("{OK}\nexit 3");
        let err = run(&fake(d.path(), &body), &[]).unwrap_err();
        assert_eq!(err.code(), "SKILLQA_CRASHED");
    }

    #[test]
    fn garbage_and_empty_output_are_invalid() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(run(&fake(d.path(), "echo not json"), &[]).unwrap_err().code(), "SKILLQA_OUTPUT_INVALID");
        assert_eq!(run(&fake(d.path(), "true"), &[]).unwrap_err().code(), "SKILLQA_OUTPUT_INVALID");
    }

    #[test]
    fn oversized_output_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let mut spec = fake(d.path(), "head -c 100000 /dev/zero");
        spec.max_output = 1000;
        assert_eq!(run(&spec, &[]).unwrap_err().code(), "SKILLQA_OUTPUT_INVALID");
    }

    #[test]
    fn a_hang_is_killed_after_the_timeout() {
        let d = tempfile::tempdir().unwrap();
        let mut spec = fake(d.path(), "sleep 30");
        spec.timeout = Duration::from_millis(300);
        let t = std::time::Instant::now();
        assert_eq!(run(&spec, &[]).unwrap_err().code(), "SKILLQA_TIMEOUT");
        assert!(t.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_missing_python_is_a_crash_not_a_panic() {
        let spec = RunnerSpec::new("/nonexistent/python");
        assert_eq!(run(&spec, &[]).unwrap_err().code(), "SKILLQA_CRASHED");
    }
}
