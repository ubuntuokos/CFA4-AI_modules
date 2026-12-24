// SPDX-License-Identifier: GPL-3.0-or-later
//! Installed worker manifests (CFA4-MODEL-MANAGER-001 13.3 point 1, D12, AC-29).
//!
//! The SDK manifests (TOML, manifest versions 1 to 8) of the installed workers are read from a
//! list of directories in priority order. This module only reads: nothing in a manifest is run,
//! opened or downloaded. A manifest that is too large, broken or repeats an implementation is
//! skipped with its reason and the others are still loaded. Directory read order never changes
//! the result.
//!
//! Only the fields the catalogue and the route selection need are typed here; the full schema
//! check is the SDK's. `paths`, `resources`, `license` and `weights` are kept as TOML values.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Largest manifest file read.
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
/// Most manifest files looked at over all directories.
pub const MAX_MANIFESTS: usize = 256;
/// Most entries of one directory looked at.
const MAX_DIR_ENTRIES: usize = 4096;
/// Highest manifest version understood.
const MAX_MANIFEST_VERSION: u32 = 8;
/// Most languages one manifest may list (SDK schema).
const MAX_LANGUAGES: usize = 512;

/// The `[capability]` table.
#[derive(Debug, Clone, Deserialize)]
pub struct Capability {
    /// `AI-nnn` or `AU-nnn`.
    pub id: String,
    /// The implementation slug (`align-wav2vec2`).
    #[serde(rename = "impl")]
    pub implementation: String,
    /// `major.minor.patch`.
    pub version: String,
    /// Display name, when the manifest has one.
    #[serde(default)]
    pub name: Option<String>,
    /// BCP 47 tags; `None` when the manifest lists none.
    #[serde(default)]
    pub languages: Option<Vec<String>>,
}

/// One worker manifest.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkerManifest {
    pub manifest_version: u32,
    pub capability: Capability,
    pub runtime: toml::Table,
    pub io: toml::Table,
    pub resources: toml::Table,
    pub license: toml::Table,
    #[serde(default)]
    pub weights: Vec<toml::Table>,
    #[serde(default)]
    pub paths: Vec<toml::Table>,
    #[serde(default)]
    pub tiers: Option<toml::Table>,
    #[serde(default)]
    pub behavior: Option<toml::Table>,
    #[serde(default)]
    pub params: Option<toml::Table>,
}

/// A loaded manifest and the file it came from.
#[derive(Debug, Clone)]
pub struct InstalledManifest {
    pub file: PathBuf,
    pub manifest: WorkerManifest,
}

/// A file that was left out, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub file: PathBuf,
    pub reason: String,
}

/// The result of one scan.
#[derive(Debug, Default)]
pub struct ManifestSet {
    /// Ordered by (capability id, implementation).
    pub installed: Vec<InstalledManifest>,
    pub skipped: Vec<Skipped>,
}

/// The standard directories, the packaged one first: `<prefix>/share/cfa4/workers` beside the
/// running binary (`<prefix>/bin/…`), then `$XDG_DATA_HOME/cfa4/workers`, which defaults to
/// `$HOME/.local/share`. A relative XDG or home path is ignored.
pub fn default_dirs(exe: Option<&Path>, xdg_data_home: Option<OsString>, home: Option<OsString>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(prefix) = exe.and_then(Path::parent).and_then(Path::parent) {
        dirs.push(prefix.join("share/cfa4/workers"));
    }
    let absolute = |v: Option<OsString>| v.map(PathBuf::from).filter(|p| p.is_absolute());
    if let Some(data) = absolute(xdg_data_home).or_else(|| absolute(home).map(|h| h.join(".local/share"))) {
        dirs.push(data.join("cfa4/workers"));
    }
    dirs
}

/// Reads the `*.toml` manifests of `dirs`; an earlier directory wins a repeated implementation.
/// A missing directory is not an error.
pub fn scan(dirs: &[PathBuf]) -> ManifestSet {
    let mut set = ManifestSet::default();
    let mut seen: BTreeMap<(String, String), InstalledManifest> = BTreeMap::new();
    let mut looked_at = 0usize;
    for dir in dirs {
        let files = match list(dir) {
            Ok(files) => files,
            Err(reason) => {
                set.skipped.push(Skipped { file: dir.clone(), reason });
                continue;
            }
        };
        for file in files {
            if looked_at >= MAX_MANIFESTS {
                set.skipped.push(Skipped { file, reason: format!("more than {MAX_MANIFESTS} manifests") });
                break;
            }
            looked_at = looked_at.saturating_add(1);
            match read(&file) {
                Ok(manifest) => {
                    let key = (manifest.capability.id.clone(), manifest.capability.implementation.clone());
                    if let Some(first) = seen.get(&key) {
                        let reason = format!("{} {} is already defined by {}", key.0, key.1, first.file.display());
                        set.skipped.push(Skipped { file, reason });
                    } else {
                        seen.insert(key, InstalledManifest { file, manifest });
                    }
                }
                Err(reason) => set.skipped.push(Skipped { file, reason }),
            }
        }
    }
    set.installed = seen.into_values().collect();
    set
}

/// The `*.toml` paths of one directory, sorted by name.
fn list(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("directory not readable: {e}")),
    };
    let mut files = Vec::new();
    for (n, entry) in entries.enumerate() {
        if n >= MAX_DIR_ENTRIES {
            return Err(format!("directory has more than {MAX_DIR_ENTRIES} entries"));
        }
        let path = entry.map_err(|e| format!("directory not readable: {e}"))?.path();
        if path.extension().is_some_and(|x| x == "toml") {
            files.push(path);
        }
    }
    files.sort();
    Ok(files)
}

