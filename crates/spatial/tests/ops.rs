//! Behaviour of the operations, and hostile input.

use cfa4_geom::{Rect, Vec2};
use cfa4_spatial::ops::metrics::{Prediction, Truth, average_precision, confusion};
use cfa4_spatial::ops::tile::{Tile, TileResult, plan, stitch};
use cfa4_spatial::ops::zone::{Crossing, Zone, ZoneConfig, ZoneEvent, ZoneShape, count, events};
use cfa4_spatial::ops::{Filter, Overlap, bounds, coco, filter, merge, nms};
use cfa4_spatial::{Anchor, PathSample, TrackPath};
use cfa4_spatial_model::{Detection, EventKind, FrameId, FrameRef, Geometry, MaskRef, TrackKey};
use cfa4_time::{Tick, TimeRange};
use proptest::prelude::*;

const IMAGE: FrameRef = FrameRef { frame_index: 7, time: Tick(700), width: 4000, height: 3000 };

fn found(id: u64, score: f32, rect: Rect) -> Detection {
    Detection {
        id,
        frame: IMAGE,
        class_id: 1,
        class_name: None,
        score,
        geometry: Geometry::AxisBox { frame: FrameId(0), rect },
        mask: None,
        keypoints: vec![],
        track: None,
        parent: None,
    }
}

#[test]
fn filter_names_what_passes() {
    let mut list =
        vec![found(1, 0.5, Rect::new(0.0, 0.0, 10.0, 10.0)), found(2, 0.49, Rect::new(0.0, 0.0, 10.0, 10.0)), found(3, 0.9, Rect::new(0.0, 0.0, 2.0, 2.0))];
    list[2].class_id = 5;
    assert_eq!(filter(&list, &Filter::default()), [0, 1, 2]);
    assert_eq!(filter(&list, &Filter { min_score: 0.5, ..Filter::default() }), [0, 2]);
    assert_eq!(filter(&list, &Filter { min_area: 5.0, ..Filter::default() }), [0, 1]);
    assert_eq!(filter(&list, &Filter { classes: Some([5].into()), ..Filter::default() }), [2]);
}

#[test]
fn equal_scores_keep_the_lower_id_in_any_order() {
    let (a, b) = (found(1, 0.5, Rect::new(0.0, 0.0, 10.0, 10.0)), found(2, 0.5, Rect::new(1.0, 0.0, 10.0, 10.0)));
    assert_eq!(nms(&[a.clone(), b.clone()], &Overlap::default()).unwrap(), [0]);
    assert_eq!(nms(&[b, a], &Overlap::default()).unwrap(), [1]);
}

#[test]
fn images_and_spaces_never_suppress_each_other() {
    let r = Rect::new(0.0, 0.0, 10.0, 10.0);
    let (a, mut b, mut c) = (found(1, 0.9, r), found(2, 0.8, r), found(3, 0.7, r));
    b.frame.frame_index += 1;
    c.geometry = Geometry::AxisBox { frame: FrameId(1), rect: r };
    assert_eq!(nms(&[a, b, c], &Overlap::default()).unwrap(), [0, 1, 2]);
}

#[test]
fn merging_does_not_run_along_a_chain() {
    let list: Vec<_> = (0..3).map(|i| found(i, 0.9 - i as f32 / 10.0, Rect::new(4.0 * i as f64, 0.0, 10.0, 10.0))).collect();
    let m = merge(&list, &Overlap { iou: 0.4, same_class_only: true }).unwrap();
    assert_eq!(m.len(), 2);
    assert_eq!((m[0].members.as_slice(), m[0].bounds), ([0, 1].as_slice(), Rect::new(0.0, 0.0, 14.0, 10.0)));
    assert_eq!(m[1].members, [2]);
}

#[test]
fn a_turned_box_has_an_upright_box_around_it() {
    let b = bounds(&Geometry::OrientedBox { frame: FrameId(0), center: Vec2::new(5.0, 5.0), width: 8.0, height: 2.0, angle_deg: 90.0 }).unwrap();
    assert!((b.x - 4.0).abs() < 1e-9 && (b.y - 1.0).abs() < 1e-9 && (b.w - 2.0).abs() < 1e-9 && (b.h - 8.0).abs() < 1e-9);
}

