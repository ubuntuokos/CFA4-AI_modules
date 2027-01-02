//! Quantization of a GGUF model with the user's own `llama-quantize` (CFA4-AGENTIC-INTELLIGENCE-001
//! E11, section 7.4). The tool comes from the same user-installed llama.cpp as the engine and is
//! never searched on `PATH`. It runs confined: it reads the input model, the importance matrix and
//! its own program folder, writes only the output file, and has no network. The input model is
//! never changed. The record of a run holds no time or path, so two runs with the same recipe,
//! tool and input give the same description.

use std::ffi::OsString;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use cfa4_ai_models::{Verdict, gguf, sha256_file};
use cfa4_sandbox::{Context, Mode, Network, ProcessKind, Profile};
use serde_json::{Value, json};

/// First argument that turns the worker into the quantizer launcher.
pub const CONFINE_QUANTIZE_ARG: &str = "--confine-quantize";
const EXIT_REFUSED: u8 = 78;
const MAX_THREADS: u32 = 1024;
const STDERR_TAIL: usize = 4096;

/// The target types of `llama-quantize` CFA4 offers.
pub const TYPES: [&str; 16] =
    ["F16", "Q8_0", "Q6_K", "Q5_K_M", "Q5_K_S", "Q5_0", "Q4_K_M", "Q4_K_S", "Q4_0", "Q3_K_L", "Q3_K_M", "Q3_K_S", "Q2_K", "IQ4_NL", "IQ4_XS", "IQ3_XXS"];

/// What to make of the input model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recipe {
    /// One of [`TYPES`].
    pub target: String,
    pub threads: u32,
    /// An importance matrix made earlier; its hash is the calibration data of the record.
    pub imatrix: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct Request {
    /// Absolute path of `llama-quantize`.
    pub tool: PathBuf,
    /// The worker's own program, used as the confining launcher. `None` runs the tool
    /// unconfined and is only for tests with a script tool.
    pub launcher: Option<PathBuf>,
    pub input: PathBuf,
    /// Must not exist yet.
    pub output: PathBuf,
    pub recipe: Recipe,
    pub timeout: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuantizeError {
    Invalid(String),
    /// The input or the result did not pass the GGUF inspection.
    Refused(String),
    Tool(String),
    Cancelled,
    TimedOut,
}

impl std::fmt::Display for QuantizeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid(m) => write!(f, "invalid quantization request: {m}"),
            Self::Refused(m) => write!(f, "the model was refused: {m}"),
            Self::Tool(m) => write!(f, "llama-quantize failed: {m}"),
            Self::Cancelled => f.write_str("the quantization was cancelled"),
            Self::TimedOut => f.write_str("the quantization took too long"),
        }
    }
}

impl std::error::Error for QuantizeError {}

/// Quantizes `request.input` into `request.output` and returns the record of the run. `cancelled`
/// is polled while the tool runs. On any failure no output file is left behind.
pub fn quantize(request: &Request, cancelled: &dyn Fn() -> bool) -> Result<Value, QuantizeError> {
    check(request)?;
    inspect(&request.input, "input")?;
    let input_sha = hash(&request.input)?;
    let tool_sha = hash(&request.tool)?;
    let imatrix_sha = request.recipe.imatrix.as_deref().map(hash).transpose()?;
    // The output is new (checked above), so it is ours to remove.
    let result = run_tool(request, cancelled).and_then(|()| {
        inspect(&request.output, "result")?;
        hash(&request.output)
    });
    let output_sha = match result {
        Ok(sha) => sha,
        Err(e) => {
            // Best effort: the error that matters is `e`.
            let _ = std::fs::remove_file(&request.output);
            return Err(e);
        }
    };
    Ok(json!({
        "recipe": { "target": request.recipe.target, "threads": request.recipe.threads, "imatrixSha256": imatrix_sha },
        "toolSha256": tool_sha,
        "inputSha256": input_sha,
        "outputSha256": output_sha,
    }))
}

fn check(request: &Request) -> Result<(), QuantizeError> {
    let invalid = |m: &str| Err(QuantizeError::Invalid(m.to_owned()));
    let recipe = &request.recipe;
    if !TYPES.contains(&recipe.target.as_str()) {
        return invalid("unknown target type");
    }
    if !(1..=MAX_THREADS).contains(&recipe.threads) {
        return invalid("threads must be 1..=1024");
    }
    let paths = [Some(&request.tool), Some(&request.input), Some(&request.output), recipe.imatrix.as_ref()];
    if paths.into_iter().flatten().any(|p| !p.is_absolute()) {
        return invalid("every path must be absolute");
    }
    if request.output.symlink_metadata().is_ok() {
        return invalid("the output file exists already");
    }
    Ok(())
}

