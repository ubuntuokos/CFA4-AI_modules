//! How a track moves.

use crate::check::{Check, coordinate, count, increasing, range, score, time};
use crate::{FrameId, MAX_ITEMS, TrackKey, Vec3};
use cfa4_time::{Tick, TimeRange};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MotionTrajectory {
    pub track: TrackKey,
    /// The space of the positions. In an image space `z` is 0.
    pub space: FrameId,
    /// True when the camera's own motion was removed. When false in an image space, the motion is
    /// only motion on the picture and says nothing about the object alone.
    pub camera_compensated: bool,
    pub samples: Vec<TrajectorySample>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrajectorySample {
    pub time: Tick,
    pub position: Vec3,
    /// Units of the space per second; absent when it cannot be known (a single sample).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub velocity: Option<Vec3>,
    /// One standard deviation of the position, in units of the space.
    pub uncertainty: f64,
}

impl TrajectorySample {
    /// The unit vector of the motion; `None` when it is unknown or the object stands still.
    pub fn direction(&self) -> Option<Vec3> {
        let v = self.velocity?;
        let len = v.length();
        (len > 0.0 && len.is_finite()).then(|| Vec3::new(v.x / len, v.y / len, v.z / len))
    }
}

impl MotionTrajectory {
    pub(crate) fn check(&self) -> Check {
        self.track.check()?;
        count(self.samples.len(), MAX_ITEMS)?;
        increasing(self.samples.iter().map(|s| s.time))?;
        self.samples.iter().try_for_each(|s| {
            time(s.time)?;
            s.position.check()?;
            s.velocity.as_ref().map_or(Ok(()), Vec3::check)?;
            coordinate(s.uncertainty)?;
            if s.uncertainty >= 0.0 { Ok(()) } else { Err("uncertainty is negative") }
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MotionKind {
    Still,
    Steady,
    Accelerating,
    Decelerating,
    Turning,
}

/// A stretch of time in which a track moves in one way.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MotionSegment {
    pub track: TrackKey,
    pub range: TimeRange,
    pub kind: MotionKind,
    pub score: f32,
}

impl MotionSegment {
    pub(crate) fn check(&self) -> Check {
        self.track.check()?;
        range(&self.range)?;
        score(self.score)
    }
}
