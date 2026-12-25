//! Regressions for damaged and hostile audio input.

use cfa4_bitstream::BitWriter;
use cfa4_isobmff::PcmConfig;

use super::*;

/// An `ipcm` / `fpcm` sample entry may declare 0 bits, which was a division by zero.
#[test]
fn zero_bit_pcm_decodes_to_nothing() {
    let cfg = PcmConfig { bits: 0, float: false, big_endian: false, signed: true, channels: 2, sample_rate: 48_000.0 };
    assert_eq!(decode_pcm(&[1, 2, 3, 4], &cfg), vec![Vec::<f32>::new(); 2]);
    let huge = PcmConfig { channels: u32::MAX, bits: 16, ..cfg };
    assert!(decode_pcm(&[1, 2, 3, 4], &huge).is_empty());
}

/// A LOAS frame: `fields` (value, bits), then `payload` with its length, padded to a byte.
fn loas(fields: &[(u32, u32)], payload: &[u8]) -> Vec<u8> {
    let mut w = BitWriter::new();
    for &(v, n) in fields {
        w.write_bits(v, n);
    }
    let mut len = payload.len();
    while len >= 255 {
        w.write_bits(255, 8);
        len -= 255;
    }
    w.write_bits(len as u32, 8);
    for &b in payload {
        w.write_bits(u32::from(b), 8);
    }
    w.align_zero();
    let body = w.finish();
    [&[0x56, 0xE0 | (body.len() >> 8) as u8, body.len() as u8][..], &body].concat()
}

/// `useSameStreamMux` 0 and a version-0 `StreamMuxConfig` for AAC-LC at 48 kHz with `ch`.
fn config_fields(ch: u32) -> Vec<(u32, u32)> {
    vec![(0, 1), (0, 1), (1, 1), (0, 6), (0, 4), (0, 3), (2, 5), (3, 4), (ch, 4), (0, 3), (0, 3), (0xFF, 8), (0, 1), (0, 1)]
}

#[test]
fn a_latm_channel_configuration_is_not_a_channel_count() {
    for (config, channels) in [(1, 1), (2, 2), (6, 6), (7, 8), (11, 7), (12, 8)] {
        assert_eq!(latm_config(&loas(&config_fields(config), &[0; 4])).map(|c| c.channels), Some(channels), "configuration {config}");
    }
    for reserved in [8, 9, 10, 13, 15] {
        assert_eq!(latm_config(&loas(&config_fields(reserved), &[0; 4])), None, "configuration {reserved}");
    }
}

/// 5.1 in a program config element of the `StreamMuxConfig` was read as silent stereo.
#[test]
fn a_latm_program_config_element_gives_the_layout() {
    let pce = cfa4_aac::ProgramConfig { sf_index: 3, front: vec![(false, 0), (true, 0)], back: vec![(true, 1)], lfe: vec![0], ..Default::default() };
    // the element as the AudioSpecificConfig holds it: it starts 16 bits in, so a byte aligned
    // writer positioned after 13 header bits copies it bit for bit once aligned from its start
    let mut w = BitWriter::new();
    pce.write(&mut w);
    let bytes = w.finish();
    let mut fields = vec![(0, 1), (0, 1), (1, 1), (0, 6), (0, 4), (0, 3), (2, 5), (3, 4), (0, 4), (0, 3)];
    fields.extend(bytes.iter().map(|&b| (u32::from(b), 8)));
    fields.extend([(0, 3), (0xFF, 8), (0, 1), (0, 1)]);
    let cfg = latm_config(&loas(&fields, &[0; 4])).unwrap();
    assert_eq!((cfg.channels, cfg.sample_rate), (6, 48_000));
    assert_eq!(cfa4_aac::AudioSpecificConfig::parse(&cfg.asc).unwrap().pce, Some(pce));
}

