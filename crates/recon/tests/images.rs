//! Undistortion, image quality and the choice of frames.

use cfa4_recon::colmap::Camera;
use cfa4_recon::quality::{Limits, Problem, Quality, judge, measure, select};
use cfa4_recon::undistort::{Raster, Sampling, Undistort};

const W: u32 = 320;
const H: u32 = 200;

fn camera(distortion: [f64; 4]) -> Camera {
    Camera { id: 1, width: W, height: H, fx: 260.0, fy: 260.0, cx: 160.0, cy: 100.0, distortion }
}

fn image(channels: usize, f: impl Fn(f64, f64) -> f64) -> Vec<u8> {
    let at = |x: u32, y: u32| f(f64::from(x) + 0.5, f64::from(y) + 0.5).round().clamp(0.0, 255.0) as u8;
    (0..H).flat_map(|y| (0..W).map(move |x| (x, y))).flat_map(|(x, y)| std::iter::repeat_n(at(x, y), channels)).collect()
}

#[test]
fn a_photographed_pattern_becomes_straight() {
    for distortion in [[-0.2, 0.03, 0.0, 0.0], [0.1, 0.0, 0.002, -0.001]] {
        let lens = Undistort::new(&camera(distortion)).unwrap();
        let t = *lens.camera();
        // a smooth pattern in the straight picture; the photograph shows it bent
        let pattern = |x: f64, y: f64| 128.0 + 100.0 * ((x / 14.0).sin() * (y / 17.0).cos());
        let photo = image(3, |sx, sy| {
            // the straight position of a photographed pixel, by fixed-point steps
            let (mut x, mut y) = (sx, sy);
            for _ in 0..60 {
                let (px, py) = lens.source_position(x, y);
                (x, y) = (x + 0.8 * (sx - px), y + 0.8 * (sy - py));
            }
            pattern(x, y)
        });
        let out = lens.apply(&Raster { width: W, height: H, channels: 3, data: &photo }, Sampling::Bilinear).unwrap();
        let worst = out.iter().zip(image(3, pattern)).map(|(a, b)| a.abs_diff(b)).max().unwrap();
        assert!(worst <= 3, "{distortion:?}: off by {worst}");
        assert_eq!((t.width, t.height, t.cx, t.cy, t.distortion), (W, H, 160.0, 100.0, [0.0; 4]));
    }
}

#[test]
fn no_pixel_comes_from_outside_the_photograph() {
    for distortion in [[-0.25, 0.05, 0.0, 0.0], [0.2, 0.0, 0.0, 0.0], [-0.1, 0.02, 0.003, -0.002]] {
        let lens = Undistort::new(&camera(distortion)).unwrap();
        assert!(lens.camera().fx >= 260.0);
        for y in 0..=H {
            for x in 0..=W {
                let (sx, sy) = lens.source_position(f64::from(x), f64::from(y));
                assert!((-0.01..=f64::from(W) + 0.01).contains(&sx) && (-0.01..=f64::from(H) + 0.01).contains(&sy), "{distortion:?} {x},{y}");
            }
        }
    }
}

#[test]
fn an_image_without_distortion_is_returned_as_it_is() {
    let photo = image(1, |x, y| x + y);
    let lens = Undistort::new(&camera([0.0; 4])).unwrap();
    assert_eq!(lens.apply(&Raster { width: W, height: H, channels: 1, data: &photo }, Sampling::Bilinear).unwrap(), photo);
    assert_eq!(*lens.camera(), camera([0.0; 4]));
}

#[test]
fn a_mask_keeps_its_two_values() {
    let mask = image(1, |x, _| if x > 100.0 { 255.0 } else { 0.0 });
    let out =
        Undistort::new(&camera([-0.2, 0.0, 0.0, 0.0])).unwrap().apply(&Raster { width: W, height: H, channels: 1, data: &mask }, Sampling::Nearest).unwrap();
    assert!(out.iter().all(|v| *v == 0 || *v == 255) && out.contains(&0) && out.contains(&255));
}

#[test]
fn impossible_lenses_and_images_are_refused() {
    for distortion in [[-30.0, 0.0, 0.0, 0.0], [1e8, -1e8, 0.0, 0.0], [f64::NAN, 0.0, 0.0, 0.0]] {
        assert!(Undistort::new(&camera(distortion)).is_err(), "{distortion:?}");
    }
    let lens = Undistort::new(&camera([0.0; 4])).unwrap();
    let data = vec![0; 12];
    for (width, height, channels) in [(2, 2, 3), (W, H, 1), (0, 4, 1), (u32::MAX, u32::MAX, 4), (12, 1, 0)] {
        assert!(lens.apply(&Raster { width, height, channels, data: &data }, Sampling::Bilinear).is_err());
    }
}

#[test]
fn blur_and_exposure_are_measured() {
    let of = |data: Vec<u8>| measure(&Raster { width: W, height: H, channels: 3, data: &data }).unwrap();
    let detail = |period: f64| move |x: f64, y: f64| 128.0 + 90.0 * (x / period).sin() * (y / period).sin();
    let (sharp, soft) = (of(image(3, detail(1.5))), of(image(3, detail(9.0))));
    assert!(soft.sharpness < 0.1 * sharp.sharpness);
    assert_eq!((sharp.crushed, sharp.blown), (0.0, 0.0));
    assert_eq!(
        of(image(3, |x, _| if x < 80.0 { 0.0 } else { 255.0 })),
        Quality { crushed: 0.25, blown: 0.75, ..of(image(3, |x, _| if x < 80.0 { 0.0 } else { 255.0 })) }
    );
    assert_eq!(measure(&Raster { width: 1, height: 1, channels: 1, data: &[9] }).unwrap().sharpness, 0.0);
    assert!(measure(&Raster { width: 1, height: 1, channels: 2, data: &[9, 9] }).is_err());
}

#[test]
fn bad_frames_are_named_and_not_chosen() {
    let good = |sharpness| Quality { sharpness, crushed: 0.0, blown: 0.0 };
    let take = [good(100.0), good(120.0), good(10.0), Quality { blown: 0.9, ..good(500.0) }, Quality { crushed: 0.9, ..good(500.0) }, good(90.0)];
    let limits = Limits::default();
    assert_eq!(judge(&take, &limits), [None, None, Some(Problem::Blurred), Some(Problem::TooBright), Some(Problem::TooDark), None]);
    assert_eq!(select(&take, &limits, 2), [1, 5]);
    assert_eq!(select(&take, &limits, 3), [1, 5], "the middle stretch has no good frame");
    assert_eq!(select(&take, &limits, 100), [0, 1, 5]);
    assert_eq!(select(&take, &limits, 0), [0usize; 0]);
    assert_eq!(select(&[], &limits, 5), [0usize; 0]);
    assert_eq!(select(&[good(5.0); 9], &limits, 3), [0, 3, 6], "equal frames: always the same choice");
}
