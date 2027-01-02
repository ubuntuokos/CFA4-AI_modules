//! The pinned GPU build of ONNX Runtime (CFA4-MODEL-RUNTIME-MANAGER-001 3.2, MR-29 a).
//!
//! ONNX Runtime finds `libonnxruntime_providers_*.so` next to the path its own library was loaded from.
//! The user installed those files and may replace them at any time, so they are not loaded in place: each
//! is copied into a directory only this user can write (`${XDG_CACHE_HOME:-~/.cache}/cfa4/onnxruntime/<package>`),
//! the **copy** is checked against the hash pinned in `packaging/onnxruntime-version.env`, and only a checked
//! copy gets the library's name. A mismatch or a missing file is an error; nothing is loaded.

use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use crate::library::{MAX_LIB_BYTES, open_checked};

const PINS: &str = include_str!("../../../packaging/onnxruntime-version.env");

/// The package's files and their SHA-256; the first one is `libonnxruntime` itself.
pub struct GpuPackage {
    name: String,
    files: Vec<(String, String)>,
}

fn pin<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
}

/// The GPU package recorded in the build's pin file.
pub fn pinned() -> Option<GpuPackage> {
    parse(PINS)
}

fn parse(text: &str) -> Option<GpuPackage> {
    let version = pin(text, "CFA4_ONNXRUNTIME_VERSION")?;
    let files = [
        (format!("libonnxruntime.so.{version}"), "LIB"),
        ("libonnxruntime_providers_shared.so".to_owned(), "PROVIDERS_SHARED"),
        ("libonnxruntime_providers_cuda.so".to_owned(), "PROVIDERS_CUDA"),
        ("libonnxruntime_providers_tensorrt.so".to_owned(), "PROVIDERS_TENSORRT"),
    ]
    .into_iter()
    .map(|(file, key)| Some((file, pin(text, &format!("CFA4_ONNXRUNTIME_GPU_{key}_SHA256"))?.to_owned())))
    .collect::<Option<Vec<_>>>()?;
    Some(GpuPackage { name: pin(text, "CFA4_ONNXRUNTIME_GPU_PACKAGE")?.to_owned(), files })
}

/// `${XDG_CACHE_HOME:-$HOME/.cache}/cfa4/onnxruntime`; relative values are ignored.
pub fn cache_root() -> Result<PathBuf, String> {
    let dir = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    dir("XDG_CACHE_HOME")
        .or_else(|| dir("HOME").map(|h| h.join(".cache")))
        .map(|c| c.join("cfa4/onnxruntime"))
        .ok_or_else(|| "neither XDG_CACHE_HOME nor HOME names a directory for the checked copy of the GPU libraries".to_owned())
}

impl GpuPackage {
    /// Whether `sha256` is the hash of this package's `libonnxruntime`.
    pub fn is_library(&self, sha256: &str) -> bool {
        self.files.first().is_some_and(|(_, want)| want == sha256)
    }

    /// Puts a checked copy of every file of the package under `root` and returns the path of the copied
    /// `libonnxruntime`. The source files are those beside `library`. A copy that is already there and
    /// still matches is kept; anything else is replaced.
    pub fn stage(&self, library: &Path, root: &Path) -> Result<PathBuf, String> {
        let library = fs::canonicalize(library).map_err(|e| format!("the ONNX Runtime library cannot be opened: {e}"))?;
        let source = library.parent().ok_or("the ONNX Runtime library has no directory")?;
        let dir = private_dir(&root.join(&self.name))?;
        for (index, (name, want)) in self.files.iter().enumerate() {
            let target = dir.join(name);
            if open_checked(&target, want, name, "the pinned hash").is_ok() {
                continue;
            }
            let from = if index == 0 { library.clone() } else { source.join(name) };
            copy_checked(&from, &target, name, want)?;
        }
        let first = self.files.first().ok_or("the GPU package lists no file")?;
        Ok(dir.join(&first.0))
    }
}

