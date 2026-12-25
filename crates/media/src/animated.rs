//! Animated images (APNG, animated GIF and animated WebP) as movie clips (#402, #87).
//!
//! The still decoders read only the first picture of these files. [`open`] decodes every frame
//! instead, composited onto the full canvas by the `image` crate (APNG blend and dispose operations,
//! GIF disposal methods), and keeps them with their timing:
//!
//! - each frame lasts its own delay; GIF and WebP delays of 10 ms or less play as 100 ms and APNG
//!   delays under 10 ms as 10 ms, as browsers do, so a zero delay never makes a zero-length frame;
//! - WebP frames are drawn on the canvas by `animated_webp.rs`, pixel for pixel like
//!   libwebp's animation decoder;
//! - consecutive identical frames are merged (one picture, the sum of their delays);
//! - the clip is one pass through the animation (the file's loop count is not applied);
//! - transparency is kept: the source reports alpha when any frame has a pixel that is not fully
//!   opaque.
//!
//! The file is hostile: a WebP canvas larger than 256 MiB is refused before any picture is
//! allocated, decoding stops at [`MAX_FRAMES`] frames or [`MAX_DECODED_BYTES`] of
//! pictures (the clip then ends there), and a frame that fails to decode ends the animation at the
//! frames decoded before it. A file that turns out not to be animated (one frame, or no frame that
//! decodes) is left to the still decoders, which is what happened to every animated image before.

use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

use cfa4_frame::{AudioBuffer, VideoFrame};
use cfa4_time::{FrameRate, TICKS_PER_SECOND, Tick};
use image::codecs::gif::GifDecoder;
use image::codecs::png::PngDecoder;
use image::{AnimationDecoder, Delay, Frames, ImageDecoder, Limits};

use crate::{FrameCache, FrameRequest, MediaError, MediaInfo, MediaKind, MediaSource, Result, VideoStreamInfo};

/// Most frames kept from one file (frames past this are dropped; the clip ends there).
pub const MAX_FRAMES: usize = 10_000;
/// Most bytes of decoded RGBA pictures kept from one file (after merging identical frames).
pub const MAX_DECODED_BYTES: usize = 1 << 30;

/// Budget of decoded animated image frames shared by every open source (1 GiB, like the GOP cache).
/// Without it each open file could hold up to [`MAX_DECODED_BYTES`] of its own.
pub const ANIMATED_BUDGET: usize = 1 << 30;

// Keyed by (source id, frame index); the cache's own mutex guards storage, accounting and eviction.
static CACHE: LazyLock<Arc<FrameCache<(u64, usize)>>> = LazyLock::new(|| Arc::new(FrameCache::new(ANIMATED_BUDGET)));
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Bytes of decoded animated image frames held right now (`perf.stats`).
pub fn cached_bytes() -> usize {
    CACHE.bytes()
}

/// Animated image formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Apng,
    Gif,
    WebP,
}

impl Format {
    fn sniff(b: &[u8]) -> Option<Format> {
        if b.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some(Format::Apng)
        } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
            Some(Format::Gif)
        } else if b.get(0..4) == Some(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
            Some(Format::WebP)
        } else {
            None
        }
    }

    fn codec(self) -> &'static str {
        match self {
            Format::Apng => "APNG",
            Format::Gif => "GIF",
            Format::WebP => "WebP",
        }
    }

    /// A frame's delay in ticks, with browsers' minimum for zero and near-zero delays.
    fn frame_ticks(self, delay: Delay) -> Tick {
        let (numer, denom) = delay.numer_denom_ms();
        let (numer, denom) = (u128::from(numer), u128::from(denom.max(1)));
        // whole milliseconds, rounded down, decide the minimum (GIF delays are 10 ms steps)
        let ms = numer / denom;
        let (numer, denom) = match self {
            Format::Gif | Format::WebP if ms <= 10 => (100, 1),
            Format::Apng if ms < 10 => (10, 1),
            _ => (numer, denom),
        };
        let ticks = numer.saturating_mul(TICKS_PER_SECOND as u128) / denom.saturating_mul(1000);
        Tick(i64::try_from(ticks).unwrap_or(i64::MAX).max(1))
    }
}

