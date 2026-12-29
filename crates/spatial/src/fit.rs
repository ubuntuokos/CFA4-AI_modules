//! Local least-squares fits: a smooth value, its rate and its bend, each with its error.
//!
//! Real sample times are used, so a variable frame rate and missing frames are handled as they are.

use cfa4_spatial_model::Vec3;
use cfa4_time::Tick;

/// Most samples on each side of one fit, whatever the frame rate.
const MAX_SIDE: usize = 64;

/// What the samples around one moment say. Rates are per second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Fit {
    pub value: Vec3,
    pub rate: Option<Vec3>,
    pub bend: Option<Vec3>,
    /// One standard deviation of the value, the rate and the bend, per axis.
    pub sigma: [f64; 3],
}

/// Fits a parabola around sample `i` to the samples nearer than `radius` seconds; a line when
/// there are fewer than 5, and the sample itself when it is alone. `noise` is the smallest error
/// of one sample that is assumed.
pub(crate) fn fit(samples: &[(Tick, Vec3)], i: usize, radius: f64, noise: f64) -> Option<Fit> {
    let (now, _) = samples.get(i)?;
    let from = i.saturating_sub(MAX_SIDE);
    let near: Vec<Near> = samples
        .get(from..samples.len().min(i + MAX_SIDE + 1))?
        .iter()
        .filter_map(|(t, p)| {
            let u = (*t - *now).seconds() / radius;
            let w = (1.0 - u.abs().powi(3)).powi(3);
            (u.abs() < 1.0).then_some(Near { u, w, p: [p.x, p.y, p.z] })
        })
        .collect();
    let most = match near.len() {
        0 => return None,
        1 => 1,
        2..=4 => 2,
        _ => 3,
    };
    (1..=most).rev().find_map(|terms| solve(&near, terms, radius, noise))
}

struct Near {
    u: f64,
    w: f64,
    p: [f64; 3],
}

fn solve(near: &[Near], terms: usize, radius: f64, noise: f64) -> Option<Fit> {
    let inverse = invert(near, terms)?;
    // coefficient k is the sum of kernel[k] · sample, so its error follows from the kernel
    let kernel = |k: usize, n: &Near| {
        let row = inverse.get(k).copied().unwrap_or_default();
        n.w * (row[0] + row[1] * n.u + row[2] * n.u * n.u)
    };
    let mut c = [[0.0f64; 3]; 3];
    let mut norm = [0.0f64; 3];
    for (k, (c, norm)) in c.iter_mut().zip(&mut norm).enumerate().take(terms) {
        for n in near {
            let l = kernel(k, n);
            *norm += l * l;
            for (c, p) in c.iter_mut().zip(n.p) {
                *c += l * p;
            }
        }
    }
    let mut spread = [0.0f64; 3];
    for n in near {
        for (axis, s) in spread.iter_mut().enumerate() {
            let at = c[0][axis] + c[1][axis] * n.u + c[2][axis] * n.u * n.u;
            *s += (n.p[axis] - at).powi(2);
        }
    }
    let free = near.len().saturating_sub(terms).max(1) as f64;
    let error = (spread.into_iter().fold(0.0, f64::max) / free).sqrt().max(noise);
    // u is time ÷ radius: undo that scale; the second derivative of c₂u² is 2c₂
    let scale = [1.0, 1.0 / radius, 2.0 / (radius * radius)];
    let vector = |k: usize| Vec3::new(c[k][0] * scale[k], c[k][1] * scale[k], c[k][2] * scale[k]);
    let sigma = [0, 1, 2].map(|k| error * norm[k].sqrt() * scale[k]);
    let out = Fit { value: vector(0), rate: (terms > 1).then(|| vector(1)), bend: (terms > 2).then(|| vector(2)), sigma };
    let finite = |v: Vec3| v.length().is_finite();
    (finite(out.value) && out.rate.is_none_or(finite) && out.bend.is_none_or(finite) && sigma.iter().all(|s| s.is_finite())).then_some(out)
}

/// The inverse of the normal matrix of 1, u, u² (the first `terms` of them); unused rows are 0.
fn invert(near: &[Near], terms: usize) -> Option<[[f64; 3]; 3]> {
    let mut m = [[0.0f64; 6]; 3];
    for n in near {
        let basis = [1.0, n.u, n.u * n.u];
        for (r, row) in m.iter_mut().enumerate().take(terms) {
            for (cell, b) in row.iter_mut().zip(basis).take(terms) {
                *cell += n.w * basis[r] * b;
            }
        }
    }
    for (r, row) in m.iter_mut().enumerate() {
        row[3 + r] = 1.0;
        if r >= terms {
            row[r] = 1.0;
        }
    }
    for col in 0..3 {
        let pivot = (col..3).max_by(|a, b| m[*a][col].abs().total_cmp(&m[*b][col].abs()))?;
        m.swap(col, pivot);
        let lead = m[col];
        if lead[col].abs() < 1e-9 {
            return None;
        }
        for (r, row) in m.iter_mut().enumerate() {
            let f = if r == col { 1.0 - 1.0 / lead[col] } else { row[col] / lead[col] };
            for (cell, l) in row.iter_mut().zip(lead) {
                *cell -= f * l;
            }
        }
    }
    let mut out = [[0.0; 3]; 3];
    for (out, row) in out.iter_mut().zip(m).take(terms) {
        out.copy_from_slice(&row[3..]);
    }
    Some(out)
}
