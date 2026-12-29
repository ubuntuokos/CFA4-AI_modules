//! Reads a COLMAP dataset (text or binary) and writes it as text.
//!
//! Only what a reconstruction needs is kept: cameras, poses, image names and coloured points. The
//! 2D observations and point tracks are read past and written empty.

use crate::ReconError;
use crate::pose::{ColmapPose, Quat, in_range};
use cfa4_spatial_model::{MAX_IMAGE_SIDE, Vec3};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};

/// Most cameras or images of a dataset.
pub const MAX_IMAGES: usize = 100_000;
/// Most points of a dataset.
pub const MAX_POINTS: usize = 50_000_000;
/// Longest image name in bytes.
const MAX_NAME: usize = 1_024;
/// Longest line of a text file: an image's observations are one line.
const MAX_LINE: u64 = 64 * 1024 * 1024;

/// A pinhole camera with COLMAP's `OPENCV` distortion (k1, k2, p1, p2). The centre of the top left
/// pixel is at (0.5, 0.5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub fx: f64,
    pub fy: f64,
    pub cx: f64,
    pub cy: f64,
    pub distortion: [f64; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub id: u32,
    pub camera: u32,
    pub pose: ColmapPose,
    /// Path below the image folder, with `/` between the parts.
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub id: u64,
    /// In COLMAP's world.
    pub position: Vec3,
    pub color: [u8; 3],
    /// Mean reprojection error in pixels; negative when COLMAP did not compute it.
    pub error: f64,
}

/// A dataset whose references were checked. Entries keep the order of the files.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dataset {
    pub cameras: Vec<Camera>,
    pub images: Vec<Image>,
    pub points: Vec<Point>,
}

impl Camera {
    pub(crate) fn check(&self) -> Result<(), &'static str> {
        let side = 1..=MAX_IMAGE_SIDE;
        if !side.contains(&self.width) || !side.contains(&self.height) {
            return Err("the image size is empty or too large");
        }
        let limit = 1e9;
        if ![self.fx, self.fy].iter().all(|f| *f > 0.0 && *f <= limit) {
            return Err("the focal length is not positive or is out of range");
        }
        if [self.cx, self.cy].iter().chain(&self.distortion).all(|v| v.is_finite() && v.abs() <= limit) {
            Ok(())
        } else {
            Err("a camera value is not finite or is out of range")
        }
    }

    /// Builds a camera from COLMAP's model name and its values in COLMAP's order.
    fn from_model(id: u32, model: &str, width: u32, height: u32, p: &[f64]) -> Result<Self, String> {
        let (fx, fy, cx, cy, distortion) = match (model, p) {
            ("SIMPLE_PINHOLE", &[f, cx, cy]) => (f, f, cx, cy, [0.0; 4]),
            ("PINHOLE", &[fx, fy, cx, cy]) => (fx, fy, cx, cy, [0.0; 4]),
            ("SIMPLE_RADIAL", &[f, cx, cy, k]) => (f, f, cx, cy, [k, 0.0, 0.0, 0.0]),
            ("RADIAL", &[f, cx, cy, k1, k2]) => (f, f, cx, cy, [k1, k2, 0.0, 0.0]),
            ("OPENCV", &[fx, fy, cx, cy, k1, k2, p1, p2]) => (fx, fy, cx, cy, [k1, k2, p1, p2]),
            ("SIMPLE_PINHOLE" | "PINHOLE" | "SIMPLE_RADIAL" | "RADIAL" | "OPENCV", _) => return Err(format!("wrong number of values for {model}")),
            _ => return Err("the camera model is not supported (supported: SIMPLE_PINHOLE, PINHOLE, SIMPLE_RADIAL, RADIAL, OPENCV)".into()),
        };
        let camera = Self { id, width, height, fx, fy, cx, cy, distortion };
        camera.check()?;
        Ok(camera)
    }
}

