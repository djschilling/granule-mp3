// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-18. LGPL-2.0-or-later. See NOTICE.md.
//! Frame-wide stereo selection and automatic quantizer inputs for FLAME CBR.
//! Adapted from LAME encoder.c, quantize.c and FLAME flame_quant.h.
//! LGPL-2.0-or-later.
mod weights;

use crate::{
    Channels, Config,
    psycho::{self, Hearing, Profile},
    quantize::{Block, Error, QuantizedFrame, Unit},
};
use weights::Weights;

/// Channel representation used to code an entire frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    /// One audio channel.
    Mono,
    /// Independent left and right channels.
    LeftRight,
    /// Sum and difference channels for joint stereo.
    MidSide,
}

/// Selected stereo representation and weighted quantizer input.
#[derive(Debug, Clone)]
pub struct Frame {
    /// Initial perceptual entropy decision before the near-mono override.
    #[cfg(any(test, feature = "unstable-internals"))]
    pub entropy_mode: Mode,
    /// Mode to signal in the frame header.
    pub mode: Mode,
    /// Smoothed side energy fraction used by FLAME's CBR presets.
    #[cfg(any(test, feature = "unstable-internals"))]
    pub side_fraction: f32,
    /// Two granules in time order, each with one or two channels.
    pub units: Vec<Unit>,
}

/// One instance per stream. Prepare in input order and report feedback
/// in output order when the quantizer commits an older frame.
pub struct Processor {
    profile: Profile,
    hearing: Hearing,
    weights: Weights,
    side_fraction: Option<f32>,
}

// Bands whose hole penalty depends on the most recent committed
// frame. Analysis can prepare the other coefficients ahead of feedback.
pub(crate) type Deferred = Vec<(usize, usize, f32)>;
pub(crate) type Coded = [[bool; 22]; 2];

impl Processor {
    /// Initialize stereo decisions and band weights for a new recording.
    pub fn new(config: Config) -> Self {
        let profile = Profile::new(config);
        Self {
            hearing: Hearing::new(&profile),
            profile,
            weights: Weights::new(config),
            side_fraction: None,
        }
    }

    /// Convert a complete psychoacoustic frame. Incompatible layouts leave
    /// the smoothing and previous-band state unchanged.
    #[cfg(any(test, feature = "unstable-internals"))]
    pub fn prepare(&mut self, frame: psycho::Frame) -> Result<Frame, Error> {
        let config = self.profile.config;
        if frame.config != config || !frame.granules.iter().all(|g| valid(config, g)) {
            return Err(Error::Layout);
        }
        self.prepare_inner(frame, None, false)
    }

    pub(crate) fn prepare_stream(&mut self, frame: psycho::Frame) -> Result<Frame, Error> {
        self.prepare_inner(frame, None, true)
    }

    pub(crate) fn prepare_ahead(
        &mut self,
        frame: psycho::Frame,
        feedback: bool,
    ) -> Result<(Frame, Deferred), Error> {
        let mut pending = Vec::new();
        let prepared = self.prepare_inner(frame, feedback.then_some(&mut pending), true)?;
        Ok((prepared, pending))
    }

    fn prepare_inner(
        &mut self,
        frame: psycho::Frame,
        mut pending: Option<&mut Deferred>,
        deferred_thresholds: bool,
    ) -> Result<Frame, Error> {
        let config = self.profile.config;
        let (_entropy_mode, mode, fraction) = decide(&frame);
        let side_fraction = self
            .side_fraction
            .map_or(fraction, |old| 0.96 * old + 0.04 * fraction);
        self.side_fraction = Some(side_fraction);
        self.hearing.adjust = frame.ath_adjust;
        let mut units = Vec::with_capacity(2 * config.channels().count());
        for mut g in frame.granules {
            if mode == Mode::MidSide {
                let [mid, side] = g.channels.as_mut_slice() else {
                    unreachable!()
                };
                convert(
                    mid,
                    side,
                    if config.high_profile() {
                        0.28 * ((side_fraction - 0.002) / 0.035).clamp(0., 1.)
                    } else {
                        0.
                    },
                );
                // Thresholds depend on the *converted* spectrum. L/R noise
                // budgets cannot be transformed by the stereo matrix.
                for (ch, masks) in g.stereo.unwrap().mid_side.into_iter().enumerate() {
                    let c = &mut g.channels[ch];
                    c.xmin = self
                        .hearing
                        .thresholds(&self.profile, c.block, &c.bands, &masks, ch == 1)
                        .1;
                }
            } else if deferred_thresholds {
                for c in &mut g.channels {
                    c.xmin = self
                        .hearing
                        .thresholds(&self.profile, c.block, &c.bands, &c.masks, false)
                        .1;
                }
            }
            let mut mid_energy = None;
            for (ch, channel) in g.channels.into_iter().enumerate() {
                let (unit, energy) = self.weights.unit(
                    channel,
                    ch,
                    mode == Mode::MidSide && ch == 1,
                    side_fraction,
                    mid_energy.as_ref(),
                    pending.as_deref_mut().map(|list| (units.len(), list)),
                );
                mid_energy = energy;
                units.push(unit);
            }
        }
        Ok(Frame {
            #[cfg(any(test, feature = "unstable-internals"))]
            entropy_mode: _entropy_mode,
            mode,
            #[cfg(any(test, feature = "unstable-internals"))]
            side_fraction,
            units,
        })
    }

