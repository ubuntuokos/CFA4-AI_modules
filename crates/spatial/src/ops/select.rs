//! Which detections to keep: filter, non-maximum suppression and merging.

use super::bounds;
use crate::invalid;
use cfa4_geom::Rect;
use cfa4_spatial_model::{Detection, FrameId, SpatialError};
use std::collections::{BTreeMap, BTreeSet};

/// Most detections of one image that overlap removal accepts; the work grows with the square.
pub const MAX_PER_FRAME: usize = 4_096;

/// Conditions a detection must meet. The default keeps everything.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    /// Keeps scores at or above this value.
    pub min_score: f32,
    /// Keeps only these classes.
    pub classes: Option<BTreeSet<u32>>,
    /// Keeps boxes of at least this area, in square units of the shape's own space.
    pub min_area: f64,
}

/// The positions of the detections that pass, in input order.
pub fn filter(detections: &[Detection], by: &Filter) -> Vec<usize> {
    let passes = |d: &Detection| {
        d.score >= by.min_score && by.classes.as_ref().is_none_or(|c| c.contains(&d.class_id)) && bounds(&d.geometry).is_some_and(|r| r.w * r.h >= by.min_area)
    };
    detections.iter().enumerate().filter(|(_, d)| passes(d)).map(|(i, _)| i).collect()
}

/// When two detections of one image count as the same object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Overlap {
    /// They are the same when their boxes' intersection over union is above this value (0…1).
    pub iou: f64,
    /// When false, detections of different classes can be the same object too.
    pub same_class_only: bool,
}

impl Default for Overlap {
    fn default() -> Self {
        Self { iou: 0.5, same_class_only: true }
    }
}

/// A detection and those that are the same object.
#[derive(Clone, Debug, PartialEq)]
pub struct Merged {
    /// Position of the highest scoring detection.
    pub leader: usize,
    /// Positions of all of them, the leader first, then by score.
    pub members: Vec<usize>,
    /// The box around all of them.
    pub bounds: Rect,
}

/// Non-maximum suppression: the positions of the detections to keep, in input order.
///
/// Only detections of the same image and the same coordinate frame are compared. The higher score
/// wins; with equal scores the lower id wins, so the order of the input does not matter.
pub fn nms(detections: &[Detection], same: &Overlap) -> Result<Vec<usize>, SpatialError> {
    let mut kept: Vec<usize> = groups(detections, same)?.into_iter().map(|g| g.leader).collect();
    kept.sort_unstable();
    Ok(kept)
}

/// Joins the detections of one object into one box, for objects cut by a tile edge. Overlap is
/// measured to the leader's own box, not to the growing one, so a chain of neighbours stays apart.
/// Ordered by the leader's position.
pub fn merge(detections: &[Detection], same: &Overlap) -> Result<Vec<Merged>, SpatialError> {
    let mut merged = groups(detections, same)?;
    merged.sort_unstable_by_key(|m| m.leader);
    Ok(merged)
}

struct Candidate {
    position: usize,
    rect: Rect,
    class: u32,
}

fn groups(detections: &[Detection], same: &Overlap) -> Result<Vec<Merged>, SpatialError> {
    if !(0.0..=1.0).contains(&same.iou) {
        return Err(invalid("iou", "is not between 0 and 1"));
    }
    let mut images: BTreeMap<(u64, FrameId), Vec<Candidate>> = BTreeMap::new();
    for (position, d) in detections.iter().enumerate() {
        let rect = bounds(&d.geometry).ok_or_else(|| invalid(format!("detections[{position}]"), "the shape has no area"))?;
        images.entry((d.frame.frame_index, d.geometry.frame())).or_default().push(Candidate { position, rect, class: d.class_id });
    }
    let mut out = Vec::new();
    for mut image in images.into_values() {
        if image.len() > MAX_PER_FRAME {
            return Err(invalid("detections", "one image has too many detections"));
        }
        let rank = |c: &Candidate| detections.get(c.position).map_or((0.0, 0), |d| (d.score, d.id));
        image.sort_by(|a, b| {
            let ((sa, ia), (sb, ib)) = (rank(a), rank(b));
            sb.total_cmp(&sa).then(ia.cmp(&ib)).then(a.position.cmp(&b.position))
        });
        while !image.is_empty() {
            let leader = image.remove(0);
            let mut found = Merged { leader: leader.position, members: vec![leader.position], bounds: leader.rect };
            image.retain(|c| {
                let joins = (!same.same_class_only || c.class == leader.class) && cfa4_objtrack::iou(&leader.rect, &c.rect) > same.iou;
                if joins {
                    found.members.push(c.position);
                    found.bounds = found.bounds.union(&c.rect);
                }
                !joins
            });
            out.push(found);
        }
    }
    Ok(out)
}
