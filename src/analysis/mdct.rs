// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-18. LGPL-2.0-or-later. See NOTICE.md.
// Adapted from FLAME/LAME newmdct.c (mdct_sub48, mdct_long, mdct_short),
// lame.c (CBR low-pass defaults).
// Copyright (c) 1999-2000 Takehiro Tominaga. LGPL-2.0-or-later.
use super::{
    Subbands,
    tables::{CA, COS, CS, LONG, SHORT, START, STOP, TAN},
};
use crate::{Channels, Config, quantize::Block};

fn endpoints(config: Config) -> (f32, f32) {
    let bitrate = config.kbps();
    let per_channel = usize::from(bitrate) / config.channels().count();
    let (cutoff, width) = if config.high_profile() {
        (if bitrate == 64 { 18500 } else { 19000 }, 1000)
    } else if per_channel <= 64 {
        (
            match per_channel {
                ..=39 => 17500,
                40..=47 => 18500,
                _ => 20000,
            },
            2000,
        )
    } else {
        // The mono bandwidth multiplier reaches the 20.5 kHz CBR ceiling.
        (
            match (config.channels(), bitrate) {
                (Channels::Stereo, 160) => 17500,
                (Channels::Stereo, 192) => 18600,
                (Channels::Stereo, 224) => 19400,
                (Channels::Stereo, 256) => 19700,
                _ => 20500,
            },
            0,
        )
    };
    let nyquist = config.sample_rate() as f32 * 0.5;
    let lo = (cutoff - width) as f32 / nyquist;
    let hi = cutoff as f32 / nyquist;
    // Snap the transition to representable bands and begin 3/4 band early.
    let stop = (0..32).find(|&i| i as f32 / 31.0 >= hi).unwrap_or(32);
    let first = (0..stop).find(|&i| i as f32 / 31.0 > lo).unwrap_or(stop);
    let from = (first as f32 - 0.75) / 31.0;
    let to = stop as f32 / 31.0;
    (from, to)
}

impl Config {
    pub(crate) fn lowpass_hz(self) -> f32 {
        endpoints(self).1 * 0.5 * self.sample_rate() as f32
    }
}

/// The CBR low-pass response on the 32 analysis bands.
fn lowpass(config: Config) -> [f32; 32] {
    let (from, to) = endpoints(config);
    std::array::from_fn(|i| {
        // The reference multiplies by a single-precision reciprocal here,
        // while the transition endpoints were calculated in double precision.
        let ratio = (i as f32 * (1.0 / 31.0) - from) / (to - from);
        if ratio <= 0.0 {
            1.0
        } else if ratio >= 1.0 {
            0.0
        } else {
            (f64::from(ratio) * std::f64::consts::FRAC_PI_2).cos() as f32
        }
    })
}

/// Hybrid analysis for one channel. The previous granule is retained even
/// when switching windows. Input and output have the same number of values.
#[derive(Clone)]
pub struct Mdct {
    previous: Subbands,
    response: [f32; 32],
}

impl Mdct {
    /// Create a single-channel transform with zero overlap.
    pub fn new(config: Config) -> Self {
        Self {
            previous: [[0.0; 32]; 18],
            response: lowpass(config),
        }
    }

    /// Return 32 consecutive groups of 18 frequency lines. For a short
    /// block each group interleaves three windows (frequency first).
    pub fn transform(&mut self, current: Subbands, block: Block) -> [f32; 576] {
        crate::cpu::dispatch(|| self.transform_inner(current, block))
    }

    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn transform_inner(&mut self, mut current: Subbands, block: Block) -> [f32; 576] {
        let mut lines = [0.0; 576];
        if block == Block::Short {
            for (band, &gain) in self.response.iter().enumerate() {
                if gain == 0. {
                    continue;
                }
                let mut input = [0.; 36];
                for t in 0..18 {
                    input[t] = self.previous[t][band];
                    current[t][band] *= gain;
                    input[18 + t] = current[t][band];
                }
                lines[18 * band..18 * (band + 1)].copy_from_slice(&short(&input));
            }
        } else {
            let window = match block {
                Block::Start => &START,
                Block::Stop => &STOP,
                _ => &LONG,
            };
            for (group, &gains) in self.response.as_chunks::<8>().0.iter().enumerate() {
                if gains[0] == 0. {
                    break;
                }
                let mut input = [Bands::default(); 36];
                for t in 0..18 {
                    input[t] = Bands(self.previous[t].as_chunks::<8>().0[group]);
                    let dst = &mut current[t].as_chunks_mut::<8>().0[group];
                    for (v, gain) in dst.iter_mut().zip(gains) {
                        *v *= gain;
                    }
                    input[18 + t] = Bands(*dst);
                }
                let values = long_bands(&input, window);
                for (j, &gain) in gains.iter().enumerate() {
                    if gain == 0. {
                        break;
                    }
                    let out = &mut lines.as_chunks_mut::<18>().0[8 * group + j];
                    for (dst, src) in out.iter_mut().zip(values.iter()) {
                        *dst = src.0[j];
                    }
                }
            }
        }
        self.previous = current;
        if block != Block::Short {
            // Include the first muted band. Its boundary still receives
            // energy from the preceding band during alias reduction.
            // The final eight lines of one band and first eight of the
            // next are disjoint from the neighboring boundaries.
            for pair in lines[10..].as_chunks_mut::<18>().0 {
                let mut low: [f32; 8] = pair[..8].try_into().unwrap();
                low.reverse();
                let high: [f32; 8] = pair[8..16].try_into().unwrap();
                for k in 0..8 {
                    pair[7 - k] = low[k].mul_add(CS[k], high[k] * CA[k]);
                    pair[8 + k] = (-low[k]).mul_add(CA[k], high[k] * CS[k]);
                }
            }
        }
        lines
    }
}

