//! The splat file and the manifest.

mod common;
use cfa4_recon::manifest::*;
use cfa4_recon::ply::check_splat;
use cfa4_recon::pose::{Quat, WorldPose};
use cfa4_spatial_model::{CoordinateFrame, FrameId, FrameKind, FrameRef, Unit, Vec3};
use cfa4_time::Tick;
use common::Temp;
use proptest::prelude::*;
use sha2::{Digest, Sha256};

const NAMES: [&str; 14] = ["x", "y", "z", "f_dc_0", "f_dc_1", "f_dc_2", "opacity", "scale_0", "scale_1", "scale_2", "rot_0", "rot_1", "rot_2", "rot_3"];

fn splat(count: usize, rest: usize, edit: impl Fn(usize, &str, f32) -> f32) -> Vec<u8> {
    let names: Vec<String> = NAMES.iter().map(|n| (*n).to_owned()).chain((0..rest).map(|i| format!("f_rest_{i}"))).collect();
    let mut out = format!("ply\nformat binary_little_endian 1.0\ncomment test\nelement vertex {count}\n").into_bytes();
    for n in &names {
        out.extend(format!("property float {n}\n").bytes());
    }
    out.extend(b"end_header\n");
    for i in 0..count {
        for n in &names {
            out.extend(edit(i, n, if n == "rot_0" { 1.0 } else { i as f32 }).to_le_bytes());
        }
    }
    out
}

#[test]
fn a_sound_splat_file_is_described() {
    let dir = Temp::new();
    for (rest, degree) in [(0, 0), (9, 1), (24, 2), (45, 3)] {
        let bytes = splat(4, rest, |_, n, v| if n == "y" { -v } else { v });
        let found = check_splat(&dir.write("a.ply", &bytes)).unwrap();
        assert_eq!((found.splats, found.sh_degree, found.min, found.max), (4, degree, [0.0, -3.0, 0.0], [3.0, 0.0, 3.0]));
        assert_eq!(found.artifact.bytes, bytes.len() as u64);
        assert_eq!(found.artifact.sha256, Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect::<String>());
    }
}

#[test]
fn damaged_splat_files_are_refused() {
    let dir = Temp::new();
    let same = |_: usize, _: &str, v: f32| v;
    let good = splat(3, 9, same);
    let text = |from: &str, to: &str| {
        let at = good.windows(from.len()).position(|w| w == from.as_bytes()).unwrap();
        [&good[..at], to.as_bytes(), &good[at + from.len()..]].concat()
    };
    for (bytes, why) in [
        (splat(3, 9, |i, n, v| if i == 2 && n == "scale_1" { f32::NAN } else { v }), "not finite"),
        (splat(3, 9, |i, n, v| if i == 1 && n.starts_with("rot") { 0.0 } else { v }), "rotation is zero"),
        (splat(3, 10, same), "fits no degree"),
        (splat(0, 9, same), "zero or too large"),
        ([good.as_slice(), b"x"].concat(), "after the last"),
        (text("vertex 3", "vertex 99999999999"), "too large"),
        (text("property float opacity", "property float opacitx"), "opacity is missing"),
        (text("property float opacity", "property uchar opacity"), "not a float"),
        (text("property float opacity", "property list uchar float opacity"), "not understood"),
        (text("f_rest_8", "f_rest_9"), "one row"),
        (text("f_rest_8", "f_rest_7"), "one twice"),
        (text("binary_little_endian", "ascii"), "not a binary"),
        (text("comment test", "element face 3"), "something else"),
        (b"PLY\n".to_vec(), "not a PLY"),
        (b"ply\nformat binary_little_endian 1.0\n".iter().copied().chain(b"comment x\n".repeat(9000)).collect(), "too long"),
        (Vec::new(), "not a PLY"),
    ] {
        let found = check_splat(&dir.write("a.ply", &bytes)).unwrap_err().to_string();
        assert!(found.contains(why), "expected {why:?}, got {found:?}");
    }
    for cut in 0..good.len() {
        assert!(check_splat(&dir.write("a.ply", &good[..cut])).is_err(), "cut at {cut}");
    }
}

