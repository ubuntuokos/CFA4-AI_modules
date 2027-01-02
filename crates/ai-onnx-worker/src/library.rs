//! The check every native runtime library passes before it is loaded: a regular file of bounded size
//! whose SHA-256 is the one recorded when the user chose it.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

/// Largest library accepted, in bytes.
pub(crate) const MAX_LIB_BYTES: u64 = 512 * 1024 * 1024;

/// Opens the library and checks its size and SHA-256 through the same handle.
/// `what` names the library and `variable` the setting that holds the wanted hash, for the messages.
pub fn open_checked(path: &Path, want: &str, what: &str, variable: &str) -> Result<File, String> {
    if want.len() != 64 || !want.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err(format!("{variable} must be 64 lowercase hex characters"));
    }
    let mut file = File::open(path).map_err(|e| format!("the {what} cannot be opened: {e}"))?;
    let meta = file.metadata().map_err(|e| format!("the {what}: {e}"))?;
    if !meta.is_file() || meta.len() > MAX_LIB_BYTES {
        return Err(format!("the {what} is not a regular file or is too large"));
    }
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut total: u64 = 0;
    loop {
        let n = file.read(&mut buf).map_err(|e| format!("the {what}: {e}"))?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > MAX_LIB_BYTES {
            return Err(format!("the {what} is too large"));
        }
        hasher.update(buf.get(..n).unwrap_or_default());
    }
    let got: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != want {
        return Err(format!("the {what} does not match its pinned SHA-256"));
    }
    Ok(file)
}