fn read(file: &Path) -> Result<WorkerManifest, String> {
    // Checked before opening: opening a FIFO would block.
    let meta = std::fs::metadata(file).map_err(|e| format!("not readable: {e}"))?;
    if !meta.is_file() {
        return Err("not a regular file".into());
    }
    let mut text = String::new();
    File::open(file).and_then(|f| f.take(MAX_MANIFEST_BYTES.saturating_add(1)).read_to_string(&mut text)).map_err(|e| format!("not readable: {e}"))?;
    if text.len() as u64 > MAX_MANIFEST_BYTES {
        return Err("larger than 1 MiB".into());
    }
    parse(&text)
}

/// Parses and checks one manifest text.
pub fn parse(text: &str) -> Result<WorkerManifest, String> {
    let m: WorkerManifest = toml::from_str(text).map_err(|e| format!("not a worker manifest: {}", e.message()))?;
    if m.manifest_version == 0 || m.manifest_version > MAX_MANIFEST_VERSION {
        return Err(format!("manifest version {} is not supported", m.manifest_version));
    }
    let c = &m.capability;
    let id_ok = matches!(c.id.as_bytes(), [b'A', b'I' | b'U', b'-', a, b, d] if a.is_ascii_digit() && b.is_ascii_digit() && d.is_ascii_digit());
    if !id_ok {
        return Err("capability.id is not AI-nnn or AU-nnn".into());
    }
    let slug_ok = c.implementation.len() <= 64
        && c.implementation.bytes().next().is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && c.implementation.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !slug_ok {
        return Err("capability.impl is not a lowercase slug".into());
    }
    let mut parts = c.version.split('.');
    let number = |p: Option<&str>| p.is_some_and(|p| !p.is_empty() && p.len() <= 9 && p.bytes().all(|b| b.is_ascii_digit()));
    if !(number(parts.next()) && number(parts.next()) && number(parts.next()) && parts.next().is_none()) {
        return Err("capability.version is not major.minor.patch".into());
    }
    if c.name.as_ref().is_some_and(|n| n.is_empty() || n.chars().count() > 120 || n.chars().any(char::is_control)) {
        return Err("capability.name is empty, too long or has control characters".into());
    }
    if let Some(languages) = &c.languages {
        let tag = |l: &String| !l.is_empty() && l.len() <= 64 && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        if languages.is_empty() || languages.len() > MAX_LANGUAGES || !languages.iter().all(tag) {
            return Err("capability.languages is not a list of language tags".into());
        }
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn text(id: &str, implementation: &str) -> String {
        format!(
            "manifest_version = 2\n[capability]\nid = \"{id}\"\nimpl = \"{implementation}\"\nversion = \"0.1.0\"\nshape = \"a->b\"\nscope = \"clip\"\n\
             [runtime]\nkind = \"onnx\"\n[io]\ninputs = []\noutputs = []\n[resources]\nvram_mb = {{ \"any\" = 1 }}\n[license]\n"
        )
    }

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let p = std::env::temp_dir().join(format!("cfa4-manifest-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn put(&self, name: &str, body: &str) -> &Self {
            std::fs::write(self.0.join(name), body).unwrap();
            self
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn bad_oversize_and_repeated_manifests_are_skipped_with_a_reason() {
        let packaged = Dir::new();
        packaged.put("b.toml", &text("AU-037", "align")).put("broken.toml", "manifest_version = ").put("note.txt", "x");
        packaged.put("big.toml", &"#".repeat(MAX_MANIFEST_BYTES as usize + 1));
        std::fs::create_dir(packaged.0.join("dir.toml")).unwrap();
        let user = Dir::new();
        user.put("a.toml", &text("AU-037", "align")).put("c.toml", &text("AI-091", "upscale"));
        let set = scan(&[packaged.0.clone(), user.0.clone(), user.0.join("missing")]);
        let got: Vec<_> = set.installed.iter().map(|m| (m.manifest.capability.id.as_str(), m.file.clone())).collect();
        assert_eq!(got, [("AI-091", user.0.join("c.toml")), ("AU-037", packaged.0.join("b.toml"))]);
        let mut skipped: Vec<_> = set.skipped.iter().filter_map(|s| s.file.file_name()?.to_str()).collect();
        skipped.sort_unstable();
        assert_eq!(skipped, ["a.toml", "big.toml", "broken.toml", "dir.toml"]);
        assert!(set.skipped.iter().all(|s| !s.reason.is_empty()));
    }

    #[test]
    fn at_most_the_limit_is_read() {
        let d = Dir::new();
        for n in 0..=MAX_MANIFESTS {
            d.put(&format!("{n:04}.toml"), &text("AI-001", &format!("i{n}")));
        }
        let set = scan(std::slice::from_ref(&d.0));
        assert_eq!(set.installed.len(), MAX_MANIFESTS);
        assert_eq!(set.skipped.len(), 1);
    }

    #[test]
    fn hostile_fields_are_refused() {
        assert!(parse(&text("AU-037", "align")).is_ok());
        for bad in [
            text("AU-37", "align"),
            text("XX-037", "align"),
            text("AU-037", "../x"),
            text("AU-037", ""),
            text("AU-037", "align").replace("0.1.0", "1.0"),
            text("AU-037", "align").replace("manifest_version = 2", "manifest_version = 9"),
            text("AU-037", "align").replace("scope = \"clip\"", "languages = []"),
            format!("surprise = 1\n{}", text("AU-037", "align")),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn default_dirs_ignore_relative_paths() {
        let dirs = default_dirs(Some(Path::new("/opt/cfa4/bin/cfa4")), Some("relative".into()), Some("/home/u".into()));
        assert_eq!(dirs, [PathBuf::from("/opt/cfa4/share/cfa4/workers"), PathBuf::from("/home/u/.local/share/cfa4/workers")]);
    }
}