impl Dataset {
    /// Reads `sparse/0`, `sparse` or the folder itself below `root`. Binary files win over text
    /// files, as in COLMAP.
    pub fn read(root: &Path) -> Result<Self, ReconError> {
        let has = |dir: &Path, ext: &str| ["cameras", "images", "points3D"].iter().all(|n| dir.join(format!("{n}.{ext}")).is_file());
        for dir in [root.join("sparse/0"), root.join("sparse"), root.to_path_buf()] {
            let data = if has(&dir, "bin") {
                Self { cameras: binary_cameras(&dir)?, images: binary_images(&dir)?, points: binary_points(&dir)? }
            } else if has(&dir, "txt") {
                Self { cameras: text_cameras(&dir)?, images: text_images(&dir)?, points: text_points(&dir)? }
            } else {
                continue;
            };
            data.validate()?;
            return Ok(data);
        }
        Err(ReconError::invalid(root.display().to_string(), "no COLMAP dataset here (cameras, images and points3D as .bin or .txt)"))
    }

    /// Checks every value and that each image names a camera of the dataset.
    pub fn validate(&self) -> Result<(), ReconError> {
        for (name, len, max) in
            [("cameras", self.cameras.len(), MAX_IMAGES), ("images", self.images.len(), MAX_IMAGES), ("points", self.points.len(), MAX_POINTS)]
        {
            if len > max {
                return Err(ReconError::invalid(name, "too many entries"));
            }
        }
        if self.images.is_empty() {
            return Err(ReconError::invalid("images", "the dataset has no image"));
        }
        let mut cameras = HashSet::new();
        for c in &self.cameras {
            let at = || format!("camera {}", c.id);
            c.check().map_err(|why| ReconError::invalid(at(), why))?;
            if !cameras.insert(c.id) {
                return Err(ReconError::invalid(at(), "the id is used twice"));
            }
        }
        let (mut ids, mut names) = (HashSet::new(), HashSet::new());
        for i in &self.images {
            let at = || format!("image {}", i.id);
            check_name(&i.name).map_err(|why| ReconError::invalid(at(), why))?;
            ColmapPose::checked(i.pose.rotation, i.pose.translation).map_err(|why| ReconError::invalid(at(), why))?;
            if !cameras.contains(&i.camera) {
                return Err(ReconError::invalid(at(), "its camera is not in the dataset"));
            }
            if !ids.insert(i.id) || !names.insert(i.name.as_str()) {
                return Err(ReconError::invalid(at(), "the id or the name is used twice"));
            }
        }
        for p in &self.points {
            check_point(p).map_err(|why| ReconError::invalid(format!("point {}", p.id), why))?;
        }
        Ok(())
    }

    /// The file of every image, in order. Each one must be a real file inside `folder`: a link
    /// that leads out of it is refused.
    pub fn image_files(&self, folder: &Path) -> Result<Vec<PathBuf>, ReconError> {
        let root = folder.canonicalize().map_err(ReconError::io(folder))?;
        self.images
            .iter()
            .map(|i| {
                check_name(&i.name).map_err(|why| ReconError::invalid(format!("image {}", i.id), why))?;
                let path = root.join(&i.name);
                let real = path.canonicalize().map_err(ReconError::io(&path))?;
                if real.starts_with(&root) && real.is_file() { Ok(real) } else { Err(ReconError::invalid(&i.name, "not a file inside the image folder")) }
            })
            .collect()
    }

    /// Writes `cameras.txt`, `images.txt` and `points3D.txt` into `dir`, which must exist. An
    /// existing file is never overwritten. Numbers read back as exactly the same values.
    pub fn write_text(&self, dir: &Path) -> Result<(), ReconError> {
        self.validate()?;
        if let Some(i) = self.images.iter().find(|i| i.name.contains(char::is_whitespace)) {
            // the engines split the line at spaces
            return Err(ReconError::invalid(format!("image {}", i.id), "the image name has a space; rename the image for the export"));
        }
        write_file(&dir.join("cameras.txt"), |w| {
            for c in &self.cameras {
                let [k1, k2, p1, p2] = c.distortion;
                if c.distortion == [0.0; 4] {
                    writeln!(w, "{} PINHOLE {} {} {} {} {} {}", c.id, c.width, c.height, c.fx, c.fy, c.cx, c.cy)?;
                } else {
                    writeln!(w, "{} OPENCV {} {} {} {} {} {} {k1} {k2} {p1} {p2}", c.id, c.width, c.height, c.fx, c.fy, c.cx, c.cy)?;
                }
            }
            Ok(())
        })?;
        write_file(&dir.join("images.txt"), |w| {
            for i in &self.images {
                let (q, t) = (i.pose.rotation, i.pose.translation);
                // the second line, the observations, is always there and always empty
                writeln!(w, "{} {} {} {} {} {} {} {} {} {}\n", i.id, q.w, q.x, q.y, q.z, t.x, t.y, t.z, i.camera, i.name)?;
            }
            Ok(())
        })?;
        write_file(&dir.join("points3D.txt"), |w| {
            for p in &self.points {
                let (v, [r, g, b]) = (p.position, p.color);
                writeln!(w, "{} {} {} {} {r} {g} {b} {}", p.id, v.x, v.y, v.z, p.error)?;
            }
            Ok(())
        })
    }
}