#[test]
fn tiles_cover_the_image_and_keep_their_size() {
    let t = plan((1000, 500), (400, 400), (100, 100)).unwrap();
    assert_eq!(t.iter().map(|t| (t.x, t.y)).collect::<Vec<_>>(), [(0, 0), (300, 0), (600, 0), (0, 100), (300, 100), (600, 100)]);
    assert!(t.iter().all(|t| (t.width, t.height) == (400, 400)));
    assert_eq!(plan((300, 200), (400, 400), (100, 100)).unwrap(), [Tile { x: 0, y: 0, width: 300, height: 200 }]);
    assert!(plan((1000, 500), (400, 400), (400, 0)).is_err());
    assert!(plan((0, 500), (400, 400), (0, 0)).is_err());
    assert!(plan((65_536, 65_536), (1, 1), (0, 0)).is_err());
}

/// The detector saw each 1000 px tile at 640 px. The boxes must come back within one source pixel
/// (plan chapter 12.2), and an object on a seam must come back once.
#[test]
fn stitching_restores_boxes_within_a_pixel() {
    let objects = [Rect::new(100.3, 120.7, 81.0, 60.0), Rect::new(830.0, 400.0, 140.0, 90.0), Rect::new(3500.5, 2700.25, 300.0, 200.0)];
    let mut tiles = Vec::new();
    for tile in plan((4000, 3000), (1000, 1000), (200, 200)).unwrap() {
        let area = Rect::new(f64::from(tile.x), f64::from(tile.y), 1000.0, 1000.0);
        let s = 640.0 / 1000.0;
        let whole = |r: &&Rect| r.x >= area.x && r.y >= area.y && r.right() <= area.right() && r.bottom() <= area.bottom();
        let seen = objects.iter().filter(whole).enumerate();
        let detections = seen.map(|(i, r)| found(i as u64, 0.9, Rect::new((r.x - area.x) * s, (r.y - area.y) * s, r.w * s, r.h * s))).collect();
        tiles.push(TileResult { tile, input: (640, 640), detections });
    }
    assert!(tiles.iter().map(|t| t.detections.len()).sum::<usize>() > objects.len(), "the case needs an object in two tiles");
    let out = stitch(&IMAGE, FrameId(3), &tiles, &Overlap::default()).unwrap();
    assert_eq!(out.len(), objects.len());
    for (i, want) in objects.iter().enumerate() {
        let near = |d: &&Detection| {
            let r = bounds(&d.geometry).unwrap();
            [(r.x, want.x), (r.y, want.y), (r.w, want.w), (r.h, want.h)].iter().all(|(a, b)| (a - b).abs() <= 1.0)
        };
        assert_eq!(out.iter().filter(near).count(), 1, "object {i}");
    }
    assert!(out.iter().enumerate().all(|(i, d)| d.id == i as u64 && d.frame == IMAGE && d.geometry.frame() == FrameId(3)));
}

#[test]
fn stitching_keeps_parts_with_their_object_and_refuses_masks() {
    let tile = |x| Tile { x, y: 0, width: 1000, height: 1000 };
    // the same car in two tiles; the wheel was found with the weaker one
    let (car, weak) = (found(4, 0.9, Rect::new(800.0, 0.0, 100.0, 100.0)), found(9, 0.5, Rect::new(0.0, 0.0, 100.0, 100.0)));
    let mut wheel = found(10, 0.8, Rect::new(5.0, 80.0, 20.0, 20.0));
    wheel.parent = Some(9);
    let tiles = [
        TileResult { tile: tile(0), input: (1000, 1000), detections: vec![car] },
        TileResult { tile: tile(800), input: (1000, 1000), detections: vec![weak, wheel] },
    ];
    let out = stitch(&IMAGE, FrameId(0), &tiles, &Overlap::default()).unwrap();
    assert_eq!(out.iter().map(|d| (d.id, d.parent, d.score)).collect::<Vec<_>>(), [(0, None, 0.9), (1, Some(0), 0.8)]);

    let mut masked = tiles.clone();
    masked[0].detections[0].mask = Some(MaskRef { sha256: "a".repeat(64), width: 8, height: 8 });
    assert_eq!(
        stitch(&IMAGE, FrameId(0), &masked, &Overlap::default()).unwrap_err().to_string(),
        "tiles[0].detections[0]: a mask of a tile does not fit the image"
    );
    let outside = [TileResult { tile: tile(3500), input: (10, 10), detections: vec![] }];
    assert!(stitch(&IMAGE, FrameId(0), &outside, &Overlap::default()).is_err());
}

