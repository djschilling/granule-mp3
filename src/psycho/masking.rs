// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-18. LGPL-2.0-or-later. See NOTICE.md.
// Adapted from FLAME flame_quant.h, fq_geom_init and fq_mask_model_ex.
// LGPL-2.0-or-later.
use super::{Block, Config};
use crate::math::{exp2, log2};

pub(super) struct BandEnergy {
    pub energy: f32,
    pub peak: f32,
    pub floor: f32,
    pub factor: f32,
    pub cap: f32,
}

struct Band {
    tonality: Tonality,
    width: f32,
    high_gain: f32,
    start: usize,
    weights: Box<[f32]>,
}

pub(super) struct Spreading {
    windows: usize,
    bands: Vec<Band>,
}

// FLAME uses single precision here, unlike the FFT partition layout.
pub(crate) fn bark(f: f32) -> f32 {
    13. * (0.00076 * f).atan() + 3.5 * (f / 7500.).powi(2).atan()
}

// Two of the three logarithms depend only on the band width. Cache
// their values in each layout, retaining the original division order.
pub(crate) struct Tonality {
    lines: f32,
    noise: f32,
    range: f32,
}

impl Tonality {
    pub(crate) fn new(lines: f32) -> Self {
        let noise = 0.58 + std::f32::consts::LN_2 * log2(lines);
        let tone = (0.7 * lines).max(1.3 * noise);
        Self {
            lines,
            noise,
            range: log2(tone / noise),
        }
    }

    pub(crate) fn measure(&self, peak: f32, energy: f32) -> f32 {
        if self.lines < 4. || energy <= 0. {
            return 0.;
        }
        self.strength(peak, energy)
    }

    #[inline]
    fn strength(&self, peak: f32, energy: f32) -> f32 {
        (log2(peak * self.lines / (energy * self.noise)) / self.range).clamp(0., 1.)
    }
}

impl Spreading {
    pub fn new(config: Config, block: Block) -> Self {
        let edges = config.band_edges(block);
        let hz = config.sample_rate() as f32 / (2 * edges.last().unwrap()) as f32;
        let offset = match usize::from(config.kbps()) / config.channels().count() {
            ..=48 => 0.,
            49..=64 => -2.,
            _ => -3.,
        };
        let center = |e: &[usize]| bark(0.5 * (e[0] as f32 * hz + e[1] as f32 * hz));
        let bands = edges
            .windows(2)
            .map(|e| {
                let z = center(e);
                let weights: Vec<_> = edges
                    .windows(2)
                    .map(|other| {
                        let dz = z - center(other);
                        let attenuation = if dz >= 0. { 8. * dz } else { -20. * dz };
                        if attenuation < 80. {
                            10f32.powf(-0.1 * attenuation)
                        } else {
                            0.
                        }
                    })
                    .collect();
                // The attenuation cutoff leaves one contiguous nonzero
                // interval around the band itself. Keep frequency order.
                let start = weights.iter().position(|&x| x != 0.).unwrap();
                let end = weights.iter().rposition(|&x| x != 0.).unwrap();
                Band {
                    tonality: Tonality::new((e[1] - e[0]) as f32),
                    width: bark(e[1] as f32 * hz) - bark(e[0] as f32 * hz),
                    high_gain: 10f32.powf(0.1 * offset * ((z - 18.) / 5.5).clamp(0., 1.)),
                    start,
                    weights: weights[start..=end].into(),
                }
            })
            .collect();
        Self {
            windows: if block == Block::Short { 3 } else { 1 },
            bands,
        }
    }

    #[inline]
    fn effective(&self, data: &[BandEnergy]) -> [f32; 39] {
        let w = self.windows;
        let mut effective = [0.; 39];
        // Our exp2 polynomial has a non-unit constant term. Preserve
        // that exact multiplier for windows without tonal attenuation.
        let flat = exp2(0.);
        if w == 1 {
            // Select the silent lanes after the logarithm so neighboring
            // bands can share the polynomial evaluation. Their gain is
            // exactly exp2(0), including the non-unit constant above.
            for ((d, b), out) in data.iter().zip(&self.bands).zip(&mut effective) {
                let t = &b.tonality;
                let v = t.strength(d.peak, d.energy);
                let tonal = if (t.lines >= 4.) & (d.energy > 1e-20) {
                    v
                } else {
                    0.
                };
                *out = d.energy * exp2(-0.3321928 * 8. * tonal);
            }
        } else {
            for (d, out) in data.iter().zip(&mut effective) {
                *out = d.energy * flat;
            }
        }

        effective
    }