/// A relative path of plain names: nothing that leads out of the image folder.
fn check_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty() || name.len() > MAX_NAME || name.contains('\\') || name.chars().any(char::is_control) {
        return Err("the image name is empty, too long or has a forbidden character");
    }
    if Path::new(name).components().all(|c| matches!(c, Component::Normal(_))) { Ok(()) } else { Err("the image name leads out of the image folder") }
}

fn check_point(p: &Point) -> Result<(), &'static str> {
    in_range(p.position)?;
    if p.error.is_finite() { Ok(()) } else { Err("the error is not finite") }
}

fn write_file(path: &Path, body: impl FnOnce(&mut BufWriter<File>) -> std::io::Result<()>) -> Result<(), ReconError> {
    let mut w = BufWriter::new(File::create_new(path).map_err(ReconError::io(path))?);
    // flushed here, so a full disk is an error and not a cut-off file
    body(&mut w).and_then(|()| w.flush()).and_then(|()| w.get_ref().sync_all()).map_err(ReconError::io(path))
}

// ---- text ----

/// A text file, line by line, with a bounded line length.
struct Lines {
    path: PathBuf,
    reader: BufReader<File>,
    number: usize,
    line: Vec<u8>,
}

impl Lines {
    fn open(path: PathBuf) -> Result<Self, ReconError> {
        let file = File::open(&path).map_err(ReconError::io(&path))?;
        Ok(Self { path, reader: BufReader::new(file), number: 0, line: Vec::new() })
    }

    fn at(&self, why: impl Into<String>) -> ReconError {
        ReconError::invalid(format!("{}:{}", self.path.display(), self.number), why)
    }

    /// Reads the next line, whatever it holds. False at the end of the file.
    fn advance(&mut self) -> Result<bool, ReconError> {
        self.line.clear();
        self.number = self.number.saturating_add(1);
        let n = (&mut self.reader).take(MAX_LINE).read_until(b'\n', &mut self.line).map_err(ReconError::io(&self.path))?;
        if n as u64 == MAX_LINE { Err(self.at("the line is too long")) } else { Ok(n > 0) }
    }

    /// The next line that is neither empty nor a comment.
    fn entry(&mut self) -> Result<Option<String>, ReconError> {
        while self.advance()? {
            let line = std::str::from_utf8(&self.line).map_err(|_| self.at("not UTF-8 text"))?.trim();
            if !line.is_empty() && !line.starts_with('#') {
                return Ok(Some(line.to_owned()));
            }
        }
        Ok(None)
    }
}

/// Splits the leading `n` words off a line; the rest keeps its inner spaces.
fn words(line: &str, n: usize) -> Option<(Vec<&str>, &str)> {
    let (mut out, mut rest) = (Vec::with_capacity(n), line);
    for _ in 0..n {
        rest = rest.trim_start();
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (word, tail) = rest.split_at_checked(end)?;
        if word.is_empty() {
            return None;
        }
        out.push(word);
        rest = tail;
    }
    Some((out, rest.trim()))
}

fn numbers<const N: usize>(words: &[&str]) -> Option<[f64; N]> {
    let v: Vec<f64> = words.iter().map(|w| w.parse().ok()).collect::<Option<_>>()?;
    v.try_into().ok()
}

