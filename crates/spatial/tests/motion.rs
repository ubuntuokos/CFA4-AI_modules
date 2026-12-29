//! Motion, relations, events and join proposals on synthetic tracks (plan chapter 12.2).

use cfa4_geom::{Rect, Vec2};
use cfa4_spatial::join::{JoinConfig, propose};
use cfa4_spatial::motion::{CameraView, Distance, Motion, MotionConfig, analyse, on_picture, without_camera};
use cfa4_spatial::relations::{Observed, relations};
use cfa4_spatial::{Anchor, PathSample, TrackPath, scene_events};
use cfa4_spatial_model::{
    CoordinateFrame, EventKind, FrameId, FrameKind, Header, MotionKind, Provenance, RelationKind, SCHEMA_VERSION, SpatialDocument, TrackKey, Unit, Vec3,
};
use cfa4_time::{Tick, TimeRange};
use proptest::prelude::*;

fn key(n: u64) -> TrackKey {
    TrackKey { run_id: "run".into(), stream_index: 0, local_id: n }
}

fn frame(i: usize) -> Tick {
    Tick::from_units(i as i64, 25)
}

fn frames(from: usize, to: usize) -> TimeRange {
    TimeRange::from_bounds(frame(from), frame(to))
}

/// A box of 80×60 px whose centre follows `at`, on the frames `from..to` of 1/25 s.
fn track(n: u64, from: usize, to: usize, at: impl Fn(f64) -> (f64, f64)) -> TrackPath {
    let sample = |i: usize| {
        let (x, y) = at(frame(i).seconds());
        PathSample { range: frames(i, i + 1), rect: Rect::new(x - 40.0, y - 30.0, 80.0, 60.0) }
    };
    TrackPath { track: key(n), samples: (from..to).map(sample).collect() }
}

fn config() -> MotionConfig {
    MotionConfig::for_image(1920, 1080)
}

fn picture(path: &TrackPath) -> Motion {
    on_picture(path, Anchor::Center, FrameId(0), &config()).unwrap()
}

fn kinds(m: &Motion) -> Vec<MotionKind> {
    m.segments.iter().map(|s| s.kind).collect()
}

fn rms(errors: impl Iterator<Item = f64>) -> f64 {
    let (sum, n) = errors.fold((0.0, 0), |(s, n), e| (s + e * e, n + 1));
    (sum / f64::from(n)).sqrt()
}

/// Small repeatable errors of about one `size`, without a random generator.
fn wobble(i: usize, size: f64) -> f64 {
    let x = (i as f64 * 12.9898).sin() * 43_758.547;
    (x - x.floor() - 0.5) * 3.46 * size
}

#[test]
fn the_centre_is_within_half_a_pixel() {
    let paths: [fn(f64) -> (f64, f64); 4] = [
        |t| (100.0 + 300.0 * t, 200.0 + 50.0 * t),
        |t| (100.0 + 80.0 * t * t, 500.0),
        // a circle of 200 px in 3 s
        |t| (900.0 + 200.0 * (t * 2.0944).cos(), 500.0 + 200.0 * (t * 2.0944).sin()),
        // stops dead after 2 s
        |t| (100.0 + 200.0 * t.min(2.0), 500.0),
    ];
    for (n, at) in paths.into_iter().enumerate() {
        let m = picture(&track(1, 0, 100, at));
        let off = m.trajectory.samples.iter().map(|s| {
            let (x, y) = at(s.time.seconds());
            (s.position.x - x).hypot(s.position.y - y)
        });
        let error = rms(off);
        assert!(error <= 0.5, "path {n}: {error} px");
    }
}