fn manifest() -> ReconManifest {
    let sha = "ab".repeat(32);
    let dir = Temp::new();
    let file = check_splat(&dir.write("a.ply", &splat(2, 45, |_, _, v| v))).unwrap();
    ReconManifest {
        manifest_version: MANIFEST_VERSION,
        result_id: "0190a8d4-1111-7222-8333-444455556666".into(),
        job_id: "recon-1".into(),
        sources: vec![
            Source {
                sha256: sha.clone(),
                media: SourceMedia::Video { stream_index: 0, frames: vec![FrameRef { frame_index: 7, time: Tick(99), width: 1280, height: 720 }] },
                rights: Some("own footage".into()),
            },
            Source { sha256: sha.clone(), media: SourceMedia::Image { name: "a.png".into() }, rights: None },
        ],
        cameras: vec![UsedCamera {
            image: "a.png".into(),
            width: 1280,
            height: 720,
            fx: 900.1,
            fy: 900.2,
            cx: 640.0,
            cy: 360.0,
            pose: WorldPose { position: Vec3::new(0.1, 0.2, 0.3), rotation: Quat::IDENTITY },
            camera_id: None,
        }],
        world: CoordinateFrame { id: FrameId(0), kind: FrameKind::World, unit: Unit::Unscaled, parent: None },
        file_axes: FileAxes::Colmap,
        colour_space: "sRGB".into(),
        sh_degree: file.sh_degree,
        engine: Engine {
            name: "Brush".into(),
            version: "0.3.0".into(),
            sha256: sha,
            licence: "Apache-2.0".into(),
            backend: "vulkan".into(),
            device: "test".into(),
            driver: None,
        },
        profile: Profile { name: "balanced".into(), settings: [("total-steps".to_owned(), "30000".to_owned())].into() },
        seed: 42,
        measured: Measured { duration_ms: 1, ..Measured::default() },
        outputs: vec![Output { file: "a.ply".into(), artifact: file.artifact }],
        limitations: vec!["No known scale.".into()],
    }
}

#[test]
fn the_manifest_reads_back_unchanged() {
    let (m, dir) = (manifest(), Temp::new());
    m.write(&dir.0).unwrap();
    assert_eq!(ReconManifest::read(&dir.0).unwrap(), m);
    assert_eq!(m.to_json().unwrap(), m.to_json().unwrap());
    assert!(m.write(&dir.0).is_err(), "a finished result is never overwritten");
    let json = String::from_utf8(m.to_json().unwrap()).unwrap();
    assert!(!json.contains("peak_vram") && !json.contains("driver"), "what is not known is absent");
    assert_eq!(m.file_to_world(Vec3::new(1.0, 2.0, 3.0)), Vec3::new(1.0, -2.0, -3.0));
}

#[test]
fn wrong_manifests_are_refused() {
    let edits: Vec<(&str, fn(&mut ReconManifest))> = vec![
        ("version 2", |m| m.manifest_version = 2),
        ("result_id", |m| m.result_id = "00000000-0000-0000-0000-000000000000".into()),
        ("sources", |m| m.sources.clear()),
        ("sources[0]", |m| m.sources[0].media = SourceMedia::Video { stream_index: 0, frames: vec![] }),
        ("sources[1]", |m| m.sources[1].sha256 = "AB".repeat(32)),
        ("cameras[0]", |m| m.cameras[0].fx = f64::NAN),
        ("cameras[0]", |m| m.cameras[0].pose.rotation.w = 0.0),
        ("world", |m| m.world.kind = FrameKind::Camera),
        ("sh_degree", |m| m.sh_degree = 4),
        ("engine", |m| m.engine.licence.clear()),
        ("outputs[0]", |m| m.outputs[0].file = "../a.ply".into()),
        ("outputs", |m| m.outputs.push(m.outputs[0].clone())),
        ("outputs", |m| m.outputs.clear()),
        ("limitations[0]", |m| m.limitations[0] = "a\nb".into()),
    ];
    for (at, edit) in edits {
        let mut m = manifest();
        edit(&mut m);
        let found = m.to_json().unwrap_err().to_string();
        assert!(found.contains(at), "expected {at:?}, got {found:?}");
    }
    let newer = String::from_utf8(manifest().to_json().unwrap()).unwrap().replace("\"manifest_version\": 1", "\"manifest_version\": 9");
    assert!(ReconManifest::from_json(newer.as_bytes()).unwrap_err().to_string().contains("version 9"));
}

proptest! {
    #[test]
    fn hostile_bytes_never_panic(at in 0usize..4000, value in any::<u8>(), bytes in prop::collection::vec(any::<u8>(), 0..200)) {
        let mut json = manifest().to_json().unwrap();
        let len = json.len();
        json[at % len] = value;
        let _ = ReconManifest::from_json(&json);
        let _ = ReconManifest::from_json(&bytes);
        let dir = Temp::new();
        let mut ply = splat(3, 9, |_, _, v| v);
        let len = ply.len();
        ply[at % len] = value;
        let _ = check_splat(&dir.write("a.ply", &ply));
        let _ = check_splat(&dir.write("b.ply", &[&splat(3, 9, |_, _, v| v)[..at % len], &bytes].concat()));
    }
}
