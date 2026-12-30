//! Managed download, the model side (MM-F4, plan `CFA4-MODEL-MANAGER-001` §5, AC-21, AC-26).
//!
//! Pure planning and finishing; this crate has no network. The caller (a `cfa4-tasks` task type that
//! runs `cfa4-fetch`) turns a [`DownloadPlan`] into a fetch request, and calls [`finish_download`]
//! when the downloader reports done. Rules kept here:
//! - a plan exists only on the user's explicit command and only when the terms are accepted
//!   (`Acceptances::needs_acceptance`); there is no automatic download;
//! - a model whose source is gone is refused (the manager suggests a substitute instead);
//! - the staged file is named by its SHA-256, never by the source's name; only the extension is kept
//!   (ASCII letters and digits), because ONNX detection and modelscan need it;
//! - a file already in the store is not downloaded again (one copy per hash, D4);
//! - finishing runs the normal import steps (hash, format, structure, modelscan, quarantine);
//!   a wrong hash leaves the store untouched.
//!
//! Resume: the downloader keeps its `.part` file and continues it on the next run of the same plan.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::acceptance::Acceptances;
use crate::error::ModelError;
use crate::hash::Sha256Hex;
use crate::import::{ImportOutcome, ScanOverride, Scanner, import_staged};
use crate::location::StoreLocation;
use crate::manifest::is_safe_path;
use crate::package::{self, PackageOutcome, PackageReport, Staged};
use crate::record::ModelRecord;

/// One file the downloader must fetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedFile {
    /// Staging name: the SHA-256 of the file, with the artifact's extension if it is a plain one.
    pub name: String,
    pub url: String,
    pub sha256: Sha256Hex,
    pub size: u64,
}

/// What to download into the store's staging area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadPlan {
    /// The staging directory (absolute).
    pub dir: PathBuf,
    /// Files still missing; empty when the store already has every artifact.
    pub files: Vec<PlannedFile>,
}

