//! `recon-manifest.json`: what a reconstruction was made from, with what, and what came out
//! (chapter 6.4). It lies next to every splat file.

use crate::ReconError;
use crate::pose::WorldPose;
use cfa4_spatial_model::{ArtifactRef, CoordinateFrame, FrameKind, FrameRef, MAX_IMAGE_SIDE, MAX_TEXT, Unit, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

/// The version this crate writes. A change of meaning needs a new number.
pub const MANIFEST_VERSION: u32 = 1;
pub const FILE_NAME: &str = "recon-manifest.json";
/// Largest manifest in bytes.
pub const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_LIST: usize = 100_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReconManifest {
    pub manifest_version: u32,
    /// Lowercase hyphenated UUID of the result.
    pub result_id: String,
    pub job_id: String,
    pub sources: Vec<Source>,
    pub cameras: Vec<UsedCamera>,
    /// The world the cameras are placed in: right-handed, Y up.
    pub world: CoordinateFrame,
    /// How the axes of the output files lie to that world.
    pub file_axes: FileAxes,
    pub colour_space: String,
    /// Degree of the spherical harmonics, 0…3.
    pub sh_degree: u8,
    pub engine: Engine,
    pub profile: Profile,
    pub seed: u64,
    pub measured: Measured,
    pub outputs: Vec<Output>,
    /// What the person has to know about this result, in plain sentences.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub limitations: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub sha256: String,
    pub media: SourceMedia,
    /// The licence or the origin the person gave. Absent when unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rights: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SourceMedia {
    Video {
        stream_index: u32,
        /// The frames that were used.
        frames: Vec<FrameRef>,
    },
    /// One still image, by its name in the dataset.
    Image { name: String },
}

/// A camera as it was used for the training: after undistortion.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UsedCamera {
    /// Name of the image in the dataset.
    pub image: String,
    pub width: u32,
    pub height: u32,
    pub fx: f64,
    pub fy: f64,
    pub cx: f64,
    pub cy: f64,
    pub pose: WorldPose,
    /// The project's camera entity, when the pose came from one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FileAxes {
    /// The files use the world's axes.
    World,
    /// The files use COLMAP's axes, Y down: (x, y, z) in the file is (x, −y, −z) in the world.
    Colmap,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Engine {
    pub name: String,
    pub version: String,
    /// Of the program that ran.
    pub sha256: String,
    pub licence: String,
    pub backend: String,
    pub device: String,
    /// Absent on the CPU.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    /// The settings the engine was given, so the run can be repeated.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, String>,
}

/// Measured values. What was not measured is absent, never zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Measured {
    pub duration_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_ram_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_vram_bytes: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Output {
    /// File name next to the manifest.
    pub file: String,
    pub artifact: ArtifactRef,
}

#[derive(Deserialize)]
struct VersionProbe {
    manifest_version: u32,
}

impl ReconManifest {
    /// Reads and checks a manifest. Unknown fields are ignored; a newer version is named as such.
    pub fn from_json(bytes: &[u8]) -> Result<Self, ReconError> {
        let malformed = |e: serde_json::Error| ReconError::invalid(FILE_NAME, e.to_string());
        if bytes.len() > MAX_BYTES {
            return Err(ReconError::invalid(FILE_NAME, "the file is too large"));
        }
        version(serde_json::from_slice::<VersionProbe>(bytes).map_err(malformed)?.manifest_version)?;
        let manifest: Self = serde_json::from_slice(bytes).map_err(malformed)?;
        manifest.validate()?;
        Ok(manifest)
    }

    /// Checks and writes the manifest; the same manifest always gives the same bytes.
    pub fn to_json(&self) -> Result<Vec<u8>, ReconError> {
        self.validate()?;
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| ReconError::invalid(FILE_NAME, e.to_string()))?;
        if bytes.len() > MAX_BYTES { Err(ReconError::invalid(FILE_NAME, "the file is too large")) } else { Ok(bytes) }
    }

    pub fn read(dir: &Path) -> Result<Self, ReconError> {
        let path = dir.join(FILE_NAME);
        let mut bytes = Vec::new();
        File::open(&path).and_then(|f| f.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)).map_err(ReconError::io(&path))?;
        Self::from_json(&bytes)
    }

    /// Writes the manifest into `dir`. A finished result is never overwritten.
    pub fn write(&self, dir: &Path) -> Result<(), ReconError> {
        let (bytes, path) = (self.to_json()?, dir.join(FILE_NAME));
        File::create_new(&path).and_then(|mut f| f.write_all(&bytes).and_then(|()| f.sync_all())).map_err(ReconError::io(&path))
    }

    pub fn validate(&self) -> Result<(), ReconError> {
        version(self.manifest_version)?;
        one("result_id", uuid(&self.result_id))?;
        one("job_id", text(&self.job_id))?;
        some("sources", &self.sources)?;
        some("cameras", &self.cameras)?;
        some("outputs", &self.outputs)?;
        each("sources", &self.sources, |s| {
            sha256(&s.sha256)?;
            s.rights.as_deref().map_or(Ok(()), text)?;
            match &s.media {
                SourceMedia::Image { name } => text(name),
                SourceMedia::Video { frames, .. } if frames.is_empty() || frames.len() > MAX_LIST => Err("no frames, or too many"),
                SourceMedia::Video { frames, .. } => frames.iter().try_for_each(|f| size(f.width, f.height)),
            }
        })?;
        each("cameras", &self.cameras, |c| {
            text(&c.image)?;
            c.camera_id.as_deref().map_or(Ok(()), text)?;
            size(c.width, c.height)?;
            let lens = [c.fx, c.fy].iter().all(|f| f.is_finite() && *f > 0.0) && c.cx.is_finite() && c.cy.is_finite();
            if !lens {
                return Err("the lens values are not finite or not positive");
            }
            crate::pose::in_range(c.pose.position)?;
            c.pose.rotation.normalized().map(|_| ()).ok_or("the rotation is not a quaternion")
        })?;
        let world = self.world.kind == FrameKind::World && self.world.unit != Unit::Pixel && self.world.parent.is_none();
        one("world", if world { Ok(()) } else { Err("not a world coordinate frame") })?;
        one("colour_space", text(&self.colour_space))?;
        one("sh_degree", if self.sh_degree <= 3 { Ok(()) } else { Err("not between 0 and 3") })?;
        let e = &self.engine;
        one("engine", [&e.name, &e.version, &e.licence, &e.backend, &e.device].into_iter().try_for_each(|s| text(s)))?;
        one("engine", sha256(&e.sha256).and_then(|()| e.driver.as_deref().map_or(Ok(()), text)))?;
        one("profile", text(&self.profile.name))?;
        one("profile", self.profile.settings.iter().try_for_each(|(k, v)| text(k).and_then(|()| text(v))))?;
        each("limitations", &self.limitations, |s| text(s))?;
        let mut names = HashSet::new();
        each("outputs", &self.outputs, |o| {
            text(&o.file)?;
            if o.file.contains(['/', '\\']) || o.file == ".." || o.file == "." {
                return Err("not a plain file name");
            }
            sha256(&o.artifact.sha256)?;
            text(&o.artifact.format)?;
            text(&o.artifact.format_version)?;
            if o.artifact.bytes > 0 { Ok(()) } else { Err("the file is empty") }
        })?;
        one("outputs", if self.outputs.iter().all(|o| names.insert(&o.file)) { Ok(()) } else { Err("a file is listed twice") })
    }

    /// Turns a position read from an output file into the world of the manifest.
    pub fn file_to_world(&self, v: Vec3) -> Vec3 {
        match self.file_axes {
            FileAxes::World => v,
            FileAxes::Colmap => crate::pose::turn(v),
        }
    }
}