// Three overlapping 12-point transforms start at offsets 6, 12 and 18.
// The folded window includes the scale of the polyphase filter.
#[cfg_attr(target_arch = "x86_64", inline(always))]
fn short(x: &[f32; 36]) -> [f32; 18] {
    const TRIG: f64 = 1.907525191737281e-11;
    const MID: f64 = 2.069978111953089e-11;
    const ROOT3_HALF: f64 = 0.8660254037844387;
    let mut out = [0.0; 18];
    for window in 0..3 {
        let start = 6 * (window + 1);
        let mut a = [0.0_f32; 6];
        for (i, &w) in SHORT.iter().enumerate() {
            a[i] = x[start + i].mul_add(w, -x[start + 5 - i]);
            a[i + 3] = x[start + 11 - i].mul_add(w, x[start + 6 + i]);
        }
        let c0 = a[2].mul_add(SHORT[0], -a[5]);
        let c1 = a[0].mul_add(SHORT[2], -a[3]);
        let s0 = a[5].mul_add(SHORT[0], a[2]);
        let s1 = a[3].mul_add(SHORT[2], a[0]);
        // The intermediate tc0 and ts0 are stored as FLOAT before
        // entering the final double-precision butterfly.
        let middle = |v: f32| f64::from((f64::from(v) * MID) as f32);
        let c = middle(a[1].mul_add(SHORT[1], -a[4]));
        let s = middle(a[4].mul_add(SHORT[1], a[1]));
        let cp = f64::from(c0 + c1) * TRIG;
        let sp = f64::from(s0 + s1) * TRIG;
        let cm = (f64::from(c0 - c1) * ROOT3_HALF * TRIG) as f32;
        let sm = (f64::from(s1 - s0) * ROOT3_HALF * TRIG) as f32;
        let odd = (sp * 0.5 + s) as f32;
        let even = (cp * 0.5 - c) as f32;
        for (k, v) in [
            (cp + c) as f32,
            cm - odd,
            cm + odd,
            even + sm,
            even - sm,
            (s - sp) as f32,
        ]
        .into_iter()
        .enumerate()
        {
            out[3 * k + window] = v;
        }
    }
    out
}

// Eight adjacent subbands use identical windows and transform factors.
// Keeping them together preserves the scalar reduction order in each lane.
#[derive(Clone, Copy, Default)]
struct Bands([f32; 8]);
impl std::ops::Add for Bands {
    type Output = Self;
    #[inline]
    fn add(self, rhs: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] + rhs.0[i]))
    }
}
impl std::ops::Sub for Bands {
    type Output = Self;
    #[inline]
    fn sub(self, rhs: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] - rhs.0[i]))
    }
}
impl std::ops::Neg for Bands {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        Self(self.0.map(|x| -x))
    }
}
impl std::ops::Mul<f32> for Bands {
    type Output = Self;
    #[inline]
    fn mul(self, rhs: f32) -> Self {
        Self(self.0.map(|x| x * rhs))
    }
}
impl Bands {
    #[inline]
    fn mul_add(self, scale: f32, offset: Self) -> Self {
        Self(std::array::from_fn(|i| {
            self.0[i].mul_add(scale, offset.0[i])
        }))
    }
}

#[cfg(test)]
fn long(x: &[f32; 36], window: &[f32; 36]) -> [f32; 18] {
    long_bands(&x.map(|v| Bands([v; 8])), window).map(|v| v.0[0])
}

#[cfg_attr(target_arch = "x86_64", inline(always))]
fn long_bands(x: &[Bands; 36], window: &[f32; 36]) -> [Bands; 18] {
    let mut v = [Bands::default(); 18];
    for i in 0..9 {
        let a = x[35 - i].mul_add(window[27 + i], x[i + 18] * window[i + 18]);
        let b = (-x[17 - i]).mul_add(window[9 + i], x[i] * window[i]);
        v[i] = (-b).mul_add(TAN[i], a);
        v[i + 9] = a.mul_add(TAN[i], b);
    }
    transform18(v)
}

