//! The dataset import and export, against files and answers written by COLMAP itself.

mod common;
use cfa4_recon::colmap::{Camera, Dataset, Image, cameras_by_id};
use cfa4_recon::pose::{ColmapPose, Quat, WorldPose};
use cfa4_recon::undistort::Undistort;
use cfa4_spatial_model::Vec3;
use common::{Temp, data};
use proptest::prelude::*;

fn answers() -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(data("answers.json")).unwrap()).unwrap()
}

fn vec3(v: &serde_json::Value) -> Vec3 {
    Vec3::new(v[0].as_f64().unwrap(), v[1].as_f64().unwrap(), v[2].as_f64().unwrap())
}

fn apart(a: Vec3, b: Vec3) -> f64 {
    Vec3::new(a.x - b.x, a.y - b.y, a.z - b.z).length()
}

/// The angle between two rotations, in degrees.
fn angle(a: Quat, b: Quat) -> f64 {
    let sign = if a.w * b.w + a.x * b.x + a.y * b.y + a.z * b.z < 0.0 { -1.0 } else { 1.0 };
    let half = [a.w - sign * b.w, a.x - sign * b.x, a.y - sign * b.y, a.z - sign * b.z].iter().map(|d| d * d).sum::<f64>().sqrt() / 2.0;
    (4.0 * half.min(1.0).asin()).to_degrees()
}

#[test]
fn binary_and_text_give_the_same_dataset() {
    let (bin, txt) = (Dataset::read(&data("bin")).unwrap(), Dataset::read(&data("txt")).unwrap());
    assert_eq!(bin.cameras.len(), 5);
    assert_eq!(bin.cameras, txt.cameras);
    assert_eq!(bin.points, txt.points);
    let name = |d: &Dataset| d.images.iter().map(|i| (i.id, i.camera, i.name.clone())).collect::<Vec<_>>();
    assert_eq!(name(&bin), name(&txt));
    assert!(name(&bin).contains(&(30, 3, "cam 3/kép_3.png".into())));
    for (a, b) in bin.images.iter().zip(&txt.images) {
        assert!(angle(a.pose.rotation, b.pose.rotation) < 1e-12 && apart(a.pose.translation, b.pose.translation) < 1e-12);
    }
}

#[test]
fn poses_match_colmap_after_the_turn_of_axes() {
    let answers = answers();
    for i in Dataset::read(&data("bin")).unwrap().images {
        let world = i.pose.to_world();
        let id = i.id.to_string();
        let turned = |v: Vec3| Vec3::new(v.x, -v.y, -v.z);
        assert!(apart(world.position, turned(vec3(&answers["centres"][&id]))) < 1e-9);
        // a CFA4 camera looks along −Z
        assert!(apart(world.rotation.rotate(Vec3::new(0.0, 0.0, -1.0)), turned(vec3(&answers["forward"][&id]))) < 1e-12);
    }
}

#[test]
fn an_identity_camera_looks_along_minus_z_with_y_up() {
    let w = ColmapPose { rotation: Quat::IDENTITY, translation: Vec3::new(1.0, 2.0, 3.0) }.to_world();
    assert_eq!((w.position, w.rotation), (Vec3::new(-1.0, 2.0, 3.0), Quat::IDENTITY));
}

#[test]
fn distortion_matches_colmap() {
    let (answers, set) = (answers(), Dataset::read(&data("bin")).unwrap());
    let cameras = cameras_by_id(&set);
    for (id, rows) in answers["distorted"].as_object().unwrap() {
        let lens = Undistort::new(cameras[&id.parse::<u32>().unwrap()]).unwrap();
        let straight = lens.camera();
        for row in rows.as_array().unwrap() {
            let v: Vec<f64> = row.as_array().unwrap().iter().map(|n| n.as_f64().unwrap()).collect();
            let (x, y) = lens.source_position(v[0] * straight.fx + straight.cx, v[1] * straight.fy + straight.cy);
            assert!((x - v[2]).abs() < 1e-8 && (y - v[3]).abs() < 1e-8, "camera {id}: {x} {y} {v:?}");
        }
    }
}

#[test]
fn the_export_reads_back_unchanged() {
    let mut set = Dataset::read(&data("bin")).unwrap();
    let dir = Temp::new();
    let refused = set.write_text(&dir.0).unwrap_err().to_string();
    assert!(refused.contains("space"), "{refused}");
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0, "nothing is written before the check");
    for i in &mut set.images {
        i.name = i.name.replace(' ', "_");
    }
    set.write_text(&dir.0).unwrap();
    assert_eq!(Dataset::read(&dir.0).unwrap(), set);
    assert!(set.write_text(&dir.0).is_err(), "an existing dataset is never overwritten");
}

