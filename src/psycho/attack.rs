// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-18. LGPL-2.0-or-later. See NOTICE.md.
// Adapted from LAME psymodel.c, vbrpsy_attack_detection and short_preecho.
use super::{Block, Mask};

#[derive(Clone)]
pub(super) struct Detector {
    peaks: [f32; 9],
    last: usize,
}
impl Default for Detector {
    fn default() -> Self {
        Self {
            peaks: [10.0; 9],
            last: 0,
        }
    }
}

pub(super) struct Attack {
    pub short: bool,
    position: [usize; 4],
    previous: usize,
    factor: [f32; 3],
}

fn highpass(x: &[f32; 1024]) -> [f32; 576] {
    crate::cpu::dispatch(|| highpass_inner(x))
}

#[cfg_attr(target_arch = "x86_64", inline(always))]
fn highpass_inner(x: &[f32; 1024]) -> [f32; 576] {
    // The 21-tap transient detector starts 397 samples into the FFT.
    let x = &x[397..];
    std::array::from_fn(|i| {
        let mut y = x[i + 10];
        for (j, c) in [-0.00851586_f32, 0.0209036, -0.0438162, 0.0931738, -0.313819]
            .into_iter()
            .enumerate()
        {
            y = (2.0 * c).mul_add(x[i + 1 + j * 2] + x[i + 20 - j * 2], y);
        }
        y
    })
}

// Four detector streams share the high-pass output. Track peaks for
// L, R, L + R and L - R together without storing the two derived signals.
fn peaks<const N: usize>(left: &[f32; 576], right: &[f32; 576]) -> [[f32; 9]; N] {
    let mut out = [[0.; 9]; N];
    for (i, (l, r)) in left
        .as_chunks::<64>()
        .0
        .iter()
        .zip(right.as_chunks::<64>().0)
        .enumerate()
    {
        let mut lanes = [[1f32; 8]; N];
        for (lp, rp) in l.as_chunks::<8>().0.iter().zip(r.as_chunks::<8>().0) {
            for j in 0..8 {
                let x = lp[j];
                let y = rp[j];
                let v = [x, y, x + y, x - y];
                for ch in 0..N {
                    lanes[ch][j] = lanes[ch][j].max(v[ch].abs());
                }
            }
        }
        for ch in 0..N {
            out[ch][i] = lanes[ch].into_iter().fold(1., f32::max);
        }
    }
    out
}

pub(super) fn analyze(
    detectors: &mut [Detector],
    pcm: &[[f32; 1024]],
    threshold: f32,
    side: f32,
) -> Vec<Attack> {
    let left = highpass(&pcm[0]);
    if pcm.len() == 1 {
        return vec![detectors[0].detect(peaks::<1>(&left, &left)[0], threshold)];
    }
    let right = highpass(&pcm[1]);
    let levels = peaks::<4>(&left, &right);
    detectors
        .iter_mut()
        .zip(levels)
        .enumerate()
        .map(|(i, (d, p))| d.detect(p, if i == 3 { side } else { threshold }))
        .collect()
}

impl Detector {
    fn detect(&mut self, current: [f32; 9], threshold: f32) -> Attack {
        let mut peaks = [0.; 12];
        peaks[..3].copy_from_slice(&self.peaks[6..]);
        let mut position = [0; 4];
        let mut sums = [0.; 4];
        for i in 0..12 {
            let ratio = if i < 3 {
                peaks[i] / self.peaks[4 + i]
            } else {
                let p = current[i - 3];
                peaks[i] = p;
                let old = peaks[i - 2];
                if p > old {
                    p / old
                } else if old > 10. * p {
                    old / (10. * p)
                } else {
                    0.
                }
            };
            sums[i / 3] += peaks[i];
            if ratio > threshold && position[i / 3] == 0 {
                position[i / 3] = i % 3 + 1;
            }
        }
        self.peaks.copy_from_slice(&peaks[3..]);
        let factor = std::array::from_fn(|i| {
            if peaks[5 + i * 3] * 6. >= sums[i + 1] {
                1.
            } else if peaks[4 + i * 3] * 6. < sums[i + 1] {
                0.25
            } else {
                0.5
            }
        });
        // Reject repeated peaks of similar size in periodic signals.
        for i in 1..4 {
            let (a, b) = (sums[i - 1], sums[i]);
            if a.max(b) < 40000. && a < 1.7 * b && b < 1.7 * a {
                if i == 1 && position[0] <= position[i] {
                    position[0] = 0;
                }
                position[i] = 0;
            }
        }
        let previous = self.last;
        if position[0] <= previous {
            position[0] = 0;
        }
        let short = previous == 3 || position.iter().any(|&v| v != 0);
        for i in 1..4 {
            if position[i - 1] != 0 {
                position[i] = 0;
            }
        }
        self.last = position[2];
        Attack {
            short,
            previous,
            position,
            factor,
        }
    }
}

impl Attack {
    pub fn preecho(&self, current: &mut [Mask], previous: &[Mask]) {
        for (now, old) in current
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(previous.as_chunks::<3>().0)
        {
            let mut last = old[2].threshold;
            let mut earlier = old[1].threshold;
            for (i, band) in now.iter_mut().enumerate() {
                let mut t = band.threshold * 0.8;
                let limit = |x: f32, y: f32, r: f32| {
                    if y > 0. && x < y {
                        (x / y).powf(r) * y
                    } else {
                        y
                    }
                };
                if self.position[i] >= 2 || self.position[i + 1] == 1 {
                    t = limit(last, t, 0.36);
                }
                if self.position[i] == 1 {
                    t = limit(last, t, 0.18);
                } else if (if i == 0 {
                    self.previous
                } else {
                    self.position[i - 1]
                }) == 3
                {
                    t = limit(earlier, t, 0.18);
                }
                band.threshold = t * self.factor[i];
                (earlier, last) = (last, band.threshold);
            }
        }
    }
}

// One granule of lookahead allows a pending stop to become another short block.
pub(super) fn transition(old: Block, short: bool) -> (Block, Block) {
    use Block::*;
    match (old, short) {
        (Long, true) => (Start, Short),
        (_, true) => (Short, Short),
        (Short, false) => (Short, Stop),
        (_, false) => (old, Long),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detector_peaks_match_separate_channel_scans() {
        let mut seed = 0x79124719u32;
        let mut draw = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed as i16) as f32 * 0.95
        };
        let left = highpass(&std::array::from_fn(|_| draw()));
        let other = highpass(&std::array::from_fn(|_| draw()));
        for right in [other, left, left.map(|x| -x), [0.; 576]] {
            let peaks4 = peaks::<4>(&left, &right);
            assert_eq!(peaks::<1>(&left, &right)[0], peaks4[0]);
            let mid = std::array::from_fn(|i| left[i] + right[i]);
            let side = std::array::from_fn(|i| left[i] - right[i]);
            for (p, signal) in peaks4.into_iter().zip([left, right, mid, side]) {
                for (peak, window) in p.iter().zip(signal.as_chunks::<64>().0) {
                    assert_eq!(*peak, window.iter().map(|x| x.abs()).fold(1., f32::max));
                }
            }
        }
    }
}
