//! Depth maps and lifting into space, on made-up maps with known answers.

use cfa4_geom::{Rect, Vec2};
use cfa4_spatial::depth::{DepthInput, DepthKind, DepthMap, KnownDistance};
use cfa4_spatial::lift::lift;
use cfa4_spatial::{Anchor, motion::CameraView};
use cfa4_spatial_model::{SampleSource, Unit, Vec3};
use cfa4_time::Tick;
use proptest::prelude::*;

const INPUT: DepthInput = DepthInput { side: 518, multiple: 14, mean: [0.5, 0.5, 0.5], deviation: [0.5, 0.5, 0.5] };

fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { x, y, w, h }
}

/// A 40×20 map over a 400×200 picture: the left half has one value, the right half another.
fn halves(kind: DepthKind, left: f32, right: f32) -> DepthMap {
    let values = (0..800).map(|i| if i % 40 < 20 { left } else { right }).collect();
    DepthMap::new(40, 20, (400, 200), kind, values).unwrap()
}

const LEFT: Rect = Rect { x: 40.0, y: 40.0, w: 80.0, h: 80.0 };
const RIGHT: Rect = Rect { x: 280.0, y: 40.0, w: 80.0, h: 80.0 };

fn camera() -> CameraView {
    CameraView {
        rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        position: Vec3::new(1.0, 2.0, 3.0),
        focal: Vec2::new(100.0, 100.0),
        center: Vec2::new(200.0, 100.0),
    }
}

#[test]
fn the_input_keeps_the_shape_and_the_multiple() {
    assert_eq!(INPUT.size(1920, 1080).unwrap(), (924, 518));
    assert_eq!(INPUT.size(518, 518).unwrap(), (518, 518));
    assert!(INPUT.size(0, 10).is_err());
    assert!(INPUT.size(16_000, 1).is_err(), "a sliver would need a huge input");
    let (tensor, w, h) = INPUT.tensor(&[255, 0, 127].repeat(64 * 48), 64, 48).unwrap();
    assert_eq!((w, h, tensor.len()), (686, 518, 686 * 518 * 3));
    let plane = (w * h) as usize;
    assert!(tensor[..plane].iter().all(|v| (v - 1.0).abs() < 1e-5));
    assert!(tensor[plane..2 * plane].iter().all(|v| (v + 1.0).abs() < 1e-5));
    assert!(INPUT.tensor(&[0; 5], 2, 2).is_err());
}

#[test]
fn shrinking_averages_instead_of_skipping_pixels() {
    let input = DepthInput { side: 1, multiple: 1, mean: [0.0; 3], deviation: [1.0; 3] };
    // black and white columns: the small picture is grey, whatever the phase
    let rgb: Vec<u8> = (0..16 * 16).flat_map(|i| [if i % 2 == 0 { 0 } else { 255 }; 3]).collect();
    let (tensor, w, h) = input.tensor(&rgb, 16, 16).unwrap();
    assert_eq!((w, h), (1, 1));
    assert!((tensor[0] - 0.5).abs() < 0.1, "{}", tensor[0]);
}

#[test]
fn order_is_known_for_every_kind_but_distance_is_not() {
    let near_left = halves(DepthKind::Inverse, 8.0, 2.0);
    assert_eq!(near_left.in_front(&LEFT, &RIGHT), Some(true));
    assert_eq!(halves(DepthKind::Meters, 8.0, 2.0).in_front(&LEFT, &RIGHT), Some(false));
    assert_eq!(near_left.in_front(&LEFT, &LEFT), None);
    assert_eq!(near_left.in_front(&LEFT, &rect(1000.0, 0.0, 10.0, 10.0)), None);
    let one = [KnownDistance { at: Vec2::new(50.0, 50.0), meters: 2.0 }];
    assert!(near_left.distances(&[]).unwrap().is_none());
    assert!(near_left.distances(&one).unwrap().is_none(), "one distance does not fix factor and offset");
}

