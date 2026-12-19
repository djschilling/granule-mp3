// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-18. LGPL-2.0-or-later. See NOTICE.md.
// Adapted from FLAME/LAME newmdct.c (window_subband) and encoder.c.
// Copyright (c) 1999-2000 Takehiro Tominaga. LGPL-2.0-or-later.
use super::tables::{CENTER, WINDOW};
use crate::Config;
use std::f64::consts::SQRT_2;

/// Eighteen time slots of 32 subbands in ascending frequency order.
/// The odd-band inversion is already compensated. No low-pass applied yet.
pub type Subbands = [[f32; 32]; 18];

// ENCDELAY - MDCTDELAY. The first 480 samples of this delay line
// provide the polyphase overlap. The remaining 48 align the MDCT.
const DELAY: usize = 576 - 48;

/// One channel's stateful MPEG-1 analysis filterbank.
#[derive(Clone)]
pub struct Filterbank {
    gain: f32,
    history: [f32; DELAY],
}

impl Config {
    pub(crate) fn pcm_gain(self) -> f32 {
        // Input headroom used by the CBR presets in LAME presets.c.
        // This depends on the total bitrate, even with two channels.
        match self.kbps() {
            ..=160 => 0.95,
            192 => 0.97,
            224 => 0.98,
            _ => 1.0,
        }
    }
}

impl Filterbank {
    /// Create a single-channel filterbank with zeroed input history.
    pub fn new(config: Config) -> Self {
        let gain = config.pcm_gain();
        Self {
            history: [0.0; DELAY],
            gain,
        }
    }

    /// Consume exactly one granule of signed PCM at the output sample rate.
    #[cfg(any(test, feature = "unstable-internals"))]
    pub fn analyze(&mut self, pcm: &[i16; 576]) -> Subbands {
        self.analyze_pcm(pcm)
    }

    pub(super) fn analyze_pcm<T: Copy + Into<f32>>(&mut self, pcm: &[T; 576]) -> Subbands {
        let mut input = [0.0; DELAY + 576];
        input[..DELAY].copy_from_slice(&self.history);
        for (dst, &x) in input[DELAY..].iter_mut().zip(pcm) {
            *dst = x.into() * self.gain;
        }
        self.history.copy_from_slice(&input[576..]);
        std::array::from_fn(|slot| {
            let start = 32 * slot;
            let mut bands = window(input[start..start + 512].try_into().unwrap());
            if slot % 2 == 1 {
                for x in bands.iter_mut().skip(1).step_by(2) {
                    *x = -*x;
                }
            }
            bands
        })
    }
}

// The paired polyphase sums use the symmetry of the 512-tap analysis
// window. The last tap is zero. Each row also contains two DCT factors.
fn window(x: &[f32; 512]) -> [f32; 32] {
    crate::cpu::dispatch(|| window_inner(x))
}

#[cfg_attr(target_arch = "x86_64", inline(always))]
fn window_inner(x: &[f32; 512]) -> [f32; 32] {
    let mut a = [0.0; 32];
    // Transpose the prototype once at compile time. This exposes
    // adjacent input samples in each of the 16 multiply-add passes.
    const TAPS: [[f32; 16]; 18] = {
        let mut taps = [[0.; 16]; 18];
        let mut r = 0;
        while r < 15 {
            let mut k = 0;
            while k < 18 {
                taps[k][r] = WINDOW[r][k];
                k += 1;
            }
            r += 1;
        }
        taps
    };
    // Reverse the coefficient order instead of striding backwards through
    // the PCM. Flip the accumulated lanes only when the direction changes.
    let mut s: [f32; 16] = std::array::from_fn(|r| x[r].mul_add(TAPS[0][r], 0.));
    let mut t: [f32; 16] = std::array::from_fn(|r| x[495 + r].mul_add(TAPS[0][15 - r], 0.));
    for (i, w) in TAPS[..8].iter().enumerate().skip(1) {
        for r in 0..16 {
            s[r] = x[r + 64 * i].mul_add(w[r], s[r]);
            t[r] = x[495 + r - 64 * i].mul_add(w[15 - r], t[r]);
        }
    }
    s.reverse();
    t.reverse();
    for (i, w) in TAPS[8..16].iter().enumerate() {
        for r in 0..16 {
            s[r] = x[15 + r + 64 * i].mul_add(w[15 - r], s[r]);
            t[r] = (-x[480 + r - 64 * i]).mul_add(w[r], t[r]);
        }
    }
    s.reverse();
    for r in 0..16 {
        let s = s[r] * TAPS[16][r];
        a[2 * r] = t[r] + s;
        a[2 * r + 1] = (t[r] - s) * TAPS[17][r];
    }

    let mut t = x[255] * CENTER[0];
    for i in 1..8 {
        let right = x[255 + 32 * i];
        let pair = x[255 - 32 * i] + if i % 2 == 0 { right } else { -right };
        t = pair.mul_add(CENTER[i], t);
    }
    let mut s = 0.0;
    for i in 0..4 {
        s = x[239 - 64 * i].mul_add(CENTER[i + 8], s);
    }
    for i in 0..3 {
        s = (-x[303 + 64 * i]).mul_add(CENTER[i + 12], s);
    }
    s -= x[495];
    let (u, v) = (s - t, s + t);
    let (even, odd) = (a[14], a[15] - a[14]);
    a[31] = v + even;
    a[30] = u + odd;
    a[15] = u - odd;
    a[14] = v - even;
    cosine_modulation(a)
}