    // Short blocks interleave three independent windows per frequency
    // band. Reuse each weight while keeping each window's sum in order.
    fn spread<const W: usize>(&self, effective: &[f32; 39]) -> [f32; 39] {
        let mut shape = [0.; 39];
        let energy = effective.as_chunks::<W>().0;
        for (band, out) in self.bands.iter().zip(shape.as_chunks_mut::<W>().0) {
            let mut sum = [0.; W];
            for (&weight, windows) in band.weights.iter().zip(&energy[band.start..]) {
                for i in 0..W {
                    sum[i] += weight * windows[i];
                }
            }
            *out = sum;
        }
        shape
    }

    pub fn blend(&self, data: &[BandEnergy], base: &[f32]) -> Vec<f32> {
        crate::cpu::dispatch(|| self.blend_inner(data, base))
    }

    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn blend_inner(&self, data: &[BandEnergy], base: &[f32]) -> Vec<f32> {
        let w = self.windows;
        let effective = self.effective(data);
        // Spread only within each window. Normalize the geometric mean
        // over audible bands of all windows together, weighted by Bark width.
        let mut shape = if w == 1 {
            self.spread::<1>(&effective)
        } else {
            self.spread::<3>(&effective)
        };
        let mut log_base = [0.; 39];
        let (mut width, mut delta) = (0., 0.);
        for (i, d) in data.iter().enumerate() {
            let b = &self.bands[i / w];
            shape[i] *= d.factor;
            if d.energy > d.floor && base[i] < d.energy {
                log_base[i] = log2(base[i]);
                if shape[i] > 0. {
                    width += b.width;
                    delta += b.width * (log_base[i] - log2(shape[i].max(d.floor)));
                }
            }
        }
        let scale = if width > 0. { exp2(delta / width) } else { 1. };
        data.iter()
            .enumerate()
            .map(|(i, d)| {
                let t = if d.energy > d.floor && base[i] < d.energy {
                    let local = (shape[i] * scale).max(d.floor);
                    exp2(0.6 * log_base[i] + 0.4 * log2(local)).min(d.energy * d.cap)
                } else {
                    base[i]
                };
                t * self.bands[i / w].high_gain
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Channels;

    #[test]
    fn grouped_spreading_matches_individual_window_sums() {
        for rate in [44100, 48000] {
            for block in [Block::Long, Block::Short] {
                let config = Config::new(rate, Channels::Stereo, 128).unwrap();
                let layout = Spreading::new(config, block);
                let w = layout.windows;
                let data: Vec<_> = (0..layout.bands.len() * w)
                    .map(|i| {
                        let energy = [0., 1e-20f32, 1e-20f32.next_up(), 1e-9, 1., 1e5][i % 6];
                        BandEnergy {
                            energy,
                            peak: energy * 0.25,
                            floor: 1e-12,
                            factor: 0.6,
                            cap: 1.,
                        }
                    })
                    .collect();
                let effective = layout.effective(&data);
                let shape = if w == 1 {
                    layout.spread::<1>(&effective)
                } else {
                    layout.spread::<3>(&effective)
                };
                for (i, d) in data.iter().enumerate() {
                    let b = &layout.bands[i / w];
                    let tonal = if w == 1 && d.energy > 1e-20 {
                        b.tonality.measure(d.peak, d.energy)
                    } else {
                        0.
                    };
                    let expected = d.energy * exp2(-0.3321928 * 8. * tonal);
                    assert_eq!(effective[i].to_bits(), expected.to_bits());
                    let first = b.start * w + i % w;
                    let sum: f32 = b
                        .weights
                        .iter()
                        .zip(effective[first..].iter().step_by(w))
                        .map(|(x, e)| x * e)
                        .sum();
                    assert_eq!(shape[i].to_bits(), sum.to_bits());
                }
            }
        }
    }

    #[test]
    fn short_window_spread_preserves_polynomial_at_zero() {
        let config = Config::new(48000, Channels::Stereo, 96).unwrap();
        let layout = Spreading::new(config, Block::Short);
        let data: Vec<_> = (0..39)
            .map(|i| BandEnergy {
                energy: if i == 16 { 1e4 } else { 1. + i as f32 },
                peak: 1.,
                floor: 0.01,
                factor: 0.123,
                cap: 1.,
            })
            .collect();
        for (d, e) in data.iter().zip(layout.effective(&data)) {
            assert_eq!(
                e.to_bits(),
                (d.energy * exp2(-0.3321928 * 8. * 0.)).to_bits()
            );
        }
        let base = [0.125; 39];
        let mut dense = Spreading::new(config, Block::Short);
        for b in &mut dense.bands {
            let mut weights = vec![0.; 13];
            weights[b.start..b.start + b.weights.len()].copy_from_slice(&b.weights);
            b.start = 0;
            b.weights = weights.into_boxed_slice();
        }
        let got = layout.blend(&data, &base);
        assert_eq!(got, dense.blend(&data, &base));
    }
}
