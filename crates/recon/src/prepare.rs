//! Builds the folder an engine is trained on from a finished COLMAP dataset: the text files, the
//! images without lens distortion, and the masks.

use crate::ReconError;
use crate::colmap::{Dataset, cameras_by_id};
use crate::manifest::{Source, SourceMedia};
use crate::undistort::{Raster, Sampling, Undistort};
use image::{DynamicImage, ImageReader, Limits};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};

/// Brush 0.3.0 reads this many bytes of every image at once and stops at a shorter file.
const SHORTEST_IMAGE: u64 = 16_387;

/// What was built.
#[derive(Clone, Debug)]
pub struct Prepared {
    /// As the engine sees it: straight cameras, the new image names.
    pub dataset: Dataset,
    pub sources: Vec<Source>,
    /// Images whose lens distortion was taken out.
    pub undistorted: usize,
    pub masks: usize,
    /// Of the cameras, the images and the masks together: the same input has the same value.
    pub sha256: String,
}

/// Fills the empty folder `target` from `source` (`images/`, `masks/`, `sparse/0/`). A mask lies
/// under the image's name with `.png` at the end or in place of the ending; black is left out of the
/// training. The images are linked or copied, never changed. `go_on` is asked before each image and
/// hears how many are done; `false` ends the work with `Ok(None)`.
pub fn prepare(source: &Path, target: &Path, mut go_on: impl FnMut(usize, usize) -> bool) -> Result<Option<Prepared>, ReconError> {
    let mut data = Dataset::read(source)?;
    let refuse = |at: &str, why: &str| Err(ReconError::invalid(at, why));
    if data.images.len() < 2 || data.points.is_empty() {
        return refuse("dataset", "it needs at least two images and some 3D points");
    }
    let files = data.image_files(&source.join("images"))?;
    let masks_root = source.join("masks");
    let masks_root = if masks_root.is_dir() { Some(masks_root.canonicalize().map_err(ReconError::io(&masks_root))?) } else { None };

    let mut lenses = BTreeMap::new();
    for (id, camera) in cameras_by_id(&data) {
        lenses.insert(id, (Undistort::new(camera)?, camera.distortion != [0.0; 4]));
    }
    let mut out = Prepared { dataset: Dataset::default(), sources: Vec::new(), undistorted: 0, masks: 0, sha256: String::new() };
    let (mut total, mut names) = (Sha256::new(), HashSet::new());
    let count = files.len();
    for (done, (entry, file)) in data.images.iter_mut().zip(&files).enumerate() {
        if !go_on(done, count) {
            return Ok(None);
        }
        let Some((lens, bent)) = lenses.get(&entry.camera) else { return refuse(&entry.name, "the image has no camera") };
        let size = (lens.camera().width, lens.camera().height);
        if dimensions(file)? != size {
            return refuse(&entry.name, "the image does not have the size of its camera");
        }
        let sha256 = hash(file)?;
        total.update(sha256.as_bytes());
        out.sources.push(Source { sha256, media: SourceMedia::Image { name: entry.name.clone() }, rights: None });
        let mask = masks_root.as_deref().and_then(|root| find_mask(root, &entry.name));

        let place = |folder: &str, name: &Path| -> Result<PathBuf, ReconError> {
            let path = target.join(folder).join(name);
            let parent = path.parent().unwrap_or(target);
            std::fs::create_dir_all(parent).map_err(ReconError::io(parent))?;
            Ok(path)
        };
        let straight = Path::new(&entry.name).with_extension("png");
        let to;
        if *bent {
            let picture = decode(file)?;
            to = place("images", &straight)?;
            let alpha = picture.color().has_alpha();
            let (data, channels, colour) =
                if alpha { (picture.into_rgba8().into_raw(), 4, image::ColorType::Rgba8) } else { (picture.into_rgb8().into_raw(), 3, image::ColorType::Rgb8) };
            save(&to, lens, &data, channels, colour, Sampling::Bilinear)?;
            out.undistorted += 1;
        } else {
            to = place("images", Path::new(&entry.name))?;
            if file.metadata().map_err(ReconError::io(file))?.len() < SHORTEST_IMAGE { copy(file, &to)? } else { link(file, &to)? }
        }
        lengthen(&to)?;
        if let Some(mask) = mask {
            if dimensions(&mask)? != size {
                return refuse(&entry.name, "the mask does not have the size of the image");
            }
            total.update(hash(&mask)?.as_bytes());
            let to = place("masks", &straight)?;
            if *bent {
                save(&to, lens, &decode(&mask)?.into_luma8().into_raw(), 1, image::ColorType::L8, Sampling::Nearest)?;
            } else {
                link(&mask, &to)?;
            }
            out.masks += 1;
        }
        total.update(b"\n");
        // two images that differ only in the ending would share a mask or a straightened file
        if !names.insert(straight.clone()) {
            return refuse(&entry.name, "two images differ only in the file ending");
        }
        if *bent {
            entry.name = straight.to_string_lossy().into_owned();
        }
    }
    for camera in &mut data.cameras {
        if let Some((lens, _)) = lenses.get(&camera.id) {
            *camera = *lens.camera();
        }
    }
    let sparse = target.join("sparse/0");
    std::fs::create_dir_all(&sparse).map_err(ReconError::io(&sparse))?;
    data.write_text(&sparse)?;
    for name in ["cameras.txt", "images.txt", "points3D.txt"] {
        total.update(hash(&sparse.join(name))?.as_bytes());
    }
    out.dataset = data;
    out.sha256 = hex(total);
    Ok(Some(out))
}