    /// Call once after committing a quantized frame, not during price trials.
    /// Only the last granule of the written frame updates the coded-band flags.
    pub fn observe(&mut self, frame: &Frame, output: &QuantizedFrame) -> Result<(), Error> {
        let config = self.profile.config;
        let n = config.channels().count();
        if frame.units.len() != 2 * n || output.units.len() != 2 * n {
            return Err(Error::Layout);
        }
        let coded = coded_bands(config, frame, output);
        self.observe_bands(&coded[..n])
    }

    /// Lower-level feedback for a quantizer that already tracks nonzero
    /// bands. Supply None for short or inactive channels to retain history.
    pub fn observe_bands(&mut self, coded: &[Option<[bool; 22]>]) -> Result<(), Error> {
        if coded.len() != self.profile.config.channels().count() {
            return Err(Error::Layout);
        }
        self.weights.observe(coded);
        Ok(())
    }
}

pub(crate) fn coded_bands(
    config: Config,
    frame: &Frame,
    output: &QuantizedFrame,
) -> [Option<[bool; 22]>; 2] {
    let n = config.channels().count();
    let mut coded = [None; 2];
    let edges = config.band_edges(Block::Long);
    for (i, dst) in coded[..n].iter_mut().enumerate() {
        let unit = &frame.units[n + i];
        if unit.block != Block::Short && !unit.bands.is_empty() {
            let lines = &output.units[n + i].lines;
            *dst = Some(std::array::from_fn(|b| {
                lines[edges[b]..edges[b + 1]].iter().any(|&v| v != 0)
            }));
        }
    }
    coded
}

#[cfg(any(test, feature = "unstable-internals"))]
fn valid(config: Config, g: &psycho::Granule) -> bool {
    if g.channels.len() != config.channels().count()
        || g.stereo.is_some() != (config.channels() == Channels::Stereo)
    {
        return false;
    }
    g.channels.iter().enumerate().all(|(ch, c)| {
        let edges = config.band_edges(c.block);
        let w = if c.block == Block::Short { 3 } else { 1 };
        let count = (edges.len() - 1) * w;
        c.bands.len() == count
            && c.xmin.len() == count
            && g.stereo
                .as_ref()
                .is_none_or(|s| s.mid_side[ch].len() == count)
            && c.bands
                .iter()
                .enumerate()
                .all(|(i, lines)| lines.len() == edges[i / w + 1] - edges[i / w])
    })
}

fn decide(frame: &psycho::Frame) -> (Mode, Mode, f32) {
    use Mode::*;
    if frame.config.channels() == Channels::Mono {
        return (Mono, Mono, 0.);
    }
    let (mut lr, mut ms, mut fraction) = (0., 0., 0.);
    let mut matched = true;
    let mut near_mono = true;
    for g in &frame.granules {
        let s = g.stereo.as_ref().unwrap();
        matched &= g.channels[0].block == g.channels[1].block;
        near_mono &= s.side_fraction < 0.05;
        fraction += s.side_fraction;
        for i in 0..2 {
            lr += s.entropy[i];
            ms += s.entropy[i + 2];
        }
    }
    let initial = if matched && ms <= lr {
        MidSide
    } else {
        LeftRight
    };
    let selected = if matched && near_mono {
        MidSide
    } else {
        initial
    };
    (initial, selected, 0.5 * fraction)
}

fn convert(mid: &mut psycho::Channel, side: &mut psycho::Channel, strength: f32) {
    for (left, right) in mid.bands.iter_mut().zip(&mut side.bands) {
        for (l, r) in left.iter_mut().zip(right) {
            let scale = std::f32::consts::FRAC_1_SQRT_2;
            (*l, *r) = ((*l + *r) * scale, (*l - *r) * scale);
        }
    }
    if mid.block == Block::Long && strength > 0. {
        concentrate(&mut mid.bands, strength);
        concentrate(&mut side.bands, strength);
    }
}

// Diffuse high-frequency components in the 44.1 kHz 64/80 kbps presets.
// Each group spans eight consecutive lines, even across a band boundary.
fn concentrate(bands: &mut [Vec<f32>], strength: f32) {
    let mut lines = [0.; 576];
    for (dst, x) in lines.iter_mut().zip(bands.iter().flatten()) {
        *dst = *x;
    }
    for (group, x) in lines[176..].as_chunks_mut::<8>().0.iter_mut().enumerate() {
        let energy: f32 = x.iter().map(|x| x * x).sum();
        let peak = x.iter().map(|x| x.abs()).fold(0., f32::max);
        if energy < 1e-20 || peak * peak > 0.65 * energy {
            continue;
        }
        let threshold = strength * peak * (group as f32 / 18.).min(1.);
        let mut kept = 0.;
        for v in x.iter_mut() {
            *v = (v.abs() - threshold).max(0.).copysign(*v);
            kept += *v * *v;
        }
        let gain = (energy / kept).sqrt();
        for v in x {
            *v *= gain;
        }
    }
    for (dst, x) in bands.iter_mut().flatten().zip(lines) {
        *dst = x;
    }
}
