//! How well detections match a reference: precision, recall, F1, mAP and the confusion matrix.
//!
//! The average precision follows the COCO definition (boxes, all sizes, 101 recall points), so a
//! number is comparable with published ones that use the same definition.

use super::bounds;
use crate::invalid;
use cfa4_geom::Rect;
use cfa4_objtrack::{iou, is_valid_box};
use cfa4_spatial_model::{Detection, MAX_ITEMS, SpatialError};
use std::collections::{BTreeMap, BTreeSet};

/// Most predictions of one class in one image that count towards the average precision.
pub const MAX_PREDICTIONS: usize = 100;
/// Most boxes of one image, in the reference or predicted.
pub const MAX_PER_IMAGE: usize = 4_096;
const RECALL_STEPS: u32 = 100;

/// A box of the reference.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Truth {
    pub image: u64,
    pub class_id: u32,
    pub rect: Rect,
    /// Marks a group that is not outlined one by one: a prediction on it is neither right nor wrong.
    pub crowd: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prediction {
    pub image: u64,
    pub class_id: u32,
    pub rect: Rect,
    pub score: f32,
}

/// The detections as predictions; the image is the frame number. A shape without area is refused.
pub fn predictions(detections: &[Detection]) -> Result<Vec<Prediction>, SpatialError> {
    let one = |(i, d): (usize, &Detection)| {
        let rect = bounds(&d.geometry).ok_or_else(|| invalid(format!("detections[{i}]"), "the shape has no area"))?;
        Ok(Prediction { image: d.frame.frame_index, class_id: d.class_id, rect, score: d.score })
    };
    detections.iter().enumerate().map(one).collect()
}

/// Average precision of one class. `None` when the reference has no box of the class.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClassPrecision {
    /// Mean over the overlaps 0.50, 0.55, … 0.95.
    pub ap: Option<f64>,
    /// At overlap 0.50.
    pub ap50: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AveragePrecision {
    pub classes: BTreeMap<u32, ClassPrecision>,
    /// Mean over the classes the reference has; `None` when it has none.
    pub map: Option<f64>,
    pub map50: Option<f64>,
}

/// COCO average precision over all images.
pub fn average_precision(truth: &[Truth], predicted: &[Prediction]) -> Result<AveragePrecision, SpatialError> {
    check(truth, predicted)?;
    let mut classes = BTreeMap::new();
    for class in truth.iter().map(|t| t.class_id).chain(predicted.iter().map(|p| p.class_id)).collect::<BTreeSet<_>>() {
        let images = by_image(truth, predicted, |c| c == class);
        let mut at = Vec::with_capacity(10);
        for step in 0..10 {
            at.push(class_ap(&images, 0.5 + 0.05 * f64::from(step)));
        }
        classes.insert(class, ClassPrecision { ap: mean(at.iter().copied()), ap50: at.first().copied().flatten() });
    }
    let map = mean(classes.values().map(|c| c.ap));
    let map50 = mean(classes.values().map(|c| c.ap50));
    Ok(AveragePrecision { classes, map, map50 })
}

/// Mean of the known values.
fn mean(values: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    let (sum, n) = values.flatten().fold((0.0, 0u32), |(s, n), v| (s + v, n + 1));
    (n > 0).then(|| sum / f64::from(n))
}

#[derive(Default)]
struct Image<'a> {
    truth: Vec<&'a Truth>,
    /// Best score first.
    predicted: Vec<&'a Prediction>,
}

fn by_image<'a>(truth: &'a [Truth], predicted: &'a [Prediction], class: impl Fn(u32) -> bool) -> BTreeMap<u64, Image<'a>> {
    let mut images: BTreeMap<u64, Image<'_>> = BTreeMap::new();
    for t in truth.iter().filter(|t| class(t.class_id)) {
        images.entry(t.image).or_default().truth.push(t);
    }
    for p in predicted.iter().filter(|p| class(p.class_id)) {
        images.entry(p.image).or_default().predicted.push(p);
    }
    for i in images.values_mut() {
        // crowds last: a prediction goes to a single object if it can; both sorts are stable
        i.truth.sort_by_key(|t| t.crowd);
        i.predicted.sort_by(|a, b| b.score.total_cmp(&a.score));
    }
    images
}