fn key(n: u64) -> TrackKey {
    TrackKey { run_id: "run".into(), stream_index: 0, local_id: n }
}

/// A 10×10 box whose centre is at each point, one point per frame of 1/25 s.
fn walk(points: &[(f64, f64)]) -> TrackPath {
    let samples = points
        .iter()
        .enumerate()
        .map(|(i, (x, y))| PathSample { range: TimeRange::from_bounds(frame(i), frame(i + 1)), rect: Rect::new(x - 5.0, y - 5.0, 10.0, 10.0) })
        .collect();
    TrackPath { track: key(1), samples }
}

fn frame(i: usize) -> Tick {
    Tick::from_units(i as i64, 25)
}

fn square() -> Zone {
    let points = [(100.0, 100.0), (200.0, 100.0), (200.0, 200.0), (100.0, 200.0)].map(|(x, y)| Vec2::new(x, y));
    Zone { id: "door".into(), shape: ZoneShape::Polygon(points.into()) }
}

fn upright_line() -> Zone {
    Zone { id: "line".into(), shape: ZoneShape::Line { from: Vec2::new(150.0, 100.0), to: Vec2::new(150.0, 200.0) } }
}

fn run(zone: Zone, path: TrackPath, min_dwell: Tick) -> Vec<ZoneEvent> {
    events(&[zone], &[path], &ZoneConfig { anchor: Anchor::Center, min_dwell, ..ZoneConfig::default() }).unwrap()
}

/// 10 px per frame from x = 5: inside from frame 10 (x = 105) to frame 19 (x = 195).
#[test]
fn zone_events_are_on_the_exact_frame() {
    let path = walk(&(0..30).map(|i| (5.0 + 10.0 * f64::from(i), 150.0)).collect::<Vec<_>>());
    let found = run(square(), path.clone(), frame(10));
    let seen: Vec<_> = found.iter().map(|e| (e.event.kind, e.event.range)).collect();
    let span = |a, b| TimeRange::from_bounds(frame(a), frame(b));
    assert_eq!(seen, [(EventKind::ZoneEnter, span(10, 11)), (EventKind::ZoneDwell, span(10, 20)), (EventKind::ZoneExit, span(20, 21))]);
    assert_eq!(run(square(), path, frame(11)).len(), 2, "a short stay is not reported");
    let totals = &count(&found)["door"];
    assert_eq!((totals.entered, totals.left, totals.dwell, totals.tracks.len()), (1, 1, frame(10), 1));
}

#[test]
fn already_inside_is_a_stay_but_no_entry() {
    let found = run(square(), walk(&[(150.0, 150.0); 5]), Tick::ZERO);
    assert_eq!(found.iter().map(|e| e.event.kind).collect::<Vec<_>>(), [EventKind::ZoneDwell]);
}

#[test]
fn nothing_is_claimed_about_a_long_gap() {
    let mut path = walk(&[(50.0, 150.0), (150.0, 150.0), (250.0, 150.0)]);
    let config = ZoneConfig { anchor: Anchor::Center, min_dwell: Tick::ZERO, max_gap: frame(5) };
    // 5 missing frames are bridged, 6 are not
    for (missing, kinds) in [(5, vec![EventKind::ZoneEnter, EventKind::ZoneDwell, EventKind::ZoneExit]), (6, vec![EventKind::ZoneDwell])] {
        path.samples[1].range = TimeRange::from_bounds(frame(1 + missing), frame(2 + missing));
        path.samples[2].range = TimeRange::from_bounds(frame(2 + 2 * missing), frame(3 + 2 * missing));
        let found = events(&[square()], std::slice::from_ref(&path), &config).unwrap();
        assert_eq!(found.iter().map(|e| e.event.kind).collect::<Vec<_>>(), kinds, "{missing} missing");
    }
}