#[test]
fn speed_and_error_are_right() {
    let straight = |t: f64| (100.0 + 300.0 * t, 200.0 - 40.0 * t);
    let m = picture(&track(1, 0, 60, straight));
    for s in &m.trajectory.samples {
        let v = s.velocity.unwrap();
        assert!((v.x - 300.0).abs() < 1e-6 && (v.y + 40.0).abs() < 1e-6 && v.z == 0.0, "{v:?}");
        assert!(s.uncertainty > 0.0 && s.uncertainty <= 0.5, "a marked box is never exact: {}", s.uncertainty);
    }
    // 4 px of error on every box: the path gets better than its samples, and says how good it is
    let mut noisy = track(1, 0, 200, straight);
    for (i, s) in noisy.samples.iter_mut().enumerate() {
        s.rect.x += wobble(i, 4.0);
    }
    let m = picture(&noisy);
    let error = rms(m.trajectory.samples.iter().map(|s| s.position.x - straight(s.time.seconds()).0));
    let claimed = rms(m.trajectory.samples.iter().map(|s| s.uncertainty));
    assert!(error < 3.0 && claimed / error > 0.6 && claimed / error < 1.7, "error {error}, claimed {claimed}");
    assert_eq!(kinds(&m), [MotionKind::Steady], "noise is not a turn");
}

#[test]
fn a_variable_frame_rate_does_not_change_the_speed() {
    let mut start = Tick::ZERO;
    let samples = (0..60)
        .map(|i| {
            let range = TimeRange::new(start, Tick::from_units(1, if i % 3 == 0 { 15 } else { 30 }));
            let x = 100.0 + 240.0 * start.seconds();
            start = range.end();
            PathSample { range, rect: Rect::new(x, 100.0, 50.0, 50.0) }
        })
        .collect();
    let m = picture(&TrackPath { track: key(1), samples });
    assert!(m.trajectory.samples.iter().all(|s| (s.velocity.unwrap().x - 240.0).abs() < 1e-6));
}

#[test]
fn segments_name_the_kind_of_motion() {
    let stop = |t: f64| (100.0 + 200.0 * t.min(2.0), 500.0);
    let m = picture(&track(1, 0, 100, stop));
    assert_eq!((m.segments.first().unwrap().kind, m.segments.last().unwrap().kind), (MotionKind::Steady, MotionKind::Still));
    let halt = m.segments.last().unwrap().range.start;
    assert!((halt - frame(50)).abs() <= frame(5), "still from {halt:?}");

    assert_eq!(kinds(&picture(&track(1, 0, 60, |_| (500.0, 500.0)))), [MotionKind::Still]);
    let circle = |t: f64| (900.0 + 200.0 * (t * 2.0944).cos(), 500.0 + 200.0 * (t * 2.0944).sin());
    assert_eq!(kinds(&picture(&track(1, 0, 75, circle))), [MotionKind::Turning]);
    let faster = kinds(&picture(&track(1, 0, 50, |t| (100.0 + 100.0 * t + 300.0 * t * t, 500.0))));
    assert_eq!(faster, [MotionKind::Accelerating]);
    let slower = kinds(&picture(&track(1, 0, 25, |t| (100.0 + 800.0 * t - 300.0 * t * t, 500.0))));
    assert_eq!(slower, [MotionKind::Decelerating]);
}

#[test]
fn a_gap_ends_a_segment_and_one_sample_has_no_speed() {
    let mut path = track(1, 0, 20, |t| (100.0 + 300.0 * t, 200.0));
    path.samples.extend(track(1, 60, 80, |t| (100.0 + 300.0 * t, 200.0)).samples);
    let m = picture(&path);
    assert_eq!(m.segments.iter().map(|s| s.range).collect::<Vec<_>>(), [frames(0, 20), frames(60, 80)]);
    let single = picture(&track(1, 5, 6, |_| (10.0, 10.0)));
    assert_eq!((single.trajectory.samples.len(), single.trajectory.samples[0].velocity, single.segments.len()), (1, None, 0));
}

