//! Depth maps: the input of a depth model, and what its answer says about distance.
//!
//! The model runs elsewhere (the ONNX worker). Which size, mean and deviation it needs and what its
//! numbers mean come from its registry entry, so nothing here is tied to one model.

use crate::invalid;
use crate::path::in_range;
use cfa4_geom::{Rect, Vec2};
use cfa4_spatial_model::{MAX_IMAGE_SIDE, SpatialError, Unit};

/// Most values of one input or depth map.
pub const MAX_VALUES: usize = 16 * 1024 * 1024;

/// How an RGB picture becomes the model's input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DepthInput {
    /// The shorter side of the input before rounding.
    pub side: u32,
    /// Both sides are a multiple of this.
    pub multiple: u32,
    /// Per channel, on values in 0…1.
    pub mean: [f32; 3],
    pub deviation: [f32; 3],
}

impl DepthInput {
    /// The model's input size for a picture: the shape is kept as far as the multiple allows.
    pub fn size(&self, width: u32, height: u32) -> Result<(u32, u32), SpatialError> {
        let sides = 1..=MAX_IMAGE_SIDE;
        if !sides.contains(&width) || !sides.contains(&height) {
            return Err(invalid("image", "is empty or too large"));
        }
        if !sides.contains(&self.side) || !sides.contains(&self.multiple) {
            return Err(invalid("input", "the side or the multiple is zero or too large"));
        }
        let shorter = f64::from(width.min(height));
        let round = |len: u32| {
            let scaled = f64::from(len) * f64::from(self.side) / shorter;
            let steps = (scaled / f64::from(self.multiple)).round().max(1.0);
            // bounded below, so the cast cannot wrap
            (steps * f64::from(self.multiple)).min(f64::from(MAX_IMAGE_SIDE)) as u32
        };
        let size = (round(width), round(height));
        if (size.0 as usize).saturating_mul(size.1 as usize).saturating_mul(3) > MAX_VALUES {
            return Err(invalid("input", "the input would be too large"));
        }
        Ok(size)
    }

    /// The input as channels × height × width, from interleaved 8 bit RGB rows.
    pub fn tensor(&self, rgb: &[u8], width: u32, height: u32) -> Result<(Vec<f32>, u32, u32), SpatialError> {
        let (w, h) = self.size(width, height)?;
        if (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(3)) != Some(rgb.len()) {
            return Err(invalid("image", "the bytes do not fill the picture"));
        }
        if !self.mean.iter().all(|m| m.is_finite()) || !self.deviation.iter().all(|d| d.is_finite() && *d > 0.0) {
            return Err(invalid("input", "the mean or the deviation is not usable"));
        }
        let columns = weights(width, w);
        let rows = weights(height, h);
        let stride = width as usize * 3;
        let plane = w as usize * h as usize;
        let mut out = vec![0.0f32; plane * 3];
        for (y, (top, down)) in rows.iter().enumerate() {
            for (x, (left, across)) in columns.iter().enumerate() {
                let mut sum = [0.0f32; 3];
                for (j, wy) in down.iter().enumerate() {
                    for (i, wx) in across.iter().enumerate() {
                        let at = (top + j) * stride + (left + i) * 3;
                        if let Some(pixel) = rgb.get(at..at + 3) {
                            for (s, v) in sum.iter_mut().zip(pixel) {
                                *s += wx * wy * f32::from(*v);
                            }
                        }
                    }
                }
                for (c, ((s, mean), deviation)) in sum.iter().zip(self.mean).zip(self.deviation).enumerate() {
                    if let Some(v) = out.get_mut(c * plane + y * w as usize + x) {
                        *v = (s / 255.0 - mean) / deviation;
                    }
                }
            }
        }
        Ok((out, w, h))
    }
}

/// For each output pixel the first source pixel and the weights of a triangle filter, wide enough
/// that shrinking does not skip pixels.
fn weights(from: u32, to: u32) -> Vec<(usize, Vec<f32>)> {
    let scale = f64::from(from) / f64::from(to);
    let radius = scale.max(1.0);
    let last = from.saturating_sub(1);
    (0..to)
        .map(|i| {
            let centre = (f64::from(i) + 0.5) * scale - 0.5;
            let first = (centre - radius).ceil().max(0.0) as u32;
            let end = ((centre + radius).floor().max(0.0) as u32).min(last);
            let first = first.min(end);
            let mut w: Vec<f32> = (first..=end).map(|p| (1.0 - (f64::from(p) - centre).abs() / radius).max(0.0) as f32).collect();
            let total: f32 = w.iter().sum();
            if total > 0.0 {
                w.iter_mut().for_each(|v| *v /= total);
            } else {
                w.iter_mut().for_each(|v| *v = 1.0);
                w.truncate(1);
            }
            (first as usize, w)
        })
        .collect()
}