fn class_ap(images: &BTreeMap<u64, Image<'_>>, overlap: f64) -> Option<f64> {
    let mut wanted = 0u32;
    let mut hits: Vec<(f32, bool)> = Vec::new();
    for image in images.values() {
        wanted += image.truth.iter().map(|t| u32::from(!t.crowd)).sum::<u32>();
        let best = image.predicted.get(..MAX_PREDICTIONS).unwrap_or(&image.predicted);
        let mut taken = vec![false; image.truth.len()];
        for p in best {
            match find(image, &mut taken, p, overlap) {
                Found::Crowd => {}
                Found::Single => hits.push((p.score, true)),
                Found::Nothing => hits.push((p.score, false)),
            }
        }
    }
    if wanted == 0 {
        return None;
    }
    hits.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (mut right, mut curve) = (0u32, Vec::with_capacity(hits.len()));
    for (n, (_, hit)) in (1u32..).zip(&hits) {
        right += u32::from(*hit);
        curve.push((f64::from(right) / f64::from(wanted), f64::from(right) / f64::from(n)));
    }
    // precision at a recall is the best one at that recall or beyond
    let mut best = 0.0f64;
    for point in curve.iter_mut().rev() {
        best = best.max(point.1);
        point.1 = best;
    }
    let at = |step: u32| {
        let recall = f64::from(step) / f64::from(RECALL_STEPS);
        curve.get(curve.partition_point(|c| c.0 < recall)).map_or(0.0, |c| c.1)
    };
    Some((0..=RECALL_STEPS).map(at).sum::<f64>() / f64::from(RECALL_STEPS + 1))
}

enum Found {
    Single,
    Crowd,
    Nothing,
}

/// The free reference box with the largest overlap; a crowd only when no single box fits.
fn find(image: &Image<'_>, taken: &mut [bool], p: &Prediction, overlap: f64) -> Found {
    let mut best: Option<(usize, f64, bool)> = None;
    for (i, t) in image.truth.iter().enumerate() {
        if taken.get(i).copied().unwrap_or(true) && !t.crowd {
            continue;
        }
        if t.crowd && best.is_some_and(|b| !b.2) {
            break;
        }
        let v = if t.crowd { covered(&p.rect, &t.rect) } else { iou(&p.rect, &t.rect) };
        if v >= best.map_or(overlap, |b| b.1) {
            best = Some((i, v, t.crowd));
        }
    }
    match best {
        None => Found::Nothing,
        Some((_, _, true)) => Found::Crowd,
        Some((i, _, false)) => {
            if let Some(t) = taken.get_mut(i) {
                *t = true;
            }
            Found::Single
        }
    }
}

/// How much of `p` lies on the crowd.
fn covered(p: &Rect, crowd: &Rect) -> f64 {
    p.intersect(crowd).map_or(0.0, |i| (i.w * i.h) / (p.w * p.h))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub right: u64,
    /// Predicted, but not in the reference.
    pub extra: u64,
    /// In the reference, but not predicted.
    pub missed: u64,
}

impl Tally {
    /// `None` when nothing was predicted.
    pub fn precision(&self) -> Option<f64> {
        ratio(self.right, self.right + self.extra)
    }
    /// `None` when the reference has nothing.
    pub fn recall(&self) -> Option<f64> {
        ratio(self.right, self.right + self.missed)
    }
    /// `None` when there is neither a prediction nor a reference.
    pub fn f1(&self) -> Option<f64> {
        ratio(2 * self.right, 2 * self.right + self.extra + self.missed)
    }
}

fn ratio(part: u64, whole: u64) -> Option<f64> {
    (whole > 0).then(|| part as f64 / whole as f64)
}

/// Counts at one score and one overlap.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Confusion {
    /// (class in the reference, predicted class) → count. No reference class: an extra
    /// prediction. No predicted class: a missed object.
    pub cells: BTreeMap<(Option<u32>, Option<u32>), u64>,
}