/// A source file name that is safe to append to a base URL (unreserved characters only).
fn url_safe(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The staging name of an artifact. ONNX has no magic number and modelscan picks its scanner by
/// extension, so a bare hash would refuse every downloaded ONNX and unscanned pickle or HDF5 file.
/// `.part` is left out: the downloader reserves it.
fn staged_name(hash: &Sha256Hex, source_name: &str) -> String {
    let ext = Path::new(source_name)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| e.len() <= 16 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .map(str::to_ascii_lowercase)
        .filter(|e| e != "part");
    match ext {
        Some(ext) => format!("{}.{ext}", hash.as_str()),
        None => hash.as_str().to_owned(),
    }
}

/// Plans the download of `rec` into `store`, on the user's explicit command.
///
/// The artifact URL is `source.url` itself for a one-file model; for a model with several files
/// `source.url` must end with `/` and each file is `source.url` + its file name.
pub fn plan_download(rec: &ModelRecord, store: &StoreLocation, acceptances: &Acceptances, project: Option<&str>) -> Result<DownloadPlan, ModelError> {
    rec.validate()?;
    if rec.source.status.gone() {
        return Err(ModelError::Invalid { field: "source", reason: "the source is gone; choose a substitute" });
    }
    if acceptances.needs_acceptance(rec, project) {
        return Err(ModelError::NotAccepted(rec.id.as_str().to_owned()));
    }
    let single = rec.artifacts.len() == 1;
    if !single && !rec.source.url.ends_with('/') {
        return Err(ModelError::Invalid { field: "source url", reason: "a model with several files needs a base URL ending in /" });
    }
    let mut files: Vec<PlannedFile> = Vec::new();
    for a in &rec.artifacts {
        if store.store_path(&a.sha256).is_file() || files.iter().any(|f| f.sha256 == a.sha256) {
            continue;
        }
        let url = if single {
            rec.source.url.clone()
        } else {
            if !a.file_name.split('/').all(url_safe) || a.file_name.contains('/') && !is_safe_path(&a.file_name) {
                return Err(ModelError::Invalid { field: "file name", reason: "not usable in a URL" });
            }
            format!("{}{}", rec.source.url, a.file_name)
        };
        files.push(PlannedFile { name: staged_name(&a.sha256, &a.file_name), url, sha256: a.sha256.clone(), size: a.size_bytes });
    }
    Ok(DownloadPlan { dir: store.staging_dir(), files })
}

/// [`finish_download`] for a model folder ([`ModelRecord::is_package`]): the downloaded files, and
/// those the store already holds, are put together under staging `name` and checked as a whole. All
/// of it is installed or none of it. The downloads are removed from staging only once installed.
pub fn finish_package(
    store: &StoreLocation,
    rec: &ModelRecord,
    plan: &DownloadPlan,
    name: &str,
    overrides: &[ScanOverride],
) -> Result<(Staged, PackageReport, PackageOutcome), ModelError> {
    let downloaded: BTreeMap<_, _> = plan.files.iter().map(|f| (f.sha256.clone(), plan.dir.join(&f.name))).collect();
    let staged = package::assemble(rec.manifest()?, &downloaded, store, name)?;
    let report = package::check(staged.dir(), staged.manifest())?;
    let outcome = package::finish(store, &staged, &report, &rec.id, overrides)?;
    if matches!(outcome, PackageOutcome::Installed) {
        for path in downloaded.values() {
            // left over only costs space; the store has its own name for the file
            let _ = std::fs::remove_file(path);
        }
    }
    Ok((staged, report, outcome))
}

/// After the downloader reported done: every planned file goes through the same import steps as a
/// user import ([`import_staged`]: size, hash, format, structure, modelscan, quarantine, promotion).
/// One outcome per planned file, in order; a refusal or a quarantine does not stop the others, and
/// nothing is installed from a file that did not pass.
pub fn finish_download(
    store: &StoreLocation,
    rec: &ModelRecord,
    plan: &DownloadPlan,
    scanner: Option<&dyn Scanner>,
    overrides: &[ScanOverride],
) -> Result<Vec<ImportOutcome>, ModelError> {
    plan.files
        .iter()
        .map(|f| {
            let artifact = rec
                .artifacts
                .iter()
                .find(|a| a.sha256 == f.sha256)
                .ok_or(ModelError::Invalid { field: "planned file", reason: "not an artifact of the model" })?;
            import_staged(store, &f.name, &rec.id, artifact, scanner, overrides)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acceptance::Scope;
    use crate::format::ModelFormat;
    use crate::import::Refusal;
    use crate::import::ScanOutcome;
    use crate::license::LicenseText;
    use crate::record::tests::sample;
    use crate::state::SourceStatus;

    fn store(tag: &str) -> StoreLocation {
        let p = std::env::temp_dir().join(format!("cfa4-mm-dl-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        StoreLocation::choose(&p, 0).unwrap()
    }

    #[test]
    fn plans_one_staged_file_named_by_hash() {
        let st = store("plan");
        let rec = sample("a/b");
        let plan = plan_download(&rec, &st, &Acceptances::new(), None).unwrap();
        assert_eq!(plan.dir, st.staging_dir());
        assert_eq!(plan.files.len(), 1);
        assert_eq!(plan.files[0].name, format!("{}.onnx", "a".repeat(64)));
        assert_eq!(plan.files[0].url, "https://example.org/m");
    }

    #[test]
    fn unaccepted_terms_and_gone_sources_are_refused() {
        let st = store("refuse");
        let mut rec = sample("a/b");
        rec.license.weights = LicenseText::new("unknown").unwrap();
        let mut acc = Acceptances::new();
        assert!(matches!(plan_download(&rec, &st, &acc, None), Err(ModelError::NotAccepted(_))));
        acc.accept(&rec, Scope::Everywhere, 1, "warned");
        assert!(plan_download(&rec, &st, &acc, None).is_ok());
        rec.source.status = SourceStatus::Discontinued;
        assert!(plan_download(&rec, &st, &acc, None).is_err());
    }

    #[test]
    fn several_files_need_a_base_url_and_safe_names() {
        let st = store("multi");
        let mut rec = sample("a/b");
        let mut second = rec.artifacts[0].clone();
        second.file_name = "extra.onnx".into();
        second.sha256 = Sha256Hex::parse(&"b".repeat(64)).unwrap();
        rec.artifacts.push(second);
        assert!(plan_download(&rec, &st, &Acceptances::new(), None).is_err());
        rec.source.url = "https://example.org/m/".into();
        let plan = plan_download(&rec, &st, &Acceptances::new(), None).unwrap();
        assert_eq!(plan.files[1].url, "https://example.org/m/extra.onnx");
        rec.artifacts[1].file_name = "bad name?.onnx".into();
        assert!(plan_download(&rec, &st, &Acceptances::new(), None).is_err());
    }

    #[test]
    fn finish_checks_the_bytes_and_a_stored_file_is_not_fetched_again() {
        let st = store("finish");
        let json = br#"{"w":{"dtype":"F32","shape":[1],"data_offsets":[0,4]}}"#;
        let mut data = (json.len() as u64).to_le_bytes().to_vec();
        data.extend_from_slice(json);
        data.extend_from_slice(&[0; 4]);
        let h = crate::hash::sha256_reader(&data[..]).unwrap().0;
        let mut rec = sample("a/b");
        rec.artifacts[0].sha256 = h.clone();
        rec.artifacts[0].size_bytes = data.len() as u64;
        rec.artifacts[0].format = ModelFormat::Safetensors;
        let plan = plan_download(&rec, &st, &Acceptances::new(), None).unwrap();
        // The downloader wrote the wrong bytes: refused, store untouched.
        let staged = st.staging_dir().join(&plan.files[0].name);
        std::fs::write(&staged, b"other").unwrap();
        let out = finish_download(&st, &rec, &plan, None, &[]).unwrap();
        assert!(matches!(out[0], ImportOutcome::Refused { .. }));
        assert!(!st.store_path(&h).exists());
        std::fs::write(&staged, &data).unwrap();
        let out = finish_download(&st, &rec, &plan, None, &[]).unwrap();
        assert!(matches!(out[0], ImportOutcome::Installed { .. }), "{:?}", out[0]);
        // Now present: nothing left to download.
        assert!(plan_download(&rec, &st, &Acceptances::new(), None).unwrap().files.is_empty());
    }

    /// Plans `data` as the only artifact of a model called `file_name` and finishes the download.
    fn download_one(tag: &str, file_name: &str, format: ModelFormat, data: &[u8], scanner: Option<&dyn Scanner>) -> ImportOutcome {
        let st = store(tag);
        let mut rec = sample("a/b");
        rec.artifacts[0].file_name = file_name.into();
        rec.artifacts[0].format = format;
        rec.artifacts[0].sha256 = crate::hash::sha256_reader(data).unwrap().0;
        rec.artifacts[0].size_bytes = data.len() as u64;
        let plan = plan_download(&rec, &st, &Acceptances::new(), None).unwrap();
        std::fs::write(st.staging_dir().join(&plan.files[0].name), data).unwrap();
        finish_download(&st, &rec, &plan, scanner, &[]).unwrap().remove(0)
    }

    #[test]
    fn a_downloaded_onnx_model_installs() {
        let out = download_one("onnx", "model.ONNX", ModelFormat::Onnx, &[0x08, 0x07, 0x12, 0x00], None);
        assert!(matches!(out, ImportOutcome::Installed { .. }), "{out:?}");
    }

    #[test]
    fn a_downloaded_pickle_keeps_the_extension_the_scanner_selects_by() {
        struct NeedsExtension;
        impl Scanner for NeedsExtension {
            fn scan(&self, path: &Path) -> ScanOutcome {
                if path.extension().is_some_and(|e| e == "pt") { ScanOutcome::Clean } else { ScanOutcome::Unsupported }
            }
        }
        let out = download_one("pickle", "weights.pt", ModelFormat::Pickle, &[0x80, 0x04, 0x95, 0x2e], Some(&NeedsExtension));
        // scanned (the extension was kept), and still not installed (D23)
        assert!(matches!(out, ImportOutcome::Refused { reason: Refusal::NeedsConversion, .. }), "{out:?}");
    }

    #[test]
    fn only_a_plain_extension_reaches_the_staging_name() {
        let h = Sha256Hex::parse(&"c".repeat(64)).unwrap();
        for name in ["model", "model.part", "model.o-x", "model.\u{fc}x", "model.abcdefghijklmnopq", ".onnx"] {
            assert_eq!(staged_name(&h, name), h.as_str(), "{name}");
        }
        assert_eq!(staged_name(&h, "a.b.Onnx"), format!("{}.onnx", h.as_str()));
    }

    fn package_record() -> (ModelRecord, Vec<Vec<u8>>) {
        let header = br#"{"w":{"dtype":"F32","shape":[1],"data_offsets":[0,4]}}"#;
        let mut weights = (header.len() as u64).to_le_bytes().to_vec();
        weights.extend_from_slice(header);
        weights.extend_from_slice(&[0; 4]);
        let data = vec![weights, b"{}".to_vec()];
        let mut rec = sample("a/pkg");
        rec.source.url = "https://example.org/m/".into();
        let base = rec.artifacts[0].clone();
        rec.artifacts = [("unet/model.safetensors", ModelFormat::Safetensors), ("config.json", ModelFormat::Unknown)]
            .iter()
            .zip(&data)
            .map(|((name, format), bytes)| {
                let (sha256, size_bytes) = crate::hash::sha256_reader(&bytes[..]).unwrap();
                crate::record::Artifact { file_name: (*name).into(), format: *format, sha256, size_bytes, ..base.clone() }
            })
            .collect();
        (rec, data)
    }

    #[test]
    fn a_downloaded_package_is_installed_as_a_whole() {
        let st = store("package");
        let (rec, data) = package_record();
        let plan = plan_download(&rec, &st, &Acceptances::new(), None).unwrap();
        assert_eq!(plan.files[0].url, "https://example.org/m/unet/model.safetensors");
        // one file short: nothing is installed, the download stays for the retry
        std::fs::write(plan.dir.join(&plan.files[0].name), &data[0]).unwrap();
        assert!(finish_package(&st, &rec, &plan, "p1", &[]).is_err());
        assert!(!st.store_path(&rec.artifacts[0].sha256).exists());
        assert!(plan.dir.join(&plan.files[0].name).is_file());

        std::fs::write(plan.dir.join(&plan.files[1].name), &data[1]).unwrap();
        let (_, report, outcome) = finish_package(&st, &rec, &plan, "p2", &[]).unwrap();
        assert!(matches!(outcome, PackageOutcome::Installed), "{:?}", report.findings);
        assert!(rec.artifacts.iter().all(|a| st.store_path(&a.sha256).is_file()));
        assert!(!plan.dir.join(&plan.files[0].name).exists());
        // everything is in the store now: nothing to fetch, and the check still runs
        let again = plan_download(&rec, &st, &Acceptances::new(), None).unwrap();
        assert!(again.files.is_empty());
        assert!(matches!(finish_package(&st, &rec, &again, "p3", &[]).unwrap().2, PackageOutcome::Installed));
    }
}