/// What the numbers of a depth model mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DepthKind {
    /// Larger is nearer; the inverse distance is known only up to a factor and an offset.
    Inverse,
    /// The distance up to one unknown factor.
    Scaled,
    /// Metres.
    Meters,
}

/// A depth map over the whole picture, usually smaller than the picture.
#[derive(Clone, Debug, PartialEq)]
pub struct DepthMap {
    width: u32,
    height: u32,
    image: (u32, u32),
    kind: DepthKind,
    values: Vec<f32>,
}

/// A distance in metres that is known at one point of the picture, in source pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KnownDistance {
    pub at: Vec2,
    pub meters: f64,
}

/// The middle value of a region and how much the values scatter around it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Depth {
    pub value: f64,
    pub spread: f64,
}

/// Distances in one unit, made from a depth map.
#[derive(Clone, Debug, PartialEq)]
pub struct DistanceMap {
    map: DepthMap,
    /// Metres, or unscaled when no real size is known. Never shown as metres then.
    pub unit: Unit,
}

impl DepthMap {
    /// `image` is the size of the source picture the map covers.
    pub fn new(width: u32, height: u32, image: (u32, u32), kind: DepthKind, values: Vec<f32>) -> Result<Self, SpatialError> {
        let sides = 1..=MAX_IMAGE_SIDE;
        if ![width, height, image.0, image.1].iter().all(|s| sides.contains(s)) {
            return Err(invalid("depth", "a size is zero or too large"));
        }
        if (width as usize).checked_mul(height as usize) != Some(values.len()) || values.len() > MAX_VALUES {
            return Err(invalid("depth", "the values do not fill the map"));
        }
        if !values.iter().all(|v| v.is_finite()) {
            return Err(invalid("depth", "a value is not finite"));
        }
        Ok(Self { width, height, image, kind, values })
    }

    pub fn kind(&self) -> DepthKind {
        self.kind
    }

    pub fn image(&self) -> (u32, u32) {
        self.image
    }

    /// The depth of what a box shows: the median of its middle half, where the background is rarer
    /// than at the edges. `None` when the box is outside the picture or has no usable value.
    pub fn of_box(&self, rect: &Rect) -> Option<Depth> {
        let inner = Rect { x: rect.x + rect.w / 4.0, y: rect.y + rect.h / 4.0, w: rect.w / 2.0, h: rect.h / 2.0 };
        if ![inner.x, inner.y, inner.w, inner.h].into_iter().all(in_range) || inner.w <= 0.0 || inner.h <= 0.0 {
            return None;
        }
        let span = |start: f64, len: f64, image: u32, size: u32| {
            let scale = f64::from(size) / f64::from(image);
            let from = (start * scale).floor().max(0.0);
            let to = ((start + len) * scale).ceil().min(f64::from(size));
            (from < to).then_some(from as usize..to as usize)
        };
        let columns = span(inner.x, inner.w, self.image.0, self.width)?;
        let rows = span(inner.y, inner.h, self.image.1, self.height)?;
        let mut seen: Vec<f64> = Vec::new();
        for y in rows {
            let row = y * self.width as usize;
            if let Some(values) = self.values.get(row + columns.start..row + columns.end) {
                // an inverse depth of zero is infinitely far and still a value; a distance must be positive
                seen.extend(values.iter().map(|v| f64::from(*v)).filter(|v| self.kind == DepthKind::Inverse || *v > 0.0));
            }
        }
        let value = median(&mut seen)?;
        seen.iter_mut().for_each(|v| *v = (*v - value).abs());
        // the median of the deviations, scaled to one standard deviation of a normal distribution
        let spread = median(&mut seen)? * 1.4826;
        Some(Depth { value, spread })
    }

