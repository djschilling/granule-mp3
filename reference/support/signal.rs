// SPDX-License-Identifier: LGPL-2.0-or-later
use granule_mp3::{Channels, Config};

/// Deterministic integer-only test signal with silence, transients, aligned
/// channels and stereo differences. Meant for regression tests, not listening.
pub fn signal(config: Config, samples: usize) -> Vec<i16> {
    let mut pcm = Vec::with_capacity(samples * config.channels().count());
    let mut state = 0x1234_5678u32;
    for i in 0..samples {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        let phase = (i % 256) as i32;
        let tone = ((phase - 128).abs() - 64) * 180;
        let noise = (state as i32) >> 19;
        let pos = i % 22050;
        let left = match pos {
            0..1024 => 0,
            1024 => 32000,
            _ => tone + noise / 4,
        };
        pcm.push(left as i16);
        if config.channels() == Channels::Stereo {
            let right = if pos < 11025 { left } else { tone - noise };
            pcm.push(right as i16);
        }
    }
    pcm
}
