//! Large images in overlapping tiles: the plan, and putting the results back.

use super::{Overlap, bounds, merge};
use crate::invalid;
use cfa4_geom::{Rect, Vec2};
use cfa4_spatial_model::{Detection, FrameId, FrameRef, Geometry, MAX_IMAGE_SIDE, SpatialError};
use std::collections::HashMap;

/// Most tiles of one image.
pub const MAX_TILES: usize = 16_384;

/// A part of the source image, in source pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tile {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Covers the image with tiles of one size, row by row. Neighbours share at least `overlap`
/// pixels. The last tile of a row or column moves inward instead of being cut, so every tile has
/// the full size unless the image itself is smaller.
pub fn plan(image: (u32, u32), tile: (u32, u32), overlap: (u32, u32)) -> Result<Vec<Tile>, SpatialError> {
    let columns = starts(image.0, tile.0, overlap.0)?;
    let rows = starts(image.1, tile.1, overlap.1)?;
    if columns.len().saturating_mul(rows.len()) > MAX_TILES {
        return Err(invalid("tile", "the image needs too many tiles"));
    }
    let (width, height) = (tile.0.min(image.0), tile.1.min(image.1));
    Ok(rows.iter().flat_map(|&y| columns.iter().map(move |&x| Tile { x, y, width, height })).collect())
}

fn starts(image: u32, tile: u32, overlap: u32) -> Result<Vec<u32>, SpatialError> {
    if image == 0 || image > MAX_IMAGE_SIDE {
        return Err(invalid("image", "size is empty or too large"));
    }
    let step = tile.checked_sub(overlap).filter(|s| *s > 0).ok_or_else(|| invalid("overlap", "must be smaller than the tile"))?;
    let last = image.saturating_sub(tile);
    if (last / step) as usize >= MAX_TILES {
        return Err(invalid("tile", "the image needs too many tiles"));
    }
    let mut out: Vec<u32> = (0..last).step_by(step as usize).collect();
    out.push(last);
    Ok(out)
}

/// What a detector found in one tile. The shapes are in pixels of the image the detector saw.
#[derive(Clone, Debug, PartialEq)]
pub struct TileResult {
    pub tile: Tile,
    /// Size of the image the detector saw: the tile, scaled to fill this size.
    pub input: (u32, u32),
    pub detections: Vec<Detection>,
}

/// Puts the tiles' detections back into the source image and joins an object found in several
/// tiles. The shapes come out in `space`, which must be the source pixel frame of the image.
///
/// Ids are given anew from 0, in the order of the input. A joined object keeps the best scoring
/// detection's data; if anything was joined, its shape is the box around all parts. A tile's mask
/// does not fit the whole image, so a detection with a mask is refused.
pub fn stitch(image: &FrameRef, space: FrameId, tiles: &[TileResult], same: &Overlap) -> Result<Vec<Detection>, SpatialError> {
    let mut all = Vec::new();
    for (t, result) in tiles.iter().enumerate() {
        let place = Placement::new(image, result).map_err(|why| invalid(format!("tiles[{t}]"), why))?;
        let base = all.len() as u64;
        let ids: HashMap<u64, u64> = result.detections.iter().zip(base..).map(|(d, new)| (d.id, new)).collect();
        for (i, d) in result.detections.iter().enumerate() {
            let refuse = |why| invalid(format!("tiles[{t}].detections[{i}]"), why);
            if d.mask.is_some() {
                return Err(refuse("a mask of a tile does not fit the image"));
            }
            let mut out = d.clone();
            out.id = base + i as u64;
            out.frame = *image;
            out.geometry = place.shape(&d.geometry, space).map_err(refuse)?;
            for k in &mut out.keypoints {
                k.position = place.point(k.position);
            }
            out.parent = d.parent.and_then(|p| ids.get(&p).copied());
            all.push(out);
        }
    }
    let merged = merge(&all, same)?;
    // a part whose own detection was joined into another one now belongs to that one
    let mut leader = HashMap::new();
    for m in &merged {
        for &i in &m.members {
            leader.insert(i as u64, m.leader as u64);
        }
    }
    let mut out = Vec::with_capacity(merged.len());
    for m in &merged {
        let Some(mut d) = all.get(m.leader).cloned() else { continue };
        if m.members.len() > 1 {
            d.geometry = Geometry::AxisBox { frame: space, rect: m.bounds };
        }
        d.parent = d.parent.and_then(|p| leader.get(&p).copied()).filter(|p| *p != d.id);
        out.push(d);
    }
    let renumber: HashMap<u64, u64> = out.iter().zip(0..).map(|(d, new)| (d.id, new)).collect();
    for d in &mut out {
        d.id = renumber.get(&d.id).copied().unwrap_or(d.id);
        d.parent = d.parent.and_then(|p| renumber.get(&p).copied());
    }
    Ok(out)
}

struct Placement {
    offset: Vec2,
    scale: Vec2,
}

impl Placement {
    fn new(image: &FrameRef, result: &TileResult) -> Result<Self, &'static str> {
        let t = result.tile;
        let fits = |start: u32, len: u32, whole: u32| len > 0 && start.checked_add(len).is_some_and(|end| end <= whole);
        if !fits(t.x, t.width, image.width) || !fits(t.y, t.height, image.height) {
            return Err("the tile is empty or outside the image");
        }
        if result.input.0 == 0 || result.input.1 == 0 {
            return Err("the detector's image is empty");
        }
        let scale = Vec2::new(f64::from(t.width) / f64::from(result.input.0), f64::from(t.height) / f64::from(result.input.1));
        Ok(Self { offset: Vec2::new(f64::from(t.x), f64::from(t.y)), scale })
    }

    fn point(&self, p: Vec2) -> Vec2 {
        Vec2::new(p.x * self.scale.x + self.offset.x, p.y * self.scale.y + self.offset.y)
    }

    fn shape(&self, shape: &Geometry, frame: FrameId) -> Result<Geometry, &'static str> {
        let moved = match shape {
            Geometry::AxisBox { rect, .. } => {
                let start = self.point(Vec2::new(rect.x, rect.y));
                Geometry::AxisBox { frame, rect: Rect::new(start.x, start.y, rect.w * self.scale.x, rect.h * self.scale.y) }
            }
            Geometry::OrientedBox { center, width, height, angle_deg, .. } => {
                let s = self.scale;
                if (s.x - s.y).abs() > 1e-6 * s.x.max(s.y) {
                    return Err("a turned box can't be stretched unevenly");
                }
                Geometry::OrientedBox { frame, center: self.point(*center), width: width * s.x, height: height * s.y, angle_deg: *angle_deg }
            }
            Geometry::Polygon { points, .. } => Geometry::Polygon { frame, points: points.iter().map(|p| self.point(*p)).collect() },
        };
        if bounds(&moved).is_some() { Ok(moved) } else { Err("the shape has no area") }
    }
}