/// A fresh decoder over the file's raw frames. `None` when it is not animated in this format.
fn decode_raw_frames<'a>(name: &str, format: Format, bytes: &'a [u8]) -> Option<Result<Frames<'a>>> {
    match format {
        Format::Apng => {
            let mut d = PngDecoder::new(Cursor::new(bytes)).ok()?;
            if !d.is_apng().ok()? {
                return None;
            }
            d.set_limits(Limits::default()).ok()?;
            Some(Ok(d.apng().ok()?.into_frames()))
        }
        Format::Gif => {
            let mut d = GifDecoder::new(Cursor::new(bytes)).ok()?;
            d.set_limits(Limits::default()).ok()?;
            Some(Ok(d.into_frames()))
        }
        Format::WebP => {
            let anim = crate::animated_webp::parse(bytes)?;
            if !anim.fits() {
                return Some(Err(MediaError::Decode(format!("{name}: WebP canvas {}×{} is too large", anim.width, anim.height))));
            }
            Some(Ok(Frames::new(Box::new(anim.frames()))))
        }
    }
}

/// An animation: its timing table and encoded bytes. Decoded pictures (full canvas) live in the
/// shared cache and are decoded again from the bytes after eviction.
pub struct AnimatedSource {
    info: MediaInfo,
    /// Media time each frame starts at; ascending, `starts[0]` is zero.
    starts: Vec<Tick>,
    /// Unique id of this source in the cache.
    id: u64,
    format: Format,
    bytes: Arc<[u8]>,
    /// Raw decoder frame index that produced each merged frame.
    raw_indices: Vec<usize>,
    cache: Arc<FrameCache<(u64, usize)>>,
}

impl Drop for AnimatedSource {
    fn drop(&mut self) {
        self.cache.retain(|&(id, _)| id != self.id);
    }
}

/// Decode `bytes` as an animated image. `None` when it is not an APNG, GIF or WebP with at least two
/// frames that decode (the caller then opens it as a still).
pub fn open(name: &str, bytes: &[u8]) -> Option<Result<AnimatedSource>> {
    from_bytes(name, Arc::from(bytes))
}

/// [`open`] without copying the file.
pub fn from_bytes(name: &str, bytes: Arc<[u8]>) -> Option<Result<AnimatedSource>> {
    from_bytes_with_cache(name, bytes, CACHE.clone())
}

fn from_bytes_with_cache(name: &str, bytes: Arc<[u8]>, cache: Arc<FrameCache<(u64, usize)>>) -> Option<Result<AnimatedSource>> {
    let format = Format::sniff(&bytes)?;
    let data = bytes.clone();
    let frames = match decode_raw_frames(name, format, &data)? {
        Ok(frames) => frames,
        Err(e) => return Some(Err(e)),
    };
    AnimatedSource::from_frames(name, format, bytes, frames, cache).map(Ok)
}

impl AnimatedSource {
    fn from_frames(name: &str, format: Format, bytes: Arc<[u8]>, frames: Frames<'_>, cache: Arc<FrameCache<(u64, usize)>>) -> Option<Self> {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        // only the previous picture is kept outside the cache, to merge repeats
        let mut last_picture: Option<(u32, u32, Vec<u8>)> = None;
        let mut first_dim: Option<(u32, u32)> = None;
        let mut raw_indices: Vec<usize> = Vec::new();
        let mut durations: Vec<Tick> = Vec::new();
        let mut decoded = 0usize;
        let mut has_alpha = false;
        for (raw_idx, frame) in frames.take(MAX_FRAMES).enumerate() {
            // a damaged frame ends the animation at the frames before it
            let Ok(frame) = frame else { break };
            let ticks = format.frame_ticks(frame.delay());
            let buffer = frame.into_buffer();
            let (w, h) = buffer.dimensions();
            let rgba = buffer.into_raw();
            if let (Some(last), Some(d)) = (&last_picture, durations.last_mut())
                && (last.0, last.1) == (w, h)
                && last.2 == rgba
            {
                *d = Tick(d.0.saturating_add(ticks.0));
                continue;
            }
            decoded = decoded.saturating_add(rgba.len());
            if decoded > MAX_DECODED_BYTES {
                break;
            }
            has_alpha = has_alpha || rgba.as_chunks::<4>().0.iter().any(|p| p[3] < 255);
            first_dim.get_or_insert((w, h));
            cache.insert((id, durations.len()), Arc::new(VideoFrame::rgba8(w, h, rgba.clone())));
            durations.push(ticks);
            raw_indices.push(raw_idx);
            last_picture = Some((w, h, rgba));
        }
        if durations.len() < 2 {
            cache.retain(|&(k, _)| k != id);
            return None;
        }
        let (width, height) = first_dim?;
        let mut starts = Vec::with_capacity(durations.len());
        let mut t = Tick::ZERO;
        for d in &durations {
            starts.push(t);
            t = Tick(t.0.saturating_add(d.0));
        }
        let file_size = bytes.len() as u64;
        let info = MediaInfo {
            name: name.to_string(),
            kind: MediaKind::Movie,
            duration: t,
            video: Some(VideoStreamInfo {
                width,
                height,
                frame_rate: rate_of(&durations),
                par: (1, 1),
                codec: format.codec().into(),
                pixel_format: if has_alpha { "RGBA 8-bit".into() } else { "RGB 8-bit".into() },
                color: cfa4_color::ColorInfo::SRGB_FULL,
                has_alpha,
                bitrate: None,
                hdr: None,
            }),
            audio_streams: Vec::new(),
            container: format.codec().into(),
            start_timecode: None,
            file_size: Some(file_size),
        };
        Some(Self { info, starts, id, format, bytes, raw_indices, cache })
    }

