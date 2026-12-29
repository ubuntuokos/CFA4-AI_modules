//! Moments worth finding again: an object appears, leaves, stops, or nears another one.

use crate::{TrackPath, path};
use cfa4_spatial_model::{EventKind, MotionKind, MotionSegment, RelationKind, SceneEvent, SpatialError, SpatialRelation, TrackKey};
use cfa4_time::{Tick, TimeRange};
use std::collections::HashMap;

/// Collects the events of the analysed time `span`, ordered by time. Zone events come from
/// [`crate::ops::zone`].
///
/// A track that is there from the first moment of `span` does not appear, and one that is there to
/// the end does not disappear. These events are about the track: an object that was only hidden for
/// a while and got a new track gives both, unless the join was accepted first (see [`crate::join`]).
pub fn scene_events(span: TimeRange, paths: &[TrackPath], segments: &[MotionSegment], relations: &[SpatialRelation]) -> Result<Vec<SceneEvent>, SpatialError> {
    path::check(paths)?;
    let event = |kind, range, subjects, score| SceneEvent { kind, range, subjects, zone: None, score };
    let mut out = Vec::new();
    for p in paths {
        let (Some(first), Some(last)) = (p.samples.first(), p.samples.last()) else { continue };
        if first.range.start > span.start {
            out.push(event(EventKind::Appear, first.range, vec![p.track.clone()], 1.0));
        }
        if last.range.end() < span.end() {
            out.push(event(EventKind::Disappear, last.range, vec![p.track.clone()], 1.0));
        }
    }
    let mut before: HashMap<&TrackKey, &MotionSegment> = HashMap::new();
    for s in segments {
        let last = before.insert(&s.track, s);
        // a stop needs motion right before it, not after a gap
        if s.kind == MotionKind::Still && last.is_some_and(|l| l.kind != MotionKind::Still && l.range.end() == s.range.start) {
            let frame = first_frame(paths, &s.track, s.range.start).unwrap_or(s.range);
            out.push(event(EventKind::Stop, frame, vec![s.track.clone()], s.score));
        }
    }
    for r in relations.iter().filter(|r| r.kind == RelationKind::Approaching) {
        out.push(event(EventKind::Approach, r.range, vec![r.subject.clone(), r.object.clone()], r.score));
    }
    out.sort_by_key(|e| e.range.start);
    Ok(out)
}

fn first_frame(paths: &[TrackPath], track: &TrackKey, start: Tick) -> Option<TimeRange> {
    let samples = &paths.iter().find(|p| p.track == *track)?.samples;
    let i = samples.binary_search_by_key(&start, |s| s.range.start).ok()?;
    samples.get(i).map(|s| s.range)
}
