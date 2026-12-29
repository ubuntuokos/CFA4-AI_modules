//! Image shapes as boxes.

use cfa4_geom::{Rect, Vec2};
use cfa4_spatial_model::Geometry;

/// The upright box around a shape. `None` when the shape is empty or not finite.
pub fn bounds(shape: &Geometry) -> Option<Rect> {
    let rect = match shape {
        Geometry::AxisBox { rect, .. } => *rect,
        Geometry::OrientedBox { center, width, height, angle_deg, .. } => {
            let (sin, cos) = angle_deg.to_radians().sin_cos();
            let w = width * cos.abs() + height * sin.abs();
            let h = width * sin.abs() + height * cos.abs();
            Rect::new(center.x - w / 2.0, center.y - h / 2.0, w, h)
        }
        Geometry::Polygon { points, .. } => around(points)?,
    };
    cfa4_objtrack::is_valid_box(&rect).then_some(rect)
}

fn around(points: &[Vec2]) -> Option<Rect> {
    let first = points.first()?;
    let (mut lo, mut hi) = (*first, *first);
    for p in points {
        lo = Vec2::new(lo.x.min(p.x), lo.y.min(p.y));
        hi = Vec2::new(hi.x.max(p.x), hi.y.max(p.y));
    }
    Some(Rect::new(lo.x, lo.y, hi.x - lo.x, hi.y - lo.y))
}
