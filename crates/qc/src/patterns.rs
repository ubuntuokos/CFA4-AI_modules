//! Synthetic QC test patterns (`qc.*` catalogue of `https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/MEDIA-QC-2026-10-27.md` §2.2).
//!
//! Every pattern is generated from code, deterministically (a seeded PRNG where noise is
//! needed), so nothing is downloaded or committed and the known values (code values, levels,
//! positions) are exact test oracles. Pictures are 8-bit 4:2:0 Y'CbCr in limited range unless a
//! function says otherwise; audio is planar `f32`. `cargo xtask fixtures qc` writes them to
//! `target/fixtures/qc/` for manual and visual checks.
//!
//! The patterns are ideas from the public test-pattern vocabulary (grey steps, ramps, 2-pop);
//! no third-party file, picture, sound or text is used.

use cfa4_audio_dsp::loudness::LoudnessMeter;

/// An 8-bit 4:2:0 Y'CbCr picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

impl Picture {
    fn flat(width: usize, height: usize, luma: u8) -> Self {
        let chroma = (width / 2) * (height / 2);
        Picture { width, height, y: vec![luma; width * height], u: vec![128; chroma], v: vec![128; chroma] }
    }

    fn fill_columns(&mut self, from: usize, to: usize, luma: u8) {
        for row in 0..self.height {
            let line = row * self.width;
            for x in from.min(self.width)..to.min(self.width) {
                if let Some(p) = self.y.get_mut(line + x) {
                    *p = luma;
                }
            }
        }
    }
}

/// An 8-bit RGB picture (packed R, G, B).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbPicture {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

/// Luma code value of `percent` (0–100) of the range, 8-bit.
pub fn luma_code(percent: f64, full_range: bool) -> u8 {
    let p = percent.clamp(0.0, 100.0) / 100.0;
    let v = if full_range { p * 255.0 } else { 16.0 + p * 219.0 };
    v.round().clamp(0.0, 255.0) as u8
}

/// `qc.grey-steps-11`: eleven vertical bands, 0 % to 100 % in 10 % steps (left to right).
/// The expected luma code of band `i` is [`luma_code`]`(i * 10)`.
pub fn grey_steps_11(width: usize, height: usize, full_range: bool) -> Picture {
    let mut pic = Picture::flat(width, height, 0);
    for i in 0..11usize {
        let (from, to) = (i * width / 11, (i + 1) * width / 11);
        pic.fill_columns(from, to, luma_code(i as f64 * 10.0, full_range));
    }
    pic
}

/// Luma percentages of the `qc.near-black` bands (0–5 % in 1 % steps) and the `qc.near-white`
/// bands (95–100 %).
pub const NEAR_BLACK_PERCENT: [f64; 6] = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
pub const NEAR_WHITE_PERCENT: [f64; 6] = [95.0, 96.0, 97.0, 98.0, 99.0, 100.0];

/// `qc.near-black` / `qc.near-white`: six bands of `percents`, left to right.
pub fn fine_steps(width: usize, height: usize, percents: &[f64; 6], full_range: bool) -> Picture {
    let mut pic = Picture::flat(width, height, 0);
    for (i, p) in percents.iter().enumerate() {
        pic.fill_columns(i * width / 6, (i + 1) * width / 6, luma_code(*p, full_range));
    }
    pic
}

/// `qc.ramp`: a horizontal 0 → 100 % luma ramp (monotonic, one code value per column step).
pub fn ramp(width: usize, height: usize, full_range: bool) -> Picture {
    let mut pic = Picture::flat(width, height, 0);
    let denom = width.saturating_sub(1).max(1) as f64;
    for x in 0..width {
        pic.fill_columns(x, x + 1, luma_code(x as f64 * 100.0 / denom, full_range));
    }
    pic
}

/// `qc.rgb-boxes-10`: one row of grey, red, green and blue boxes each, at ten brightness
/// levels (10 %, 20 % … 100 % of 255). Box `(row, level)` with row 0 grey, 1 red, 2 green,
/// 3 blue has the channel value [`rgb_box_value`]`(level)`.
pub fn rgb_boxes_10(width: usize, height: usize) -> RgbPicture {
    let mut rgb = vec![0u8; width * height * 3];
    for y in 0..height {
        let row = (y * 4 / height.max(1)).min(3);
        for x in 0..width {
            let level = (x * 10 / width.max(1)).min(9);
            let v = rgb_box_value(level);
            let px = match row {
                0 => [v, v, v],
                1 => [v, 0, 0],
                2 => [0, v, 0],
                _ => [0, 0, v],
            };
            let o = (y * width + x) * 3;
            if let Some(dst) = rgb.get_mut(o..o + 3) {
                dst.copy_from_slice(&px);
            }
        }
    }
    RgbPicture { width, height, rgb }
}

