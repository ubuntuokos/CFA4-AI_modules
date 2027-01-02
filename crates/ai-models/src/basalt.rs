//! Structural check of a `.basalt` pack (CFA4-AMPERITE-INTEGRATION-001 §20.7, §25.2): header,
//! section table, and for a multi-part pack every part and the `pack_id`. The section contents
//! are not hashed again; no model name or family is looked at.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

const HEADER: usize = 64 * 1024;
const FIXED: usize = 64;
const SECTION: usize = 128;
const PART: usize = 40;
const MAX_SECTIONS: usize = 511;
const MAX_PARTS: usize = 99;

struct Head {
    bytes: Vec<u8>,
    size: u64,
    version: u32,
    sections: usize,
    part: u8,
    extra: usize,
}

fn array<const N: usize>(b: &[u8], at: usize) -> Option<[u8; N]> {
    b.get(at..at.checked_add(N)?)?.try_into().ok()
}

fn read_head(path: &Path) -> Result<Head, String> {
    let unreadable = |e: std::io::Error| format!("{}: {e}", path.display());
    let file = File::open(path).map_err(unreadable)?;
    let size = file.metadata().map_err(unreadable)?.len();
    let mut bytes = Vec::new();
    file.take(HEADER as u64).read_to_end(&mut bytes).map_err(unreadable)?;
    let bad = || format!("{}: not a .basalt pack (bad or short header)", path.display());
    if bytes.len() < FIXED || !bytes.starts_with(b"BASALTMF") {
        return Err(bad());
    }
    let version = u32::from_le_bytes(array(&bytes, 8).ok_or_else(bad)?);
    let sections = u32::from_le_bytes(array(&bytes, 12).ok_or_else(bad)?) as usize;
    let file_bytes = u64::from_le_bytes(array(&bytes, 16).ok_or_else(bad)?);
    let [part, extra] = array(&bytes, 24).ok_or_else(bad)?;
    if !matches!(version, 2 | 3) || sections > MAX_SECTIONS {
        return Err(format!("{}: unsupported .basalt version or section count", path.display()));
    }
    if file_bytes != size {
        return Err(format!("{}: truncated or extended (header says {file_bytes} bytes, file has {size})", path.display()));
    }
    Ok(Head { bytes, size, version, sections, part, extra: usize::from(extra) })
}

/// `NAME-01.basalt` → `NAME-0k.basalt`.
fn part_path(first: &Path, number: usize) -> Option<PathBuf> {
    let stem = first.file_name()?.to_str()?.strip_suffix("-01.basalt")?;
    Some(first.with_file_name(format!("{stem}-{number:02}.basalt")))
}

