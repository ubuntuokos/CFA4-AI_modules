//! How two tracks lie and move relative to each other on the picture.

use crate::motion::{MotionConfig, fits};
use crate::path;
use crate::{Anchor, PathSample, TrackPath, invalid};
use cfa4_spatial_model::{MAX_ITEMS, RelationKind, SpatialError, SpatialRelation, Vec3};
use cfa4_time::TimeRange;

/// Most tracks in one call: every pair is compared.
pub const MAX_TRACKS: usize = 256;

/// One track, and how far it is at each sample if that is known.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Observed<'a> {
    pub path: &'a TrackPath,
    /// Along the viewing direction. Without it nothing is said about in front and behind.
    pub distances: Option<&'a [f64]>,
}

/// Finds the relations that last at least `config.min_segment`, for every pair of tracks.
///
/// Each pair is reported once, with the track given first as the subject. Left and right mean that
/// the boxes are clear of each other. Approaching and receding mean that the distance between
/// the centres on the picture changes faster than `config.still`; the camera's motion moves both
/// alike and does not matter, but the depth is not seen.
pub fn relations(tracks: &[Observed<'_>], config: &MotionConfig) -> Result<Vec<SpatialRelation>, SpatialError> {
    config.check()?;
    if tracks.len() > MAX_TRACKS {
        return Err(invalid("tracks", "too many entries"));
    }
    for (i, t) in tracks.iter().enumerate() {
        path::check(std::slice::from_ref(t.path)).map_err(|_| invalid(format!("tracks[{i}]"), "has a bad sample"))?;
        let good = |d: &[f64]| d.len() == t.path.samples.len() && d.iter().all(|d| path::in_range(*d) && *d > 0.0);
        if !t.distances.is_none_or(good) {
            return Err(invalid(format!("tracks[{i}].distances"), "there must be one positive distance for each sample"));
        }
        if tracks.iter().take(i).any(|o| o.path.track == t.path.track) {
            return Err(invalid(format!("tracks[{i}]"), "a track is given twice"));
        }
    }
    let mut out = Vec::new();
    for (i, subject) in tracks.iter().enumerate() {
        for object in tracks.iter().skip(i + 1) {
            pair(subject, object, config, &mut out);
            if out.len() > MAX_ITEMS {
                return Err(invalid("relations", "too many entries"));
            }
        }
    }
    out.sort_by_key(|r| r.range.start);
    Ok(out)
}

/// Both tracks in one frame.
struct Shared {
    range: TimeRange,
    a: PathSample,
    b: PathSample,
    /// Distance of the subject less that of the object.
    depth: Option<f64>,
}

fn pair(subject: &Observed<'_>, object: &Observed<'_>, config: &MotionConfig, out: &mut Vec<SpatialRelation>) {
    let shared = shared(subject, object);
    for stretch in shared.chunk_by(|x, y| y.range.start - x.range.end() <= config.max_gap) {
        let centre = |s: &PathSample| Anchor::Center.of(&s.rect);
        let apart: Vec<_> = stretch.iter().map(|s| (s.range, Vec3::new((centre(&s.a) - centre(&s.b)).length(), 0.0, 0.0))).collect();
        let speeds: Vec<Option<f64>> = fits(&apart, config)
            .iter()
            .map(|f| f.as_ref().and_then(|f| Some((f.rate?.x, f.sigma[1]))).map(|(v, e)| if v.abs() > config.still.max(2.0 * e) { v } else { 0.0 }))
            .collect();
        let mut add = |kind: RelationKind, holds: &dyn Fn(usize, &Shared) -> bool| {
            let marks: Vec<(TimeRange, bool)> = stretch.iter().enumerate().map(|(i, s)| (s.range, holds(i, s))).collect();
            for run in marks.chunk_by(|x, y| x.1 == y.1) {
                let (Some(first), Some(last)) = (run.first().filter(|r| r.1), run.last()) else { continue };
                let range = TimeRange::from_bounds(first.0.start, last.0.end());
                if range.duration >= config.min_segment {
                    out.push(SpatialRelation { subject: subject.path.track.clone(), object: object.path.track.clone(), kind, range, score: 1.0 });
                }
            }
        };
        let speed = |i: usize| speeds.get(i).copied().flatten().unwrap_or(0.0);
        add(RelationKind::LeftOf, &|_, s| s.a.rect.right() <= s.b.rect.x);
        add(RelationKind::RightOf, &|_, s| s.b.rect.right() <= s.a.rect.x);
        add(RelationKind::Overlaps, &|_, s| s.a.rect.intersect(&s.b.rect).is_some());
        add(RelationKind::InFrontOf, &|_, s| s.depth.is_some_and(|d| d < 0.0));
        add(RelationKind::Behind, &|_, s| s.depth.is_some_and(|d| d > 0.0));
        add(RelationKind::Approaching, &|i, _| speed(i) < 0.0);
        add(RelationKind::Receding, &|i, _| speed(i) > 0.0);
    }
}

/// The frames both tracks have. Both are in time order, so one pass is enough.
fn shared(a: &Observed<'_>, b: &Observed<'_>) -> Vec<Shared> {
    let distance = |o: &Observed<'_>, i: usize| o.distances.and_then(|d| d.get(i)).copied();
    let mut others = b.path.samples.iter().enumerate().peekable();
    let mut out = Vec::new();
    for (i, s) in a.path.samples.iter().enumerate() {
        while others.next_if(|(_, o)| o.range.start < s.range.start).is_some() {}
        if let Some((j, o)) = others.next_if(|(_, o)| o.range.start == s.range.start) {
            let depth = distance(a, i).zip(distance(b, j)).map(|(x, y)| x - y);
            out.push(Shared { range: s.range, a: *s, b: *o, depth });
        }
    }
    out
}
