// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-18. LGPL-2.0-or-later. See NOTICE.md.
// Adapted from FLAME lame.c, fq_geom_init, fq_analyze_units and fq_build.
// LGPL-2.0-or-later.
use crate::{
    Channels, Config,
    math::{log2, pow},
    psycho::{Channel, Tonality, bark},
    quantize::{Block, Unit},
};

struct Geometry {
    tonality: Tonality,
    width: f32,
    bark: f32,
    hz: f32,
    weight: f32,
    effective: f32,
}

impl Geometry {
    fn new(config: Config, short: bool, tilt: f32) -> Vec<Self> {
        let edges = config.band_edges(if short { Block::Short } else { Block::Long });
        let step = config.sample_rate() as f32 / (2 * edges.last().unwrap()) as f32;
        let cutoff = config.lowpass_hz();
        edges
            .windows(2)
            .map(|e| {
                let lo = e[0] as f32 * step;
                let hi = e[1] as f32 * step;
                let top = hi.min(cutoff).max(lo);
                let n = (e[1] - e[0]) as f32;
                let effective = if top <= lo || e[1] == *edges.last().unwrap() {
                    0.
                } else {
                    (n * (top - lo) / (hi - lo)).round().max(1.)
                };
                let mut weight = bark(top) - bark(lo);
                if short {
                    weight *= 1. / 3.;
                }
                weight *= (bark((lo + top) * 0.5).max(0.5) * 0.1).powf(tilt);
                Self {
                    tonality: Tonality::new(n),
                    width: bark(hi) - bark(lo),
                    bark: bark((lo + hi) * 0.5),
                    hz: lo + 0.5 * n * step,
                    weight,
                    effective,
                }
            })
            .collect()
    }
}

pub(super) struct Weights {
    config: Config,
    per: usize,
    alpha: f32,
    alpha_band: f32,
    side_mask: f32,
    layouts: [Vec<Geometry>; 2],
    // The energy history advances at analysis time. Coded flags advance
    // separately when a frame leaves the lookahead queue.
    previous: [Option<[f32; 22]>; 2],
    coded: Option<[[bool; 22]; 2]>,
}

impl Weights {
    pub fn new(config: Config) -> Self {
        let per = usize::from(config.kbps()) / config.channels().count();
        let stereo = config.channels() == Channels::Stereo;
        let (alpha, alpha_band, tilt) = match per {
            ..=24 => (0.25, 0.25, 1.6),
            25..=32 => (0.30, 0.2262, 1.5),
            33..=40 => (0.35, 0.2511, 1.2),
            41..=48 => (0.381, 0.241, if stereo { 1. } else { 1.2 }),
            49..=64 => (0.381, 0.29, if stereo { 0.6 } else { 0.8 }),
            _ => (0.381, 0.381, 0.5),
        };
        let side_mask = match per {
            ..=24 => 10f64.powf(-2.4) as f32,
            25..=48 => 0.001,
            _ => 10f64.powf(-3.6) as f32,
        };
        Self {
            config,
            per,
            alpha,
            alpha_band,
            side_mask,
            layouts: [
                Geometry::new(config, false, tilt),
                Geometry::new(config, true, tilt),
            ],
            previous: [None; 2],
            coded: None,
        }
    }

    pub fn observe(&mut self, coded: &[Option<[bool; 22]>]) {
        let history = self.coded.get_or_insert([[false; 22]; 2]);
        for (old, new) in history.iter_mut().zip(coded) {
            if let Some(new) = new {
                *old = *new;
            }
        }
    }