/// Turns the camera to the right by `pan` and up by `tilt` (degrees).
fn view(pan: f64, tilt: f64, position: Vec3, focal: f64) -> CameraView {
    let ((sp, cp), (st, ct)) = ((-pan).to_radians().sin_cos(), tilt.to_radians().sin_cos());
    let rotation = [[cp, sp * st, sp * ct], [0.0, ct, -st], [-sp, cp * st, cp * ct]];
    CameraView { rotation, position, focal: Vec2::new(focal, focal), center: Vec2::new(960.0, 540.0) }
}

/// The picture of a world point, worked out on its own so it does not repeat the code under test.
fn see(v: &CameraView, p: Vec3) -> (Vec2, f64) {
    let d = [p.x - v.position.x, p.y - v.position.y, p.z - v.position.z];
    let c: Vec<f64> = (0..3).map(|k| (0..3).map(|r| v.rotation[r][k] * d[r]).sum()).collect();
    (Vec2::new(960.0 + v.focal.x * c[0] / -c[2], 540.0 - v.focal.y * c[1] / -c[2]), -c[2])
}

#[test]
fn a_still_object_stays_still_when_the_camera_moves() {
    let object = Vec3::new(1.0, 0.5, -8.0);
    let turning: Vec<CameraView> = (0..75).map(|i| view(f64::from(i) * 0.2 - 5.0, f64::from(i) * 0.05, Vec3::default(), 1500.0 + f64::from(i))).collect();
    let moving: Vec<CameraView> = (0..75).map(|i| view(f64::from(i) * 0.1, 0.0, Vec3::new(f64::from(i) * 0.02, 0.0, f64::from(i) * -0.03), 1500.0)).collect();
    for (name, views, needs_distance) in [("turning", &turning, false), ("moving", &moving, true)] {
        let (seen, depth): (Vec<Vec2>, Vec<f64>) = views.iter().map(|v| see(v, object)).unzip();
        let samples =
            seen.iter().enumerate().map(|(i, p)| PathSample { range: frames(i, i + 1), rect: Rect::new(p.x - 20.0, p.y - 20.0, 40.0, 40.0) }).collect();
        let path = TrackPath { track: key(1), samples };
        assert_ne!(kinds(&picture(&path)), [MotionKind::Still], "{name}: on the picture it moves");

        let unknown = without_camera(&path, Anchor::Center, views, Distance::Unknown).unwrap();
        assert_eq!(unknown.is_none(), needs_distance, "{name}");
        let steady = without_camera(&path, Anchor::Center, views, Distance::Known(&depth)).unwrap().unwrap();
        for points in [unknown, Some(steady)].into_iter().flatten() {
            let error = rms(points.iter().map(|p| (*p - seen[0]).length()));
            assert!(error <= 1.0, "{name}: {error} px");
            let points: Vec<_> = path.samples.iter().zip(&points).map(|(s, p)| (s.range, Vec3::new(p.x, p.y, 0.0))).collect();
            let m = analyse(&path.track, &points, FrameId(0), true, &config()).unwrap();
            assert_eq!(kinds(&m), [MotionKind::Still], "{name}");
            assert!(m.trajectory.camera_compensated);
        }
    }
}

#[test]
fn bad_cameras_are_refused() {
    let path = track(1, 0, 2, |_| (960.0, 540.0));
    let good = view(0.0, 0.0, Vec3::default(), 1000.0);
    let mirrored = CameraView { rotation: [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], ..good };
    let flat = CameraView { focal: Vec2::new(0.0, 1000.0), ..good };
    for bad in [mirrored, flat] {
        assert!(without_camera(&path, Anchor::Center, &[good, bad], Distance::Unknown).is_err());
    }
    assert!(without_camera(&path, Anchor::Center, &[good], Distance::Unknown).is_err());
    assert!(without_camera(&path, Anchor::Center, &[good, good], Distance::Known(&[1.0, 0.0])).is_err());
    // turned right round: the object is behind the first camera
    let behind = view(180.0, 0.0, Vec3::default(), 1000.0);
    assert_eq!(without_camera(&path, Anchor::Center, &[good, behind], Distance::Unknown).unwrap(), None);
}