type Check = Result<(), &'static str>;

fn version(found: u32) -> Result<(), ReconError> {
    if found == MANIFEST_VERSION {
        return Ok(());
    }
    Err(ReconError::invalid(FILE_NAME, format!("version {found} is not supported (this build reads version {MANIFEST_VERSION})")))
}

fn one(at: &str, check: Check) -> Result<(), ReconError> {
    check.map_err(|why| ReconError::invalid(at, why))
}

fn some<T>(at: &str, items: &[T]) -> Result<(), ReconError> {
    one(at, if items.is_empty() { Err("the list is empty") } else { Ok(()) })
}

fn each<T>(at: &str, items: &[T], check: impl Fn(&T) -> Check) -> Result<(), ReconError> {
    one(at, if items.len() > MAX_LIST { Err("too many entries") } else { Ok(()) })?;
    items.iter().enumerate().try_for_each(|(i, item)| check(item).map_err(|why| ReconError::invalid(format!("{at}[{i}]"), why)))
}

pub(crate) fn text(s: &str) -> Check {
    if s.is_empty() || s.len() > MAX_TEXT || s.chars().any(char::is_control) { Err("a text is empty, too long or has control characters") } else { Ok(()) }
}

fn lower_hex(b: u8) -> bool {
    b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
}

fn sha256(s: &str) -> Check {
    if s.len() == 64 && s.bytes().all(lower_hex) { Ok(()) } else { Err("not a lowercase hex SHA-256") }
}

pub(crate) fn uuid(s: &str) -> Check {
    let shape = s.len() == 36 && s.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { lower_hex(b) });
    if shape && s.bytes().any(|b| b != b'0' && b != b'-') { Ok(()) } else { Err("not a lowercase hyphenated UUID") }
}

fn size(width: u32, height: u32) -> Check {
    let side = 1..=MAX_IMAGE_SIDE;
    if side.contains(&width) && side.contains(&height) { Ok(()) } else { Err("the image size is empty or too large") }
}