#[test]
fn a_latm_payload_longer_than_its_frame_is_refused() {
    let mut frame = loas(&config_fields(2), &[7; 4]);
    // a second frame that reuses the configuration and claims far more payload than it holds
    let mut w = BitWriter::new();
    w.write_bits(1, 1);
    for _ in 0..1000 {
        w.write_bits(255, 8);
    }
    w.write_bits(0, 8);
    w.align_zero();
    let body = w.finish();
    let mut last = None;
    assert!(latm_split(&frame, &mut last).is_some());
    frame = [&[0x56, 0xE0 | (body.len() >> 8) as u8, body.len() as u8][..], &body].concat();
    assert_eq!(latm_split(&frame, &mut last), None);
}

/// A damaged first ADTS header must not silence the units after it.
#[test]
fn the_stream_format_is_the_one_most_units_share() {
    let enc = |frames: usize| {
        let mut e = cfa4_aac::Encoder::new(cfa4_aac::EncoderConfig::cbr(48_000, 2, 128_000)).unwrap();
        let x: Vec<f32> = (0..frames * 1024).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        let mut aus = e.encode(&[&x, &x]);
        aus.extend(e.flush());
        (e.audio_specific_config(), aus)
    };
    let (asc, aus) = enc(10);
    let mut units: Vec<(Vec<u8>, Vec<u8>)> = aus.iter().map(|au| (asc.clone(), au.clone())).collect();
    let clean = decode_aac_units(&units, usize::MAX).unwrap().unwrap();
    units.insert(0, (asc_bytes(2, 4, 1), aus[0].clone()));
    let damaged = decode_aac_units(&units, usize::MAX).unwrap().unwrap();
    assert_eq!((damaged.0, damaged.1.len()), (clean.0, clean.1.len()));
    assert_eq!(damaged.1[0].len(), clean.1[0].len());
    // a unit in another format in the middle keeps its duration as silence
    units.remove(0);
    units[5].0 = asc_bytes(2, 4, 1);
    let spliced = decode_aac_units(&units, usize::MAX).unwrap().unwrap();
    assert_eq!(spliced.1[0].len(), clean.1[0].len());
}

/// A damaged FLAC frame was dropped by the demuxer and all later audio came out a block early.
#[test]
fn a_damaged_flac_keeps_its_length_and_timing() {
    const BLOCK: usize = 4096;
    let x: Vec<i32> = (0..BLOCK * 6).map(|i| ((i as f32 * 0.01).sin() * 10_000.0) as i32).collect();
    let mut enc = cfa4_flac::Encoder::new(cfa4_flac::EncoderConfig::new(48_000, 1, 16)).unwrap();
    let mut frames = enc.encode_frames(&[&x]).unwrap();
    let tail = enc.finish();
    if !tail.is_empty() {
        frames.push(tail);
    }
    let mut header = enc.header();
    header[8..42].copy_from_slice(&enc.streaminfo());
    let file = |damage: bool| {
        let mut f = header.clone();
        for (i, frame) in frames.iter().enumerate() {
            let mut frame = frame.clone();
            if damage && i == 2 {
                let mid = frame.len() / 2;
                frame[mid] ^= 0x55;
            }
            f.extend(frame);
        }
        AudioFileSource::decode("x.flac", f.into()).unwrap()
    };
    let (clean, damaged) = (file(false), file(true));
    assert_eq!(damaged.info().duration, clean.info().duration);
    let at = |s: &AudioFileSource, from: usize| s.samples[0][from..from + BLOCK].to_vec();
    assert!(at(&damaged, 2 * BLOCK).iter().all(|&v| v == 0.0), "the lost frame is silence");
    assert_eq!(at(&damaged, 3 * BLOCK), at(&clean, 3 * BLOCK));
}

#[test]
fn a_timestamp_jump_is_bounded() {
    assert_eq!(lost_frames(8192, 4096, Some(100_000)), 4096);
    assert_eq!(lost_frames(u64::MAX, 4096, Some(100_000)), 0);
    assert_eq!(lost_frames(u64::MAX, 4096, None), 0);
    assert_eq!(lost_frames(100, 4096, None), 0);
}
