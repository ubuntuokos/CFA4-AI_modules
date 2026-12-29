//! Agreement with Supervision and pycocotools on recorded cases (`data/make_oracle.py`).

use cfa4_geom::{Rect, Vec2};
use cfa4_spatial::ops::zone::{Crossing, Zone, ZoneConfig, ZoneShape, events};
use cfa4_spatial::ops::{Overlap, coco, metrics, nms};
use cfa4_spatial::{Anchor, PathSample, TrackPath};
use cfa4_spatial_model::{Detection, FrameId, FrameRef, Geometry, TrackKey};
use cfa4_time::{Tick, TimeRange};
use serde_json::Value;

fn data() -> Value {
    serde_json::from_str(include_str!("data/oracle.json")).unwrap()
}

fn floats(v: &Value) -> Vec<f64> {
    v.as_array().unwrap().iter().map(|n| n.as_f64().unwrap()).collect()
}

fn ints(v: &Value) -> Vec<usize> {
    v.as_array().unwrap().iter().map(|n| n.as_u64().unwrap() as usize).collect()
}

fn vec2(v: &Value) -> Vec2 {
    let p = floats(v);
    Vec2::new(p[0], p[1])
}

fn rect(v: &Value) -> Rect {
    let b = floats(v);
    Rect::new(b[0], b[1], b[2], b[3])
}

#[test]
fn nms_keeps_what_supervision_keeps() {
    for (n, case) in data()["nms"].as_array().unwrap().iter().enumerate() {
        let (scores, classes) = (floats(&case["scores"]), ints(&case["classes"]));
        let detections: Vec<Detection> = case["boxes"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(i, b)| Detection {
                id: i as u64,
                frame: FrameRef { frame_index: 0, time: Tick::ZERO, width: 1000, height: 1000 },
                class_id: classes[i] as u32,
                class_name: None,
                score: scores[i] as f32,
                geometry: Geometry::AxisBox { frame: FrameId(0), rect: rect(b) },
                mask: None,
                keypoints: vec![],
                track: None,
                parent: None,
            })
            .collect();
        let same = Overlap { iou: case["iou"].as_f64().unwrap(), same_class_only: case["same_class"].as_bool().unwrap() };
        assert_eq!(nms(&detections, &same).unwrap(), ints(&case["kept"]), "case {n}");
    }
}

/// Supervision looks only at points beside the line's own length and ignores the others; we look
/// at where the path meets the line. The two must agree on every walk that stays beside the line.
#[test]
fn line_crossings_agree_with_supervision() {
    let (mut walks, mut found) = (0, 0);
    for (n, case) in data()["lines"].as_array().unwrap().iter().enumerate() {
        let (from, to) = (vec2(&case["line"][0]), vec2(&case["line"][1]));
        let along = to - from;
        let beside = |p: &Vec2| (0.0..=1.0).contains(&(((p.x - from.x) * along.x + (p.y - from.y) * along.y) / (along.x * along.x + along.y * along.y)));
        let points: Vec<Vec2> = case["path"].as_array().unwrap().iter().map(vec2).collect();
        // the part of the walk before it first leaves the band beside the line
        let len = points.iter().position(|p| !beside(p)).unwrap_or(points.len());
        let samples = points[..len]
            .iter()
            .enumerate()
            .map(|(i, p)| PathSample { range: TimeRange::new(Tick(i as i64), Tick(1)), rect: Rect::new(p.x - 10.0, p.y - 10.0, 20.0, 20.0) })
            .collect();
        let path = TrackPath { track: TrackKey { run_id: "r".into(), stream_index: 0, local_id: 1 }, samples };
        let zone = Zone { id: "line".into(), shape: ZoneShape::Line { from, to } };
        let ours: Vec<(u64, &str)> = events(&[zone], &[path], &ZoneConfig { anchor: Anchor::Center, ..ZoneConfig::default() })
            .unwrap()
            .iter()
            .map(|e| (e.event.range.start.0 as u64, if e.crossing == Some(Crossing::RightToLeft) { "in" } else { "out" }))
            .collect();
        let marks = case["crossings"].as_array().unwrap();
        let theirs: Vec<(u64, &str)> = marks.iter().map(|m| (m[0].as_u64().unwrap(), m[1].as_str().unwrap())).filter(|m| m.0 < len as u64).collect();
        assert_eq!(ours, theirs, "walk {n}");
        walks += usize::from(len > 1);
        found += ours.len();
    }
    assert!(walks >= 20 && found >= 10, "too little compared: {walks} walks, {found} crossings");
}

#[test]
fn average_precision_equals_pycocotools() {
    let data = data();
    let case = &data["coco"];
    let truth = coco::read(case["file"].to_string().as_bytes()).unwrap();
    assert_eq!((truth.images.len(), truth.classes.len(), truth.skipped), (12, 4, 0));
    assert!(truth.boxes.iter().any(|b| b.crowd));
    let predicted: Vec<metrics::Prediction> = case["predictions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| metrics::Prediction {
            image: p["image_id"].as_u64().unwrap(),
            class_id: p["category_id"].as_u64().unwrap() as u32,
            rect: rect(&p["bbox"]),
            score: p["score"].as_f64().unwrap() as f32,
        })
        .collect();
    let ours = metrics::average_precision(&truth.boxes, &predicted).unwrap();
    let near = |a: Option<f64>, b: &Value| (a.unwrap() - b.as_f64().unwrap()).abs() < 1e-9;
    assert!(near(ours.map, &case["map"]), "{:?} {}", ours.map, case["map"]);
    assert!(near(ours.map50, &case["map50"]));
    for (i, c) in ours.classes.values().enumerate() {
        assert!(near(c.ap, &case["ap"][i]) && near(c.ap50, &case["ap50"][i]), "class {i}");
    }
}