// Tominaga's factored 32-point cosine modulation. Intermediate results
// stay in the butterfly permutation until the final sum/difference stage.
const ORDER: [usize; 32] = [
    0, 1, 16, 17, 8, 9, 24, 25, 4, 5, 20, 21, 12, 13, 28, 29, 2, 3, 18, 19, 10, 11, 26, 27, 6, 7,
    22, 23, 14, 15, 30, 31,
];

fn butterfly(a: &mut [f32; 32], i: usize, j: usize, scale: f32) {
    (a[i], a[j]) = (a[i] + a[j], (a[j] - a[i]) * scale);
}

// LAME's SQRT2 constant is double precision. Rounding the factor
// before multiplication adds leakage when forming a quiet side channel.
fn diagonal(a: &mut [f32; 32], i: usize, j: usize, scale: f64) {
    (a[i], a[j]) = (a[i] + a[j], (f64::from(a[j] - a[i]) * scale) as f32);
}

fn differences(a: &mut [f32; 32], order: &[usize]) {
    for pair in order.windows(2) {
        a[pair[1]] -= a[pair[0]];
    }
}

fn cosine_modulation(mut a: [f32; 32]) -> [f32; 32] {
    for i in (0..14).step_by(2) {
        if i == 6 {
            diagonal(&mut a, 6, 22, SQRT_2);
            let d = f64::from(a[23] - a[7]);
            a[7] += a[23];
            a[23] = (d * SQRT_2 - f64::from(a[7])) as f32;
            continue;
        }
        let scale = WINDOW[13 - i][17];
        butterfly(&mut a, i, 28 - i, scale);
        butterfly(&mut a, i + 1, 29 - i, scale);
    }
    differences(&mut a, &[6, 7, 22, 23]);
    for (i, j) in [(31, 6), (30, 7), (15, 22), (14, 23)] {
        butterfly(&mut a, i, j, -1.0);
    }

    let (c3, c11) = (WINDOW[3][17], WINDOW[11][17]);
    for i in 0..2 {
        butterfly(&mut a, 20 + i, 24 + i, c3);
        butterfly(&mut a, 4 + i, 8 + i, -c3);
        butterfly(&mut a, i, 12 + i, -c11);
        butterfly(&mut a, 16 + i, 28 + i, if i == 0 { -c11 } else { c11 });
        diagonal(&mut a, 2 + i, 10 + i, -SQRT_2);
        diagonal(&mut a, 18 + i, 26 + i, SQRT_2);
        a[26 + i] -= a[18 + i];
    }
    a[19] -= a[3];
    a[3] -= a[2];
    a[11] -= a[19];
    a[18] -= a[3];
    a[27] -= a[11];
    a[19] -= a[18];
    differences(&mut a, &[19, 10, 11, 26, 27]);
    for (i, j) in [
        (31, 2),
        (30, 3),
        (15, 18),
        (14, 19),
        (23, 10),
        (22, 11),
        (7, 26),
        (6, 27),
    ] {
        butterfly(&mut a, i, j, -1.0);
    }
    for i in [0, 1, 16, 17] {
        diagonal(&mut a, i, i + 4, -SQRT_2);
    }
    a[28] = -a[28];
    for i in [8, 9, 24, 25] {
        diagonal(&mut a, i, i + 4, SQRT_2);
        a[i + 4] -= a[i];
    }
    differences(&mut a, &[16, 24, 20, 28]);
    differences(&mut a, &[17, 25, 21, 29]);
    differences(&mut a, &[1, 17, 9, 25, 5, 21, 13, 29]);
    differences(&mut a, &ORDER[..16]);
    for &i in &ORDER[..16] {
        butterfly(&mut a, i, 31 - i, 1.0);
    }
    std::array::from_fn(|i| a[ORDER[i]])
}