#[test]
fn line_crossings() {
    let cross =
        |points: &[(f64, f64)]| run(upright_line(), walk(points), Tick::ZERO).iter().map(|e| (e.event.range.start, e.crossing.unwrap())).collect::<Vec<_>>();
    // the line runs down the screen, so its left is the picture's right
    assert_eq!(cross(&[(160.0, 150.0), (155.0, 150.0), (145.0, 150.0)]), [(frame(2), Crossing::LeftToRight)]);
    assert_eq!(cross(&[(145.0, 150.0), (155.0, 150.0)]), [(frame(1), Crossing::RightToLeft)]);
    assert_eq!(cross(&[(140.0, 150.0), (150.0, 150.0), (160.0, 150.0)]), [(frame(2), Crossing::RightToLeft)], "through a point on the line");
    assert_eq!(cross(&[(140.0, 150.0), (150.0, 150.0), (140.0, 150.0)]), [], "touching is not crossing");
    assert_eq!(cross(&[(140.0, 250.0), (160.0, 250.0)]), [], "past the end of the line");
    assert_eq!(cross(&[(140.0, 90.0), (160.0, 120.0)]), [(frame(1), Crossing::RightToLeft)], "meets the line at y = 105");
}

#[test]
fn bad_zones_and_paths_are_refused() {
    let path = walk(&[(1.0, 1.0), (2.0, 2.0)]);
    let try_zone = |z: Vec<Zone>| events(&z, std::slice::from_ref(&path), &ZoneConfig::default());
    assert!(try_zone(vec![square(), square()]).is_err());
    assert!(try_zone(vec![Zone { id: String::new(), ..square() }]).is_err());
    assert!(try_zone(vec![Zone { id: "z".into(), shape: ZoneShape::Polygon(vec![Vec2::ZERO; 2]) }]).is_err());
    assert!(try_zone(vec![Zone { id: "z".into(), shape: ZoneShape::Line { from: Vec2::ZERO, to: Vec2::ZERO } }]).is_err());
    assert!(try_zone(vec![Zone { id: "z".into(), shape: ZoneShape::Line { from: Vec2::ZERO, to: Vec2::new(f64::NAN, 0.0) } }]).is_err());
    let mut backwards = path.clone();
    backwards.samples.reverse();
    let e = events(&[square()], &[backwards], &ZoneConfig::default()).unwrap_err();
    assert_eq!(e.to_string(), "paths[0].samples[1]: the frames are empty, overlap or are not in time order");
}

#[test]
fn confusion_and_tallies() {
    let at = |x: f64| Rect::new(x, 0.0, 10.0, 10.0);
    let truth = |class_id, x, crowd| Truth { image: 0, class_id, rect: at(x), crowd };
    let guess = |class_id, x, score| Prediction { image: 0, class_id, rect: at(x), score };
    let c = confusion(
        &[truth(1, 0.0, false), truth(1, 100.0, false), truth(2, 200.0, false), truth(2, 300.0, true)],
        // right, taken for class 2, missed (low score), on a crowd, extra
        &[guess(1, 1.0, 0.9), guess(2, 100.0, 0.8), guess(2, 200.0, 0.1), guess(2, 300.0, 0.9), guess(1, 500.0, 0.7)],
        0.5,
        0.5,
    )
    .unwrap();
    let cells: Vec<_> = c.cells.iter().map(|(k, n)| (*k, *n)).collect();
    assert_eq!(cells, [((None, Some(1)), 1), ((Some(1), Some(1)), 1), ((Some(1), Some(2)), 1), ((Some(2), None), 1)]);
    let one = c.tally(1);
    assert_eq!((one.precision(), one.recall(), one.f1()), (Some(0.5), Some(0.5), Some(0.5)));
    assert_eq!(c.tally(2).precision(), Some(0.0));
    assert_eq!(c.tally(9).precision(), None, "unknown is not zero");
}

#[test]
fn precision_without_a_reference_is_unknown() {
    let p = Prediction { image: 0, class_id: 1, rect: Rect::new(0.0, 0.0, 1.0, 1.0), score: 0.5 };
    let r = average_precision(&[], &[p]).unwrap();
    assert_eq!((r.map, r.classes[&1].ap), (None, None));
    assert!(average_precision(&[], &[Prediction { score: f32::NAN, ..p }]).is_err());
}