    pub fn unit(
        &mut self,
        mut c: Channel,
        ch: usize,
        side: bool,
        fraction: f32,
        mid: Option<&[f32; 39]>,
        mut pending: Option<(usize, &mut super::Deferred)>,
    ) -> (Unit, Option<[f32; 39]>) {
        if c.inactive() {
            return (
                Unit {
                    block: c.block,
                    bands: vec![],
                },
                None,
            );
        }
        let short = c.block == Block::Short;
        let windows = if short { 3 } else { 1 };
        let layout = &self.layouts[usize::from(short)];
        if side && let Some(mid) = mid {
            // At low frequencies the mid signal masks the side 5 dB less.
            let low = if short { 12 } else { 8 };
            for (i, t) in c.xmin.iter_mut().enumerate() {
                let scale = if i < low { 0.316 } else { 1. };
                *t = t.max(self.side_mask * scale * mid[i]);
            }
        }

        // Separate the frame-level exponent from the intra-band exponent.
        let mut reference = 1.;
        if self.alpha != self.alpha_band {
            let (mut width, mut log_sum) = (0., 0.);
            for (i, &x) in c.xmin.iter().enumerate() {
                if x > 1e-20 {
                    let w = f64::from(layout[i / windows].width);
                    width += w;
                    log_sum += w * f64::from(x).ln();
                }
            }
            if width > 0. {
                reference =
                    (f64::from(self.alpha - self.alpha_band) * (log_sum / width)).exp() as f32;
            }
        }
        let mut energies = [0.; 39];
        let mut tuning = Vec::with_capacity(c.bands.len());
        for (i, lines) in c.bands.iter().enumerate() {
            let b = i / windows;
            let geom = &layout[b];
            let energy: f32 = lines.iter().map(|x| x * x).sum();
            energies[i] = energy;
            let (weight, envelope) = self.envelope(geom, lines, energy, b, short, side);
            let mut kappa = if side {
                0.
            } else if (25..=32).contains(&self.per) {
                0.98
            } else {
                0.683
            };
            if side && !short && (4..=14).contains(&b) && (fraction - 0.02) / 0.12 > 0.25 {
                kappa = match self.per {
                    ..=40 => 0.5,
                    41..=48 => 0.35,
                    _ => 0.,
                };
            }
            let mut cost = kappa * geom.effective;
            // The side's additive mid-band penalty is independent of
            // the hysteresis on regular channels.
            if !side
                && self.per <= 64
                && !short
                && geom.bark > 14.
                && energy > c.xmin[i]
                && let Some(prev) = &self.previous[ch]
                && log2((energy + 1e-12) / (prev[b] + 1e-12)).abs() < 1.5
            {
                if let Some(coded) = &self.coded {
                    cost *= if coded[ch][b] { 1.35 } else { 1. / 1.175 };
                } else if let Some((unit, list)) = &mut pending
                    && cost != 0.
                {
                    list.push((*unit, b, cost));
                    // Store the exact fraction until the scale is known.
                    cost = 1.;
                }
            }
            tuning.push((
                weight * (reference * pow(c.xmin[i], self.alpha_band)),
                cost,
                envelope,
            ));
        }
        self.previous[ch] = if short {
            None
        } else {
            Some(std::array::from_fn(|b| energies[b]))
        };
        (c.active_unit(|i| tuning[i]), Some(energies))
    }

    fn envelope(
        &self,
        g: &Geometry,
        lines: &[f32],
        energy: f32,
        b: usize,
        short: bool,
        side: bool,
    ) -> (f32, f32) {
        let n = lines.len() as f32;
        let mut weight = g.weight;
        let mut blend = 0f32;
        let stereo_air = self.config.stereo_air();
        if self.per <= 48 && (!side || stereo_air) && energy > 0. {
            let first = if stereo_air { 14 } else { 17 };
            let amount = if short && b >= 9 {
                0.55
            } else if !short && b >= first {
                let ramp = (b - first + 1) as f32 * if stereo_air { 0.25 } else { 0.5 };
                ramp.min(1.) * if self.per <= 32 { 0.75 } else { 0.65 }
            } else {
                0.
            };
            if amount > 0. {
                let peak = lines.iter().map(|x| x * x).fold(0., f32::max);
                blend = amount * (1. - g.tonality.measure(peak, energy));
            }
        }
        if self.config.high_profile() && energy > 1e-20 && n >= 4. {
            let mass: f32 = lines.iter().map(|x| x.abs()).sum();
            let density = ((mass * mass / (n * energy) - 0.18) * 2.2).clamp(0., 1.);
            let mix = (0.2 + (if side { 0.60 } else { 0.54 }) * density) * (g.hz / 5000.).min(1.);
            let presence =
                ((g.hz - 1200.) / 2500.).clamp(0., 1.) * ((8500. - g.hz) / 2700.).clamp(0., 1.);
            blend = blend.max(mix) * (1. - 0.35 * presence);
            weight *= 1. + 0.38 * presence;
            if g.hz > 12000. {
                blend = blend.max(0.65);
                weight *= 1. + ((g.hz - 12000.) / 3000.).min(1.) * if side { 1.25 } else { 1. };
            }
            weight *= (if side { 1.10 } else { 1. })
                * (1. + 0.16 * ((g.hz - 6500.) / 5000.).clamp(0., 1.));
        }
        (weight, blend)
    }
}
