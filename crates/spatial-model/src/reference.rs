//! References: tracks, masks and files that live outside the document.

use crate::check::{Check, sha256, text};
use serde::{Deserialize, Serialize};

/// Longest mask side and most mask pixels, the limits of the project file's masks.
const MAX_MASK_SIDE: u32 = 16_384;
const MAX_MASK_PIXELS: u64 = 1 << 27;

/// Names a track. The number alone is not enough: two runs or two streams both have a track 1.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TrackKey {
    pub run_id: String,
    pub stream_index: u32,
    pub local_id: u64,
}

impl TrackKey {
    pub(crate) fn check(&self) -> Check {
        text(&self.run_id)
    }
}

/// A mask in the content-addressed cache: the same three values the project file keeps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaskRef {
    pub sha256: String,
    pub width: u32,
    pub height: u32,
}

impl MaskRef {
    pub(crate) fn check(&self) -> Check {
        sha256(&self.sha256)?;
        let side = 1..=MAX_MASK_SIDE;
        let fits = side.contains(&self.width) && side.contains(&self.height) && u64::from(self.width) * u64::from(self.height) <= MAX_MASK_PIXELS;
        if fits { Ok(()) } else { Err("mask size is empty or too large") }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ArtifactKind {
    DepthMap,
    PointCloud,
    GaussianSplat,
    Mesh,
}

/// A large result kept as a file. The document holds its hash, never its bytes or its path.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactRef {
    pub kind: ArtifactKind,
    pub sha256: String,
    pub bytes: u64,
    pub format: String,
    pub format_version: String,
}

impl ArtifactRef {
    pub(crate) fn check(&self) -> Check {
        sha256(&self.sha256)?;
        text(&self.format)?;
        text(&self.format_version)?;
        if self.bytes > 0 { Ok(()) } else { Err("the file is empty") }
    }
}