/// Channel value of brightness level `level` (0–9) of [`rgb_boxes_10`].
pub fn rgb_box_value(level: usize) -> u8 {
    (((level + 1).min(10) * 255 + 5) / 10).min(255) as u8
}

/// `qc.frame-counter`: every frame differs. The frame index is written in the top rows as 16
/// binary blocks (MSB first, luma 235 for 1 and 16 for 0), under a body whose grey level and
/// moving bar depend on the index. [`read_frame_counter`] reads the index back.
pub fn frame_counter(index: u32, width: usize, height: usize) -> Picture {
    let base = 40 + (index.wrapping_mul(7) % 160) as u8;
    let mut pic = Picture::flat(width, height, base);
    let bar = (index as usize).wrapping_mul(3) % width.max(1);
    pic.fill_columns(bar, bar + 4, 235);
    let block = (width / 16).max(1);
    let rows = (height / 8).max(1);
    for bit in 0..16usize {
        let on = (index >> (15 - bit)) & 1 == 1;
        let luma = if on { 235 } else { 16 };
        for row in 0..rows {
            for x in bit * block..((bit + 1) * block).min(width) {
                if let Some(p) = pic.y.get_mut(row * width + x) {
                    *p = luma;
                }
            }
        }
    }
    pic
}

/// The frame index written by [`frame_counter`] (index modulo 65 536).
pub fn read_frame_counter(pic: &Picture) -> u32 {
    let block = (pic.width / 16).max(1);
    let mut value = 0u32;
    for bit in 0..16usize {
        let centre = (bit * block + block / 2).min(pic.width.saturating_sub(1));
        let luma = pic.y.get(centre).copied().unwrap_or(0);
        value = (value << 1) | u32::from(luma > 126);
    }
    value
}

/// `qc.sync-flash` picture: white (luma 235) on the flash frame, black (16) elsewhere.
pub fn sync_flash_picture(index: u32, flash_frame: u32, width: usize, height: usize) -> Picture {
    Picture::flat(width, height, if index == flash_frame { 235 } else { 16 })
}

/// Planar `f32` audio.
pub type Planes = Vec<Vec<f32>>;

fn db_to_amp(dbfs: f64) -> f32 {
    10f64.powf(dbfs / 20.0) as f32
}

fn sine(rate: u32, from: usize, count: usize, freq: f64, amp: f32) -> Vec<f32> {
    (from..from + count).map(|k| (k as f64 * freq * std::f64::consts::TAU / f64::from(rate)).sin() as f32 * amp).collect()
}

/// `qc.tone-1k`: a 1 kHz sine at `dbfs` peak, one channel at a time: channel `c` carries it
/// during second `c` (`seconds_each` seconds per channel) and is silent otherwise.
pub fn tone_1k_channels(rate: u32, channels: usize, seconds_each: f32, dbfs: f64) -> Planes {
    let seg = (rate as f32 * seconds_each) as usize;
    let total = seg * channels;
    let amp = db_to_amp(dbfs);
    (0..channels)
        .map(|c| {
            let mut plane = vec![0.0f32; total];
            let tone = sine(rate, 0, seg, 1000.0, amp);
            plane[c * seg..(c + 1) * seg].copy_from_slice(&tone);
            plane
        })
        .collect()
}

/// `qc.silence-gap`: a −20 dBFS 1 kHz tone with digital silence from `gap_from` to `gap_to`
/// seconds, on every channel.
pub fn silence_gap(rate: u32, channels: usize, seconds: f32, gap_from: f32, gap_to: f32) -> Planes {
    let n = (rate as f32 * seconds) as usize;
    let mut plane = sine(rate, 0, n, 1000.0, db_to_amp(-20.0));
    let (a, b) = ((gap_from * rate as f32) as usize, ((gap_to * rate as f32) as usize).min(n));
    if let Some(gap) = plane.get_mut(a.min(b)..b) {
        gap.iter_mut().for_each(|x| *x = 0.0);
    }
    vec![plane; channels]
}

