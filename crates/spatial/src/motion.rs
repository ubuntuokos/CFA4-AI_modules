//! How one track moves: a smooth trajectory and stretches of one kind of motion.

use crate::fit::{Fit, fit};
use crate::path::{self, in_range};
use crate::{Anchor, TrackPath, invalid};
use cfa4_geom::Vec2;
use cfa4_spatial_model::{FrameId, MAX_COORDINATE, MotionKind, MotionSegment, MotionTrajectory, SpatialError, TrackKey, TrajectorySample, Vec3};
use cfa4_time::{Tick, TimeRange};

/// Thresholds of the motion analysis. Lengths are in units of the trajectory's space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionConfig {
    /// Samples up to this far before and after a moment count for it.
    pub window: Tick,
    /// The error of one marked position that is always assumed.
    pub noise: f64,
    /// Slower than this per second is standing still.
    pub still: f64,
    /// Turning at least this fast, in degrees per second, is a turn.
    pub turn: f64,
    /// Changing speed by at least this part of the speed per second is speeding up or slowing down.
    pub change: f64,
    /// A shorter stretch joins its neighbour.
    pub min_segment: Tick,
    /// Samples further apart are not connected.
    pub max_gap: Tick,
}

impl MotionConfig {
    /// For source pixels: a position is good to half a pixel, and crossing half a percent of the
    /// picture's diagonal per second is still standing.
    pub fn for_image(width: u32, height: u32) -> Self {
        Self {
            window: Tick::from_units(1, 5),
            noise: 0.5,
            still: 0.005 * f64::from(width).hypot(f64::from(height)),
            turn: 45.0,
            change: 0.5,
            min_segment: Tick::from_units(1, 5),
            max_gap: Tick::from_units(1, 1),
        }
    }

    pub(crate) fn check(&self) -> Result<(), SpatialError> {
        let numbers = [self.noise, self.still, self.turn, self.change];
        if self.window <= Tick::ZERO || self.min_segment < Tick::ZERO || self.max_gap < Tick::ZERO || !numbers.iter().all(|n| in_range(*n) && *n >= 0.0) {
            return Err(invalid("config", "a value is negative or not finite, or the window is empty"));
        }
        Ok(())
    }
}

/// Where a pinhole camera without distortion stood at one sample. World space is right-handed with
/// Y up, and the camera looks along its own −Z.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraView {
    /// The rows of the rotation from camera to world.
    pub rotation: [[f64; 3]; 3],
    pub position: Vec3,
    /// Focal length in pixels, along the width and the height.
    pub focal: Vec2,
    /// The optical centre in the picture.
    pub center: Vec2,
}

/// What is known about how far the object is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Distance<'a> {
    /// Nothing. The camera's motion can be removed only while it turns or zooms in one place.
    Unknown,
    /// Along the camera's viewing direction, for each sample.
    Known(&'a [f64]),
}

/// The object's positions as the first sample's camera would have seen them.
///
/// `None` when the camera moved and the distance is unknown, or when the object is not in front of
/// that camera: then the camera's motion can't be told from the object's.
pub fn without_camera(path: &TrackPath, anchor: Anchor, views: &[CameraView], distance: Distance<'_>) -> Result<Option<Vec<Vec2>>, SpatialError> {
    path::check(std::slice::from_ref(path))?;
    if views.len() != path.samples.len() {
        return Err(invalid("views", "there must be one for each sample"));
    }
    if let Some(i) = views.iter().position(|v| !v.is_usable()) {
        return Err(invalid(format!("views[{i}]"), "is not a rotation, or a number is not finite or out of range"));
    }
    if let Distance::Known(d) = distance {
        if d.len() != path.samples.len() {
            return Err(invalid("distance", "there must be one for each sample"));
        }
        if let Some(i) = d.iter().position(|d| !(in_range(*d) && *d > 0.0)) {
            return Err(invalid(format!("distance[{i}]"), "is not positive"));
        }
    }
    let Some(first) = views.first() else { return Ok(Some(Vec::new())) };
    let mut out = Vec::with_capacity(views.len());
    for (i, (sample, view)) in path.samples.iter().zip(views).enumerate() {
        let (depth, from) = match distance {
            Distance::Known(d) => (d.get(i).copied().unwrap_or(1.0), sub(view.position, first.position)),
            Distance::Unknown if view.position == first.position => (1.0, Vec3::default()),
            Distance::Unknown => return Ok(None),
        };
        let seen = add(from, view.ray(anchor.of(&sample.rect), depth));
        match first.project(seen) {
            Some(p) if in_range(p.x) && in_range(p.y) => out.push(p),
            _ => return Ok(None),
        }
    }
    Ok(Some(out))
}

