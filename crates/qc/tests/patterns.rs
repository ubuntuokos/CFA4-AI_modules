//! The synthetic patterns have the exact known values the QC catalogue promises, and the same
//! seed gives the same bytes. `generate_fixtures` (ignored, run by `cargo xtask fixtures qc`)
//! writes them to `target/fixtures/qc/` for manual and visual checks.

use cfa4_audio_dsp::loudness::LoudnessMeter;
use cfa4_qc::patterns::{self, broken};

const RATE: u32 = 48_000;

fn lufs(planes: &[Vec<f32>]) -> f64 {
    let mut meter = LoudnessMeter::new(f64::from(RATE), planes.len());
    let refs: Vec<&[f32]> = planes.iter().map(Vec::as_slice).collect();
    meter.process(&refs);
    meter.integrated()
}

#[test]
fn grey_steps_have_the_exact_code_values() {
    let pic = patterns::grey_steps_11(110, 8, false);
    for i in 0..11usize {
        let centre = i * 10 + 5;
        assert_eq!(pic.y[centre], patterns::luma_code(i as f64 * 10.0, false), "band {i}");
    }
    assert_eq!((pic.y[5], pic.y[105]), (16, 235));
    let full = patterns::grey_steps_11(110, 8, true);
    assert_eq!((full.y[5], full.y[105]), (0, 255));
}

#[test]
fn ramp_is_monotonic_from_black_to_white() {
    let pic = patterns::ramp(256, 4, false);
    assert_eq!((pic.y[0], pic.y[255]), (16, 235));
    assert!(pic.y[..256].windows(2).all(|w| w[0] <= w[1]));
}

#[test]
fn fine_steps_straddle_the_clipping_points() {
    let black = patterns::fine_steps(60, 4, &patterns::NEAR_BLACK_PERCENT, false);
    let white = patterns::fine_steps(60, 4, &patterns::NEAR_WHITE_PERCENT, false);
    assert_eq!((black.y[5], black.y[55]), (16, 27));
    assert_eq!((white.y[5], white.y[55]), (224, 235));
}

#[test]
fn rgb_boxes_carry_known_channel_values() {
    let pic = patterns::rgb_boxes_10(100, 40);
    let px = |x: usize, y: usize| &pic.rgb[(y * 100 + x) * 3..(y * 100 + x) * 3 + 3];
    assert_eq!(px(5, 5), [26, 26, 26]);
    assert_eq!(px(95, 5), [255, 255, 255]);
    assert_eq!(px(95, 15), [255, 0, 0]);
    assert_eq!(px(95, 25), [0, 255, 0]);
    assert_eq!(px(95, 35), [0, 0, 255]);
}

#[test]
fn every_frame_counter_picture_differs_and_reads_back() {
    let mut seen = std::collections::HashSet::new();
    for i in 0..300u32 {
        let pic = patterns::frame_counter(i, 128, 72);
        assert_eq!(patterns::read_frame_counter(&pic), i);
        assert!(seen.insert(pic.y), "frame {i} repeats an earlier picture");
    }
}

#[test]
fn sync_flash_is_one_frame_long() {
    let flashes: Vec<u32> = (0..48).filter(|i| patterns::sync_flash_picture(*i, 24, 16, 16).y[0] == 235).collect();
    assert_eq!(flashes, [24]);
    let beep = patterns::sync_beep(RATE, 2, RATE as usize * 2, RATE as usize, 41);
    let first = beep[0].iter().position(|x| *x != 0.0).unwrap_or(usize::MAX);
    assert!((RATE as usize..RATE as usize + 50).contains(&first));
    assert_eq!(beep[0], beep[1]);
}

#[test]
fn tone_visits_one_channel_at_a_time_at_the_requested_level() {
    let planes = patterns::tone_1k_channels(RATE, 3, 1.0, -20.0);
    for (c, plane) in planes.iter().enumerate() {
        for s in 0..3usize {
            let seg = &plane[s * RATE as usize..(s + 1) * RATE as usize];
            let peak = seg.iter().fold(0f32, |m, x| m.max(x.abs()));
            if s == c {
                assert!((20.0 * f64::from(peak).log10() + 20.0).abs() < 0.01, "peak {peak}");
            } else {
                assert_eq!(peak, 0.0);
            }
        }
    }
}

#[test]
fn pink_noise_hits_its_loudness_and_is_reproducible() {
    for target in [-23.0, -16.0] {
        let a = patterns::pink_noise(RATE, 2, 8.0, 7, target);
        assert!((lufs(&a) - target).abs() < 0.1, "{target}: {}", lufs(&a));
        assert_eq!(a, patterns::pink_noise(RATE, 2, 8.0, 7, target));
    }
    assert_ne!(patterns::pink_noise(RATE, 1, 1.0, 1, -23.0), patterns::pink_noise(RATE, 1, 1.0, 2, -23.0));
}