fn text_cameras(dir: &Path) -> Result<Vec<Camera>, ReconError> {
    let mut lines = Lines::open(dir.join("cameras.txt"))?;
    let mut out = Vec::new();
    while let Some(line) = lines.entry()? {
        let mut w = line.split_whitespace();
        let head = (|| Some((w.next()?.parse().ok()?, w.next()?, w.next()?.parse().ok()?, w.next()?.parse().ok()?)))();
        let (id, model, width, height) = head.ok_or_else(|| lines.at("not a camera line"))?;
        let values: Vec<f64> = w.take(16).map(|v| v.parse().ok()).collect::<Option<_>>().ok_or_else(|| lines.at("a camera value is not a number"))?;
        push(&mut out, Camera::from_model(id, model, width, height, &values).map_err(|why| lines.at(why))?, MAX_IMAGES).map_err(|why| lines.at(why))?;
    }
    Ok(out)
}

fn text_images(dir: &Path) -> Result<Vec<Image>, ReconError> {
    let mut lines = Lines::open(dir.join("images.txt"))?;
    let mut out = Vec::new();
    while let Some(line) = lines.entry()? {
        let parsed = words(&line, 9).and_then(|(w, name)| {
            let [qw, qx, qy, qz, tx, ty, tz] = numbers(w.get(1..8)?)?;
            Some((w.first()?.parse().ok()?, Quat { w: qw, x: qx, y: qy, z: qz }, Vec3::new(tx, ty, tz), w.get(8)?.parse().ok()?, name.to_owned()))
        });
        let (id, q, t, camera, name) = parsed.ok_or_else(|| lines.at("not an image line"))?;
        let pose = ColmapPose::checked(q, t).map_err(|why| lines.at(why))?;
        push(&mut out, Image { id, camera, pose, name }, MAX_IMAGES).map_err(|why| lines.at(why))?;
        // the observations: always the very next line, often empty
        lines.advance()?;
    }
    Ok(out)
}

fn text_points(dir: &Path) -> Result<Vec<Point>, ReconError> {
    let mut lines = Lines::open(dir.join("points3D.txt"))?;
    let mut out = Vec::new();
    while let Some(line) = lines.entry()? {
        let parsed = words(&line, 8).and_then(|(w, _track)| {
            let [x, y, z] = numbers(w.get(1..4)?)?;
            let color: Vec<u8> = w.get(4..7)?.iter().map(|c| c.parse().ok()).collect::<Option<_>>()?;
            Some(Point { id: w.first()?.parse().ok()?, position: Vec3::new(x, y, z), color: color.try_into().ok()?, error: w.get(7)?.parse().ok()? })
        });
        push(&mut out, parsed.ok_or_else(|| lines.at("not a point line"))?, MAX_POINTS).map_err(|why| lines.at(why))?;
    }
    Ok(out)
}

fn push<T>(list: &mut Vec<T>, item: T, max: usize) -> Result<(), &'static str> {
    if list.len() >= max {
        return Err("too many entries");
    }
    list.push(item);
    Ok(())
}

// ---- binary (little endian) ----

struct Binary {
    path: PathBuf,
    reader: BufReader<File>,
}

