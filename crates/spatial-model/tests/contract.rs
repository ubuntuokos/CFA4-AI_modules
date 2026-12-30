//! The contract from the outside: a full document survives JSON unchanged, and every damaged one
//! is refused with a reason.

use cfa4_geom::{Rect, Vec2};
use cfa4_spatial_model::*;
use cfa4_time::{TICKS_PER_SECOND, Tick, TimeRange};
use proptest::prelude::*;
use serde_json::{Value, json};

const PIXELS: FrameId = FrameId(1);
const CAMERA: FrameId = FrameId(2);
const WORLD: FrameId = FrameId(3);

fn sec(n: i64) -> Tick {
    Tick(n * TICKS_PER_SECOND)
}

fn header() -> Header {
    Header {
        schema_version: SCHEMA_VERSION,
        project_uuid: Some("0190b7a4-5c1e-7d3a-9f00-0123456789ab".into()),
        asset_sha256: "a".repeat(64),
        stream_index: 0,
        run_id: "run-1".into(),
        provenance: Provenance {
            analyzer: "test".into(),
            analyzer_version: "1.0".into(),
            model: Some(ModelInfo { model_id: "detector".into(), weight_sha256: "b".repeat(64), licence: "Apache-2.0".into() }),
            backend: Some("cuda".into()),
            device: None,
        },
    }
}

fn detection(id: u64, geometry: Geometry) -> Detection {
    Detection {
        id,
        frame: FrameRef { frame_index: 25, time: sec(1), width: 1920, height: 1080 },
        class_id: 0,
        class_name: Some("személy".into()),
        score: 0.9,
        geometry,
        mask: None,
        keypoints: Vec::new(),
        track: Some(header().track(7)),
        parent: None,
    }
}

/// A document that uses every type and every optional field.
fn full() -> SpatialDocument {
    let h = header();
    let (a, b) = (h.track(7), h.track(8));
    let range = TimeRange::new(sec(1), sec(2));
    let mut doc = SpatialDocument::new(h);
    let frame = |id, kind, unit, parent| CoordinateFrame { id, kind, unit, parent };
    doc.frames = vec![
        frame(PIXELS, FrameKind::SourcePixel, Unit::Pixel, Some(CAMERA)),
        frame(CAMERA, FrameKind::Camera, Unit::Unscaled, Some(WORLD)),
        frame(WORLD, FrameKind::World, Unit::Unscaled, None),
        frame(FrameId(4), FrameKind::NormalizedImage, Unit::Unscaled, None),
    ];
    let mut first = detection(1, Geometry::AxisBox { frame: PIXELS, rect: Rect::new(-10.5, 20.0, 100.0, 200.25) });
    first.mask = Some(MaskRef { sha256: "c".repeat(64), width: 1920, height: 1080 });
    first.keypoints = vec![Keypoint { index: 3, position: Vec2::new(0.1, 0.2), score: 1.0 }];
    let mut second = detection(2, Geometry::OrientedBox { frame: PIXELS, center: Vec2::new(50.0, 60.0), width: 10.0, height: 20.0, angle_deg: 33.3 });
    second.parent = Some(1);
    let triangle = vec![Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0)];
    doc.detections = vec![first, second, detection(3, Geometry::Polygon { frame: FrameId(4), points: triangle })];
    let sample = |t, x, velocity| TrajectorySample { time: sec(t), position: Vec3::new(x, 2.0, 0.0), velocity, uncertainty: 0.5 };
    doc.trajectories = vec![MotionTrajectory {
        track: a.clone(),
        space: PIXELS,
        camera_compensated: false,
        samples: vec![sample(1, 1.0, Some(Vec3::new(3.0, 4.0, 0.0))), sample(2, 4.0, None)],
    }];
    doc.segments = vec![MotionSegment { track: a.clone(), range, kind: MotionKind::Steady, score: 0.5 }];
    doc.relations = vec![SpatialRelation { subject: a.clone(), object: b.clone(), kind: RelationKind::LeftOf, range, score: 1.0 }];
    doc.events = vec![SceneEvent { kind: EventKind::ZoneEnter, range, subjects: vec![a.clone()], zone: Some("ajtó".into()), score: 1.0 }];
    doc.artifacts =
        vec![ArtifactRef { kind: ArtifactKind::GaussianSplat, sha256: "d".repeat(64), bytes: 1024, format: "ply".into(), format_version: "1.0".into() }];
    doc.scene = Some(SpatialScene {
        world: WORLD,
        cameras: vec![CameraLink { camera_id: "cam-a".into(), stream_index: 0 }],
        objects: vec![SceneObject {
            id: 1,
            tracks: vec![a, TrackKey { run_id: "run-2".into(), stream_index: 1, local_id: 7 }],
            class_name: None,
            samples: vec![SpatialSample {
                time: sec(1),
                position: Vec3::new(1.0, 2.0, -3.0),
                covariance: [1.0, 0.0, 0.0, 1.0, 0.0, 1.0],
                source: SampleSource::DepthLift,
            }],
        }],
    });
    doc
}

