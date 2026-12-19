// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-18. LGPL-2.0-or-later. See NOTICE.md.
// Adapted from LAME presets.c, util.c, encoder.c and quantize_pvt.c.
// LGPL-2.0-or-later.
use super::{
    Block, Config, Mask,
    masking::{BandEnergy, Spreading},
};

pub(crate) struct Profile {
    pub config: Config,
    pub attack: f32,
    pub side_attack: f32,
    pub msfix: f32,
    pub offset: f32,
    curve: f64,
    cap: f32,
    side_cap: f32,
}

impl Profile {
    pub fn new(config: Config) -> Self {
        let rate = config.kbps();
        let per = usize::from(rate) / config.channels().count();
        let (curve, offset) = match rate {
            32 => (11., 15.),
            40 | 48 => (11., 10.),
            56 => (11., 6.),
            64 => (11., 2.),
            80 => (8., 0.),
            96 => (5.5, -1.),
            112 => (4.5, -2.),
            128 => (4., -3.),
            160 => (3.5, -5.),
            192 => (3., -7.),
            224 => (2., -9.),
            256 => (1., -10.),
            _ => (0., -12.),
        };
        let attack = match per {
            ..=55 => 15.,
            56..=63 => 8.,
            64 => 6.,
            _ => match rate {
                ..=112 => 6.6,
                128 => 6.4,
                160 => 6.,
                192 => 5.6,
                _ => 5.2,
            },
        };
        let side_attack = match rate {
            ..=112 => 145.,
            128 => 140.,
            160 => 135.,
            _ => 125.,
        };
        let msfix = if rate >= 160 { 1. } else { 3.5 };
        let cap = 10f32.powf(if per <= 64 { -1.2 } else { -0.9 });
        Self {
            config,
            attack,
            side_attack,
            curve,
            offset,
            msfix,
            cap,
            side_cap: if (33..=64).contains(&per) {
                10f32.powf(-0.8)
            } else {
                10f32.powf(-0.9)
            },
        }
    }

    pub fn hearing(&self, hz: f32) -> f32 {
        let f = f64::from((hz * 0.001).clamp(0.1, 24.));
        (3.64 * f.powf(-0.8) - 6.8 * (-0.6 * (f - 3.4).powi(2)).exp()
            + 6. * (-0.15 * (f - 8.7).powi(2)).exp()
            + (0.6 + 0.04 * self.curve) * 0.001 * f.powi(4)) as f32
    }
}

struct HearingBand {
    above_floor: f32,
    ath: f32,
    factor: f32,
    high: bool,
}

pub(crate) struct Hearing {
    weights: Vec<f32>,
    long: Vec<HearingBand>,
    short: Vec<HearingBand>,
    floor: f32,
    pub adjust: f32,
    last_adjust: [f32; 2],
    limit: f32,
    decay: f32,
    spreading: [Spreading; 2],
}

impl Hearing {
    pub fn new(p: &Profile) -> Self {
        let rate = p.config.sample_rate() as f32;
        let mut weights: Vec<_> = (1..=512)
            .map(|i| 10f32.powf(-0.1 * p.hearing(rate * i as f32 / 1024.)))
            .collect();
        let total: f32 = weights.iter().sum();
        for w in &mut weights {
            *w /= total;
        }
        let floor = p.hearing(3410.) - 100. + p.offset;
        let bands = |block| {
            let edges = p.config.band_edges(block);
            let scale = rate / (2 * edges.last().unwrap()) as f32;
            edges
                .windows(2)
                .enumerate()
                .map(|(b, e)| {
                    let ath = (e[0]..e[1])
                        .map(|i| p.hearing(i as f32 * scale))
                        .fold(f32::INFINITY, f32::min);
                    let a = 10f32.powf((ath - 100. + p.offset) * 0.1);
                    let x = if block == Block::Short {
                        a * (e[1] - e[0]) as f32
                    } else {
                        a
                    };
                    let db = if block == Block::Short {
                        match b {
                            0..=2 => -2.,
                            3..=6 => -1.,
                            7..=11 => -0.05,
                            _ => 0.5,
                        }
                    } else {
                        match b {
                            0..=6 => -0.5,
                            7..=13 => -0.25,
                            14..=20 => -0.025,
                            _ => 0.5,
                        }
                    };
                    let factor = 10f32.powf(db * 0.1);
                    HearingBand {
                        ath: 0.,
                        above_floor: ath_log2(x) * 3.0103 - floor,
                        factor,
                        high: e[0] * p.config.sample_rate() as usize
                            >= 3000 * 2 * edges.last().unwrap(),
                    }
                })
                .collect()
        };
        Self {
            spreading: [
                Spreading::new(p.config, Block::Long),
                Spreading::new(p.config, Block::Short),
            ],
            weights,
            long: bands(Block::Long),
            short: bands(Block::Short),
            floor,
            adjust: 0.01,
            last_adjust: [f32::NAN; 2],
            limit: 1.,
            decay: 10f32.powf(-19200. / rate),
        }
    }

    pub fn loudness(&self, energy: &[Vec<f32>], channels: usize) -> f32 {
        energy[..channels]
            .iter()
            .map(|bins| {
                bins.iter()
                    .zip(&self.weights)
                    .map(|(x, w)| x * w)
                    .sum::<f32>()
            })
            .sum::<f32>()
            / (channels as f32 * 14752. * 14752. * 512.)
    }