#[test]
fn damaged_datasets_are_refused() {
    let camera = "1 PINHOLE 100 100 90 90 50 50\n";
    let image = "1 1 0 0 0 0 0 0 1 a.png\n\n";
    let point = "1 0 0 0 1 2 3 0.5\n";
    let read = |c: &str, i: &str, p: &str| {
        let dir = Temp::new();
        dir.write("cameras.txt", c.as_bytes());
        dir.write("images.txt", i.as_bytes());
        dir.write("points3D.txt", p.as_bytes());
        Dataset::read(&dir.0).map_err(|e| e.to_string())
    };
    assert_eq!(read(camera, image, point).unwrap().images.len(), 1);
    assert_eq!(read(camera, "# head\n1 1 0 0 0 0 0 0 1 a.png\n5 5 1 6 6 2\n2 1 0 0 0 0 0 0 1 b.png", "").unwrap().images.len(), 2);
    for (c, i, p, why) in [
        ("1 FOV 100 100 90 90 50 50 1\n", image, point, "not supported"),
        ("1 PINHOLE 100 100 90 90 50\n", image, point, "wrong number"),
        ("1 PINHOLE 100 100 0 90 50 50\n", image, point, "focal length"),
        ("1 PINHOLE 100 100 NaN 90 50 50\n", image, point, "focal length"),
        ("1 PINHOLE 0 100 90 90 50 50\n", image, point, "image size"),
        (&camera.repeat(2), image, point, "used twice"),
        (camera, &image.repeat(2), point, "used twice"),
        (camera, "", point, "no image"),
        (camera, "1 0 0 0 0 0 0 0 1 a.png\n\n", point, "quaternion"),
        (camera, "1 1 0 0 0 inf 0 0 1 a.png\n\n", point, "coordinate"),
        (camera, "1 1 0 0 0 0 0 0 7 a.png\n\n", point, "camera is not in"),
        (camera, "1 1 0 0 0 0 0 0 1 ../a.png\n\n", point, "leads out"),
        (camera, "1 1 0 0 0 0 0 0 1 /etc/passwd\n\n", point, "leads out"),
        (camera, "1 1 0 0 0 0 0 0 1\n\n", point, "image name is empty"),
        (camera, "1 1 0 0\n\n", point, "not an image line"),
        (camera, image, "1 0 0 0 1 2 300 0.5\n", "not a point line"),
        (camera, image, "1 NaN 0 0 1 2 3 0.5\n", "coordinate"),
    ] {
        let found = read(c, i, p).unwrap_err();
        assert!(found.contains(why), "expected {why:?}, got {found:?}");
    }
    assert!(Dataset::read(&Temp::new().0).is_err());
}

#[test]
fn every_cut_of_a_binary_file_is_an_error() {
    for name in ["cameras.bin", "images.bin", "points3D.bin"] {
        let whole = std::fs::read(data("bin/sparse/0").join(name)).unwrap();
        let dir = Temp::new();
        for other in ["cameras.bin", "images.bin", "points3D.bin"] {
            dir.write(other, &std::fs::read(data("bin/sparse/0").join(other)).unwrap());
        }
        for cut in 0..whole.len() {
            dir.write(name, &whole[..cut]);
            assert!(Dataset::read(&dir.0).is_err(), "{name} cut at {cut}");
        }
        dir.write(name, &[whole.as_slice(), &[0]].concat());
        assert!(Dataset::read(&dir.0).is_err(), "{name} with a tail");
        dir.write(name, &[&u64::MAX.to_le_bytes()[..], &whole[8..]].concat());
        assert!(Dataset::read(&dir.0).is_err(), "{name} with a huge count");
    }
}

#[test]
fn image_files_stay_inside_the_folder() {
    let dir = Temp::new();
    dir.write("images/sub/a.png", b"a");
    dir.write("secret.png", b"s");
    std::os::unix::fs::symlink(dir.0.join("secret.png"), dir.0.join("images/link.png")).unwrap();
    let set = |name: &str| Dataset {
        images: vec![Image { id: 1, camera: 1, pose: ColmapPose { rotation: Quat::IDENTITY, translation: Vec3::default() }, name: name.into() }],
        ..Dataset::default()
    };
    let folder = dir.0.join("images");
    assert!(set("sub/a.png").image_files(&folder).unwrap()[0].ends_with("images/sub/a.png"));
    for bad in ["link.png", "sub", "missing.png", "../secret.png"] {
        assert!(set(bad).image_files(&folder).is_err(), "{bad}");
    }
}

proptest! {
    /// Chapter 12.2: at most 0.001° and 1e-6 relative, there and back and through a text file.
    #[test]
    fn poses_survive_the_round_trip(q in prop::array::uniform4(-1.0f64..1.0), p in prop::array::uniform3(-1e5f64..1e5)) {
        let Some(rotation) = Quat { w: q[0], x: q[1], y: q[2], z: q[3] }.normalized() else { return Ok(()) };
        let start = WorldPose { position: Vec3::new(p[0], p[1], p[2]), rotation };
        let set = Dataset {
            cameras: vec![Camera { id: 1, width: 10, height: 10, fx: 9.0, fy: 9.0, cx: 5.0, cy: 5.0, distortion: [0.0; 4] }],
            images: vec![Image { id: 1, camera: 1, pose: start.to_colmap().unwrap(), name: "a.png".into() }],
            points: vec![],
        };
        let dir = Temp::new();
        set.write_text(&dir.0).unwrap();
        let end = Dataset::read(&dir.0).unwrap().images[0].pose.to_world();
        prop_assert!(angle(start.rotation, end.rotation) <= 0.001);
        prop_assert!(apart(start.position, end.position) <= 1e-6 * start.position.length().max(1.0));
    }

    #[test]
    fn hostile_files_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..400), which in 0usize..6) {
        let dir = Temp::new();
        let kind = if which < 3 { "bin" } else { "txt" };
        for (i, n) in ["cameras", "images", "points3D"].iter().enumerate() {
            let good = std::fs::read(data(kind).join("sparse/0").join(format!("{n}.{kind}"))).unwrap();
            // a sound start, so the damage lies deeper than the first number
            let hostile = [&good[..good.len().min(bytes.len())], &bytes].concat();
            dir.write(&format!("{n}.{kind}"), if i == which % 3 { &hostile } else { &good });
        }
        let _ = Dataset::read(&dir.0);
    }
}