/// The first walks right through the second, which stands still.
#[test]
fn relations_events_and_the_document() {
    let walker = track(1, 0, 100, |t| (200.0 + 200.0 * t, 500.0));
    let post = track(2, 10, 100, |_| (600.0, 500.0));
    let (near, far) = (vec![4.0; 100], vec![6.0; 90]);
    let seen = [Observed { path: &walker, distances: Some(&near) }, Observed { path: &post, distances: Some(&far) }];
    let found = relations(&seen, &config()).unwrap();
    let of = |kind| found.iter().filter(|r| r.kind == kind).map(|r| r.range).collect::<Vec<_>>();
    // centres 400 px apart, boxes 80 px wide, 8 px per frame: touching after 40 frames, clear after 60
    assert_eq!(of(RelationKind::LeftOf), [frames(10, 41)]);
    assert_eq!(of(RelationKind::Overlaps), [frames(41, 60)]);
    assert_eq!(of(RelationKind::RightOf), [frames(60, 100)]);
    assert_eq!(of(RelationKind::InFrontOf), [frames(10, 100)]);
    assert_eq!(of(RelationKind::Behind), []);
    let (nearing, leaving) = (of(RelationKind::Approaching), of(RelationKind::Receding));
    assert!(nearing.len() == 1 && (nearing[0].end() - frame(50)).abs() <= frame(3), "{nearing:?}");
    assert!(leaving.len() == 1 && (leaving[0].start - frame(50)).abs() <= frame(3), "{leaving:?}");
    let unknown = relations(&seen.map(|o| Observed { distances: None, ..o }), &config()).unwrap();
    assert!(unknown.iter().all(|r| !matches!(r.kind, RelationKind::InFrontOf | RelationKind::Behind)));

    let paths = [walker, post];
    let motions: Vec<Motion> = paths.iter().map(picture).collect();
    let segments: Vec<_> = motions.iter().flat_map(|m| m.segments.clone()).collect();
    let events = scene_events(frames(0, 100), &paths, &segments, &found).unwrap();
    assert_eq!(events.iter().map(|e| (e.kind, e.range.start)).collect::<Vec<_>>(), [(EventKind::Appear, frame(10)), (EventKind::Approach, frame(10))]);

    let provenance = Provenance { analyzer: "cfa4-spatial".into(), analyzer_version: "1".into(), model: None, backend: None, device: None };
    let header = Header { schema_version: SCHEMA_VERSION, project_uuid: None, asset_sha256: "a".repeat(64), stream_index: 0, run_id: "run".into(), provenance };
    let mut doc = SpatialDocument::new(header);
    doc.frames.push(CoordinateFrame { id: FrameId(0), kind: FrameKind::SourcePixel, unit: Unit::Pixel, parent: None });
    doc.trajectories = motions.into_iter().map(|m| m.trajectory).collect();
    (doc.segments, doc.relations, doc.events) = (segments, found, events);
    assert_eq!(SpatialDocument::from_json(&doc.to_json().unwrap()).unwrap(), doc);
}

#[test]
fn a_stop_is_an_event_on_one_frame() {
    let path = track(1, 0, 100, |t| (100.0 + 200.0 * t.min(2.0), 500.0));
    let m = picture(&path);
    let events = scene_events(frames(0, 100), &[path], &m.segments, &[]).unwrap();
    assert_eq!(events.iter().map(|e| e.kind).collect::<Vec<_>>(), [EventKind::Stop]);
    assert_eq!(events[0].range.duration, frame(1));
}

