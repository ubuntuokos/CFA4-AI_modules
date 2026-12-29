//! The S1 exit condition from the project side: an `ObjectTrack` survives the trip through the
//! contract and back without a lost sample, box, score, mask, time or track identity.
//!
//! The real `ObjectTrack` lives in `cfa4-project` and stays an editor-side project type (plan
//! 5.3.6). `cfa4-spatial-model` has no dependency on that crate (plan 5.2), so the test uses a
//! matching stand-in with the same fields and the same snapshot rule: project-only metadata
//! (`label`, `source`, `prompts`, `provenance`) stays in the project object, while the
//! contract-carried data (track id, class name, samples, boxes, scores, masks, times) goes
//! through `SpatialDocument` and back.

use cfa4_geom::Rect;
use cfa4_spatial_model::*;
use cfa4_time::{TICKS_PER_SECOND, Tick};

const PIXELS: FrameId = FrameId(1);
const WIDTH: u32 = 1920;
const HEIGHT: u32 = 1080;

fn sec(n: i64) -> Tick {
    Tick(n * TICKS_PER_SECOND)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ObjectSource {
    Manual,
    Detected,
}

#[derive(Clone, Debug, PartialEq)]
struct ProjectMaskRef {
    sha256: String,
    width: u32,
    height: u32,
}

#[derive(Clone, Debug, PartialEq)]
struct ObjectSample {
    time: Tick,
    bbox: Rect,
    score: f32,
    mask: Option<ProjectMaskRef>,
}

#[derive(Clone, Debug, PartialEq)]
struct PromptPoint {
    x: f64,
    y: f64,
    positive: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct PromptRect {
    rect: Rect,
    positive: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct ObjectPrompt {
    time: Tick,
    points: Vec<PromptPoint>,
    rects: Vec<PromptRect>,
}

#[derive(Clone, Debug, PartialEq)]
struct ObjectProvenance {
    model: String,
    revision: String,
    sha256: String,
}

/// The fields of the project's `ObjectTrack` that the analysis sees and returns.
#[derive(Clone, Debug, PartialEq)]
struct ObjectTrack {
    id: u64,
    label: String,
    class: Option<String>,
    source: ObjectSource,
    samples: Vec<ObjectSample>,
    prompts: Vec<ObjectPrompt>,
    provenance: Option<ObjectProvenance>,
}

fn track() -> ObjectTrack {
    ObjectTrack {
        id: 7,
        label: "személy".into(),
        class: Some("person".into()),
        source: ObjectSource::Detected,
        samples: vec![
            ObjectSample {
                time: sec(1),
                bbox: Rect::new(-10.5, 20.0, 100.0, 200.25),
                score: 0.9,
                mask: Some(ProjectMaskRef { sha256: "c".repeat(64), width: WIDTH, height: HEIGHT }),
            },
            ObjectSample { time: sec(2), bbox: Rect::new(30.0, 40.0, 50.5, 60.75), score: 1.0, mask: None },
        ],
        prompts: vec![ObjectPrompt {
            time: sec(1),
            points: vec![PromptPoint { x: 54.25, y: 80.5, positive: true }],
            rects: vec![PromptRect { rect: Rect::new(0.0, 0.0, 100.0, 200.25), positive: false }],
        }],
        provenance: Some(ObjectProvenance { model: "sam2".into(), revision: "abc123".into(), sha256: "b".repeat(64) }),
    }
}

fn header() -> Header {
    Header {
        schema_version: SCHEMA_VERSION,
        project_uuid: None,
        asset_sha256: "a".repeat(64),
        stream_index: 0,
        run_id: "run-1".into(),
        provenance: Provenance { analyzer: "object-track-conversion-test".into(), analyzer_version: "1.0".into(), model: None, backend: None, device: None },
    }
}

/// Project track → spatial document: one detection per sample, in the source-pixel space.
fn to_document(track: &ObjectTrack) -> Result<SpatialDocument, SpatialError> {
    let header = header();
    let track_key = header.track(track.id);
    let class_name = track.class.clone().or_else(|| Some(track.label.clone()));
    let mut doc = SpatialDocument::new(header);
    doc.frames = vec![CoordinateFrame { id: PIXELS, kind: FrameKind::SourcePixel, unit: Unit::Pixel, parent: None }];
    doc.detections = track
        .samples
        .iter()
        .enumerate()
        .map(|(i, s)| Detection {
            id: i as u64 + 1,
            frame: FrameRef { frame_index: i as u64, time: s.time, width: WIDTH, height: HEIGHT },
            class_id: 0,
            class_name: class_name.clone(),
            score: s.score,
            geometry: Geometry::AxisBox { frame: PIXELS, rect: s.bbox },
            mask: s.mask.as_ref().map(|m| MaskRef { sha256: m.sha256.clone(), width: m.width, height: m.height }),
            keypoints: Vec::new(),
            track: Some(track_key.clone()),
            parent: None,
        })
        .collect();
    doc.validate()?;
    Ok(doc)
}

/// Spatial document → project track: the project metadata comes from the template.
fn from_document(template: &ObjectTrack, doc: &SpatialDocument) -> Result<ObjectTrack, SpatialError> {
    let key = doc.header.track(template.id);
    let mut track = ObjectTrack {
        id: template.id,
        label: template.label.clone(),
        class: template.class.clone(),
        source: template.source,
        samples: Vec::new(),
        prompts: template.prompts.clone(),
        provenance: template.provenance.clone(),
    };
    for detection in &doc.detections {
        if detection.track.as_ref() != Some(&key) {
            return Err(SpatialError::Invalid { at: "detections".into(), why: "the detection belongs to another track" });
        }
        let Geometry::AxisBox { rect, frame } = &detection.geometry else {
            return Err(SpatialError::Invalid { at: "detections".into(), why: "an object track sample needs an axis-aligned box" });
        };
        if *frame != PIXELS {
            return Err(SpatialError::Invalid { at: "detections".into(), why: "the box is not in the source-pixel space" });
        }
        let mask = detection.mask.as_ref().map(|m| ProjectMaskRef { sha256: m.sha256.clone(), width: m.width, height: m.height });
        track.samples.push(ObjectSample { time: detection.frame.time, bbox: *rect, score: detection.score, mask });
    }
    if track.samples.windows(2).any(|w| w[0].time >= w[1].time) {
        return Err(SpatialError::Invalid { at: "detections".into(), why: "the samples are not in increasing time order" });
    }
    Ok(track)
}

#[test]
fn object_track_round_trips_through_the_contract_without_loss() {
    let original = track();
    let doc = to_document(&original).unwrap();
    assert_eq!(doc.detections.len(), original.samples.len());
    assert_eq!(doc.detections[0].class_name.as_deref(), Some("person"));
    assert_eq!(doc.detections[0].track, Some(header().track(original.id)));
    assert_eq!(doc.detections[0].mask.as_ref().map(|m| m.width), Some(WIDTH));

    let bytes = doc.to_json().unwrap();
    let read_back = SpatialDocument::from_json(&bytes).unwrap();
    let reconstructed = from_document(&original, &read_back).unwrap();

    assert_eq!(reconstructed, original, "no sample, box, score, mask, time or project metadata changed");
    assert_eq!(to_document(&reconstructed).unwrap(), doc, "the contract side is unchanged too");
}

#[test]
fn a_track_without_a_model_class_keeps_its_label_as_the_class_name() {
    let original = ObjectTrack {
        id: 9,
        label: "autó".into(),
        class: None,
        source: ObjectSource::Manual,
        samples: vec![ObjectSample { time: sec(3), bbox: Rect::new(1.0, 2.0, 3.0, 4.0), score: 1.0, mask: None }],
        prompts: Vec::new(),
        provenance: None,
    };
    let doc = to_document(&original).unwrap();
    assert_eq!(doc.detections[0].class_name.as_deref(), Some("autó"));
    let back = from_document(&original, &SpatialDocument::from_json(&doc.to_json().unwrap()).unwrap()).unwrap();
    assert_eq!(back, original);
}
