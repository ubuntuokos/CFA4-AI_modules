//! Proposes which tracks may be the same object, seen again after it was hidden.
//!
//! Only motion and size are compared, never what the object looks like. A proposal changes
//! nothing: a person accepts or refuses it.

use crate::motion::{MotionConfig, fits, flat};
use crate::{Anchor, TrackPath, invalid, path};
use cfa4_geom::Vec2;
use cfa4_objtrack::hungarian::assign;
use cfa4_spatial_model::{SpatialError, TrackKey};
use cfa4_time::{Tick, TimeRange};

/// Most tracks in one call; the work grows with the cube.
pub const MAX_TRACKS: usize = 1_024;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JoinConfig {
    /// The longest time an object may be hidden.
    pub max_hidden: Tick,
    /// Proposals below this score are left out.
    pub min_score: f32,
}

impl Default for JoinConfig {
    fn default() -> Self {
        Self { max_hidden: Tick::from_units(2, 1), min_score: 0.5 }
    }
}

/// `later` may go on where `earlier` ended.
#[derive(Clone, Debug, PartialEq)]
pub struct JoinProposal {
    pub earlier: TrackKey,
    pub later: TrackKey,
    /// The time without a sample.
    pub hidden: TimeRange,
    /// 1: the position and the size are as expected; near 0: far off.
    pub score: f32,
}

/// The best set of joins: a track is continued by at most one other and continues at most one.
/// Ordered by the time of the gap. `motion` decides how the speed at a track's end is measured.
pub fn propose(paths: &[TrackPath], motion: &MotionConfig, config: &JoinConfig) -> Result<Vec<JoinProposal>, SpatialError> {
    path::check(paths)?;
    motion.check()?;
    if paths.len() > MAX_TRACKS {
        return Err(invalid("paths", "too many entries"));
    }
    if config.max_hidden < Tick::ZERO || !(0.0..=1.0).contains(&config.min_score) {
        return Err(invalid("config", "a time is negative, or the score is not between 0 and 1"));
    }
    let ends: Vec<Option<(End, End)>> = paths.iter().map(|p| ends(p, motion)).collect();
    let n = paths.len();
    let mut scores = vec![0.0f64; n * n];
    for (row, a) in scores.chunks_mut(n.max(1)).zip(&ends) {
        for (cell, b) in row.iter_mut().zip(&ends) {
            if let (Some((_, last)), Some((first, _))) = (a, b) {
                // a pair that is too weak must not take a track away from a good one
                *cell = Some(score(last, first, config)).filter(|s| *s >= f64::from(config.min_score)).unwrap_or(0.0);
            }
        }
    }
    let costs: Vec<f64> = scores.iter().map(|s| 1.0 - s).collect();
    let mut out = Vec::new();
    for (i, j) in assign(&costs, n, n).into_iter().enumerate().filter_map(|(i, j)| Some((i, j?))) {
        let score = scores.get(i * n + j).copied().unwrap_or(0.0) as f32;
        let (Some(a), Some(b), Some(Some((_, last))), Some(Some((first, _)))) = (paths.get(i), paths.get(j), ends.get(i), ends.get(j)) else { continue };
        if score > 0.0 {
            let hidden = TimeRange::from_bounds(last.range.end(), first.range.start);
            out.push(JoinProposal { earlier: a.track.clone(), later: b.track.clone(), hidden, score });
        }
    }
    out.sort_by_key(|p| p.hidden.start);
    Ok(out)
}

/// One end of a track.
struct End {
    range: TimeRange,
    at: Vec2,
    size: Vec2,
    /// Per second.
    speed: Vec2,
}

fn ends(p: &TrackPath, config: &MotionConfig) -> Option<(End, End)> {
    // the samples near each end are enough; a track may be very long
    const NEAR: usize = 130;
    let points: Vec<_> = p.samples.iter().map(|s| (s.range, flat(Anchor::Center.of(&s.rect)))).collect();
    let end = |near: &[(TimeRange, _)], i: usize, sample: &crate::PathSample| {
        let speed = fits(near, config).get(i).copied().flatten().and_then(|f| f.rate).map_or(Vec2::ZERO, |v| Vec2::new(v.x, v.y));
        End { range: sample.range, at: Anchor::Center.of(&sample.rect), size: Vec2::new(sample.rect.w, sample.rect.h), speed }
    };
    let head = points.get(..points.len().min(NEAR))?;
    let tail = points.get(points.len().saturating_sub(NEAR)..)?;
    Some((end(head, 0, p.samples.first()?), end(tail, tail.len().checked_sub(1)?, p.samples.last()?)))
}

/// Carries both ends to the other side of the gap at constant speed and compares the misses with
/// the size of the object. Two uncertain guesses are averaged, so one bad speed does not decide.
fn score(last: &End, first: &End, config: &JoinConfig) -> f64 {
    let hidden = first.range.start - last.range.end();
    if hidden < Tick::ZERO || hidden > config.max_hidden {
        return 0.0;
    }
    let time = (first.range.start - last.range.start).seconds();
    let miss = |speed: Vec2| (last.at + speed * time - first.at).length();
    let size = (last.size.length() + first.size.length()) / 2.0;
    let off = (miss(last.speed) + miss(first.speed)) / 2.0 / size;
    let alike = |a: f64, b: f64| a.min(b) / a.max(b);
    let score = (-off * off).exp() * alike(last.size.x, first.size.x) * alike(last.size.y, first.size.y);
    if score.is_finite() { score } else { 0.0 }
}