    /// Whether the first box is in front of the second. `None` when they are not clearly apart.
    pub fn in_front(&self, a: &Rect, b: &Rect) -> Option<bool> {
        let (a, b) = (self.of_box(a)?, self.of_box(b)?);
        let apart = (a.value - b.value).abs() > 2.0 * a.spread.hypot(b.spread);
        apart.then_some(if self.kind == DepthKind::Inverse { a.value > b.value } else { a.value < b.value })
    }

    fn at(&self, p: Vec2) -> Option<f64> {
        let x = p.x * f64::from(self.width) / f64::from(self.image.0);
        let y = p.y * f64::from(self.height) / f64::from(self.image.1);
        if !(x >= 0.0 && y >= 0.0 && x < f64::from(self.width) && y < f64::from(self.height)) {
            return None;
        }
        self.values.get(y as usize * self.width as usize + x as usize).map(|v| f64::from(*v))
    }

    /// The map as distances.
    ///
    /// - `Meters` needs nothing.
    /// - `Scaled` without a known distance stays unscaled; with one it is in metres.
    /// - `Inverse` needs two known distances at different depths. With fewer it only orders
    ///   objects ([`DepthMap::in_front`]) and the answer is `None`.
    pub fn distances(&self, known: &[KnownDistance]) -> Result<Option<DistanceMap>, SpatialError> {
        let mut points = Vec::with_capacity(known.len());
        for (i, k) in known.iter().enumerate() {
            let value = self.at(k.at).filter(|_| in_range(k.meters) && k.meters > 0.0);
            points.push((value.ok_or_else(|| invalid(format!("known[{i}]"), "is outside the picture or not a positive distance"))?, k.meters));
        }
        let done = |unit, values: Vec<f32>| {
            // a factor can overflow; such a pixel has no distance
            let values = values.into_iter().map(|v| if v.is_finite() { v } else { 0.0 }).collect();
            let map = DepthMap { values, kind: if unit == Unit::Meter { DepthKind::Meters } else { DepthKind::Scaled }, ..self.clone() };
            Ok(Some(DistanceMap { map, unit }))
        };
        match (self.kind, points.as_slice()) {
            (DepthKind::Meters, _) => done(Unit::Meter, self.values.clone()),
            (DepthKind::Scaled, []) => done(Unit::Unscaled, self.values.clone()),
            (DepthKind::Scaled, points) => {
                let mut factors: Vec<f64> = points.iter().filter(|p| p.0 > 0.0).map(|p| p.1 / p.0).collect();
                let factor = median(&mut factors).ok_or_else(|| invalid("known", "no point has a usable depth"))?;
                done(Unit::Meter, self.values.iter().map(|v| (f64::from(*v) * factor) as f32).collect())
            }
            (DepthKind::Inverse, [] | [_]) => Ok(None),
            (DepthKind::Inverse, points) => {
                // least squares of 1 / distance = gain * value + offset
                let n = points.len() as f64;
                let mean_v = points.iter().map(|p| p.0).sum::<f64>() / n;
                let mean_i = points.iter().map(|p| 1.0 / p.1).sum::<f64>() / n;
                let spread: f64 = points.iter().map(|p| (p.0 - mean_v).powi(2)).sum();
                let gain = points.iter().map(|p| (p.0 - mean_v) * (1.0 / p.1 - mean_i)).sum::<f64>() / spread;
                if !(gain.is_finite() && gain > 0.0) {
                    return Err(invalid("known", "the points do not get nearer as the depth says"));
                }
                let offset = mean_i - gain * mean_v;
                // behind the horizon of the fit there is no distance: 0 is left out of every box
                let distance = |v: f32| {
                    let inverse = gain * f64::from(v) + offset;
                    if inverse > 1.0 / cfa4_spatial_model::MAX_COORDINATE { (1.0 / inverse) as f32 } else { 0.0 }
                };
                done(Unit::Meter, self.values.iter().map(|v| distance(*v)).collect())
            }
        }
    }
}

impl DistanceMap {
    /// The distance of what a box shows, along the camera's viewing direction.
    pub fn of_box(&self, rect: &Rect) -> Option<Depth> {
        self.map.of_box(rect)
    }
}

/// The middle value; the values are reordered.
fn median(values: &mut [f64]) -> Option<f64> {
    values.sort_unstable_by(f64::total_cmp);
    let n = values.len();
    let upper = *values.get(n / 2)?;
    if n % 2 == 1 { Some(upper) } else { values.get(n / 2 - 1).map(|lower| (lower + upper) / 2.0) }
}