#[test]
fn a_hidden_object_is_proposed_to_go_on() {
    let run = |t: f64| (100.0 + 300.0 * t, 200.0);
    // two objects cross behind a pillar: each goes on with its own motion
    let back = |t: f64| (1300.0 - 300.0 * t, 260.0);
    let paths = [track(1, 0, 40, run), track(2, 0, 40, back), track(3, 60, 100, back), track(4, 60, 100, run)];
    let before = paths.clone();
    let found = propose(&paths, &config(), &JoinConfig::default()).unwrap();
    let mut pairs: Vec<_> = found.iter().map(|p| (p.earlier.local_id, p.later.local_id, p.hidden)).collect();
    pairs.sort_by_key(|p| p.0);
    assert_eq!(pairs, [(1, 4, frames(40, 60)), (2, 3, frames(40, 60))]);
    assert!(found.iter().all(|p| p.score > 0.99));
    assert_eq!(paths, before);

    let away = [track(1, 0, 40, run), track(2, 60, 100, |_| (1500.0, 900.0))];
    assert_eq!(propose(&away, &config(), &JoinConfig::default()).unwrap(), []);
    let late = [track(1, 0, 40, run), track(2, 100, 140, run)];
    assert_eq!(propose(&late, &config(), &JoinConfig::default()).unwrap(), [], "hidden for longer than 2 s");
    let mut bigger = [track(1, 0, 40, run), track(2, 60, 100, run)];
    for s in &mut bigger[1].samples {
        s.rect = Rect::new(s.rect.x - 80.0, s.rect.y - 60.0, 240.0, 180.0);
    }
    assert_eq!(propose(&bigger, &config(), &JoinConfig::default()).unwrap(), [], "three times the size");
}

fn any_number() -> impl Strategy<Value = f64> {
    prop_oneof![6 => 1.0..500.0, 1 => any::<f64>(), 1 => prop::sample::select(vec![1e12, -1e12, 1e-12, 0.0])]
}

proptest! {
    /// Whatever goes in: an error or a result that the contract accepts, and the same one again.
    #[test]
    fn hostile_tracks_give_errors_or_valid_results(
        boxes in prop::collection::vec((any_number(), any_number(), any_number(), any_number(), 1i64..2_000_000_000_000, 0i64..3), 1..25),
        depth in any_number(),
        still in any_number(),
    ) {
        let mut start = Tick::ZERO;
        let samples = boxes.iter().map(|(x, y, w, h, d, gap)| {
            let range = TimeRange::new(start + Tick(*gap * 100_000_000_000), Tick(*d));
            start = range.end();
            PathSample { range, rect: Rect::new(*x, *y, *w, *h) }
        }).collect();
        let a = TrackPath { track: key(1), samples };
        let b = TrackPath { track: key(2), ..a.clone() };
        let config = MotionConfig { still, ..config() };
        let views = vec![CameraView { position: Vec3::new(depth, 0.0, 0.0), ..view(depth, 0.0, Vec3::default(), 1000.0) }; a.samples.len()];
        let _ = without_camera(&a, Anchor::Center, &views, Distance::Known(&vec![depth; a.samples.len()]));
        let _ = propose(&[a.clone(), b.clone()], &config, &JoinConfig::default());
        let related = relations(&[Observed { path: &a, distances: None }, Observed { path: &b, distances: None }], &config);
        if let Ok(m) = on_picture(&a, Anchor::BottomCenter, FrameId(0), &config) {
            prop_assert_eq!(&m, &on_picture(&a, Anchor::BottomCenter, FrameId(0), &config).unwrap());
            let related = related.unwrap();
            let provenance = Provenance { analyzer: "t".into(), analyzer_version: "1".into(), model: None, backend: None, device: None };
            let header = Header { schema_version: SCHEMA_VERSION, project_uuid: None, asset_sha256: "a".repeat(64), stream_index: 0, run_id: "run".into(), provenance };
            let mut doc = SpatialDocument::new(header);
            doc.frames.push(CoordinateFrame { id: FrameId(0), kind: FrameKind::SourcePixel, unit: Unit::Pixel, parent: None });
            doc.events = scene_events(TimeRange::new(Tick::ZERO, start), &[a, b], &m.segments, &related).unwrap();
            (doc.trajectories, doc.segments, doc.relations) = (vec![m.trajectory], m.segments, related);
            prop_assert!(doc.validate().is_ok(), "{:?}", doc.validate());
        }
    }
}
