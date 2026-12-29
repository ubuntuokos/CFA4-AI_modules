//! The document: header, lists, and the rules that hold between them.

use crate::check::{Check, at, count, each, opt_text, sha256, text, uuid};
use crate::{
    ArtifactRef, CoordinateFrame, Detection, FrameId, FrameKind, MAX_FRAMES, MAX_JSON_BYTES, MotionSegment, MotionTrajectory, SCHEMA_VERSION, SceneEvent,
    SpatialError, SpatialRelation, SpatialScene, TrackKey,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io;

/// Which media and which run the document is about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    pub schema_version: u32,
    /// The project's stable id. Absent until projects carry one; such a document must not be
    /// stored beyond the session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_uuid: Option<String>,
    pub asset_sha256: String,
    pub stream_index: u32,
    pub run_id: String,
    pub provenance: Provenance,
}

/// What produced the document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    pub analyzer: String,
    pub analyzer_version: String,
    /// Absent when no model took part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    /// The id in the model registry.
    pub model_id: String,
    pub weight_sha256: String,
    /// SPDX id, or the registry's own licence id.
    pub licence: String,
}

impl Header {
    fn check(&self) -> Check {
        self.project_uuid.as_deref().map_or(Ok(()), uuid)?;
        sha256(&self.asset_sha256)?;
        text(&self.run_id)?;
        let p = &self.provenance;
        text(&p.analyzer)?;
        text(&p.analyzer_version)?;
        opt_text(p.backend.as_deref())?;
        opt_text(p.device.as_deref())?;
        p.model.as_ref().map_or(Ok(()), |m| {
            text(&m.model_id)?;
            sha256(&m.weight_sha256)?;
            text(&m.licence)
        })
    }

    /// The key of a track of this run and stream.
    pub fn track(&self, local_id: u64) -> TrackKey {
        TrackKey { run_id: self.run_id.clone(), stream_index: self.stream_index, local_id }
    }

    fn owns(&self, key: &TrackKey) -> Check {
        if key.run_id == self.run_id && key.stream_index == self.stream_index { Ok(()) } else { Err("the track belongs to another run or stream") }
    }
}

/// The result of analysing one stream.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpatialDocument {
    pub header: Header,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<CoordinateFrame>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detections: Vec<Detection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trajectories: Vec<MotionTrajectory>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub segments: Vec<MotionSegment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relations: Vec<SpatialRelation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<SceneEvent>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<ArtifactRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<SpatialScene>,
}

#[derive(Deserialize)]
struct VersionProbe {
    header: VersionOnly,
}

#[derive(Deserialize)]
struct VersionOnly {
    schema_version: u32,
}

impl SpatialDocument {
    pub fn new(header: Header) -> Self {
        Self {
            header,
            frames: Vec::new(),
            detections: Vec::new(),
            trajectories: Vec::new(),
            segments: Vec::new(),
            relations: Vec::new(),
            events: Vec::new(),
            artifacts: Vec::new(),
            scene: None,
        }
    }

    /// Reads and checks a document. The version is read first, so a newer document is reported as
    /// such and not as damaged. Unknown fields are ignored: a later field may be added without a
    /// new version.
    pub fn from_json(bytes: &[u8]) -> Result<Self, SpatialError> {
        if bytes.len() > MAX_JSON_BYTES {
            return Err(SpatialError::TooLarge);
        }
        let malformed = |e: serde_json::Error| SpatialError::Malformed(e.to_string());
        let probe: VersionProbe = serde_json::from_slice(bytes).map_err(malformed)?;
        if probe.header.schema_version != SCHEMA_VERSION {
            return Err(SpatialError::UnsupportedVersion { found: probe.header.schema_version });
        }
        let doc: Self = serde_json::from_slice(bytes).map_err(malformed)?;
        doc.validate()?;
        Ok(doc)
    }

    /// Checks and writes the document. The same document always gives the same bytes. The size is
    /// held to [`MAX_JSON_BYTES`] while writing, so whatever is written can be read back.
    pub fn to_json(&self) -> Result<Vec<u8>, SpatialError> {
        self.validate()?;
        let mut out = Bounded { bytes: Vec::new(), full: false };
        match serde_json::to_writer(&mut out, self) {
            Ok(()) => Ok(out.bytes),
            Err(_) if out.full => Err(SpatialError::TooLarge),
            Err(e) => Err(SpatialError::Malformed(e.to_string())),
        }
    }

