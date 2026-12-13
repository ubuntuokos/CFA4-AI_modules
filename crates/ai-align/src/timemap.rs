// SPDX-License-Identifier: GPL-3.0-or-later
//! Source time to project time of one clip (modellvalasztas §3.3): for a forward clip,
//! `t = start + (s - source_in) / |speed|`, exact in [`Tick`]s, rounded to the nearest tick.

use cfa4_time::Tick;

use crate::{AlignError, Result};

const SPEED_SCALE: i64 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipMapping {
    pub start: Tick,
    pub source_in: Tick,
    pub source_out: Tick,
    speed_num: i64,
}

impl ClipMapping {
    /// `speed` is the clip's playback rate (its sign is ignored; use `reverse` for direction).
    /// A reversed or frozen clip is refused: speech cannot be followed there.
    pub fn new(start: Tick, source_in: Tick, source_out: Tick, speed: f64, reverse: bool, frame_hold: bool) -> Result<ClipMapping> {
        if reverse {
            return Err(AlignError::Unmappable("reversed clip"));
        }
        if frame_hold {
            return Err(AlignError::Unmappable("frame-hold clip"));
        }
        if source_out <= source_in {
            return Err(AlignError::Unmappable("empty source range"));
        }
        let s = speed.abs();
        if !s.is_finite() || s <= 0.0 {
            return Err(AlignError::Unmappable("speed is not a positive finite number"));
        }
        let num = (s * SPEED_SCALE as f64).round();
        if !(1.0..=1e12).contains(&num) {
            return Err(AlignError::Unmappable("speed out of range"));
        }
        Ok(ClipMapping { start, source_in, source_out, speed_num: num as i64 })
    }

    /// Project time of source time `s`; `None` outside `[source_in, source_out]` (cut away).
    pub fn to_project(&self, s: Tick) -> Option<Tick> {
        if s < self.source_in || s > self.source_out {
            return None;
        }
        let delta = (s.0 as i128 - self.source_in.0 as i128) * SPEED_SCALE as i128;
        let den = self.speed_num as i128;
        let q = (delta + den / 2).div_euclid(den);
        let t = (self.start.0 as i128).checked_add(q)?;
        i64::try_from(t).ok().map(Tick)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sec(s: i64) -> Tick {
        Tick::from_units(s, 1)
    }

    #[test]
    fn forward_and_sped_up() {
        let m = ClipMapping::new(sec(10), sec(2), sec(8), 1.0, false, false).unwrap();
        assert_eq!(m.to_project(sec(5)), Some(sec(13)));
        assert_eq!(m.to_project(sec(1)), None);
        assert_eq!(m.to_project(sec(9)), None);
        let fast = ClipMapping::new(sec(0), sec(0), sec(8), 2.0, false, false).unwrap();
        assert_eq!(fast.to_project(sec(4)), Some(sec(2)));
        let slow = ClipMapping::new(sec(0), sec(0), sec(8), -0.5, false, false).unwrap();
        assert_eq!(slow.to_project(sec(4)), Some(sec(8)));
    }

    #[test]
    fn refuses_what_cannot_follow_speech() {
        assert!(ClipMapping::new(sec(0), sec(0), sec(1), 1.0, true, false).is_err());
        assert!(ClipMapping::new(sec(0), sec(0), sec(1), 1.0, false, true).is_err());
        assert!(ClipMapping::new(sec(0), sec(1), sec(1), 1.0, false, false).is_err());
        for bad in [0.0, f64::NAN, f64::INFINITY, 1e-9] {
            assert!(ClipMapping::new(sec(0), sec(0), sec(1), bad, false, false).is_err());
        }
    }
}
