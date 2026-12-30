//! Takes the lens distortion out of an image, so an engine that knows only the pinhole camera can
//! use it.

use crate::ReconError;
use crate::colmap::Camera;

/// Most pixels of one image.
pub const MAX_PIXELS: u64 = 1 << 28;
/// How much the picture may be enlarged to hide the empty border.
const MAX_ZOOM: f64 = 4.0;
/// Steps along each side when the lens is examined.
const GRID: u32 = 64;

/// 8-bit samples, rows from the top, no padding.
#[derive(Clone, Copy, Debug)]
pub struct Raster<'a> {
    pub width: u32,
    pub height: u32,
    pub channels: usize,
    pub data: &'a [u8],
}

impl Raster<'_> {
    pub(crate) fn check(&self) -> Result<(), ReconError> {
        let pixels = u64::from(self.width) * u64::from(self.height);
        if pixels == 0 || pixels > MAX_PIXELS || !(1..=4).contains(&self.channels) {
            return Err(ReconError::invalid("image", "the image is empty or too large"));
        }
        if usize::try_from(pixels).ok().and_then(|p| p.checked_mul(self.channels)) == Some(self.data.len()) {
            Ok(())
        } else {
            Err(ReconError::invalid("image", "the image data does not fit its size"))
        }
    }

    fn sample(&self, x: i64, y: i64, channel: usize) -> f64 {
        let x = x.clamp(0, i64::from(self.width) - 1) as usize;
        let y = y.clamp(0, i64::from(self.height) - 1) as usize;
        self.data.get((y * self.width as usize + x) * self.channels + channel).copied().map_or(0.0, f64::from)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sampling {
    /// For pictures.
    Bilinear,
    /// For masks: no new values appear.
    Nearest,
}

/// The way from the straight image back to the photographed one.
#[derive(Clone, Copy, Debug)]
pub struct Undistort {
    source: Camera,
    target: Camera,
}

impl Undistort {
    /// The straight camera has the same size and centre. Its focal length grows just enough that
    /// no pixel falls outside the photograph, so no black border is trained on.
    pub fn new(source: &Camera) -> Result<Self, ReconError> {
        let refuse = |why| ReconError::invalid(format!("camera {}", source.id), why);
        source.check().map_err(refuse)?;
        let at = |zoom: f64| Self { source: *source, target: Camera { fx: source.fx * zoom, fy: source.fy * zoom, distortion: [0.0; 4], ..*source } };
        if source.distortion == [0.0; 4] {
            return Ok(at(1.0));
        }
        let (mut low, mut high) = (1.0, MAX_ZOOM);
        if at(low).covered() {
            high = low;
        } else if !at(high).covered() {
            return Err(refuse("the lens distortion is too strong to remove"));
        }
        while high - low > 1e-6 {
            let mid = 0.5 * (low + high);
            if at(mid).covered() { high = mid } else { low = mid }
        }
        let found = at(high);
        if found.one_to_one() { Ok(found) } else { Err(refuse("the lens distortion folds the image over itself")) }
    }

    /// The camera of the undistorted image.
    pub fn camera(&self) -> &Camera {
        &self.target
    }

    /// Where a position of the undistorted image lies in the photograph.
    pub fn source_position(&self, x: f64, y: f64) -> (f64, f64) {
        let (s, t) = (&self.source, &self.target);
        let [k1, k2, p1, p2] = s.distortion;
        let (u, v) = ((x - t.cx) / t.fx, (y - t.cy) / t.fy);
        let r2 = u * u + v * v;
        let radial = 1.0 + r2 * (k1 + r2 * k2);
        let du = u * radial + 2.0 * p1 * u * v + p2 * (r2 + 2.0 * u * u);
        let dv = v * radial + 2.0 * p2 * u * v + p1 * (r2 + 2.0 * v * v);
        (s.fx * du + s.cx, s.fy * dv + s.cy)
    }

    fn edge(&self) -> impl Iterator<Item = (f64, f64)> {
        let (w, h) = (f64::from(self.target.width), f64::from(self.target.height));
        (0..=GRID).flat_map(move |i| {
            let a = f64::from(i) / f64::from(GRID);
            [(a * w, 0.0), (a * w, h), (0.0, a * h), (w, a * h)]
        })
    }

    fn covered(&self) -> bool {
        let (w, h) = (f64::from(self.source.width), f64::from(self.source.height));
        // a rounding error's worth of room; sampling repeats the edge pixel there
        let room = 1e-6 * w.max(h);
        self.edge().all(|(x, y)| {
            let (sx, sy) = self.source_position(x, y);
            sx >= -room && sx <= w + room && sy >= -room && sy <= h + room
        })
    }

    /// The mapping keeps its orientation everywhere in the image.
    fn one_to_one(&self) -> bool {
        let (w, h) = (f64::from(self.target.width) / f64::from(GRID), f64::from(self.target.height) / f64::from(GRID));
        (0..GRID).all(|j| {
            (0..GRID).all(|i| {
                let (x, y) = (f64::from(i) * w, f64::from(j) * h);
                let (o, a, b) = (self.source_position(x, y), self.source_position(x + w, y), self.source_position(x, y + h));
                (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0) > 0.0
            })
        })
    }

    /// Returns the undistorted samples, in the layout of `image`.
    pub fn apply(&self, image: &Raster<'_>, sampling: Sampling) -> Result<Vec<u8>, ReconError> {
        image.check()?;
        if (image.width, image.height) != (self.source.width, self.source.height) {
            return Err(ReconError::invalid("image", "the image size differs from its camera"));
        }
        if self.source.distortion == [0.0; 4] {
            return Ok(image.data.to_vec());
        }
        let mut out = Vec::with_capacity(image.data.len());
        for y in 0..image.height {
            for x in 0..image.width {
                let (sx, sy) = self.source_position(f64::from(x) + 0.5, f64::from(y) + 0.5);
                if sampling == Sampling::Nearest {
                    out.extend((0..image.channels).map(|c| image.sample(sx.floor() as i64, sy.floor() as i64, c) as u8));
                    continue;
                }
                let (sx, sy) = (sx - 0.5, sy - 0.5);
                let (x0, y0) = (sx.floor(), sy.floor());
                let (ax, ay) = (sx - x0, sy - y0);
                let (x0, y0) = (x0 as i64, y0 as i64);
                out.extend((0..image.channels).map(|c| {
                    let top = image.sample(x0, y0, c) * (1.0 - ax) + image.sample(x0 + 1, y0, c) * ax;
                    let bottom = image.sample(x0, y0 + 1, c) * (1.0 - ax) + image.sample(x0 + 1, y0 + 1, c) * ax;
                    (top * (1.0 - ay) + bottom * ay).round() as u8
                }));
            }
        }
        Ok(out)
    }
}
