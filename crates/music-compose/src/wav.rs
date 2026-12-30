// SPDX-License-Identifier: GPL-3.0-or-later
//! The 24 bit PCM WAV form the Music Studio writes.

/// One sample as 24 bit, little endian. NaN becomes 0.
pub fn wav24_sample(value: f32) -> [u8; 3] {
    let v = (value * 8_388_608.0).round().clamp(-8_388_608.0, 8_388_607.0) as i32;
    let [a, b, c, _] = v.to_le_bytes();
    [a, b, c]
}

/// The header before `data` bytes of 24 bit samples (WAVEFORMATEXTENSIBLE is not needed up to two
/// channels, but players accept the plain form for more as well). An odd `data` length needs one
/// pad byte after the samples.
pub fn wav24_header(rate: u32, channels: u16, data: u32) -> Vec<u8> {
    let block = channels.saturating_mul(3);
    let mut header = b"RIFF".to_vec();
    header.extend_from_slice(&data.saturating_add(36 + (data & 1)).to_le_bytes());
    header.extend_from_slice(b"WAVEfmt ");
    header.extend_from_slice(&16u32.to_le_bytes());
    header.extend_from_slice(&1u16.to_le_bytes());
    header.extend_from_slice(&channels.to_le_bytes());
    header.extend_from_slice(&rate.to_le_bytes());
    header.extend_from_slice(&rate.saturating_mul(u32::from(block)).to_le_bytes());
    header.extend_from_slice(&block.to_le_bytes());
    header.extend_from_slice(&24u16.to_le_bytes());
    header.extend_from_slice(b"data");
    header.extend_from_slice(&data.to_le_bytes());
    header
}
