//! The folder the engine is trained on.

mod common;
use cfa4_recon::colmap::Dataset;
use cfa4_recon::prepare::{Prepared, hash, prepare};
use common::{Temp, dataset};
use std::path::Path;

const STRAIGHT: &str = "PINHOLE 60 60 32 24";
const BENT: &str = "SIMPLE_RADIAL 60 32 24 0.05";

fn build(source: &Path, target: &Path) -> Result<Prepared, String> {
    std::fs::create_dir_all(target).unwrap();
    prepare(source, target, |_, _| true).map(Option::unwrap).map_err(|e| e.to_string())
}

#[test]
fn straight_images_keep_their_pixels() {
    let t = Temp::new();
    let (from, to) = (t.0.join("a"), t.0.join("b"));
    dataset(&from, 3, 5, STRAIGHT);
    let made = build(&from, &to).unwrap();
    assert_eq!((made.undistorted, made.masks, made.sources.len()), (0, 0, 3));
    // Brush 0.3.0 fails on image files under 16387 bytes: the copy is longer, the original is not
    let read = |dir: &Path| std::fs::read(dir.join("images/f1.png")).unwrap();
    let (old, new) = (read(&from), read(&to));
    assert!(old.len() < 16_387 && new.len() == 16_387 && new.starts_with(&old));
    assert_eq!(image::open(from.join("images/f1.png")).unwrap(), image::open(to.join("images/f1.png")).unwrap());
    assert_eq!(Dataset::read(&to).unwrap(), Dataset::read(&from).unwrap());
    assert_eq!(build(&from, &t.0.join("c")).unwrap().sha256, made.sha256, "the same input has the same value");
}

#[test]
fn a_large_image_is_passed_on_byte_for_byte() {
    let t = Temp::new();
    let (from, to) = (t.0.join("a"), t.0.join("b"));
    dataset(&from, 2, 5, STRAIGHT);
    let image = from.join("images/f1.png");
    std::fs::write(&image, [std::fs::read(&image).unwrap(), vec![0; 20_000]].concat()).unwrap();
    build(&from, &to).unwrap();
    assert_eq!(hash(&image).unwrap(), hash(&to.join("images/f1.png")).unwrap());
}

#[test]
fn bent_images_and_their_masks_are_straightened() {
    let t = Temp::new();
    let (from, to) = (t.0.join("a"), t.0.join("b"));
    dataset(&from, 2, 5, BENT);
    let before = hash(&from.join("images/f1.png")).unwrap();
    std::fs::create_dir(from.join("masks")).unwrap();
    let mask: Vec<u8> = (0..64 * 48).map(|i| if i % 64 < 32 { 0 } else { 255 }).collect();
    image::save_buffer(from.join("masks/f1.png.png"), &mask, 64, 48, image::ColorType::L8).unwrap();
    let made = build(&from, &to).unwrap();
    assert_eq!((made.undistorted, made.masks), (2, 1));
    let straight = Dataset::read(&to).unwrap();
    assert_eq!(straight.cameras[0].distortion, [0.0; 4]);
    assert_eq!(straight, made.dataset);
    assert_ne!(hash(&to.join("images/f1.png")).unwrap(), before, "the image was changed");
    assert_eq!(hash(&from.join("images/f1.png")).unwrap(), before, "the original was not");
    let mask = image::open(to.join("masks/f1.png")).unwrap().into_luma8();
    assert!(mask.pixels().all(|p| p.0[0] == 0 || p.0[0] == 255));
    assert_eq!((mask.get_pixel(2, 24).0[0], mask.get_pixel(60, 24).0[0]), (0, 255));
}

#[test]
fn a_mask_changes_the_value_of_the_input() {
    let t = Temp::new();
    let from = t.0.join("a");
    dataset(&from, 2, 5, STRAIGHT);
    let without = build(&from, &t.0.join("b")).unwrap().sha256;
    std::fs::create_dir(from.join("masks")).unwrap();
    std::fs::copy(from.join("images/f1.png"), from.join("masks/f1.png")).unwrap();
    assert_ne!(build(&from, &t.0.join("c")).unwrap().sha256, without);
}

#[test]
fn unusable_datasets_are_refused() {
    let t = Temp::new();
    let from = t.0.join("a");
    let mut n = 0;
    let mut check = |why: &str, spoil: &dyn Fn()| {
        let _ = std::fs::remove_dir_all(&from);
        dataset(&from, 2, 5, STRAIGHT);
        spoil();
        n += 1;
        let found = build(&from, &t.0.join(format!("out{n}"))).unwrap_err();
        assert!(found.contains(why), "expected {why:?}, got {found:?}");
    };
    check("at least two images", &|| std::fs::write(from.join("sparse/0/points3D.txt"), "").unwrap());
    check("not a readable PNG or JPEG", &|| std::fs::write(from.join("images/f1.png"), "text").unwrap());
    check("size of its camera", &|| image::save_buffer(from.join("images/f1.png"), &[0; 12], 2, 2, image::ColorType::Rgb8).unwrap());
    check("size of the image", &|| {
        std::fs::create_dir(from.join("masks")).unwrap();
        image::save_buffer(from.join("masks/f1.png"), &[0; 4], 2, 2, image::ColorType::L8).unwrap();
    });
    check("differ only in the file ending", &|| {
        std::fs::copy(from.join("images/f2.png"), from.join("images/f1.jpg")).unwrap();
        let list = std::fs::read_to_string(from.join("sparse/0/images.txt")).unwrap();
        std::fs::write(from.join("sparse/0/images.txt"), list.replace("f2.png", "f1.jpg")).unwrap();
    });
}

#[test]
fn it_stops_when_asked() {
    let t = Temp::new();
    dataset(&t.0.join("a"), 3, 5, STRAIGHT);
    std::fs::create_dir(t.0.join("b")).unwrap();
    assert!(prepare(&t.0.join("a"), &t.0.join("b"), |done, _| done < 1).unwrap().is_none());
}