#[test]
fn coco_files() {
    let file = |a: &str| format!(r#"{{"images":[{{"id":1,"file_name":"a.png"}}],"categories":[{{"id":3,"name":"car"}}],"annotations":[{a}]}}"#);
    let good =
        coco::read(file(r#"{"id":1,"image_id":1,"category_id":3,"bbox":[1,2,3,4]},{"image_id":1,"category_id":3,"bbox":[1,2,0,4]}"#).as_bytes()).unwrap();
    assert_eq!((good.boxes.len(), good.skipped, good.classes[&3].as_str()), (1, 1, "car"));
    assert!(coco::read(file(r#"{"image_id":2,"category_id":3,"bbox":[1,2,3,4]}"#).as_bytes()).is_err());
    assert!(coco::read(b"{").is_err());
}

fn any_number() -> impl Strategy<Value = f64> {
    prop_oneof![4 => -500.0..500.0, 1 => any::<f64>()]
}

fn any_rect() -> impl Strategy<Value = Rect> {
    (any_number(), any_number(), any_number(), any_number()).prop_map(|(x, y, w, h)| Rect::new(x, y, w, h))
}

proptest! {
    #[test]
    fn hostile_numbers_give_errors_not_panics(
        rects in prop::collection::vec((any_rect(), any::<f32>()), 0..20),
        points in prop::collection::vec((any_number(), any_number()), 0..8),
        times in prop::collection::vec((any::<i64>(), any::<i64>()), 20),
        iou in any_number(),
    ) {
        let list: Vec<_> = rects.iter().enumerate().map(|(i, (r, s))| found(i as u64, *s, *r)).collect();
        let same = Overlap { iou, same_class_only: false };
        let _ = (filter(&list, &Filter { min_area: iou, ..Filter::default() }), nms(&list, &same), merge(&list, &same));
        let _ = stitch(&IMAGE, FrameId(0), &[TileResult { tile: Tile { x: 0, y: 0, width: 10, height: 10 }, input: (3, 7), detections: list }], &same);
        let corners: Vec<Vec2> = points.iter().map(|(x, y)| Vec2::new(*x, *y)).collect();
        let samples = rects.iter().zip(&times).map(|((rect, _), (s, d))| PathSample { range: TimeRange { start: Tick(*s), duration: Tick(*d) }, rect: *rect }).collect();
        let zone = Zone { id: "z".into(), shape: ZoneShape::Polygon(corners) };
        let _ = events(&[zone, upright_line()], &[TrackPath { track: key(1), samples }], &ZoneConfig::default());
        let predicted: Vec<_> = rects.iter().map(|(rect, score)| Prediction { image: 0, class_id: 0, rect: *rect, score: *score }).collect();
        let truth: Vec<_> = rects.iter().map(|(rect, _)| Truth { image: 0, class_id: 0, rect: *rect, crowd: false }).collect();
        let _ = (average_precision(&truth, &predicted), confusion(&truth, &predicted, 0.5, iou));
    }

    #[test]
    fn kept_detections_do_not_overlap_and_the_rest_do(boxes in prop::collection::vec((0.0..60.0f64, 0.0..60.0f64, 5.0..40.0f64, 5.0..40.0f64, 0.0..1.0f32), 1..40)) {
        let list: Vec<_> = boxes.iter().enumerate().map(|(i, (x, y, w, h, s))| found(i as u64, *s, Rect::new(*x, *y, *w, *h))).collect();
        let kept = nms(&list, &Overlap::default()).unwrap();
        let iou = |a: usize, b: usize| cfa4_objtrack::iou(&bounds(&list[a].geometry).unwrap(), &bounds(&list[b].geometry).unwrap());
        for i in 0..list.len() {
            let covered = kept.iter().any(|k| *k != i && iou(*k, i) > 0.5);
            prop_assert_eq!(kept.contains(&i), !covered);
        }
    }

    #[test]
    fn every_pixel_is_in_a_tile_and_neighbours_overlap(w in 1u32..3000, h in 1u32..3000, tile in 100u32..900, overlap in 0u32..50) {
        let tiles = plan((w, h), (tile, tile), (overlap, overlap)).unwrap();
        let columns: Vec<_> = tiles.iter().filter(|t| t.y == 0).collect();
        prop_assert_eq!(columns[0].x, 0);
        for pair in columns.windows(2) {
            prop_assert!(pair[1].x > pair[0].x && pair[0].x + pair[0].width >= pair[1].x + overlap);
        }
        prop_assert!(tiles.iter().all(|t| t.x + t.width <= w && t.y + t.height <= h));
        prop_assert!(tiles.iter().any(|t| t.x + t.width == w && t.y + t.height == h));
    }
}