fn inspect(path: &Path, which: &str) -> Result<(), QuantizeError> {
    let report = gguf::inspect(path).map_err(|e| QuantizeError::Refused(format!("{which}: {e}")))?;
    match report.verdict {
        Verdict::Clean | Verdict::Suspicious => Ok(()),
        v => Err(QuantizeError::Refused(format!("{which}: inspection verdict {v:?}"))),
    }
}

fn hash(path: &Path) -> Result<String, QuantizeError> {
    sha256_file(path).map(|(sha, _)| sha.as_str().to_owned()).map_err(|e| QuantizeError::Invalid(format!("cannot read a file of the run: {e}")))
}

fn tool_args(request: &Request) -> Vec<OsString> {
    let mut args = Vec::new();
    if let Some(imatrix) = &request.recipe.imatrix {
        args.push("--imatrix".into());
        args.push(imatrix.into());
    }
    args.push((&request.input).into());
    args.push((&request.output).into());
    args.push((&request.recipe.target).into());
    args.push(request.recipe.threads.to_string().into());
    args
}

fn run_tool(request: &Request, cancelled: &dyn Fn() -> bool) -> Result<(), QuantizeError> {
    let mut command = match &request.launcher {
        Some(launcher) => {
            let mut c = Command::new(launcher);
            c.arg(CONFINE_QUANTIZE_ARG).arg(&request.tool).arg(&request.input).arg(&request.output);
            c.arg(request.recipe.imatrix.as_deref().unwrap_or(Path::new("-"))).arg("--");
            c
        }
        None => Command::new(&request.tool),
    };
    command.args(tool_args(request)).env_clear().env("PATH", "/usr/bin:/bin").env("HOME", "/nonexistent");
    let mut child =
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| QuantizeError::Tool(format!("cannot start: {e}")))?;
    let tail = child.stderr.take().map(|mut err| {
        std::thread::spawn(move || {
            let mut tail = Vec::new();
            let mut buf = [0u8; 1024];
            while let Ok(n @ 1..) = err.read(&mut buf) {
                tail.extend_from_slice(buf.get(..n).unwrap_or_default());
                let excess = tail.len().saturating_sub(STDERR_TAIL);
                tail.drain(..excess);
            }
            String::from_utf8_lossy(&tail).trim().to_owned()
        })
    });
    let started = Instant::now();
    let failed = loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => {
                let text = tail.and_then(|t| t.join().ok()).unwrap_or_default();
                return Err(QuantizeError::Tool(format!("{status}: {text}")));
            }
            Ok(None) if cancelled() => break QuantizeError::Cancelled,
            Ok(None) if started.elapsed() >= request.timeout => break QuantizeError::TimedOut,
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => break QuantizeError::Tool(e.to_string()),
        }
    };
    // Best effort: the child may have ended between the poll and the kill.
    let _ = child.kill();
    let _ = child.wait();
    Err(failed)
}

/// The sandbox profile of `llama-quantize`.
#[must_use]
pub fn profile(tool: &Path, input: &Path, output: &Path, imatrix: Option<&Path>) -> Profile {
    let mut profile = Profile::for_process(ProcessKind::ModelConverter, &Context::default());
    profile.read = tool.parent().into_iter().chain([input]).chain(imatrix).map(Path::to_path_buf).collect();
    profile.outputs = vec![output.to_path_buf()];
    profile.exec = vec![tool.to_path_buf()];
    profile.network = Network::None;
    profile
}

/// Runs the launcher with the arguments after [`CONFINE_QUANTIZE_ARG`]:
/// `<tool> <input> <output> <imatrix|-> -- args…`. Returns only on failure.
#[must_use]
pub fn run_confined(mut args: impl Iterator<Item = OsString>) -> ExitCode {
    let (Some(tool), Some(input), Some(output), Some(imatrix), Some(separator)) = (args.next(), args.next(), args.next(), args.next(), args.next()) else {
        eprintln!("cfa4-llm-worker: {CONFINE_QUANTIZE_ARG} needs <tool> <input> <output> <imatrix|-> -- arguments");
        return ExitCode::from(EXIT_REFUSED);
    };
    if separator != "--" {
        eprintln!("cfa4-llm-worker: {CONFINE_QUANTIZE_ARG} needs `--` before the tool arguments");
        return ExitCode::from(EXIT_REFUSED);
    }
    let tool = PathBuf::from(tool);
    let imatrix = (imatrix != "-").then(|| PathBuf::from(imatrix));
    let profile = profile(&tool, Path::new(&input), Path::new(&output), imatrix.as_deref());
    if let Err(e) = cfa4_sandbox::apply(&profile, Mode::Strict) {
        eprintln!("cfa4-llm-worker: llama-quantize cannot be confined: {e}");
        return ExitCode::from(EXIT_REFUSED);
    }
    let error = Command::new(&tool).args(args).exec();
    eprintln!("cfa4-llm-worker: cannot start llama-quantize: {error}");
    ExitCode::from(EXIT_REFUSED)
}