    pub fn update(&mut self, loudness: f32) {
        let limit = (31.98 * loudness + 0.000625).min(1.);
        if self.adjust >= limit {
            self.adjust = (self.adjust * (0.925 + 0.075 * limit)).max(limit);
        } else {
            self.adjust = self.adjust.max(limit.min(self.limit));
        }
        self.limit = limit;
    }

    pub fn thresholds(
        &mut self,
        p: &Profile,
        block: Block,
        bands: &[Vec<f32>],
        mask: &[Mask],
        side: bool,
    ) -> (Vec<f32>, Vec<f32>) {
        let cap = if side { p.side_cap } else { p.cap };
        let short = block == Block::Short;
        let layout = if short {
            &mut self.short
        } else {
            &mut self.long
        };
        // Both granules and both stereo channels share the same ATH
        // adjustment. Short windows of a band also share that floor.
        let saved = &mut self.last_adjust[usize::from(short)];
        if *saved != self.adjust {
            let slope = (1. + ath_log2(self.adjust * self.adjust) * (3.0103 / 90.30873)).max(0.);
            for b in layout.iter_mut() {
                b.ath = adjusted(slope, b.above_floor, self.floor);
            }
            *saved = self.adjust;
        }
        let mut energies = Vec::with_capacity(bands.len());
        let mut result = Vec::with_capacity(bands.len());
        for (i, (lines, m)) in bands.iter().zip(mask).enumerate() {
            let b = if short { i / 3 } else { i };
            let band = &layout[b];
            let factor = band.factor;
            let ath = band.ath;
            let floor = ath * factor;
            let mut peak = 0f32;
            let mut energy = 0.;
            let mut clipped = f64::EPSILON as f32;
            let per_line = floor / lines.len() as f32;
            for x in lines {
                peak = peak.max(x * x);
                energy += x * x;
                clipped += (x * x).min(per_line);
            }
            let mut t = if energy < floor {
                energy
            } else {
                floor.max(clipped)
            };
            if m.energy > 1e-12 {
                t = t.max(energy * m.threshold / m.energy * factor);
            }
            let high = band.high;
            energies.push(BandEnergy {
                energy,
                peak,
                floor,
                factor,
                cap: if high { cap } else { 1. },
            });
            if energy > ath && high {
                t = t.min(energy * cap);
            }
            t = t.max(f64::EPSILON as f32);
            if short && i % 3 != 0 && result[i - 1] > t {
                t += (result[i - 1] - t) * self.decay;
            }
            result.push(t);
        }
        let blended = self.spreading[usize::from(short)].blend(&energies, &result);
        (result, blended)
    }
}

// Use the same polynomial approximations as calc_xmin around the hearing floor.
fn ath_log2(x: f32) -> f32 {
    let m = f32::from_bits(x.to_bits() & 0x7fffff | 0x3f800000);
    let r = (m - 1.) / (m + 1.);
    let q = r * r;
    ((x.to_bits() >> 23) as i32 - 127) as f32
        + 2.88539 * r * (1. + q * (1. / 3. + q * (0.2 + q / 7.)))
}

fn adjusted(slope: f32, above_floor: f32, floor: f32) -> f32 {
    let u = (above_floor * slope + floor + 90.30873 - 94.82445) * 0.3321928;
    let f = u - u.floor();
    let poly = 1.
        + f * (std::f32::consts::LN_2
            + f * (0.2402265 + f * (0.05550411 + f * (0.00961813 + f * 0.00133336))));
    poly * u.floor().exp2()
}

// LAME pecalc_l / pecalc_s. The last, unscaled band is excluded.
pub(super) fn entropy(masks: &[Mask], block: Block, scale: f32) -> f32 {
    crate::cpu::dispatch(|| entropy_inner(masks, block, scale))
}

#[cfg_attr(target_arch = "x86_64", inline(always))]
fn entropy_inner(masks: &[Mask], block: Block, scale: f32) -> f32 {
    const LONG: [f32; 21] = [
        6.8, 5.8, 5.8, 6.4, 6.5, 9.9, 12.1, 14.4, 15., 18.9, 21.6, 26.9, 34.2, 40.2, 46.8, 56.5,
        60.7, 73.9, 85.7, 93.4, 126.1,
    ];
    const SHORT: [f32; 12] = [
        11.8, 13.6, 17.2, 32., 46.5, 51.3, 57.5, 67.1, 71.5, 84.6, 97.6, 130.,
    ];
    let (mut pe, weights, windows) = if block == Block::Short {
        (1236.28 / 4., &SHORT[..], 3)
    } else {
        (1124.23 / 4., &LONG[..], 1)
    };
    for (i, m) in masks.iter().take(weights.len() * windows).enumerate() {
        let t = m.threshold * scale;
        if t > 0. && m.energy > t {
            let level = if m.energy > 1e10 * t {
                10. * std::f32::consts::LN_10
            } else {
                std::f32::consts::LOG10_2 * crate::math::log2(m.energy / t)
            };
            pe += weights[i / windows] * level;
        }
    }
    pe
}
