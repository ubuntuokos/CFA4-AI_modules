//! The three model packages the engine runs itself (CFA4-MODEL-MANAGER-001 1.6, 16.2): Whisper
//! (transcription), Silero VAD (speech detection) and the natural voices.
//!
//! `models.builtin.list` reads only: no network, no database, no hashing (a file of the right size
//! counts as installed; the hash is checked when the model is loaded). The terms are accepted with
//! the `human_only` `models.license.accept`, a run is allowed with the `human_only`
//! `models.run.approve`.

use cfa4_ai_models::{
    Artifact, LicenseInfo, LicenseText, ModelFormat, ModelId, ModelRecord, ModelState, Revision, Sha256Hex, Source, SourceStatus, SourceTrust,
};
use cfa4_speech::models::ModelInfo;
use cfa4_tts as tts;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, always, bad};
use crate::{EngineError, Result, Session};

/// The run-approval module ids (16.2).
pub const TRANSCRIBE: &str = "transcript.generate";
pub const VAD: &str = "audio.vad";
pub const VOICES: &str = "tts.voices";

fn err(what: &str, e: impl std::fmt::Display) -> EngineError {
    EngineError::Other(format!("the {what} record: {e}"))
}

/// A Whisper catalogue model as a model-manager record. Only the weights are artifacts (a record
/// holds no other file, and acceptance and run approval are tied to the first artifact's hash).
pub(crate) fn whisper_record(m: &ModelInfo) -> Result<ModelRecord> {
    let e = |x: &dyn std::fmt::Display| err("speech model", x);
    let text = |s: &str| LicenseText::new(s).map_err(|x| e(&x));
    let artifacts = m
        .files
        .iter()
        .filter(|f| f.name.ends_with(".safetensors"))
        .map(|f| {
            Ok(Artifact {
                file_name: f.name.to_owned(),
                format: ModelFormat::Safetensors,
                sha256: Sha256Hex::parse(f.sha256).map_err(|x| e(&x))?,
                size_bytes: f.size,
                precision: None,
                quantization: None,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    // the pinned Hugging Face revision is part of every file's URL
    let revision = m.files.first().and_then(|f| f.url.split("/resolve/").nth(1)).and_then(|r| r.split('/').next()).unwrap_or("pinned");
    Ok(ModelRecord {
        id: ModelId::new(&format!("openai/{}", m.id)).map_err(|x| e(&x))?,
        family: "Whisper".into(),
        revision: Revision::new(revision).map_err(|x| e(&x))?,
        source: Source { url: m.source.to_owned(), trust: SourceTrust::Canonical, status: SourceStatus::Ok },
        license: LicenseInfo { weights: text("MIT")?, dataset: text("MIT")?, code: text("MIT")?, dependencies: text("MIT OR Apache-2.0 (candle)")? },
        artifacts,
        capabilities: vec!["audio.transcribe".into()],
        state: ModelState::Discovered,
        vram_mib: None,
        behaviour: None,
        ram_mib: None,
    })
}

/// Every built-in record.
fn records() -> Result<Vec<ModelRecord>> {
    let mut out = cfa4_speech::models::catalogue().iter().map(whisper_record).collect::<Result<Vec<_>>>()?;
    out.push(crate::silence::vad_record()?);
    out.push(crate::narration::package_record()?);
    Ok(out)
}

/// The folder (under the models folder) and the file names of the built-in model with this record id.
pub(crate) fn files_of(id: &str) -> Result<Option<(&'static str, Vec<&'static str>)>> {
    for m in cfa4_speech::models::catalogue() {
        if whisper_record(m)?.id.as_str() == id {
            return Ok(Some((m.id, m.files.iter().map(|f| f.name).collect())));
        }
    }
    let v = &cfa4_speech::vad::silero::MODEL;
    if crate::silence::vad_record()?.id.as_str() == id {
        return Ok(Some((v.id, v.files.iter().map(|f| f.name).collect())));
    }
    if crate::narration::package_record()?.id.as_str() == id {
        return Ok(Some((tts::catalog::PACKAGE_ID, tts::catalog::FILES.iter().map(|f| f.name).collect())));
    }
    Ok(None)
}

/// Deletes the named files of the model folder `root/sub`, then the folder if nothing else is in it.
/// A link is deleted as a link, never followed; a model folder that is itself a link is refused.
pub(crate) fn delete_files(root: &std::path::Path, sub: &str, names: &[&str], cmd: &str) -> Result<usize> {
    let dir = root.join(sub);
    match std::fs::symlink_metadata(&dir) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Err(bad(cmd, "the model folder is a link or a file: nothing was deleted")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(bad(cmd, format!("the model folder: {e}"))),
    }
    let mut gone = 0usize;
    for name in names {
        match std::fs::remove_file(dir.join(name)) {
            Ok(()) => gone = gone.saturating_add(1),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(bad(cmd, format!("deleting `{name}`: {e}"))),
        }
    }
    // only an empty folder goes; other files in it are not ours
    let _ = std::fs::remove_dir(&dir);
    Ok(gone)
}

/// Whether `rec` is exactly one of the built-in records (a look-alike is not).
pub(crate) fn is_builtin(rec: &ModelRecord) -> bool {
    records().is_ok_and(|all| all.contains(rec))
}

/// Refuses a download until the user has accepted the package's terms.
pub(crate) fn require_acceptance(s: &Session, rec: &ModelRecord, cmd: &str) -> Result<()> {
    if s.prefs.model_acceptances.is_accepted(rec, None) {
        return Ok(());
    }
    Err(bad(cmd, "MODEL_NOT_ACCEPTED: read and accept the model's licence first (`models.builtin.list`, then `models.license.accept` from the GUI)"))
}

/// Refuses to load a model until the user has allowed it for `module` (16.2/3). The approval is
/// tied to the weights hash, so other weights need a new one.
pub(crate) fn require_run(s: &Session, rec: &ModelRecord, module: &str, cmd: &str) -> Result<()> {
    if s.prefs.model_run_approvals.is_approved(rec, module) {
        return Ok(());
    }
    Err(bad(cmd, "MODEL_NOT_APPROVED: the model may not run until it is allowed in the app (`models.builtin.list`, then `models.run.approve` from the GUI)"))
}

fn present(dir: Option<&std::path::Path>, m: &ModelInfo) -> bool {
    dir.is_some_and(|d| {
        let d = cfa4_speech::models::model_dir(d, m);
        m.files.iter().all(|f| std::fs::metadata(d.join(f.name)).is_ok_and(|x| x.is_file() && x.len() == f.size))
    })
}

#[allow(clippy::too_many_arguments)]
fn entry(s: &Session, id: &str, name: &str, size: u64, license: &str, license_url: &str, rec: &ModelRecord, installed: bool, module: &str) -> Value {
    json!({
        "id": id,
        "name": name,
        "size": size,
        "license": license,
        "licenseUrl": license_url,
        "source": rec.source.url,
        "installed": installed,
        "accepted": s.prefs.model_acceptances.is_accepted(rec, None),
        "module": module,
        "approved": s.prefs.model_run_approvals.is_approved(rec, module),
        "record": rec,
    })
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    let dir = crate::transcript::models_dir();
    let mut entries = Vec::new();
    for m in cfa4_speech::models::catalogue() {
        let mut e = entry(s, m.id, m.name, m.size(), m.license, m.license_url, &whisper_record(m)?, present(dir.as_deref(), m), TRANSCRIBE);
        if let Some(o) = e.as_object_mut() {
            o.insert("selected".into(), json!(m.id == s.prefs.media_analysis.whisper_model));
            o.insert("available".into(), json!(cfa4_speech::available()));
            o.insert("download".into(), json!({"command": "transcript.downloadModel", "params": {"model": m.id}}));
        }
        entries.push(e);
    }
    let v = &cfa4_speech::vad::silero::MODEL;
    let mut e = entry(s, v.id, v.name, v.size(), v.license, v.license_url, &crate::silence::vad_record()?, present(dir.as_deref(), v), VAD);
    if let Some(o) = e.as_object_mut() {
        o.insert("available".into(), json!(cfg!(feature = "silero")));
        o.insert("download".into(), json!({"command": "speech.downloadVadModel", "params": {}}));
    }
    entries.push(e);
    let installed = dir.as_deref().is_some_and(tts::catalog::installed);
    let mut e = entry(
        s,
        tts::catalog::PACKAGE_ID,
        tts::catalog::PACKAGE_NAME,
        tts::catalog::size(),
        tts::catalog::LICENSE,
        tts::catalog::SOURCE,
        &crate::narration::package_record()?,
        installed,
        VOICES,
    );
    if let Some(o) = e.as_object_mut() {
        o.insert("available".into(), json!(cfg!(feature = "neural-voices")));
        o.insert("download".into(), json!({"command": "tts.downloadVoices", "params": {}}));
    }
    entries.push(e);
    Ok(json!({"entries": entries}))
}

pub fn commands() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: "models.builtin.list",
        label: "Built-in Models",
        menu: &[],
        shortcut: None,
        params: "{}",
        enabled: always,
        run: list,
        journal: false,
    }]
}
