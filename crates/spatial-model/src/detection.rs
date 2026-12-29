//! What a detector, a segmenter or a person marked in one image.

use crate::check::{Check, count, opt_text, score};
use crate::frame::point;
use crate::{FrameRef, Geometry, MAX_KEYPOINTS, MaskRef, TrackKey};
use cfa4_geom::Vec2;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Detection {
    /// Unique within the document.
    pub id: u64,
    pub frame: FrameRef,
    pub class_id: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_name: Option<String>,
    /// 0…1. Its meaning belongs to the analyser: scores of two models are not comparable.
    pub score: f32,
    pub geometry: Geometry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<MaskRef>,
    /// In the coordinate frame of `geometry`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keypoints: Vec<Keypoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<TrackKey>,
    /// The detection this one is a part of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Keypoint {
    pub index: u32,
    pub position: Vec2,
    pub score: f32,
}

impl Detection {
    pub(crate) fn check(&self) -> Check {
        self.frame.check()?;
        opt_text(self.class_name.as_deref())?;
        score(self.score)?;
        self.geometry.check()?;
        self.mask.as_ref().map_or(Ok(()), MaskRef::check)?;
        self.track.as_ref().map_or(Ok(()), TrackKey::check)?;
        count(self.keypoints.len(), MAX_KEYPOINTS)?;
        self.keypoints.iter().try_for_each(|k| {
            point(k.position)?;
            score(k.score)
        })
    }
}
