// SPDX-License-Identifier: GPL-3.0-or-later
//! An imported audio file as 24 bit WAV or FLAC (MC-04), and its loudness (MC-14). The sample rate
//! and channels stay.

use std::io::{Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;

use cfa4_audio_dsp::loudness::LoudnessMeter;
use cfa4_codecs::AudioFileSource;
use cfa4_media::MediaSource;
use cfa4_music_compose::MusicError;
use serde::Deserialize;
use serde_json::{Value, json};

/// The source and the decoded sound are held in memory.
const MAX_SOURCE: u64 = 512 * 1024 * 1024;
const CHUNK: usize = 65_536;
const BITS: u8 = 24;
const PEAK: f32 = 8_388_607.0;

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Wav,
    Flac,
}

fn refused(what: impl std::fmt::Display) -> MusicError {
    MusicError::Invalid(format!("cannot convert: {what}"))
}

fn sample(value: f32) -> i32 {
    // NaN becomes 0.
    (value * 8_388_608.0).round().clamp(-8_388_608.0, PEAK) as i32
}

struct Decoded {
    audio: AudioFileSource,
    rate: u32,
    channels: u16,
    frames: usize,
}

/// Decodes `source`; its format is told by the extension of `name`.
fn decode(source: &Path, name: &str) -> Result<Decoded, MusicError> {
    if source.metadata()?.len() > MAX_SOURCE {
        return Err(MusicError::Limit("audio size for conversion"));
    }
    let audio = AudioFileSource::decode(name, Arc::from(std::fs::read(source)?)).map_err(refused)?;
    let info = audio.info();
    let stream = info.audio_streams.first().ok_or_else(|| refused("no audio stream"))?;
    let rate = stream.sample_rate;
    let channels = u16::try_from(stream.channels).ok().filter(|c| (1..=8).contains(c)).ok_or_else(|| refused("1 to 8 channels"))?;
    let frames = usize::try_from(info.duration.to_units_floor(i64::from(rate))).map_err(|_| refused("duration"))?;
    Ok(Decoded { audio, rate, channels, frames })
}

/// BS.1770 / EBU R128 values of a whole file; `null` where the sound is too quiet or too short.
pub fn loudness(source: &Path, name: &str) -> Result<Value, MusicError> {
    let Decoded { audio, rate, channels, frames } = decode(source, name)?;
    let mut meter = LoudnessMeter::new(f64::from(rate), usize::from(channels));
    // Four channels are read as quad (L R Ls Rs): the meter's defaults do not weigh its surrounds.
    if channels == 4 {
        meter.set_channel_weights(&[1.0, 1.0, 1.41, 1.41]);
    }
    let mut done = 0usize;
    while done < frames {
        let count = CHUNK.min(frames - done);
        let buffer = audio.audio(done as i64, count, rate).map_err(refused)?;
        let planar: Vec<&[f32]> = buffer.channels.iter().map(Vec::as_slice).collect();
        meter.process(&planar);
        done += count;
    }
    let summary = meter.summary();
    let value = |v: f64| if v.is_finite() && v > -120.0 { json!(v) } else { Value::Null };
    let integrated = Some(summary.integrated_lufs).filter(|v| v.is_finite() && *v > -70.0);
    Ok(json!({
        "integratedLufs": value(summary.integrated_lufs),
        "truePeakDbtp": value(summary.true_peak_dbtp),
        // A range needs a 3 s window that was not gated out; the meter says 0 when it has none.
        "loudnessRangeLu": if frames >= (rate as usize).saturating_mul(3) && integrated.is_some() {
            json!(summary.loudness_range_lu)
        } else {
            Value::Null
        },
    }))
}

/// Decodes `source` and writes it to `out`.
pub fn convert(source: &Path, name: &str, format: Format, out: &mut (impl Write + Seek)) -> Result<(), MusicError> {
    let Decoded { audio, rate, channels, frames } = decode(source, name)?;
    let mut flac = match format {
        Format::Flac => {
            let config = cfa4_flac::EncoderConfig::new(rate, channels as u8, BITS);
            let encoder = cfa4_flac::Encoder::new(config).map_err(refused)?;
            out.write_all(&encoder.header())?;
            Some(encoder)
        }
        Format::Wav => {
            let data = frames.checked_mul(usize::from(channels) * 3).and_then(|n| u32::try_from(n).ok());
            let data = data.filter(|n| *n <= u32::MAX - 37).ok_or(MusicError::Limit("WAV is at most 4 GiB"))?;
            out.write_all(&wav_header(rate, channels, data))?;
            None
        }
    };
    let mut done = 0usize;
    while done < frames {
        let count = CHUNK.min(frames - done);
        let buffer = audio.audio(done as i64, count, rate).map_err(refused)?;
        let planar: Vec<Vec<i32>> = buffer.channels.iter().map(|c| c.iter().map(|&v| sample(v)).collect()).collect();
        if let Some(encoder) = &mut flac {
            let slices: Vec<&[i32]> = planar.iter().map(Vec::as_slice).collect();
            out.write_all(&encoder.encode(&slices).map_err(refused)?)?;
        } else {
            let mut bytes = Vec::with_capacity(count * planar.len() * 3);
            for i in 0..count {
                for channel in &planar {
                    let [a, b, c, _] = channel.get(i).copied().unwrap_or(0).to_le_bytes();
                    bytes.extend_from_slice(&[a, b, c]);
                }
            }
            out.write_all(&bytes)?;
        }
        done += count;
    }
    if let Some(mut encoder) = flac {
        out.write_all(&encoder.finish())?;
        // The sizes and the checksum are known only now.
        out.seek(SeekFrom::Start(8))?;
        out.write_all(&encoder.streaminfo())?;
    } else if frames.checked_mul(usize::from(channels)).is_some_and(|n| n % 2 == 1) {
        out.write_all(&[0])?; // RIFF chunks are padded to even size
    }
    Ok(())
}

/// A 24 bit PCM WAV header (WAVEFORMATEXTENSIBLE is not needed up to two channels, but players
/// accept the plain form for more as well).
fn wav_header(rate: u32, channels: u16, data: u32) -> Vec<u8> {
    let block = channels * 3;
    let mut header = b"RIFF".to_vec();
    header.extend_from_slice(&(36 + data + (data & 1)).to_le_bytes());
    header.extend_from_slice(b"WAVEfmt ");
    header.extend_from_slice(&16u32.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&channels.to_le_bytes());
    header.extend_from_slice(&rate.to_le_bytes());
    header.extend_from_slice(&rate.saturating_mul(u32::from(block)).to_le_bytes());
    header.extend_from_slice(&block.to_le_bytes());
    header.extend_from_slice(&u16::from(BITS).to_le_bytes());
    header.extend_from_slice(b"data");
    header.extend_from_slice(&data.to_le_bytes());
    header
}
