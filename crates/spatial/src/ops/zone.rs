//! Zones and lines on the picture: entering, leaving, staying and crossing.

use crate::path::{self, in_range};
use crate::{Anchor, TrackPath, invalid};
use cfa4_geom::Vec2;
use cfa4_spatial_model::{EventKind, MAX_ITEMS, MAX_POLYGON_POINTS, MAX_TEXT, SceneEvent, SpatialError, TrackKey};
use cfa4_time::{Tick, TimeRange};
use std::collections::{BTreeMap, BTreeSet};

/// Most zones and lines in one call.
pub const MAX_ZONES: usize = 256;

#[derive(Clone, Debug, PartialEq)]
pub enum ZoneShape {
    /// Closed by itself. A shape that crosses itself uses the even-odd rule.
    Polygon(Vec<Vec2>),
    Line {
        from: Vec2,
        to: Vec2,
    },
}

/// A zone or a line, in source pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Zone {
    pub id: String,
    pub shape: ZoneShape,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoneConfig {
    pub anchor: Anchor,
    /// Shorter stays give no `ZoneDwell` event.
    pub min_dwell: Tick,
    /// After a longer time without a sample the track starts afresh: what happened in between is
    /// not known, so it gives no event.
    pub max_gap: Tick,
}

impl Default for ZoneConfig {
    fn default() -> Self {
        Self { anchor: Anchor::default(), min_dwell: Tick::from_units(1, 1), max_gap: Tick::from_units(1, 1) }
    }
}

/// Which way a line was crossed, looking along it from its first point to its second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Crossing {
    LeftToRight,
    RightToLeft,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ZoneEvent {
    pub event: SceneEvent,
    /// Only for `LineCross`.
    pub crossing: Option<Crossing>,
}

/// Finds the zone and line events of all tracks, ordered by time.
///
/// Entering and leaving are on the first frame on the new side. A track that is already inside
/// when it is first seen gives a stay, but no entry; the edge of a zone counts as inside. A line
/// is crossed on the first frame beyond it, if the path met the line between its two ends;
/// touching the line and turning back is not a crossing. The score is 1: this is geometry.
pub fn events(zones: &[Zone], paths: &[TrackPath], config: &ZoneConfig) -> Result<Vec<ZoneEvent>, SpatialError> {
    check_zones(zones)?;
    if config.min_dwell < Tick::ZERO || config.max_gap < Tick::ZERO {
        return Err(invalid("config", "a time is negative"));
    }
    let mut out = Vec::new();
    path::check(paths)?;
    for path in paths {
        for zone in zones {
            match &zone.shape {
                ZoneShape::Polygon(points) => stays(zone, points, path, config, &mut out),
                ZoneShape::Line { from, to } => crossings(zone, *from, *to, path, config, &mut out),
            }
            if out.len() > MAX_ITEMS {
                return Err(invalid("events", "too many entries"));
            }
        }
    }
    // the sort is stable, so events of one moment stay in track and zone order
    out.sort_by_key(|e| e.event.range.start);
    Ok(out)
}

fn check_zones(zones: &[Zone]) -> Result<(), SpatialError> {
    if zones.len() > MAX_ZONES {
        return Err(invalid("zones", "too many entries"));
    }
    let mut ids = BTreeSet::new();
    for (i, z) in zones.iter().enumerate() {
        let refuse = |why| Err(invalid(format!("zones[{i}]"), why));
        if z.id.is_empty() || z.id.len() > MAX_TEXT || z.id.chars().any(char::is_control) {
            return refuse("the id is empty, too long or has control characters");
        }
        if !ids.insert(&z.id) {
            return refuse("an id is used twice");
        }
        let points: &[Vec2] = match &z.shape {
            ZoneShape::Polygon(p) if p.len() < 3 || p.len() > MAX_POLYGON_POINTS => return refuse("a zone needs 3 to 4096 points"),
            ZoneShape::Polygon(p) => p,
            ZoneShape::Line { from, to } if from == to => return refuse("a line needs two different points"),
            ZoneShape::Line { from, to } => &[*from, *to],
        };
        if !points.iter().all(|p| in_range(p.x) && in_range(p.y)) {
            return refuse("coordinate is not finite or is out of range");
        }
    }
    Ok(())
}

fn event(kind: EventKind, range: TimeRange, zone: &Zone, track: &TrackKey, crossing: Option<Crossing>) -> ZoneEvent {
    ZoneEvent { event: SceneEvent { kind, range, subjects: vec![track.clone()], zone: Some(zone.id.clone()), score: 1.0 }, crossing }
}