/// The directory, created with mode 0700; refused unless it is a real directory of this user that nobody else can enter.
fn private_dir(dir: &Path) -> Result<PathBuf, String> {
    let fail = |e: std::io::Error| format!("the library cache {}: {e}", dir.display());
    fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(fail)?;
    let meta = fs::symlink_metadata(dir).map_err(fail)?;
    // `/proc/self` belongs to the user the process runs as
    let me = fs::metadata("/proc/self").map_err(fail)?.uid();
    if !meta.is_dir() || meta.uid() != me || meta.mode() & 0o077 != 0 {
        return Err(format!("the library cache {} is not a private directory of this user (mode 0700)", dir.display()));
    }
    Ok(dir.to_path_buf())
}

/// Copies `from` to a temporary file beside `target`, checks the copy and gives it the target's name.
fn copy_checked(from: &Path, target: &Path, name: &str, want: &str) -> Result<(), String> {
    let temp = target.with_file_name(format!(".{name}.{}", std::process::id()));
    let result = (|| {
        let fail = |e: std::io::Error| format!("the {name} cannot be copied: {e}");
        let source = File::open(from).map_err(fail)?;
        if !source.metadata().map_err(fail)?.is_file() {
            return Err(format!("the {name} is not a regular file"));
        }
        let _ = fs::remove_file(&temp);
        let mut copy = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temp).map_err(fail)?;
        std::io::copy(&mut source.take(MAX_LIB_BYTES.saturating_add(1)), &mut copy).map_err(fail)?;
        drop(copy);
        open_checked(&temp, want, name, "the pinned hash")?;
        fs::rename(&temp, target).map_err(fail)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use sha2::{Digest, Sha256};

    use super::*;

    fn sha(b: &[u8]) -> String {
        Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
    }

    /// A made-up package of two files in a temporary directory.
    fn fixture() -> (tempfile::TempDir, GpuPackage, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("lib");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("libmain.so"), b"main").unwrap();
        fs::write(source.join("libprov.so"), b"provider").unwrap();
        let package = GpuPackage { name: "pkg".into(), files: vec![("libmain.so".into(), sha(b"main")), ("libprov.so".into(), sha(b"provider"))] };
        let root = tmp.path().join("cache");
        (tmp, package, source.join("libmain.so"), root)
    }

    #[test]
    fn the_build_pins_a_complete_gpu_package() {
        let package = pinned().unwrap();
        assert_eq!(package.files.len(), 4);
        assert!(package.files.iter().all(|(_, h)| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())));
        assert!(package.is_library(&package.files[0].1));
        // the CPU library is not the GPU one: it keeps the descriptor-based load
        assert!(!package.is_library(pin(PINS, "CFA4_ONNXRUNTIME_LIB_SHA256").unwrap()));
    }

    #[test]
    fn every_file_is_copied_into_a_private_directory_and_a_changed_copy_is_replaced() {
        let (_tmp, package, library, root) = fixture();
        let staged = package.stage(&library, &root).unwrap();
        assert_eq!(staged, root.join("pkg/libmain.so"));
        assert_eq!(fs::read(root.join("pkg/libprov.so")).unwrap(), b"provider");
        assert_eq!(fs::metadata(root.join("pkg")).unwrap().permissions().mode() & 0o777, 0o700);
        fs::write(root.join("pkg/libprov.so"), b"tampered").unwrap();
        package.stage(&library, &root).unwrap();
        assert_eq!(fs::read(root.join("pkg/libprov.so")).unwrap(), b"provider");
    }

    #[test]
    fn a_replaced_or_missing_source_file_is_refused_and_leaves_nothing_behind() {
        let (_tmp, package, library, root) = fixture();
        fs::write(library.with_file_name("libprov.so"), b"someone else's").unwrap();
        let e = package.stage(&library, &root).unwrap_err();
        assert!(e.contains("does not match its pinned SHA-256"), "{e}");
        assert_eq!(fs::read_dir(root.join("pkg")).unwrap().count(), 1, "only the checked library");
        fs::remove_file(library.with_file_name("libprov.so")).unwrap();
        assert!(package.stage(&library, &root).unwrap_err().contains("cannot be copied"));
    }

    #[test]
    fn a_cache_directory_others_can_enter_is_refused() {
        let (_tmp, package, library, root) = fixture();
        fs::create_dir_all(root.join("pkg")).unwrap();
        fs::set_permissions(root.join("pkg"), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(package.stage(&library, &root).unwrap_err().contains("not a private directory"));
        assert!(!root.join("pkg/libmain.so").exists());
    }
}