    /// Number of distinct frames kept.
    pub fn frame_count(&self) -> usize {
        self.starts.len()
    }

    /// Media time frame `i` starts at.
    pub fn frame_start(&self, i: usize) -> Option<Tick> {
        self.starts.get(i).copied()
    }

    /// The frame shown at media time `t` (the first before the start, the last after the end).
    fn index_at(&self, t: Tick) -> usize {
        self.starts.partition_point(|s| *s <= t).saturating_sub(1)
    }

    /// Decode merged frame `target` again by streaming the file up to it, refilling the earlier
    /// evicted frames on the way.
    fn decode_frame(&self, target: usize) -> Result<Arc<VideoFrame>> {
        let failed = || MediaError::Decode(format!("{}: frame {target} could not be decoded again", self.info.name));
        let frames = decode_raw_frames(&self.info.name, self.format, &self.bytes).ok_or_else(failed)??;
        let mut index = 0usize;
        for (raw_idx, frame) in frames.take(MAX_FRAMES).enumerate() {
            let Ok(frame) = frame else { break };
            if self.raw_indices.get(index) != Some(&raw_idx) {
                continue;
            }
            let buffer = frame.into_buffer();
            let (w, h) = buffer.dimensions();
            let picture = Arc::new(VideoFrame::rgba8(w, h, buffer.into_raw()));
            if index == target {
                return Ok(picture);
            }
            if self.cache.get(&(self.id, index)).is_none() {
                self.cache.insert((self.id, index), picture);
            }
            index += 1;
        }
        Err(failed())
    }
}

/// The clip's frame rate: the rate of its most common frame duration, when that is a sensible video
/// rate (1 to 120 frames per second), else 30 fps. Frames are shown for their own durations
/// whatever this says; it sets the clip's timebase (e.g. a sequence made from the clip).
fn rate_of(durations: &[Tick]) -> FrameRate {
    let mut sorted: Vec<i64> = durations.iter().map(|d| d.0).collect();
    sorted.sort_unstable();
    let mut best = (0usize, 0i64);
    let mut i = 0;
    while let Some(&v) = sorted.get(i) {
        let run = sorted.get(i..).map_or(0, |rest| rest.iter().take_while(|&&x| x == v).count()).max(1);
        if run > best.0 {
            best = (run, v);
        }
        i = i.saturating_add(run);
    }
    let ticks = best.1;
    if ticks <= 0 {
        return FrameRate::FPS_30;
    }
    let rate = FrameRate::new(TICKS_PER_SECOND, ticks);
    let fps = rate.as_f64();
    if (1.0..=120.0).contains(&fps) { rate } else { FrameRate::FPS_30 }
}

impl MediaSource for AnimatedSource {
    fn info(&self) -> &MediaInfo {
        &self.info
    }

    fn video_frame(&self, req: FrameRequest) -> Result<Arc<VideoFrame>> {
        let index = self.index_at(req.time);
        if index >= self.starts.len() {
            return Err(MediaError::NoStream("video"));
        }
        self.cache.get_or_insert_with((self.id, index), || self.decode_frame(index))
    }

    fn audio(&self, _start: i64, _frames: usize, _sample_rate: u32) -> Result<AudioBuffer> {
        Err(MediaError::NoStream("audio"))
    }
}

#[cfg(test)]
#[path = "animated_tests.rs"]
mod tests;