// Factored 18-point transform. The two nine-point halves supply pairs
// of spectral lines with opposite signs for the sine term.
#[cfg_attr(target_arch = "x86_64", inline(always))]
fn transform18(v: [Bands; 18]) -> [Bands; 18] {
    let [c0, c1, c2, c3, c4, c5, c6, c7] = COS;
    let mut out = [Bands::default(); 18];
    let mut pair = |k: usize, c: Bands, s: Bands| {
        out[k] = c + s;
        out[k + 1] = c - s;
    };
    let a = v[17] - v[9];
    let b = (v[16] - v[10]) * c6;
    let c = v[15] - v[11];
    let d = v[14] - v[12];
    let e = v[0] + v[8];
    let f = v[1] + v[7];
    let g = v[2] + v[6];
    let h = v[3] + v[5];
    let sum = e + g - h;
    let diff = f - v[4];
    pair(5, (a - c - d) * c6, sum.mul_add(c7, diff));
    let f = f.mul_add(c7, v[4]);
    pair(
        1,
        d.mul_add(c2, c.mul_add(c1, a.mul_add(c0, b))),
        h.mul_add(c3, (-g).mul_add(c5, (-e).mul_add(c4, f))),
    );
    pair(
        9,
        d.mul_add(c0, (-c).mul_add(c2, a * c1 - b)),
        h.mul_add(c4, (-g).mul_add(c3, (-e).mul_add(c5, f))),
    );
    pair(
        13,
        (-d).mul_add(c1, c.mul_add(c0, a * c2 - b)),
        (-h).mul_add(c5, g.mul_add(c4, e * c3 - f)),
    );

    let a = v[8] - v[0];
    let b = (v[7] - v[1]) * c6;
    let c = v[6] - v[2];
    let d = v[5] - v[3];
    let e = v[17] + v[9];
    let f = v[16] + v[10];
    let g = v[15] + v[11];
    let h = v[14] + v[12];
    let even = e + g + h;
    let mid = f + v[13];
    pair(11, even * c7 - mid, (a - c + d) * c6);
    let f = (-f).mul_add(c7, v[13]);
    pair(
        3,
        h.mul_add(c5, g.mul_add(c4, e * c3 - f)),
        d.mul_add(c1, c.mul_add(c0, a.mul_add(c2, b))),
    );
    pair(
        7,
        (-h).mul_add(c4, (-g).mul_add(c3, (-e).mul_add(c5, f))),
        (-d).mul_add(c0, (-c).mul_add(c2, a.mul_add(c1, b))),
    );
    pair(
        15,
        (-h).mul_add(c3, (-g).mul_add(c5, (-e).mul_add(c4, f))),
        (-d).mul_add(c2, c.mul_add(c1, a * c0 - b)),
    );
    out[0] = even + mid;
    out[17] = sum - diff;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    // Check every column of the linear transform against the direct MDCT
    // definition, independently of the folded windows and cosine tables.
    fn basis(n: usize, k: usize, size: usize, window: f64) -> f64 {
        let angle = PI / size as f64 * (n as f64 + 0.5 + size as f64 / 2.0) * (k as f64 + 0.5);
        let normalization = 2.384e-6 / (16384.0 * size as f64);
        normalization * window * angle.cos()
    }

    fn sine(i: usize, size: usize) -> f64 {
        (PI * (i as f64 + 0.5) / size as f64).sin()
    }

    fn start(i: usize) -> f64 {
        match i {
            0..18 => sine(i, 36),
            18..24 => 1.0,
            24..30 => sine(i - 18, 12),
            _ => 0.0,
        }
    }

    #[test]
    fn adjacent_subbands_keep_distinct_basis_vectors() {
        for window in [&LONG, &START, &STOP] {
            for start in (0..36).step_by(8) {
                let input = std::array::from_fn(|i| {
                    Bands(std::array::from_fn(|lane| {
                        f32::from(i == (start + lane) % 36)
                    }))
                });
                let actual = long_bands(&input, window);
                for lane in 0..8 {
                    let expected = long(&input.map(|v| v.0[lane]), window);
                    assert_eq!(
                        actual.map(|v| v.0[lane].to_bits()),
                        expected.map(f32::to_bits)
                    );
                }
            }
        }
    }

    #[test]
    fn folded_windows_match_the_direct_mdct() {
        for n in 0..36 {
            let mut x = [0.0; 36];
            x[n] = 1.0;
            for (window, gain) in [
                (&LONG, sine(n, 36)),
                (&START, start(n)),
                (&STOP, start(35 - n)),
            ] {
                for (k, v) in long(&x, window).into_iter().enumerate() {
                    let expected = basis(n, k, 18, gain);
                    assert!(
                        (f64::from(v) - expected).abs() < 3e-18,
                        "long {n} {k} {v} vs {expected}"
                    );
                }
            }
            for (i, v) in short(&x).into_iter().enumerate() {
                let offset = 6 + 6 * (i % 3);
                let expected = if (offset..offset + 12).contains(&n) {
                    basis(n - offset, i / 3, 6, sine(n - offset, 12))
                } else {
                    0.0
                };
                assert!(
                    (f64::from(v) - expected).abs() < 6e-18,
                    "short {n} {i} {v} vs {expected}"
                );
            }
        }
    }
}
