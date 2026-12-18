// SPDX-License-Identifier: LGPL-2.0-or-later
use super::*;
use crate::{Channels, Config};

// Original per-channel calculation, including the independent peak
// scan, the index sum for each neighborhood and all nine ratio edges.
fn combine(x: f32, y: f32, near: bool) -> f32 {
    let (a, b) = (x.max(y), x.min(y));
    if !near {
        return if a < 31.622776 * b { x + y } else { a };
    }
    if b == 0. {
        return a;
    }
    let edges = [
        1.154782, 1.3335215, 1.5399265, 1.7782794, 2.053525, 2.3713737, 2.7384195, 3.1622777,
        3.6517413,
    ];
    let i = edges.partition_point(|&v| a >= b * v);
    let factor = [
        1.33352, 1.35879, 1.38454, 1.39497, 1.40548, 1.3537, 1.30382, 1.22321, 1.14758, 1.,
    ][i];
    (x + y) * (factor * factor)
}

impl Layout {
    fn scalar_mask(
        &self,
        bins: &[f32],
        scale: f32,
        history: Option<(&mut [[f32; 2]; 64], Block)>,
    ) -> Vec<Mask> {
        let mut data = vec![Mask::default(); self.parts.len()];
        let mut peaks = [0.; 64];
        let mut means = [0.; 64];
        let mut index = [0; 64];
        for (i, p) in self.parts.iter().enumerate() {
            let vals = &bins[p.bins.clone()];
            let mut lanes = [0.; 4];
            let (quads, tail) = vals.as_chunks::<4>();
            for q in quads {
                for j in 0..4 {
                    lanes[j] += q[j];
                }
            }
            let sum = (lanes[0] + lanes[1]) + (lanes[2] + lanes[3]);
            data[i].energy = tail.iter().fold(sum, |a, b| a + b);
            peaks[i] = vals.iter().copied().fold(0., f32::max);
            means[i] = data[i].energy * (vals.len() as f32).recip();
        }
        // Estimate tonality from the peak and mean energies of this
        // partition and its two neighbors.
        for (i, idx) in index.iter_mut().enumerate().take(data.len()) {
            let (lo, hi) = (i.saturating_sub(1), (i + 2).min(data.len()));
            let max = peaks[lo..hi].iter().copied().fold(0., f32::max);
            let avg: f32 = means[lo..hi].iter().sum();
            let count = self.parts[hi - 1].bins.end - self.parts[lo].bins.start;
            if avg > 0. {
                *idx = ((20. * (max * (hi - lo) as f32 - avg) / (avg * (count - 1) as f32))
                    as usize)
                    .min(8);
            }
        }
        let mut history = history;
        for (i, p) in self.parts.iter().enumerate() {
            let mut sum = 0.;
            let mut total = 0;
            for (j, &weight) in p.weights.iter().enumerate() {
                let k = p.first + j;
                let near = i.abs_diff(k) as i32 <= NEAR[index[i]];
                total += index[k];
                sum = combine(sum, weight * (data[k].energy * TONAL[index[k]]), near);
            }
            let avg = 0.5 * TONAL[(1 + 2 * total) / (2 * p.weights.len())];
            let mut t = sum * avg;
            if let Some((past, block)) = &mut history {
                let [prev, older] = past[i];
                past[i] = [t, prev];
                if prev > 0. {
                    t = t.min(2. * prev);
                } else if *block == Block::Short {
                    t = t.min(data[i].energy * 0.3);
                }
                if *block == Block::Long && older > 0. {
                    t = t.min(16. * older);
                }
            }
            data[i].threshold =
                t.min(peaks[i] * p.min * avg).min(data[i].energy) * (p.lower * scale);
        }
        data
    }
}

#[test]
fn combination_matches_at_ratio_edges() {
    for b in [0., 1e-18, 1., 1.0125, 1e15] {
        for edge in [
            1.154782f32,
            1.3335215,
            1.5399265,
            1.7782794,
            2.053525,
            2.3713737,
            2.7384195,
            3.1622777,
            3.6517413,
            31.622776,
        ] {
            let a = b * edge;
            for x in [a.next_down().max(0.), a, a.next_up()] {
                for (x, y) in [(x, b), (b, x)] {
                    assert_eq!(near(x, y).to_bits(), combine(x, y, true).to_bits());
                    assert_eq!(far(x, y).to_bits(), combine(x, y, false).to_bits());
                }
            }
        }
    }
}

#[test]
fn batched_masks_and_history_match_separate_channels() {
    let mut seed = 5599u32;
    for rate in [44100, 48000] {
        for (channels, count) in [(Channels::Mono, 1), (Channels::Stereo, 4)] {
            let p = Profile::new(Config::new(rate, channels, 96).unwrap());
            for n in [256, 1024] {
                let layout = Layout::new(&p, n);
                let mut history = vec![[[1e20; 2]; 64]; count];
                let mut expected = history.clone();
                for (frame, block) in [
                    Block::Long,
                    Block::Short,
                    Block::Start,
                    Block::Stop,
                    Block::Long,
                    Block::Long,
                ]
                .into_iter()
                .enumerate()
                {
                    let bins: Vec<Vec<f32>> = (0..count)
                        .map(|ch| {
                            (0..=n / 2)
                                .map(|k| {
                                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                                    match frame {
                                        0 => 0.,
                                        1 => {
                                            if (k + ch) % 17 == 0 {
                                                1e16
                                            } else {
                                                1e-8
                                            }
                                        }
                                        2 => 1.,
                                        _ => f32::from_bits(0x38000000 + (seed >> 3)),
                                    }
                                })
                                .collect()
                        })
                        .collect();
                    let mut got = vec![[Mask::default(); 64]; count];
                    layout.mask(
                        &bins,
                        0.834,
                        (n == 1024).then_some((&mut history[..], block)),
                        &mut got,
                    );
                    for ch in 0..count {
                        let reference = layout.scalar_mask(
                            &bins[ch],
                            0.834,
                            (n == 1024).then_some((&mut expected[ch], block)),
                        );
                        for (a, b) in got[ch].iter().zip(&reference) {
                            assert_eq!(a.energy.to_bits(), b.energy.to_bits());
                            assert_eq!(a.threshold.to_bits(), b.threshold.to_bits());
                        }
                    }
                    assert_eq!(history, expected);
                }
            }
        }
    }
}