fn find_mask(root: &Path, name: &str) -> Option<PathBuf> {
    let inside = |path: PathBuf| path.canonicalize().ok().filter(|p| p.starts_with(root) && p.is_file());
    inside(root.join(format!("{name}.png"))).or_else(|| inside(root.join(Path::new(name).with_extension("png"))))
}

/// A second name for the file, or a copy on another disk. The engine may only read the folder.
fn link(from: &Path, to: &Path) -> Result<(), ReconError> {
    if std::fs::hard_link(from, to).is_ok() {
        return Ok(());
    }
    copy(from, to)
}

/// Fills a short image up with zeros behind its end, which no decoder looks at. Only for a file of
/// the engine's folder that is no second name of the person's own file.
fn lengthen(image: &Path) -> Result<(), ReconError> {
    if image.metadata().map_err(ReconError::io(image))?.len() >= SHORTEST_IMAGE {
        return Ok(());
    }
    OpenOptions::new().write(true).open(image).and_then(|f| f.set_len(SHORTEST_IMAGE)).map_err(ReconError::io(image))
}

fn copy(from: &Path, to: &Path) -> Result<(), ReconError> {
    let mut source = File::open(from).map_err(ReconError::io(from))?;
    File::create_new(to).and_then(|mut f| io::copy(&mut source, &mut f)).map(|_| ()).map_err(ReconError::io(to))
}

fn save(to: &Path, lens: &Undistort, data: &[u8], channels: usize, colour: image::ColorType, sampling: Sampling) -> Result<(), ReconError> {
    let (width, height) = (lens.camera().width, lens.camera().height);
    let straight = lens.apply(&Raster { width, height, channels, data }, sampling)?;
    if to.exists() {
        return Err(ReconError::invalid(to.display().to_string(), "two images differ only in the file ending"));
    }
    image::save_buffer(to, &straight, width, height, colour).map_err(|e| ReconError::invalid(to.display().to_string(), e.to_string()))
}

fn reader(path: &Path) -> Result<ImageReader<BufReader<File>>, ReconError> {
    let mut reader = ImageReader::open(path).and_then(ImageReader::with_guessed_format).map_err(ReconError::io(path))?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(4 << 30);
    reader.limits(limits);
    Ok(reader)
}

fn picture_error(path: &Path) -> impl FnOnce(image::ImageError) -> ReconError {
    move |e| ReconError::invalid(path.display().to_string(), format!("not a readable PNG or JPEG image: {e}"))
}

fn dimensions(path: &Path) -> Result<(u32, u32), ReconError> {
    reader(path)?.into_dimensions().map_err(picture_error(path))
}

fn decode(path: &Path) -> Result<DynamicImage, ReconError> {
    reader(path)?.decode().map_err(picture_error(path))
}

fn hex(hash: Sha256) -> String {
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// SHA-256 of a file.
pub fn hash(path: &Path) -> Result<String, ReconError> {
    let mut file = File::open(path).map_err(ReconError::io(path))?;
    let (mut hash, mut buffer) = (Sha256::new(), vec![0u8; 1 << 20]);
    loop {
        let n = file.read(&mut buffer).map_err(ReconError::io(path))?;
        if n == 0 {
            return Ok(hex(hash));
        }
        hash.update(buffer.get(..n).unwrap_or_default());
    }
}
