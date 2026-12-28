//! Coordinate frames, positions in time and image geometry.

use crate::check::{Check, coordinate, count, time};
use crate::{MAX_IMAGE_SIDE, MAX_POLYGON_POINTS};
use cfa4_geom::{Rect, Vec2};
use cfa4_time::Tick;
use serde::{Deserialize, Serialize};

/// A 3D point or vector. World space is right-handed, Y up; a camera looks along −Z.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }
    pub fn length(self) -> f64 {
        self.x.hypot(self.y).hypot(self.z)
    }
    pub(crate) fn check(&self) -> Check {
        coordinate(self.x)?;
        coordinate(self.y)?;
        coordinate(self.z)
    }
}

/// Id of a [`CoordinateFrame`] within its document.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FrameId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FrameKind {
    /// Pixels of the source image, origin at the top left, Y down.
    SourcePixel,
    /// The source image scaled to 0…1 on both axes, origin at the top left, Y down.
    NormalizedImage,
    /// A camera: origin at the optical centre, looking along −Z, Y up.
    Camera,
    /// The world: right-handed, Y up.
    World,
}

impl FrameKind {
    /// True for the two 2D image spaces.
    pub fn is_image(self) -> bool {
        matches!(self, Self::SourcePixel | Self::NormalizedImage)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Unit {
    Pixel,
    /// Real metres: only after calibration or with a known distance in the scene.
    Meter,
    /// No known scale. Never shown as metres.
    Unscaled,
}

/// A named space that coordinates belong to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoordinateFrame {
    pub id: FrameId,
    pub kind: FrameKind,
    pub unit: Unit,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<FrameId>,
}

impl CoordinateFrame {
    pub(crate) fn check(&self) -> Check {
        let ok = match self.kind {
            FrameKind::SourcePixel => self.unit == Unit::Pixel,
            FrameKind::NormalizedImage => self.unit == Unit::Unscaled,
            FrameKind::Camera | FrameKind::World => self.unit != Unit::Pixel,
        };
        if ok { Ok(()) } else { Err("the unit does not fit the kind of coordinate frame") }
    }
}

/// One image of the stream. The frame number and the time are both kept: neither replaces the
/// other, and with a variable frame rate the time decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameRef {
    pub frame_index: u64,
    pub time: Tick,
    pub width: u32,
    pub height: u32,
}

impl FrameRef {
    pub(crate) fn check(&self) -> Check {
        time(self.time)?;
        let side = 1..=MAX_IMAGE_SIDE;
        if side.contains(&self.width) && side.contains(&self.height) { Ok(()) } else { Err("image size is empty or too large") }
    }
}

/// A shape in an image space. It may reach past the image edge (an object leaving the picture).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Geometry {
    AxisBox {
        frame: FrameId,
        rect: Rect,
    },
    /// `angle_deg` turns the box clockwise on screen around its centre.
    OrientedBox {
        frame: FrameId,
        center: Vec2,
        width: f64,
        height: f64,
        angle_deg: f64,
    },
    Polygon {
        frame: FrameId,
        points: Vec<Vec2>,
    },
}

impl Geometry {
    pub fn frame(&self) -> FrameId {
        match self {
            Self::AxisBox { frame, .. } | Self::OrientedBox { frame, .. } | Self::Polygon { frame, .. } => *frame,
        }
    }

    pub(crate) fn check(&self) -> Check {
        match self {
            Self::AxisBox { rect, .. } => {
                point(Vec2::new(rect.x, rect.y))?;
                size(rect.w, rect.h)
            }
            Self::OrientedBox { center, width, height, angle_deg, .. } => {
                point(*center)?;
                size(*width, *height)?;
                coordinate(*angle_deg)
            }
            Self::Polygon { points, .. } => {
                if points.len() < 3 {
                    return Err("a polygon needs at least 3 points");
                }
                count(points.len(), MAX_POLYGON_POINTS)?;
                points.iter().try_for_each(|p| point(*p))
            }
        }
    }
}

pub(crate) fn point(p: Vec2) -> Check {
    coordinate(p.x)?;
    coordinate(p.y)
}

fn size(w: f64, h: f64) -> Check {
    coordinate(w)?;
    coordinate(h)?;
    if w > 0.0 && h > 0.0 { Ok(()) } else { Err("a box needs a positive width and height") }
}