#[test]
fn silence_gap_is_digital_silence_exactly_where_asked() {
    let planes = patterns::silence_gap(RATE, 2, 6.0, 2.0, 4.0);
    let p = &planes[0];
    assert!(p[2 * RATE as usize..4 * RATE as usize].iter().all(|x| *x == 0.0));
    assert!(p[..2 * RATE as usize].iter().any(|x| *x != 0.0));
    assert!(p[4 * RATE as usize..].iter().any(|x| *x != 0.0));
}

#[test]
fn clipped_tone_has_full_scale_runs() {
    let p = &patterns::clipped_tone(RATE, 1, 1.0)[0];
    assert!(p.iter().all(|x| x.abs() <= 1.0));
    assert!(p.windows(3).filter(|w| w.iter().all(|x| x.abs() == 1.0)).count() > 1000);
}

#[test]
fn broken_copies_are_damaged_as_asked() {
    let data: Vec<u8> = (0..=255).collect();
    assert_eq!(broken::truncate(&data, 10), data[..10]);
    assert_eq!(broken::truncate(&data, 1000), data);
    let bad = broken::corrupt(&data, 100, 4);
    assert_eq!(bad[..100], data[..100]);
    assert_eq!(bad[100..104], [0xA5, 0x5A, 0xA5, 0x5A]);
    assert_eq!(bad[104..], data[104..]);
    assert_eq!(broken::corrupt(&data, 300, 4), data);
}

fn wav(planes: &[Vec<f32>]) -> Vec<u8> {
    let ch = planes.len() as u16;
    let frames = planes.first().map_or(0, Vec::len);
    let data_len = (frames * planes.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&ch.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * u32::from(ch) * 2).to_le_bytes());
    out.extend_from_slice(&(ch * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..frames {
        for p in planes {
            out.extend_from_slice(&((p[i].clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
        }
    }
    out
}

fn write_png(path: &std::path::Path, width: usize, height: usize, color: png::ColorType, data: &[u8]) -> bool {
    let Ok(file) = std::fs::File::create(path) else { return false };
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), width as u32, height as u32);
    enc.set_color(color);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().and_then(|mut w| w.write_image_data(data)).is_ok()
}

/// `cargo xtask fixtures qc`: writes every pattern to `target/fixtures/qc/` (WAV for sound, PNG
/// for pictures; the luma of a picture is written as a grey PNG).
#[test]
#[ignore]
fn generate_fixtures() {
    use cfa4_testkit::fixtures::{fixtures_dir, generate_and_report};
    let dir = fixtures_dir("qc");
    let mut audio: Vec<(&str, Vec<Vec<f32>>)> = vec![
        ("qc.tone-1k", patterns::tone_1k_channels(RATE, 2, 2.0, -20.0)),
        ("qc.pink", patterns::pink_noise(RATE, 2, 20.0, 1, -23.0)),
        ("qc.silence-gap", patterns::silence_gap(RATE, 2, 10.0, 4.0, 6.0)),
        ("qc.clip", patterns::clipped_tone(RATE, 2, 3.0)),
        ("qc.sync-beep", patterns::sync_beep(RATE, 2, RATE as usize * 2, RATE as usize, 41)),
    ];
    for (name, planes) in audio.drain(..) {
        let out = dir.join(format!("{name}.wav"));
        generate_and_report(name, std::slice::from_ref(&out), || cfa4_testkit::fixtures::generate(&out, |tmp| std::fs::write(tmp, wav(&planes)).is_ok()));
    }
    let (w, h) = (640, 360);
    let pics = [
        ("qc.grey-steps-11", patterns::grey_steps_11(w, h, false)),
        ("qc.ramp", patterns::ramp(w, h, false)),
        ("qc.near-black", patterns::fine_steps(w, h, &patterns::NEAR_BLACK_PERCENT, false)),
        ("qc.near-white", patterns::fine_steps(w, h, &patterns::NEAR_WHITE_PERCENT, false)),
        ("qc.frame-counter", patterns::frame_counter(1234, w, h)),
        ("qc.sync-flash", patterns::sync_flash_picture(24, 24, w, h)),
    ];
    for (name, pic) in pics {
        let out = dir.join(format!("{name}.png"));
        generate_and_report(name, std::slice::from_ref(&out), || {
            cfa4_testkit::fixtures::generate(&out, |tmp| write_png(tmp, pic.width, pic.height, png::ColorType::Grayscale, &pic.y))
        });
    }
    let boxes = patterns::rgb_boxes_10(w, h);
    let out = dir.join("qc.rgb-boxes-10.png");
    generate_and_report("qc.rgb-boxes-10", std::slice::from_ref(&out), || {
        cfa4_testkit::fixtures::generate(&out, |tmp| write_png(tmp, boxes.width, boxes.height, png::ColorType::Rgb, &boxes.rgb))
    });
}