impl CameraView {
    pub(crate) fn is_usable(&self) -> bool {
        let r = &self.rotation;
        let dot = |a: &[f64; 3], b: &[f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let det = r[0][0] * (r[1][1] * r[2][2] - r[1][2] * r[2][1]) - r[0][1] * (r[1][0] * r[2][2] - r[1][2] * r[2][0])
            + r[0][2] * (r[1][0] * r[2][1] - r[1][1] * r[2][0]);
        let turned = (0..3).all(|a| (0..3).all(|b| (dot(&r[a], &r[b]) - f64::from(u8::from(a == b))).abs() < 1e-6)) && det > 0.0;
        let p = self.position;
        let numbers = [p.x, p.y, p.z, self.focal.x, self.focal.y, self.center.x, self.center.y];
        turned && numbers.into_iter().all(in_range) && self.focal.x > 0.0 && self.focal.y > 0.0
    }

    /// From the camera to what it sees at `p`, `depth` away along the viewing direction, in world axes.
    pub(crate) fn ray(&self, p: Vec2, depth: f64) -> Vec3 {
        let c = [(p.x - self.center.x) / self.focal.x * depth, -(p.y - self.center.y) / self.focal.y * depth, -depth];
        let row = |r: &[f64; 3]| r[0] * c[0] + r[1] * c[1] + r[2] * c[2];
        let [x, y, z] = &self.rotation;
        Vec3::new(row(x), row(y), row(z))
    }

    /// Where a point is in the picture; `seen` is relative to the camera, in world axes.
    fn project(&self, seen: Vec3) -> Option<Vec2> {
        let r = &self.rotation;
        let column = |k: usize| r[0][k] * seen.x + r[1][k] * seen.y + r[2][k] * seen.z;
        let depth = -column(2);
        (depth > 1e-9 * seen.length()).then(|| Vec2::new(self.center.x + self.focal.x * column(0) / depth, self.center.y - self.focal.y * column(1) / depth))
    }
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

/// What was found about one track.
#[derive(Clone, Debug, PartialEq)]
pub struct Motion {
    pub trajectory: MotionTrajectory,
    pub segments: Vec<MotionSegment>,
}

/// The motion on the picture as it is, camera motion included.
pub fn on_picture(path: &TrackPath, anchor: Anchor, space: FrameId, config: &MotionConfig) -> Result<Motion, SpatialError> {
    path::check(std::slice::from_ref(path))?;
    let points: Vec<_> = path.samples.iter().map(|s| (s.range, flat(anchor.of(&s.rect)))).collect();
    analyse(&path.track, &points, space, false, config)
}

pub(crate) fn flat(p: Vec2) -> Vec3 {
    Vec3::new(p.x, p.y, 0.0)
}

/// The motion of points in any space, for example those of [`without_camera`] (with
/// `camera_compensated` true) or positions in the world. The samples must be in time order.
pub fn analyse(
    track: &TrackKey,
    points: &[(TimeRange, Vec3)],
    space: FrameId,
    camera_compensated: bool,
    config: &MotionConfig,
) -> Result<Motion, SpatialError> {
    config.check()?;
    if points.is_empty() {
        return Err(invalid("points", "has no samples"));
    }
    let mut end = Tick::ZERO;
    for (i, (range, p)) in points.iter().enumerate() {
        if range.start < end || range.start > Tick::MAX || range.is_empty() || range.duration > Tick::MAX || ![p.x, p.y, p.z].into_iter().all(in_range) {
            return Err(invalid(format!("points[{i}]"), "the position is out of range, or the frames are empty, overlap or are not in time order"));
        }
        end = range.end();
    }
    let mut samples = Vec::with_capacity(points.len());
    let mut segments = Vec::new();
    for stretch in points.chunk_by(|a, b| b.0.start - a.0.end() <= config.max_gap) {
        let fits = fits(stretch, config);
        samples.extend(stretch.iter().zip(&fits).map(|((range, p), f)| sample(range.start, *p, f.as_ref(), config)));
        segments.extend(split(track, stretch, &fits, config));
    }
    Ok(Motion { trajectory: MotionTrajectory { track: track.clone(), space, camera_compensated, samples }, segments })
}

/// One fit per sample. At a low frame rate the window grows to three frames each way.
pub(crate) fn fits(stretch: &[(TimeRange, Vec3)], config: &MotionConfig) -> Vec<Option<Fit>> {
    let times: Vec<_> = stretch.iter().map(|(r, p)| (r.start, *p)).collect();
    let radius = |r: &TimeRange| config.window.seconds().max(3.5 * r.duration.seconds());
    stretch.iter().enumerate().map(|(i, (r, _))| fit(&times, i, radius(r), config.noise)).collect()
}

fn sample(time: Tick, raw: Vec3, fit: Option<&Fit>, config: &MotionConfig) -> TrajectorySample {
    let fits = |v: Vec3| [v.x, v.y, v.z].into_iter().all(in_range);
    match fit {
        Some(f) if fits(f.value) => {
            TrajectorySample { time, position: f.value, velocity: f.rate.filter(|v| fits(*v)), uncertainty: f.sigma[0].min(MAX_COORDINATE) }
        }
        _ => TrajectorySample { time, position: raw, velocity: None, uncertainty: config.noise },
    }
}

/// The kind of motion at one moment. A value within twice its own error counts as zero.
fn kind(fit: &Fit, config: &MotionConfig) -> Option<MotionKind> {
    let v = fit.rate?;
    let speed = v.length();
    if speed <= config.still.max(2.0 * fit.sigma[1]) {
        return Some(MotionKind::Still);
    }
    let bend = fit.bend.unwrap_or_default();
    let along = dot(bend, v) / speed;
    let side = (dot(bend, bend) - along * along).max(0.0).sqrt();
    let real = |a: f64| a > 2.0 * fit.sigma[2];
    Some(if real(side) && (side / speed).to_degrees() >= config.turn {
        MotionKind::Turning
    } else if real(along.abs()) && along.abs() / speed >= config.change {
        if along > 0.0 { MotionKind::Accelerating } else { MotionKind::Decelerating }
    } else {
        MotionKind::Steady
    })
}

/// Cuts one stretch where the kind of motion changes. The score is the share of the samples that
/// show the segment's kind themselves.
fn split(track: &TrackKey, stretch: &[(TimeRange, Vec3)], fits: &[Option<Fit>], config: &MotionConfig) -> Vec<MotionSegment> {
    let kinds: Vec<Option<MotionKind>> = fits.iter().map(|f| f.as_ref().and_then(|f| kind(f, config))).collect();
    let range = |from: usize, to: usize| {
        let bounds = stretch.get(from).zip(stretch.get(to.saturating_sub(1)));
        bounds.map_or(TimeRange::default(), |(a, b)| TimeRange::from_bounds(a.0.start, b.0.end()))
    };
    // (first sample, one past the last, kind)
    let mut runs: Vec<(usize, usize, MotionKind)> = Vec::new();
    let mut from = 0;
    for same in kinds.chunk_by(|a, b| a == b) {
        let to = from + same.len();
        if let Some(Some(kind)) = same.first() {
            let short = range(from, to).duration < config.min_segment;
            match runs.last_mut() {
                // a short run joins the one before it; a short first run joins the one after it
                Some(last) if short || last.2 == *kind => last.1 = to,
                Some(last) if runs_short(range(last.0, last.1), config) => *last = (last.0, to, *kind),
                _ => runs.push((from, to, *kind)),
            }
        }
        from = to;
    }
    let one = |(from, to, kind): (usize, usize, MotionKind)| {
        let own = kinds.get(from..to).unwrap_or_default();
        let score = own.iter().filter(|k| **k == Some(kind)).count() as f32 / own.len().max(1) as f32;
        MotionSegment { track: track.clone(), range: range(from, to), kind, score }
    };
    runs.into_iter().map(one).collect()
}

fn runs_short(range: TimeRange, config: &MotionConfig) -> bool {
    range.duration < config.min_segment
}