/// Changes one value of the full document's JSON and reads it back.
fn damaged(pointer: &str, value: Value) -> Result<SpatialDocument, SpatialError> {
    let mut json: Value = serde_json::from_slice(&full().to_json().unwrap()).unwrap();
    *json.pointer_mut(pointer).unwrap_or_else(|| panic!("no {pointer}")) = value;
    SpatialDocument::from_json(&serde_json::to_vec(&json).unwrap())
}

#[test]
fn a_full_document_round_trips() {
    let doc = full();
    let bytes = doc.to_json().unwrap();
    let back = SpatialDocument::from_json(&bytes).unwrap();
    assert_eq!(back, doc);
    assert_eq!(back.to_json().unwrap(), bytes, "the same document gives the same bytes");
}

#[test]
fn an_empty_document_and_unknown_fields_are_fine() {
    let doc = SpatialDocument::new(header());
    let mut json: Value = serde_json::from_slice(&doc.to_json().unwrap()).unwrap();
    assert_eq!(json.as_object().unwrap().len(), 1, "empty lists are left out");
    json["addedLater"] = json!({"x": 1});
    assert_eq!(SpatialDocument::from_json(&serde_json::to_vec(&json).unwrap()).unwrap(), doc);
}

#[test]
fn a_newer_version_is_named_even_when_its_shape_is_unknown() {
    let newer = br#"{"header": {"schema_version": 2, "something": "else"}, "detections": "elsewhere"}"#;
    assert_eq!(SpatialDocument::from_json(newer), Err(SpatialError::UnsupportedVersion { found: 2 }));
}

#[test]
fn damaged_values_are_refused_with_their_position() {
    let cases: Vec<(&str, Value, &str)> = vec![
        ("/header/project_uuid", json!("00000000-0000-0000-0000-000000000000"), "header"),
        ("/header/asset_sha256", json!("A".repeat(64)), "header"),
        ("/header/run_id", json!(""), "header"),
        ("/header/provenance/model/weight_sha256", json!("12"), "header"),
        ("/frames/0/unit", json!("meter"), "frames[0]"),
        ("/frames/1/id", json!(1), "frames"),
        ("/frames/0/parent", Value::Null, ""),
        ("/frames/0/parent", json!(99), "frames[0]"),
        ("/frames/1/parent", json!(2), "frames[0]"),
        ("/detections/0/score", json!(1.5), "detections[0]"),
        ("/detections/0/score", json!(-0.1), "detections[0]"),
        ("/detections/0/class_name", json!("a\nb"), "detections[0]"),
        ("/detections/0/frame/time", json!(-1), "detections[0]"),
        ("/detections/0/frame/width", json!(0), "detections[0]"),
        ("/detections/0/geometry/rect/w", json!(-5.0), "detections[0]"),
        ("/detections/0/geometry/rect/x", json!(1e300), "detections[0]"),
        ("/detections/0/geometry/frame", json!(3), "detections[0]"),
        ("/detections/0/geometry/frame", json!(50), "detections[0]"),
        ("/detections/0/mask/height", json!(0), "detections[0]"),
        ("/detections/0/keypoints/0/score", json!(2.0), "detections[0]"),
        ("/detections/0/track/run_id", json!("run-2"), "detections[0]"),
        ("/detections/0/track/stream_index", json!(1), "detections[0]"),
        ("/detections/1/id", json!(1), "detections"),
        ("/detections/1/parent", json!(77), "detections[1]"),
        ("/detections/1/parent", json!(2), "detections[1]"),
        ("/detections/2/geometry/points", json!([{"x": 0.0, "y": 0.0}]), "detections[2]"),
        ("/trajectories/0/samples", json!([]), "trajectories[0]"),
        ("/trajectories/0/samples/1/time", json!(TICKS_PER_SECOND), "trajectories[0]"),
        ("/trajectories/0/samples/0/uncertainty", json!(-1.0), "trajectories[0]"),
        ("/trajectories/0/samples/0/position/z", json!(1.0), "trajectories[0]"),
        ("/segments/0/range/duration", json!(0), "segments[0]"),
        ("/segments/0/range/duration", json!(i64::MAX), "segments[0]"),
        ("/relations/0/object/local_id", json!(7), "relations[0]"),
        ("/events/0/subjects", json!([]), "events[0]"),
        ("/events/0/zone", Value::Null, "events[0]"),
        ("/artifacts/0/bytes", json!(0), "artifacts[0]"),
        ("/scene/world", json!(2), "scene.world"),
        ("/scene/objects/0/samples/0/covariance/0", json!(-1.0), "scene.objects[0]"),
    ];
    for (pointer, value, place) in cases {
        let result = damaged(pointer, value.clone());
        if place.is_empty() {
            assert!(result.is_ok(), "{pointer} = {value}: {result:?}");
            continue;
        }
        match result {
            Err(SpatialError::Invalid { at, .. }) => assert_eq!(at, place, "{pointer} = {value}"),
            other => panic!("{pointer} = {value}: {other:?}"),
        }
    }
}

