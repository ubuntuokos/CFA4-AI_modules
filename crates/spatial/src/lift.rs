//! From a box in the picture and its distance to a position in space.

use crate::depth::DistanceMap;
use crate::motion::CameraView;
use crate::path::in_range;
use crate::{Anchor, invalid};
use cfa4_geom::{Rect, Vec2};
use cfa4_spatial_model::{SampleSource, SpatialError, SpatialSample, Vec3};
use cfa4_time::Tick;

/// Where the object in a box is, in the space of the camera's position. The camera's position
/// must be in the same unit as the distances ([`DistanceMap::unit`]).
///
/// `noise` is the error of the marked point in pixels. `None` when the map has no distance for the box.
pub fn lift(map: &DistanceMap, view: &CameraView, time: Tick, rect: &Rect, anchor: Anchor, noise: f64) -> Result<Option<SpatialSample>, SpatialError> {
    if !view.is_usable() {
        return Err(invalid("view", "is not a rotation, or a number is not finite or out of range"));
    }
    if !(in_range(noise) && noise >= 0.0) {
        return Err(invalid("noise", "is negative or not finite"));
    }
    let Some(depth) = map.of_box(rect) else { return Ok(None) };
    let p = anchor.of(rect);
    let z = depth.value;
    let to = view.ray(p, z);
    let position = Vec3::new(view.position.x + to.x, view.position.y + to.y, view.position.z + to.z);
    // how the position moves with the distance, and with one pixel to the right and down
    let along = view.ray(p, 1.0);
    let right = sub(view.ray(Vec2::new(p.x + 1.0, p.y), z), to);
    let down = sub(view.ray(Vec2::new(p.x, p.y + 1.0), z), to);
    let terms = [(along, depth.spread), (right, noise), (down, noise)];
    let cov = |a: fn(Vec3) -> f64, b: fn(Vec3) -> f64| terms.iter().map(|(j, s)| s * s * a(*j) * b(*j)).sum::<f64>();
    let (x, y, zz): (fn(Vec3) -> f64, fn(Vec3) -> f64, fn(Vec3) -> f64) = (|v| v.x, |v| v.y, |v| v.z);
    let covariance = [cov(x, x), cov(x, y), cov(x, zz), cov(y, y), cov(y, zz), cov(zz, zz)];
    if ![position.x, position.y, position.z].into_iter().all(in_range) || !covariance.iter().all(|c| c.is_finite()) {
        return Ok(None);
    }
    Ok(Some(SpatialSample { time, position, covariance, source: SampleSource::DepthLift }))
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.x - b.x, a.y - b.y, a.z - b.z)
}
