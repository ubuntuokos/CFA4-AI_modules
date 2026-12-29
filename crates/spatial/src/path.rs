//! Tracks as the operations read them: one box per frame.

use crate::invalid;
use cfa4_geom::{Rect, Vec2};
use cfa4_spatial_model::{MAX_COORDINATE, SpatialError, TrackKey};
use cfa4_time::{Tick, TimeRange};

/// One track's boxes, in source pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackPath {
    pub track: TrackKey,
    pub samples: Vec<PathSample>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PathSample {
    /// How long the frame is on screen. It comes from the caller, so a variable frame rate works.
    pub range: TimeRange,
    pub rect: Rect,
}

/// The point of the box that decides where the object is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Anchor {
    Center,
    /// The middle of the lower edge: where a person or a vehicle stands.
    #[default]
    BottomCenter,
}

impl Anchor {
    pub fn of(self, rect: &Rect) -> Vec2 {
        let y = match self {
            Anchor::Center => rect.y + rect.h / 2.0,
            Anchor::BottomCenter => rect.bottom(),
        };
        Vec2::new(rect.x + rect.w / 2.0, y)
    }
}

pub(crate) fn in_range(v: f64) -> bool {
    v.is_finite() && v.abs() <= MAX_COORDINATE
}

impl TrackPath {
    /// The position and reason of the first bad sample.
    fn first_fault(&self) -> Result<(), (usize, &'static str)> {
        let mut end = Tick::ZERO;
        for (i, s) in self.samples.iter().enumerate() {
            let r = &s.rect;
            if !cfa4_objtrack::is_valid_box(r) || ![r.x, r.y, r.w, r.h].into_iter().all(in_range) {
                return Err((i, "the box is empty or out of range"));
            }
            if s.range.start < end || s.range.start > Tick::MAX || s.range.is_empty() || s.range.duration > Tick::MAX {
                return Err((i, "the frames are empty, overlap or are not in time order"));
            }
            end = s.range.end();
        }
        Ok(())
    }
}

/// Checks a list of tracks; the error names the track and the sample.
pub(crate) fn check(paths: &[TrackPath]) -> Result<(), SpatialError> {
    for (i, path) in paths.iter().enumerate() {
        path.first_fault().map_err(|(s, why)| invalid(format!("paths[{i}].samples[{s}]"), why))?;
    }
    Ok(())
}