/// Checks the pack that starts at `path`; returns the number of files it consists of.
pub fn check_pack(path: &Path) -> Result<usize, String> {
    let head = read_head(path)?;
    let bad = |what: &str| format!("{}: {what}", path.display());
    if head.part != 0 {
        return Err(bad("not part 1 of the pack"));
    }
    let parts = head.extra + 1;
    let table_end = FIXED + head.sections * SECTION;
    if parts > MAX_PARTS || table_end + head.extra * PART > HEADER.min(head.bytes.len()) {
        return Err(bad("the section or part table does not fit in the header"));
    }
    if head.extra > 0 && head.version < 3 {
        return Err(bad("a version 2 pack has no parts"));
    }
    let pack_id: [u8; 32] = array(&head.bytes, 32).ok_or_else(|| bad("short header"))?;
    let mut sizes = vec![head.size];
    for k in 0..head.extra {
        let size = u64::from_le_bytes(array(&head.bytes, table_end + k * PART).ok_or_else(|| bad("short part table"))?);
        let next = part_path(path, k + 2).ok_or_else(|| bad("the first part of a multi-part pack must be named NAME-01.basalt"))?;
        let other = read_head(&next)?;
        let same = array::<32>(&other.bytes, 32) == Some(pack_id) && usize::from(other.part) == k + 1 && other.extra == head.extra;
        if !same || other.size != size {
            return Err(format!("{}: not a part of this pack", next.display()));
        }
        sizes.push(size);
    }
    let mut id = Sha256::new();
    for k in 0..head.sections {
        let at = FIXED + k * SECTION;
        let entry = head.bytes.get(at..at + SECTION).ok_or_else(|| bad("short section table"))?;
        let name = entry.get(..64).unwrap_or_default().split(|b| *b == 0).next().unwrap_or_default();
        let offset = u64::from_le_bytes(array(entry, 64).ok_or_else(|| bad("short section"))?);
        let bytes = u64::from_le_bytes(array(entry, 72).ok_or_else(|| bad("short section"))?);
        let [part] = array(entry, 112).ok_or_else(|| bad("short section"))?;
        let size = sizes.get(usize::from(part)).ok_or_else(|| bad("a section names a part that does not exist"))?;
        if offset.checked_add(bytes).is_none_or(|end| end > *size) {
            return Err(bad("a section reaches past the end of its file"));
        }
        id.update(name);
        id.update([0, part]);
        id.update(offset.to_le_bytes());
        id.update(bytes.to_le_bytes());
        id.update(entry.get(80..112).unwrap_or_default());
    }
    if head.extra > 0 && id.finalize().as_slice() != pack_id {
        return Err(bad("pack_id does not match the section table"));
    }
    Ok(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: u64 = HEADER as u64 + 16;

    /// A pack with one section in each of `parts` files, as the upstream writer lays it out.
    fn pack(dir: &Path, name: &str, parts: u8) -> PathBuf {
        let mut table = Vec::new();
        let mut id = Sha256::new();
        for p in 0..parts {
            let mut entry = [0u8; SECTION];
            entry[..1].copy_from_slice(b"s");
            entry[64..72].copy_from_slice(&(HEADER as u64).to_le_bytes());
            entry[72..80].copy_from_slice(&16u64.to_le_bytes());
            entry[112] = p;
            table.extend_from_slice(&entry);
            id.update(b"s");
            id.update([0, p]);
            id.update((HEADER as u64).to_le_bytes());
            id.update(16u64.to_le_bytes());
            id.update([0u8; 32]);
        }
        let pack_id: [u8; 32] = if parts > 1 { id.finalize().into() } else { [0; 32] };
        let path = |p: u8| dir.join(if parts > 1 { format!("{name}-{:02}.basalt", p + 1) } else { format!("{name}.basalt") });
        for p in 0..parts {
            let mut b = b"BASALTMF".to_vec();
            b.extend_from_slice(&if parts > 1 { 3u32 } else { 2 }.to_le_bytes());
            b.extend_from_slice(&u32::from(if p == 0 { parts } else { 1 }).to_le_bytes());
            b.extend_from_slice(&SIZE.to_le_bytes());
            b.extend_from_slice(&[p, parts - 1, 0, 0, 0, 0, 0, 0]);
            b.extend_from_slice(&pack_id);
            if p == 0 {
                b.extend_from_slice(&table);
                for _ in 1..parts {
                    b.extend_from_slice(&SIZE.to_le_bytes());
                    b.extend_from_slice(&pack_id);
                }
            }
            b.resize(SIZE as usize, 0);
            std::fs::write(path(p), b).unwrap();
        }
        path(0)
    }

    #[test]
    fn whole_packs_pass_and_damaged_ones_do_not() {
        let dir = std::env::temp_dir().join(format!("cfa4-basalt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(check_pack(&pack(&dir, "one", 1)), Ok(1));
        let first = pack(&dir, "many", 3);
        assert_eq!(check_pack(&first), Ok(3));
        assert!(check_pack(&dir.join("many-02.basalt")).unwrap_err().contains("not part 1"));

        let third = dir.join("many-03.basalt");
        let good = std::fs::read(&third).unwrap();
        let mut other = good.clone();
        other[32] ^= 1;
        std::fs::write(&third, &other).unwrap();
        assert!(check_pack(&first).unwrap_err().contains("not a part"));
        std::fs::write(&third, &good[..good.len() - 1]).unwrap();
        assert!(check_pack(&first).unwrap_err().contains("truncated"));
        std::fs::remove_file(&third).unwrap();
        assert!(check_pack(&first).is_err());
        std::fs::write(&third, &good).unwrap();

        let mut changed = std::fs::read(&first).unwrap();
        changed[FIXED + 80] ^= 1;
        std::fs::write(&first, changed).unwrap();
        assert!(check_pack(&first).unwrap_err().contains("pack_id"));

        std::fs::write(&first, b"BASALTMF").unwrap();
        assert!(check_pack(&first).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Against a real pack: `CFA4_AMPERITE_MODEL`, or the packs in the test model folder of the
    /// owner's machine (`/opt/AI-modells/CFA4`, owner decision 2027-01-02).
    #[test]
    fn real_pack() {
        let found = match std::env::var_os("CFA4_AMPERITE_MODEL") {
            Some(path) => vec![PathBuf::from(path)],
            None => std::fs::read_dir("/opt/AI-modells/CFA4")
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "basalt"))
                // later parts of a pack are checked with its first one
                .filter(|p| {
                    p.file_stem()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| !s.rsplit_once('-').is_some_and(|(_, n)| n.len() == 2 && n != "01" && n.parse::<u8>().is_ok()))
                })
                .collect(),
        };
        for path in found {
            println!("real pack {}: {} file(s)", path.display(), check_pack(&path).unwrap());
        }
    }
}