/// `qc.clip`: a 1 kHz sine of twice full scale, hard-clipped to ±1.0 (full-scale flat tops).
pub fn clipped_tone(rate: u32, channels: usize, seconds: f32) -> Planes {
    let n = (rate as f32 * seconds) as usize;
    let plane: Vec<f32> = sine(rate, 0, n, 1000.0, 2.0).into_iter().map(|x| x.clamp(-1.0, 1.0)).collect();
    vec![plane; channels]
}

/// `qc.sync-flash` sound: a 1 kHz, −12 dBFS beep of `beep_ms` starting at sample `at`, in
/// silence of `total_samples` (every channel).
pub fn sync_beep(rate: u32, channels: usize, total_samples: usize, at: usize, beep_ms: u32) -> Planes {
    let len = (rate as usize * beep_ms as usize / 1000).min(total_samples.saturating_sub(at));
    let mut plane = vec![0.0f32; total_samples];
    if let Some(dst) = plane.get_mut(at..at + len) {
        dst.copy_from_slice(&sine(rate, 0, len, 1000.0, db_to_amp(-12.0)));
    }
    vec![plane; channels]
}

/// xorshift64*: a tiny seeded PRNG (no dependency; the same noise on every machine).
struct Rng(u64);

impl Rng {
    fn next_f32(&mut self) -> f32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let v = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D);
        ((v >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
    }
}

/// `qc.pink`: pink noise (Voss-McCartney, 16 rows, seeded), scaled so its integrated loudness
/// (ITU-R BS.1770-4, measured with `cfa4-audio-dsp`) is `target_lufs`. Channels are
/// independent noise (seed + channel). The loudness is within 0.05 LU of the target; peaks are
/// reduced if the scaling would clip.
pub fn pink_noise(rate: u32, channels: usize, seconds: f32, seed: u64, target_lufs: f64) -> Planes {
    let n = (rate as f32 * seconds) as usize;
    let mut planes: Planes = (0..channels).map(|c| voss_pink(n, seed.wrapping_add(c as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)).collect();
    let mut meter = LoudnessMeter::new(f64::from(rate), channels);
    let refs: Vec<&[f32]> = planes.iter().map(Vec::as_slice).collect();
    meter.process(&refs);
    let measured = meter.integrated();
    if measured.is_finite() {
        let gain = 10f64.powf((target_lufs - measured) / 20.0) as f32;
        planes.iter_mut().flatten().for_each(|x| *x = (*x * gain).clamp(-1.0, 1.0));
    }
    planes
}

fn voss_pink(n: usize, seed: u64) -> Vec<f32> {
    const ROWS: usize = 16;
    let mut rng = Rng(seed);
    let mut rows = [0.0f32; ROWS];
    rows.iter_mut().for_each(|r| *r = rng.next_f32());
    let mut sum: f32 = rows.iter().sum();
    let mut out = Vec::with_capacity(n);
    for k in 1..=n {
        // the row to refresh is the number of trailing zero bits of the counter
        let row = (k.trailing_zeros() as usize).min(ROWS - 1);
        let fresh = rng.next_f32();
        sum += fresh - rows[row];
        rows[row] = fresh;
        out.push((sum + rng.next_f32()) / (ROWS as f32 + 1.0));
    }
    out
}

/// Damaged copies of a file for the `qc.broken.*` family (the expected FAIL/WARN codes are in
/// the tests, not here).
pub mod broken {
    /// The first `keep` bytes (a truncated file).
    pub fn truncate(bytes: &[u8], keep: usize) -> Vec<u8> {
        bytes.get(..keep.min(bytes.len())).map(<[u8]>::to_vec).unwrap_or_default()
    }

    /// `len` bytes at `offset` replaced by a fixed pattern (a damaged stretch).
    pub fn corrupt(bytes: &[u8], offset: usize, len: usize) -> Vec<u8> {
        let mut out = bytes.to_vec();
        let end = offset.saturating_add(len).min(out.len());
        for (i, b) in out.get_mut(offset.min(end)..end).into_iter().flatten().enumerate() {
            *b = if i % 2 == 0 { 0xA5 } else { 0x5A };
        }
        out
    }
}

/// A file name that is awkward on purpose (spaces, non-ASCII), for the path-handling checks.
pub const UNICODE_FILE_NAME: &str = "QC próba – fájl (1).mp4";