fn stays(zone: &Zone, points: &[Vec2], path: &TrackPath, config: &ZoneConfig, out: &mut Vec<ZoneEvent>) {
    // the running stay, and whether the last sample was inside; None before the first sample
    let mut stay: Option<TimeRange> = None;
    let mut last: Option<(bool, Tick)> = None;
    let finish = |stay: Option<TimeRange>, out: &mut Vec<ZoneEvent>| {
        if let Some(s) = stay.filter(|s| s.duration >= config.min_dwell) {
            out.push(event(EventKind::ZoneDwell, s, zone, &path.track, None));
        }
    };
    for s in &path.samples {
        if last.is_some_and(|(_, end)| s.range.start - end > config.max_gap) {
            finish(stay.take(), out);
            last = None;
        }
        let inside = contains(points, config.anchor.of(&s.rect));
        match last {
            Some((false, _)) if inside => out.push(event(EventKind::ZoneEnter, s.range, zone, &path.track, None)),
            Some((true, _)) if !inside => {
                finish(stay.take(), out);
                out.push(event(EventKind::ZoneExit, s.range, zone, &path.track, None));
            }
            _ => {}
        }
        if inside {
            stay = Some(TimeRange::from_bounds(stay.map_or(s.range.start, |r| r.start), s.range.end()));
        }
        last = Some((inside, s.range.end()));
    }
    finish(stay, out);
}

/// Even-odd rule; a point exactly on an edge is inside.
fn contains(points: &[Vec2], p: Vec2) -> bool {
    let mut inside = false;
    let next = points.iter().cycle().skip(1);
    for (a, b) in points.iter().zip(next) {
        let side = cross(*a, *b, p);
        if side == 0.0 && p.x >= a.x.min(b.x) && p.x <= a.x.max(b.x) && p.y >= a.y.min(b.y) && p.y <= a.y.max(b.y) {
            return true;
        }
        if (a.y > p.y) != (b.y > p.y) && (side > 0.0) == (b.y > a.y) {
            inside = !inside;
        }
    }
    inside
}

/// Positive when `p` is to the right of the way from `a` to `b` on screen (Y points down).
fn cross(a: Vec2, b: Vec2, p: Vec2) -> f64 {
    (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)
}

fn crossings(zone: &Zone, from: Vec2, to: Vec2, path: &TrackPath, config: &ZoneConfig, out: &mut Vec<ZoneEvent>) {
    // the last point beside the line, and where the path first touched the line since then
    let mut beside: Option<(f64, Vec2)> = None;
    let mut touch: Option<Vec2> = None;
    let mut end: Option<Tick> = None;
    for s in &path.samples {
        if end.is_some_and(|e| s.range.start - e > config.max_gap) {
            beside = None;
            touch = None;
        }
        end = Some(s.range.end());
        let p = config.anchor.of(&s.rect);
        let side = cross(from, to, p);
        if side == 0.0 {
            touch = touch.or(Some(p));
            continue;
        }
        if let Some((before, q)) = beside
            && (before > 0.0) != (side > 0.0)
        {
            let met = touch.unwrap_or_else(|| q.lerp(p, before / (before - side)));
            let along = to - from;
            let t = ((met.x - from.x) * along.x + (met.y - from.y) * along.y) / (along.x * along.x + along.y * along.y);
            if (0.0..=1.0).contains(&t) {
                let way = if side > 0.0 { Crossing::LeftToRight } else { Crossing::RightToLeft };
                out.push(event(EventKind::LineCross, s.range, zone, &path.track, Some(way)));
            }
        }
        beside = Some((side, p));
        touch = None;
    }
}

/// Totals of one zone or line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ZoneCount {
    pub entered: u64,
    pub left: u64,
    pub left_to_right: u64,
    pub right_to_left: u64,
    /// The stays that were long enough to be an event, added up over all tracks.
    pub dwell: Tick,
    /// Tracks that gave at least one event.
    pub tracks: BTreeSet<TrackKey>,
}

/// Adds the events up by zone id.
pub fn count(events: &[ZoneEvent]) -> BTreeMap<String, ZoneCount> {
    let mut out: BTreeMap<String, ZoneCount> = BTreeMap::new();
    for e in events {
        let Some(zone) = &e.event.zone else { continue };
        let c = out.entry(zone.clone()).or_default();
        match (e.event.kind, e.crossing) {
            (EventKind::ZoneEnter, _) => c.entered += 1,
            (EventKind::ZoneExit, _) => c.left += 1,
            (EventKind::ZoneDwell, _) => c.dwell = Tick(c.dwell.0.saturating_add(e.event.range.duration.0)),
            (EventKind::LineCross, Some(Crossing::LeftToRight)) => c.left_to_right += 1,
            (EventKind::LineCross, Some(Crossing::RightToLeft)) => c.right_to_left += 1,
            _ => continue,
        }
        c.tracks.extend(e.event.subjects.iter().cloned());
    }
    out
}