    /// Checks every value and every reference inside the document.
    pub fn validate(&self) -> Result<(), SpatialError> {
        if self.header.schema_version != SCHEMA_VERSION {
            return Err(SpatialError::UnsupportedVersion { found: self.header.schema_version });
        }
        at(self.header.check(), || "header".into())?;
        let frames = self.frame_index()?;
        let kind = |id: FrameId| frames.get(&id).map(|f| f.kind).ok_or("the coordinate frame is not in the document");
        let image = |id: FrameId| if kind(id)?.is_image() { Ok(()) } else { Err("the shape is not in an image coordinate frame") };

        each("detections", &self.detections, |d| {
            d.check()?;
            image(d.geometry.frame())?;
            d.track.as_ref().map_or(Ok(()), |t| self.header.owns(t))
        })?;
        self.check_detection_ids()?;
        each("trajectories", &self.trajectories, |t| {
            t.check()?;
            self.header.owns(&t.track)?;
            let flat = kind(t.space)?.is_image();
            if flat && t.samples.iter().any(|s| s.position.z != 0.0 || s.velocity.is_some_and(|v| v.z != 0.0)) {
                return Err("a position on the image has a depth");
            }
            Ok(())
        })?;
        each("segments", &self.segments, |s| {
            s.check()?;
            self.header.owns(&s.track)
        })?;
        each("relations", &self.relations, |r| {
            r.check()?;
            self.header.owns(&r.subject)?;
            self.header.owns(&r.object)
        })?;
        each("events", &self.events, |e| {
            e.check()?;
            e.subjects.iter().try_for_each(|t| self.header.owns(t))
        })?;
        each("artifacts", &self.artifacts, ArtifactRef::check)?;
        let Some(scene) = &self.scene else { return Ok(()) };
        at(kind(scene.world).and_then(|k| if k == FrameKind::World { Ok(()) } else { Err("not a world coordinate frame") }), || "scene.world".into())?;
        each("scene.cameras", &scene.cameras, |c| c.check())?;
        // a scene joins several streams, so its tracks may come from other runs
        each("scene.objects", &scene.objects, |o| o.check())?;
        at(unique(scene.objects.iter().map(|o| o.id)), || "scene.objects".into())
    }

    /// The frames by id: ids are unique, parents exist and never form a loop.
    fn frame_index(&self) -> Result<HashMap<FrameId, &CoordinateFrame>, SpatialError> {
        at(count(self.frames.len(), MAX_FRAMES), || "frames".into())?;
        each("frames", &self.frames, |f| f.check())?;
        at(unique(self.frames.iter().map(|f| f.id)), || "frames".into())?;
        let index: HashMap<_, _> = self.frames.iter().map(|f| (f.id, f)).collect();
        each("frames", &self.frames, |f| {
            let mut next = f.parent;
            // a chain longer than the number of frames must have come back to itself
            for _ in 0..self.frames.len() {
                let Some(id) = next else { return Ok(()) };
                next = index.get(&id).ok_or("the parent coordinate frame is not in the document")?.parent;
            }
            if next.is_none() { Ok(()) } else { Err("the parents form a loop") }
        })?;
        Ok(index)
    }

    fn check_detection_ids(&self) -> Result<(), SpatialError> {
        at(unique(self.detections.iter().map(|d| d.id)), || "detections".into())?;
        let ids: HashSet<u64> = self.detections.iter().map(|d| d.id).collect();
        each("detections", &self.detections, |d| match d.parent {
            Some(p) if p == d.id => Err("a detection is its own parent"),
            Some(p) if !ids.contains(&p) => Err("the parent detection is not in the document"),
            _ => Ok(()),
        })
    }
}

/// Collects the JSON and stops at the limit instead of building an endless buffer.
struct Bounded {
    bytes: Vec<u8>,
    full: bool,
}

impl io::Write for Bounded {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() > MAX_JSON_BYTES.saturating_sub(self.bytes.len()) {
            self.full = true;
            return Err(io::Error::other("the document is too large"));
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn unique<T: std::hash::Hash + Eq>(ids: impl Iterator<Item = T>) -> Check {
    let mut seen = HashSet::new();
    for id in ids {
        if !seen.insert(id) {
            return Err("an id is used twice");
        }
    }
    Ok(())
}