#[test]
fn wrong_types_and_broken_json_are_malformed() {
    let cases = [("/detections/0/score", json!(null)), ("/frames/0/kind", json!("screen")), ("/detections/0/frame/frame_index", json!(-1))];
    for (pointer, value) in cases {
        assert!(matches!(damaged(pointer, value), Err(SpatialError::Malformed(_))), "{pointer}");
    }
    let bytes = full().to_json().unwrap();
    for end in [0, 1, bytes.len() / 2, bytes.len() - 1] {
        assert!(matches!(SpatialDocument::from_json(&bytes[..end]), Err(SpatialError::Malformed(_))));
    }
}

#[test]
fn not_a_number_is_never_written() {
    let mut doc = full();
    doc.detections[0].geometry = Geometry::AxisBox { frame: PIXELS, rect: Rect::new(f64::NAN, 0.0, 1.0, 1.0) };
    assert!(matches!(doc.to_json(), Err(SpatialError::Invalid { .. })));
    let mut doc = full();
    doc.detections[0].score = f32::NAN;
    assert!(matches!(doc.to_json(), Err(SpatialError::Invalid { .. })));
}

#[test]
fn non_finite_reversed_and_oversize_values_are_refused() {
    for (pointer_value, place) in [(f64::NAN, "detections[0]"), (f64::INFINITY, "detections[0]"), (f64::NEG_INFINITY, "detections[0]")] {
        let mut doc = full();
        doc.detections[0].geometry = Geometry::AxisBox { frame: PIXELS, rect: Rect::new(pointer_value, 0.0, 1.0, 1.0) };
        assert!(matches!(doc.to_json(), Err(SpatialError::Invalid { at, .. }) if at == place), "{pointer_value}");
    }
    for score in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut doc = full();
        doc.detections[0].score = score;
        assert!(matches!(doc.to_json(), Err(SpatialError::Invalid { at, .. }) if at == "detections[0]"), "{score}");
    }
    for (w, h) in [(-5.0, 10.0), (10.0, -5.0), (0.0, 10.0), (10.0, 0.0)] {
        let mut doc = full();
        doc.detections[0].geometry = Geometry::AxisBox { frame: PIXELS, rect: Rect::new(10.0, 10.0, w, h) };
        assert!(matches!(doc.to_json(), Err(SpatialError::Invalid { at, .. }) if at == "detections[0]"), "{w}x{h}");
    }

    let mut doc = full();
    doc.frames = (0..=MAX_FRAMES as u32).map(|id| CoordinateFrame { id: FrameId(id), kind: FrameKind::SourcePixel, unit: Unit::Pixel, parent: None }).collect();
    assert!(matches!(doc.to_json(), Err(SpatialError::Invalid { at, .. }) if at == "frames"));

    let keypoint = Keypoint { index: 0, position: Vec2::default(), score: 0.5 };
    let mut doc = full();
    doc.detections[0].keypoints = vec![keypoint; MAX_KEYPOINTS + 1];
    assert!(matches!(doc.to_json(), Err(SpatialError::Invalid { at, .. }) if at == "detections[0]"));

    let mut doc = full();
    doc.detections[2].geometry = Geometry::Polygon { frame: FrameId(4), points: vec![Vec2::default(); MAX_POLYGON_POINTS + 1] };
    assert!(matches!(doc.to_json(), Err(SpatialError::Invalid { at, .. }) if at == "detections[2]"));

    let mut doc = full();
    doc.events[0].subjects = vec![header().track(7); MAX_SUBJECTS + 1];
    assert!(matches!(doc.to_json(), Err(SpatialError::Invalid { at, .. }) if at == "events[0]"));
}

#[test]
fn direction_is_unknown_for_a_still_object() {
    let sample = |velocity| TrajectorySample { time: Tick::ZERO, position: Vec3::default(), velocity, uncertainty: 0.0 };
    assert_eq!(sample(Some(Vec3::new(3.0, 4.0, 0.0))).direction(), Some(Vec3::new(0.6, 0.8, 0.0)));
    assert_eq!(sample(Some(Vec3::default())).direction(), None);
    assert_eq!(sample(None).direction(), None);
}

proptest! {
    /// Coordinates come back bit for bit, not only nearly.
    #[test]
    fn coordinates_round_trip_exactly(x in -1e12f64..1e12, y in -1.0f64..1.0, w in 1e-9f64..1e6, score in 0.0f32..=1.0, t in 0i64..Tick::MAX.0) {
        let mut doc = full();
        doc.detections[0].geometry = Geometry::AxisBox { frame: PIXELS, rect: Rect::new(x, y, w, w) };
        doc.detections[0].score = score;
        doc.detections[0].frame.time = Tick(t);
        let back = SpatialDocument::from_json(&doc.to_json().unwrap()).unwrap();
        prop_assert_eq!(back, doc);
    }

    /// Any bytes give an answer, never a panic.
    #[test]
    fn random_changes_never_panic(at in any::<prop::sample::Index>(), byte in any::<u8>()) {
        let mut bytes = full().to_json().unwrap();
        let i = at.index(bytes.len());
        bytes[i] = byte;
        let _ = SpatialDocument::from_json(&bytes);
    }
}
