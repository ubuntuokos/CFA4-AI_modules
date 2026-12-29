//! Relations, events and the 3D scene.

use crate::check::{Check, count, increasing, opt_text, range, score, text, time};
use crate::{FrameId, MAX_ITEMS, MAX_SUBJECTS, TrackKey, Vec3};
use cfa4_time::{Tick, TimeRange};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RelationKind {
    InFrontOf,
    Behind,
    LeftOf,
    RightOf,
    Overlaps,
    Approaching,
    Receding,
}

/// "`subject` is `kind` `object`" during `range`, seen from the camera.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpatialRelation {
    pub subject: TrackKey,
    pub object: TrackKey,
    pub kind: RelationKind,
    pub range: TimeRange,
    pub score: f32,
}

impl SpatialRelation {
    pub(crate) fn check(&self) -> Check {
        self.subject.check()?;
        self.object.check()?;
        if self.subject == self.object {
            return Err("a relation needs two different tracks");
        }
        range(&self.range)?;
        score(self.score)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EventKind {
    ZoneEnter,
    ZoneExit,
    ZoneDwell,
    LineCross,
    Appear,
    Disappear,
    Approach,
    Stop,
}

impl EventKind {
    fn needs_zone(self) -> bool {
        matches!(self, Self::ZoneEnter | Self::ZoneExit | Self::ZoneDwell | Self::LineCross)
    }
}

/// Something that happened. An instant event covers the one frame it happened on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneEvent {
    pub kind: EventKind,
    pub range: TimeRange,
    pub subjects: Vec<TrackKey>,
    /// Id of the zone or line; required for zone and line events.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
    pub score: f32,
}

impl SceneEvent {
    pub(crate) fn check(&self) -> Check {
        range(&self.range)?;
        score(self.score)?;
        opt_text(self.zone.as_deref())?;
        if self.kind.needs_zone() && self.zone.is_none() {
            return Err("a zone or line event does not name its zone");
        }
        subjects(&self.subjects)
    }
}

fn subjects(keys: &[TrackKey]) -> Check {
    if keys.is_empty() {
        return Err("names no track");
    }
    count(keys.len(), MAX_SUBJECTS)?;
    keys.iter().try_for_each(TrackKey::check)
}

/// Links a camera of the project to the stream it recorded. The pose stays in the project's
/// camera entity and is never copied here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CameraLink {
    pub camera_id: String,
    pub stream_index: u32,
}

impl CameraLink {
    pub(crate) fn check(&self) -> Check {
        text(&self.camera_id)
    }
}

/// Where a 3D position came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SampleSource {
    DepthLift,
    MultiView,
    Plane,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpatialSample {
    pub time: Tick,
    pub position: Vec3,
    /// The upper triangle of the covariance: xx, xy, xz, yy, yz, zz.
    pub covariance: [f64; 6],
    pub source: SampleSource,
}

impl SpatialSample {
    fn check(&self) -> Check {
        time(self.time)?;
        self.position.check()?;
        if is_covariance(&self.covariance) { Ok(()) } else { Err("covariance is not positive semidefinite") }
    }
}

/// Every principal minor is non-negative, with room for rounding.
fn is_covariance(&[xx, xy, xz, yy, yz, zz]: &[f64; 6]) -> bool {
    let largest = xx.max(yy).max(zz);
    if ![xx, xy, xz, yy, yz, zz].iter().all(|v| v.is_finite()) || xx < 0.0 || yy < 0.0 || zz < 0.0 {
        return false;
    }
    if largest == 0.0 {
        return xy == 0.0 && xz == 0.0 && yz == 0.0;
    }
    // scaled to 1, so neither huge nor tiny variances overflow or vanish
    let [xx, xy, xz, yy, yz, zz] = [xx, xy, xz, yy, yz, zz].map(|v| v / largest);
    let det = xx * (yy * zz - yz * yz) - xy * (xy * zz - yz * xz) + xz * (xy * yz - yy * xz);
    const ROUNDING: f64 = -1e-9;
    xx * yy - xy * xy >= ROUNDING && xx * zz - xz * xz >= ROUNDING && yy * zz - yz * yz >= ROUNDING && det >= ROUNDING
}

/// One object of the scene. Several tracks: the same object seen by several cameras, or again
/// after it was hidden. The match is by motion and size only, never by a person's identity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneObject {
    /// Unique within the scene.
    pub id: u64,
    pub tracks: Vec<TrackKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_name: Option<String>,
    /// In the scene's world frame; empty when only 2D is known.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub samples: Vec<SpatialSample>,
}

impl SceneObject {
    pub(crate) fn check(&self) -> Check {
        subjects(&self.tracks)?;
        opt_text(self.class_name.as_deref())?;
        count(self.samples.len(), MAX_ITEMS)?;
        if !self.samples.is_empty() {
            increasing(self.samples.iter().map(|s| s.time))?;
        }
        self.samples.iter().try_for_each(SpatialSample::check)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpatialScene {
    /// Id of a frame of kind `world`.
    pub world: FrameId,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cameras: Vec<CameraLink>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub objects: Vec<SceneObject>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covariance_must_be_positive_semidefinite() {
        assert!(is_covariance(&[0.0; 6]));
        assert!(is_covariance(&[1.0, 0.5, 0.0, 1.0, 0.0, 1.0]));
        assert!(is_covariance(&[1e200, 0.0, 0.0, 1e-200, 0.0, 1.0]), "no overflow on huge values");
        // fully correlated: the limit case
        assert!(is_covariance(&[1.0, 1.0, 1.0, 1.0, 1.0, 1.0]));
        assert!(!is_covariance(&[-1.0, 0.0, 0.0, 1.0, 0.0, 1.0]));
        assert!(!is_covariance(&[1.0, 2.0, 0.0, 1.0, 0.0, 1.0]), "correlation above 1");
        assert!(!is_covariance(&[0.0, 1.0, 0.0, 0.0, 0.0, 0.0]));
        // every 2×2 minor is fine, the determinant is not
        assert!(!is_covariance(&[1.0, 0.9, -0.9, 1.0, 0.9, 1.0]));
        assert!(!is_covariance(&[f64::NAN, 0.0, 0.0, 1.0, 0.0, 1.0]));
        assert!(!is_covariance(&[1.0, 0.0, 0.0, 1.0, 0.0, f64::INFINITY]));
    }
}