#[test]
fn metres_appear_only_with_a_metric_model_or_known_distances() {
    let scaled = halves(DepthKind::Scaled, 1.0, 3.0);
    assert_eq!(scaled.distances(&[]).unwrap().unwrap().unit, Unit::Unscaled);
    let known = [KnownDistance { at: Vec2::new(50.0, 50.0), meters: 4.0 }];
    let meters = scaled.distances(&known).unwrap().unwrap();
    assert_eq!((meters.unit, meters.of_box(&RIGHT).unwrap().value), (Unit::Meter, 12.0));
    // inverse depth 8 at 2 m and 2 at 5 m: 1/Z = 0.05 v + 0.1
    let inverse = halves(DepthKind::Inverse, 8.0, 2.0);
    let two = [KnownDistance { at: Vec2::new(50.0, 50.0), meters: 2.0 }, KnownDistance { at: Vec2::new(350.0, 50.0), meters: 5.0 }];
    let meters = inverse.distances(&two).unwrap().unwrap();
    assert!((meters.of_box(&LEFT).unwrap().value - 2.0).abs() < 1e-6);
    assert!((meters.of_box(&RIGHT).unwrap().value - 5.0).abs() < 1e-6);
    let wrong_way = [KnownDistance { meters: 5.0, ..two[0] }, KnownDistance { meters: 2.0, ..two[1] }];
    assert!(inverse.distances(&wrong_way).is_err());
    assert!(inverse.distances(&[two[0], two[0]]).is_err());
    assert!(scaled.distances(&[KnownDistance { at: Vec2::new(-1.0, 0.0), meters: 1.0 }]).is_err());
}

#[test]
fn a_box_is_lifted_along_the_camera_ray() {
    let map = halves(DepthKind::Meters, 4.0, 4.0).distances(&[]).unwrap().unwrap();
    // the lower middle of the box is 100 px right of the centre and 50 px below it
    let sample = lift(&map, &camera(), Tick::ZERO, &rect(280.0, 70.0, 40.0, 80.0), Anchor::BottomCenter, 1.0).unwrap().unwrap();
    assert_eq!(sample.source, SampleSource::DepthLift);
    assert!(
        (sample.position.x - 5.0).abs() < 1e-9 && (sample.position.y - 0.0).abs() < 1e-9 && (sample.position.z - -1.0).abs() < 1e-9,
        "{:?}",
        sample.position
    );
    // one pixel at 4 m and 100 px focal length is 4 cm; a flat map has no spread
    assert!((sample.covariance[0] - 0.0016).abs() < 1e-12 && sample.covariance[5] == 0.0);
    assert_eq!(lift(&map, &camera(), Tick::ZERO, &rect(900.0, 0.0, 10.0, 10.0), Anchor::Center, 1.0).unwrap(), None);
    let mut broken = camera();
    broken.focal = Vec2::new(0.0, 1.0);
    assert!(lift(&map, &broken, Tick::ZERO, &LEFT, Anchor::Center, 1.0).is_err());
    assert!(lift(&map, &camera(), Tick::ZERO, &LEFT, Anchor::Center, f64::NAN).is_err());
}

#[test]
fn bad_maps_are_refused() {
    assert!(DepthMap::new(2, 2, (4, 4), DepthKind::Meters, vec![1.0; 3]).is_err());
    assert!(DepthMap::new(1, 1, (4, 4), DepthKind::Meters, vec![f32::NAN]).is_err());
    assert!(DepthMap::new(0, 1, (4, 4), DepthKind::Meters, vec![]).is_err());
    // a distance of zero or less is no value
    assert_eq!(halves(DepthKind::Meters, 0.0, -1.0).of_box(&LEFT), None);
}

proptest! {
    #[test]
    fn hostile_numbers_give_errors_or_nothing(values in prop::collection::vec(any::<f32>(), 16), x in any::<f64>(), y in any::<f64>(), w in any::<f64>(), h in any::<f64>(), noise in any::<f64>(), meters in any::<f64>()) {
        for kind in [DepthKind::Inverse, DepthKind::Scaled, DepthKind::Meters] {
            let Ok(map) = DepthMap::new(4, 4, (40, 40), kind, values.clone()) else { continue };
            let b = rect(x, y, w, h);
            let _ = map.of_box(&b);
            let known = [KnownDistance { at: Vec2::new(1.0, 1.0), meters }, KnownDistance { at: Vec2::new(35.0, 35.0), meters: 2.0 }];
            if let Ok(Some(distances)) = map.distances(&known) {
                let _ = lift(&distances, &camera(), Tick::ZERO, &b, Anchor::Center, noise);
            }
        }
    }
}