impl Confusion {
    pub fn tally(&self, class: u32) -> Tally {
        let mut out = Tally::default();
        for (&(truth, predicted), &n) in &self.cells {
            match (truth == Some(class), predicted == Some(class)) {
                (true, true) => out.right += n,
                (true, false) => out.missed += n,
                (false, true) => out.extra += n,
                (false, false) => {}
            }
        }
        out
    }
}

/// Matches boxes regardless of class, the largest overlap first, and counts which class was taken
/// for which. Only scores of at least `min_score` count; boxes match at an overlap of at least
/// `overlap`. Predictions left over on a crowd are not counted.
pub fn confusion(truth: &[Truth], predicted: &[Prediction], min_score: f32, overlap: f64) -> Result<Confusion, SpatialError> {
    if !(overlap > 0.0 && overlap <= 1.0) {
        return Err(invalid("overlap", "is not above 0 and at most 1"));
    }
    check(truth, predicted)?;
    let mut out = Confusion::default();
    for image in by_image(truth, predicted, |_| true).values() {
        let seen: Vec<&&Prediction> = image.predicted.iter().filter(|p| p.score >= min_score).collect();
        let mut pairs = Vec::new();
        for (t, reference) in image.truth.iter().enumerate().filter(|(_, r)| !r.crowd) {
            for (p, guess) in seen.iter().enumerate() {
                let v = iou(&reference.rect, &guess.rect);
                if v >= overlap {
                    pairs.push((v, t, p));
                }
            }
        }
        // equal overlaps: the right class first, then the better score
        let same = |t: usize, p: usize| image.truth.get(t).map(|t| t.class_id) == seen.get(p).map(|p| p.class_id);
        pairs.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| same(b.1, b.2).cmp(&same(a.1, a.2))).then(a.2.cmp(&b.2)).then(a.1.cmp(&b.1)));
        let mut match_of_truth: BTreeMap<usize, usize> = BTreeMap::new();
        let mut used = BTreeSet::new();
        for (_, t, p) in pairs {
            if !match_of_truth.contains_key(&t) && used.insert(p) {
                match_of_truth.insert(t, p);
            }
        }
        for (t, reference) in image.truth.iter().enumerate().filter(|(_, r)| !r.crowd) {
            let guess = match_of_truth.get(&t).and_then(|p| seen.get(*p)).map(|p| p.class_id);
            *out.cells.entry((Some(reference.class_id), guess)).or_default() += 1;
        }
        for (_, guess) in seen.iter().enumerate().filter(|(p, _)| !used.contains(p)) {
            if !image.truth.iter().any(|t| t.crowd && covered(&guess.rect, &t.rect) >= overlap) {
                *out.cells.entry((None, Some(guess.class_id))).or_default() += 1;
            }
        }
    }
    Ok(out)
}

fn check(truth: &[Truth], predicted: &[Prediction]) -> Result<(), SpatialError> {
    if truth.len() > MAX_ITEMS || predicted.len() > MAX_ITEMS {
        return Err(invalid("metrics", "too many entries"));
    }
    if let Some(i) = truth.iter().position(|t| !is_valid_box(&t.rect)) {
        return Err(invalid(format!("truth[{i}]"), "the box is empty or not finite"));
    }
    if let Some(i) = predicted.iter().position(|p| !is_valid_box(&p.rect) || !(0.0..=1.0).contains(&p.score)) {
        return Err(invalid(format!("predicted[{i}]"), "the box is empty or not finite, or the score is not between 0 and 1"));
    }
    let mut per_image: BTreeMap<u64, (usize, usize)> = BTreeMap::new();
    truth.iter().for_each(|t| per_image.entry(t.image).or_default().0 += 1);
    predicted.iter().for_each(|p| per_image.entry(p.image).or_default().1 += 1);
    if per_image.values().any(|(t, p)| *t > MAX_PER_IMAGE || *p > MAX_PER_IMAGE) {
        return Err(invalid("metrics", "one image has too many boxes"));
    }
    Ok(())
}
