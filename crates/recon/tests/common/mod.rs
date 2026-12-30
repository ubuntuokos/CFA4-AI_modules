//! A folder of its own for each test, removed at the end.
#![allow(dead_code)]
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

pub struct Temp(pub PathBuf);

impl Temp {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("recon-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    pub fn write(&self, name: &str, data: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, data).unwrap();
        path
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)
}

/// A splat file with `count` splats of degree 0.
pub fn small_splat(count: usize) -> Vec<u8> {
    let names = ["x", "y", "z", "f_dc_0", "f_dc_1", "f_dc_2", "opacity", "scale_0", "scale_1", "scale_2", "rot_0", "rot_1", "rot_2", "rot_3"];
    let mut out = format!("ply\nformat binary_little_endian 1.0\nelement vertex {count}\n").into_bytes();
    out.extend(names.iter().flat_map(|n| format!("property float {n}\n").into_bytes()));
    out.extend(b"end_header\n");
    for _ in 0..count {
        out.extend(names.iter().flat_map(|n| if *n == "rot_0" { 1.0f32 } else { 0.5 }.to_le_bytes()));
    }
    out
}

/// A COLMAP dataset with `count` images of 64×48 pixels and `points` points; `lens` is the camera line's model
/// and values.
pub fn dataset(dir: &Path, count: usize, points: usize, lens: &str) {
    let (model, values) = lens.split_once(' ').unwrap();
    std::fs::create_dir_all(dir.join("sparse/0")).unwrap();
    std::fs::create_dir_all(dir.join("images")).unwrap();
    std::fs::write(dir.join("sparse/0/cameras.txt"), format!("1 {model} 64 48 {values}\n")).unwrap();
    let images: String = (1..=count).map(|i| format!("{i} 1 0 0 0 {}.5 0 4 1 f{i}.png\n\n", i)).collect();
    std::fs::write(dir.join("sparse/0/images.txt"), images).unwrap();
    let cloud: String = (1..=points).map(|i| format!("{i} {} 0.5 0.25 200 100 50 0.1\n", i as f64 / 10.0)).collect();
    std::fs::write(dir.join("sparse/0/points3D.txt"), cloud).unwrap();
    for i in 1..=count {
        let pixels: Vec<u8> = (0..64 * 48 * 3).map(|n| ((n * i) % 251) as u8).collect();
        image::save_buffer(dir.join(format!("images/f{i}.png")), &pixels, 64, 48, image::ColorType::Rgb8).unwrap();
    }
}