impl Binary {
    /// Opens the file and reads the number of entries. The count is checked against the file size,
    /// so a damaged one can't ask for memory.
    fn open(path: PathBuf, entry_bytes: u64, max: usize) -> Result<(Self, usize), ReconError> {
        let size = fs::metadata(&path).map_err(ReconError::io(&path))?.len();
        let file = File::open(&path).map_err(ReconError::io(&path))?;
        let mut b = Self { path, reader: BufReader::new(file) };
        let count = b.u64()?;
        let len = usize::try_from(count).ok().filter(|n| *n <= max).ok_or_else(|| b.bad("too many entries"))?;
        if count.saturating_mul(entry_bytes) > size {
            return Err(b.bad("the file is cut off"));
        }
        Ok((b, len))
    }
    fn bad(&self, why: impl Into<String>) -> ReconError {
        ReconError::invalid(self.path.display().to_string(), why)
    }
    fn bytes<const N: usize>(&mut self) -> Result<[u8; N], ReconError> {
        let mut b = [0; N];
        self.reader.read_exact(&mut b).map_err(ReconError::io(&self.path))?;
        Ok(b)
    }
    fn u32(&mut self) -> Result<u32, ReconError> {
        Ok(u32::from_le_bytes(self.bytes()?))
    }
    fn u64(&mut self) -> Result<u64, ReconError> {
        Ok(u64::from_le_bytes(self.bytes()?))
    }
    fn f64(&mut self) -> Result<f64, ReconError> {
        Ok(f64::from_le_bytes(self.bytes()?))
    }
    fn vec3(&mut self) -> Result<Vec3, ReconError> {
        Ok(Vec3::new(self.f64()?, self.f64()?, self.f64()?))
    }
    /// Reads past `count` entries without keeping them.
    fn skip(&mut self, count: u64, entry_bytes: u64) -> Result<(), ReconError> {
        let n = count.checked_mul(entry_bytes).ok_or_else(|| self.bad("the file is cut off"))?;
        let copied = std::io::copy(&mut (&mut self.reader).take(n), &mut std::io::sink()).map_err(ReconError::io(&self.path))?;
        if copied == n { Ok(()) } else { Err(self.bad("the file is cut off")) }
    }
    fn end(mut self) -> Result<(), ReconError> {
        let left = self.reader.fill_buf().map_err(ReconError::io(&self.path))?.is_empty();
        if left { Ok(()) } else { Err(self.bad("there is data after the last entry")) }
    }
}

fn binary_cameras(dir: &Path) -> Result<Vec<Camera>, ReconError> {
    let (mut b, n) = Binary::open(dir.join("cameras.bin"), 48, MAX_IMAGES)?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let (id, model, width, height) = (b.u32()?, b.u32()?, b.u64()?, b.u64()?);
        let (model, values) = match model {
            0 => ("SIMPLE_PINHOLE", 3),
            1 => ("PINHOLE", 4),
            2 => ("SIMPLE_RADIAL", 4),
            3 => ("RADIAL", 5),
            4 => ("OPENCV", 8),
            _ => ("other", 0),
        };
        let p: Vec<f64> = (0..values).map(|_| b.f64()).collect::<Result<_, _>>()?;
        let side = |v: u64| u32::try_from(v).unwrap_or(0);
        out.push(Camera::from_model(id, model, side(width), side(height), &p).map_err(|why| b.bad(format!("camera {id}: {why}")))?);
    }
    b.end()?;
    Ok(out)
}

fn binary_images(dir: &Path) -> Result<Vec<Image>, ReconError> {
    let (mut b, n) = Binary::open(dir.join("images.bin"), 73, MAX_IMAGES)?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let id = b.u32()?;
        let q = Quat { w: b.f64()?, x: b.f64()?, y: b.f64()?, z: b.f64()? };
        let t = b.vec3()?;
        let camera = b.u32()?;
        let mut name = Vec::new();
        let limit = MAX_NAME as u64 + 1;
        (&mut b.reader).take(limit).read_until(0, &mut name).map_err(ReconError::io(&b.path))?;
        if name.pop() != Some(0) {
            return Err(b.bad(format!("image {id}: the name is too long or cut off")));
        }
        let name = String::from_utf8(name).map_err(|_| b.bad(format!("image {id}: the name is not UTF-8 text")))?;
        let observations = b.u64()?;
        b.skip(observations, 24)?;
        let pose = ColmapPose::checked(q, t).map_err(|why| b.bad(format!("image {id}: {why}")))?;
        out.push(Image { id, camera, pose, name });
    }
    b.end()?;
    Ok(out)
}

fn binary_points(dir: &Path) -> Result<Vec<Point>, ReconError> {
    let (mut b, n) = Binary::open(dir.join("points3D.bin"), 51, MAX_POINTS)?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let point = Point { id: b.u64()?, position: b.vec3()?, color: b.bytes()?, error: b.f64()? };
        let track = b.u64()?;
        b.skip(track, 8)?;
        out.push(point);
    }
    b.end()?;
    Ok(out)
}

/// The cameras by id, for work over many images.
pub fn cameras_by_id(data: &Dataset) -> HashMap<u32, &Camera> {
    data.cameras.iter().map(|c| (c.id, c)).collect()
}
