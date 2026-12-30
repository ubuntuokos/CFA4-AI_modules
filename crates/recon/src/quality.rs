//! Finds blurred and badly exposed images and picks the frames of a reconstruction.

use crate::ReconError;
use crate::undistort::Raster;

/// What was measured on one image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quality {
    /// Variance of the Laplacian of the brightness. It depends on the subject, so it is only
    /// compared with images of the same take.
    pub sharpness: f64,
    /// Share of pixels at the dark end, 0…1.
    pub crushed: f64,
    /// Share of pixels at the bright end, 0…1.
    pub blown: f64,
}

/// When an image counts as bad. The defaults are starting values, not measured ones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// Least sharpness as a share of the median of the neighbours.
    pub sharpness: f64,
    /// Largest share of crushed or of blown pixels.
    pub clipped: f64,
    /// Neighbours looked at on each side.
    pub neighbours: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { sharpness: 0.3, clipped: 0.5, neighbours: 15 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Problem {
    Blurred,
    TooDark,
    TooBright,
}

/// Measures an image of 1 (grey), 3 (RGB) or 4 (RGB and alpha) channels.
pub fn measure(image: &Raster<'_>) -> Result<Quality, ReconError> {
    image.check()?;
    if image.channels == 2 {
        return Err(ReconError::invalid("image", "neither grey nor RGB"));
    }
    let grey: Vec<i32> = image
        .data
        .chunks_exact(image.channels)
        .map(|p| match *p {
            // Rec. 709 weights in 1/1024
            [r, g, b, ..] => (218 * i32::from(r) + 732 * i32::from(g) + 74 * i32::from(b) + 512) >> 10,
            [v, ..] => i32::from(v),
            [] => 0,
        })
        .collect();
    let share = |test: fn(i32) -> bool| grey.iter().filter(|v| test(**v)).count() as f64 / grey.len() as f64;
    let (mut n, mut sum, mut squares) = (0u64, 0i64, 0i64);
    let width = image.width as usize;
    let rows: Vec<&[i32]> = grey.chunks_exact(width).collect();
    for r in rows.windows(3) {
        let &[above, row, below] = r else { continue };
        for ((a, m), b) in above.iter().skip(1).zip(row.windows(3)).zip(below.iter().skip(1)) {
            let &[left, mid, right] = m else { continue };
            let l = i64::from(a + b + left + right - 4 * mid);
            n += 1;
            sum += l;
            squares += l * l;
        }
    }
    // an image under 3×3 has no Laplacian: no detail to judge
    let sharpness = if n == 0 { 0.0 } else { (squares as f64 / n as f64 - (sum as f64 / n as f64).powi(2)).max(0.0) };
    Ok(Quality { sharpness, crushed: share(|v| v <= 2), blown: share(|v| v >= 253) })
}

/// Judges the images of one take, in their order.
pub fn judge(take: &[Quality], limits: &Limits) -> Vec<Option<Problem>> {
    take.iter()
        .enumerate()
        .map(|(i, q)| {
            let from = i.saturating_sub(limits.neighbours);
            let to = i.saturating_add(limits.neighbours).saturating_add(1).min(take.len());
            let mut near: Vec<f64> = take.get(from..to).unwrap_or_default().iter().map(|q| q.sharpness).collect();
            near.sort_by(f64::total_cmp);
            let median = near.get(near.len() / 2).copied().unwrap_or(0.0);
            if q.crushed > limits.clipped {
                Some(Problem::TooDark)
            } else if q.blown > limits.clipped {
                Some(Problem::TooBright)
            } else if q.sharpness < limits.sharpness * median {
                Some(Problem::Blurred)
            } else {
                None
            }
        })
        .collect()
}

/// Splits the take into `count` equal stretches and picks the sharpest good image of each. A
/// stretch without a good image gives none, so the result can be shorter than `count`. With no more
/// images than `count`, every good one is taken.
pub fn select(take: &[Quality], limits: &Limits, count: usize) -> Vec<usize> {
    let verdicts = judge(take, limits);
    let count = count.min(take.len());
    let start = |k: usize| (k as u128 * take.len() as u128 / count.max(1) as u128) as usize;
    (0..count)
        .filter_map(|k| {
            let good = (start(k)..start(k + 1)).filter(|i| matches!(verdicts.get(*i), Some(None)));
            // the earliest of equally sharp images
            good.filter_map(|i| Some((i, take.get(i)?.sharpness))).reduce(|best, x| if x.1 > best.1 { x } else { best }).map(|(i, _)| i)
        })
        .collect()
}
