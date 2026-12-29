//! Camera poses and the turn between COLMAP's axes and CFA4's.
//!
//! COLMAP: a camera looks along +Z with Y down, and the pose maps world to camera. CFA4: the world
//! is right-handed with Y up, a camera looks along −Z, and the pose places the camera in the world.
//! Both the world and the camera are turned by 180° around X, (x, y, z) → (x, −y, −z). COLMAP does
//! not know where up is, so the result is "Y up" only as far as the dataset's own Y points down.

use crate::ReconError;
use cfa4_spatial_model::{MAX_COORDINATE, Vec3};
use serde::{Deserialize, Serialize};

/// A unit rotation quaternion, `w` first.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Quat {
    pub w: f64,
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Quat {
    pub const IDENTITY: Self = Self { w: 1.0, x: 0.0, y: 0.0, z: 0.0 };

    /// Scales to length 1; `None` when the length is zero or not finite.
    pub fn normalized(self) -> Option<Self> {
        let n = self.w.hypot(self.x).hypot(self.y).hypot(self.z);
        // a rotation already of length 1 stays bit for bit the same
        if (n - 1.0).abs() <= 4.0 * f64::EPSILON {
            return Some(self);
        }
        (n.is_finite() && n > 1e-9).then(|| Self { w: self.w / n, x: self.x / n, y: self.y / n, z: self.z / n })
    }

    pub fn conjugate(self) -> Self {
        Self { w: self.w, x: -self.x, y: -self.y, z: -self.z }
    }

    pub fn rotate(self, v: Vec3) -> Vec3 {
        // v + 2w(q×v) + 2q×(q×v)
        let q = Vec3::new(self.x, self.y, self.z);
        let t = cross(q, v);
        let t = Vec3::new(2.0 * t.x, 2.0 * t.y, 2.0 * t.z);
        let u = cross(q, t);
        Vec3::new(v.x + self.w * t.x + u.x, v.y + self.w * t.y + u.y, v.z + self.w * t.z + u.z)
    }
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x)
}

/// COLMAP's world-to-camera pose.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColmapPose {
    pub rotation: Quat,
    pub translation: Vec3,
}

/// A camera placed in the CFA4 world.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldPose {
    pub position: Vec3,
    /// Turns camera axes (−Z forward, Y up) into world axes.
    pub rotation: Quat,
}

impl ColmapPose {
    pub(crate) fn checked(rotation: Quat, translation: Vec3) -> Result<Self, &'static str> {
        let rotation = rotation.normalized().ok_or("the rotation is not a quaternion")?;
        in_range(translation)?;
        Ok(Self { rotation, translation })
    }

    pub fn to_world(self) -> WorldPose {
        let c = self.rotation.conjugate().rotate(self.translation);
        let Quat { w, x, y, z } = self.rotation;
        WorldPose { position: Vec3::new(-c.x, c.y, c.z), rotation: Quat { w, x: -x, y, z } }
    }
}

impl WorldPose {
    /// Refuses a zero rotation and a position that is not finite or is out of range.
    pub fn to_colmap(self) -> Result<ColmapPose, ReconError> {
        let refuse = |why| ReconError::invalid("camera pose", why);
        in_range(self.position).map_err(refuse)?;
        let Quat { w, x, y, z } = self.rotation.normalized().ok_or_else(|| refuse("the rotation is not a quaternion"))?;
        let rotation = Quat { w, x: -x, y, z };
        let t = rotation.rotate(Vec3::new(-self.position.x, self.position.y, self.position.z));
        ColmapPose::checked(rotation, t).map_err(refuse)
    }
}

/// Turns a point or a direction between the two worlds; the turn is its own inverse.
pub fn turn(v: Vec3) -> Vec3 {
    Vec3::new(v.x, -v.y, -v.z)
}

pub(crate) fn in_range(v: Vec3) -> Result<(), &'static str> {
    if [v.x, v.y, v.z].iter().all(|c| c.is_finite() && c.abs() <= MAX_COORDINATE) { Ok(()) } else { Err("a coordinate is not finite or is out of range") }
}
