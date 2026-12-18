// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-18. LGPL-2.0-or-later. See NOTICE.md.
//! Worker-local candidate calculation and ordered feedback for one stream.
use super::{Buffers, Calibration, Config, Error, Frame, Unit, UnitTable, band, rate};
use crate::reservoir::FrameBudget;
use std::sync::mpsc::Receiver;

pub(crate) enum Precomputed {
    Complete(Frame),
    Partial(PartialFrame),
    Initial(InitialFrame),
}

pub(crate) struct InitialFrame {
    tables: Vec<UnitTable>,
    waveforms: Vec<[f32; band::PREFIX]>,
}

pub(crate) struct PartialFrame {
    tables: Vec<UnitTable>,
    preview: rate::Preview,
}

#[derive(Clone, Copy)]
pub(crate) struct Sampling {
    pub budget: FrameBudget,
    pub calibration: Calibration,
    pub calibration_pending: bool,
}

impl Sampling {
    pub fn is_warming_up(index: u64) -> bool {
        index < crate::planner::DEFAULT_LOOKAHEAD as u64
    }
}

pub(crate) struct Builder {
    config: Config,
    sampling: Receiver<Sampling>,
    profile: band::Profile,
    waveforms: Vec<[f32; band::PREFIX]>,
}

impl Builder {
    pub fn new(config: Config, sampling: Receiver<Sampling>) -> Self {
        Self {
            config,
            sampling,
            profile: band::Profile::new(config),
            waveforms: vec![[0.; band::PREFIX]; 2 * config.channels().count() * 39],
        }
    }

    pub fn prepare(
        &mut self,
        index: u64,
        units: &mut [Unit],
        buffers: Buffers,
        weights_pending: bool,
    ) -> Result<Option<Precomputed>, Error> {
        let config = self.config;
        let profile = &self.profile;
        let mut tables = Frame::tables(config, index, units, profile, buffers)?;
        let startup = Sampling::is_warming_up(index);
        // A center becomes available as soon as the preceding curve is
        // sampled. Only units built before then need a speculative prefix.
        let mut ahead = 0;
        let mut params = None;
        for unit in &mut tables {
            if !startup && let Ok(next) = self.sampling.try_recv() {
                params = Some(next);
                break;
            }
            for t in &mut unit.bands {
                // Only a band with a hole penalty must go past step zero.
                // For the others the actual price often rules out all work.
                // During startup the solver would have to do any deferred work.
                if startup || t.metric.penalty != 0. {
                    t.precompute(profile, &mut self.waveforms[ahead]);
                }
                ahead += 1;
            }
        }
        if startup {
            // Until the window fills, the solver is free to sample these
            // curves itself. Avoid a round trip for every startup frame.
            return Ok(Some(Precomputed::Initial(InitialFrame {
                tables,
                waveforms: self.waveforms[..ahead].to_vec(),
            })));
        }
        let Some(params) = params.or_else(|| self.sampling.recv().ok()) else {
            // The solver has stopped and no longer needs this frame.
            return Ok(None);
        };
        apply_price(
            &mut tables,
            &self.waveforms[..ahead],
            params.calibration.center,
            profile,
        );
        // The arriving frame's padding and center are already final.
        // Scales and hole penalties can still depend on the outgoing frame.
        if !weights_pending && !params.calibration_pending {
            let limits = Frame::limits(config, params.budget, params.calibration)?;
            return Frame::sample(
                config,
                index,
                limits,
                params.calibration,
                tables,
                profile,
                None,
            )
            .map(|frame| Some(Precomputed::Complete(frame)));
        }
        let preview = rate::Preview::new(&tables, params.calibration.center, profile.cap);
        Ok(Some(Precomputed::Partial(PartialFrame { tables, preview })))
    }
}

fn apply_price(
    tables: &mut [UnitTable],
    prefix: &[[f32; band::PREFIX]],
    center: f64,
    profile: &band::Profile,
) {
    let price = (center - 3.).exp2() as f32;
    let mut bands = tables.iter_mut().flat_map(|u| &mut u.bands);
    for (row, band) in prefix.iter().zip(&mut bands) {
        band.select_depth(price, row, profile);
    }
    for band in bands {
        band.extend(price, profile);
    }
}

impl Precomputed {
    pub fn finish(
        self,
        config: Config,
        index: u64,
        budget: FrameBudget,
        calibration: Calibration,
        pending: &crate::stereo::Deferred,
        coded: &crate::stereo::Coded,
    ) -> Result<Frame, Error> {
        let profile = band::Profile::new(config);
        let (tables, totals) = match self {
            Self::Complete(frame) => return Ok(frame),
            Self::Initial(mut early) => {
                debug_assert!(pending.is_empty());
                apply_price(
                    &mut early.tables,
                    &early.waveforms,
                    calibration.center,
                    &profile,
                );
                (early.tables, None)
            }
            Self::Partial(mut part) => {
                for &(u, b, cost) in pending {
                    let factor = if coded[u % config.channels().count()][b] {
                        1.35
                    } else {
                        1. / 1.175
                    };
                    part.tables[u].bands[b].set_hole_cost(cost * factor);
                    part.preview.update(&part.tables, u, b);
                }
                (part.tables, Some(part.preview.sum()))
            }
        };
        Frame::sample(
            config,
            index,
            Frame::limits(config, budget, calibration)?,
            calibration,
            tables,
            &profile,
            totals.as_ref(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Channels,
        quantize::{Band, Block},
        reservoir::Reservoir,
    };
    use std::sync::mpsc;

    #[test]
    fn early_sampling_preserves_order_after_feedback_and_recalibration() {
        let config = Config::new(44100, Channels::Stereo, 96).unwrap();
        let budget = Reservoir::new(config).frame();
        let (send, recv) = mpsc::channel();
        let mut builder = Builder::new(config, recv);
        let mut seed = 173u32;
        let input: Vec<_> = (0..4)
            .map(|i| Unit {
                block: Block::Long,
                bands: config
                    .band_edges(Block::Long)
                    .windows(2)
                    .take(if i == 1 { 0 } else { 22 })
                    .map(|w| Band {
                        spectrum: (w[0]..w[1])
                            .map(|_| {
                                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                                (seed as i32) as f32 * 1e-9
                            })
                            .collect(),
                        weight: 0.31,
                        mask: 0.9,
                        hole_cost: 1.,
                        envelope: 0.38,
                    })
                    .collect(),
            })
            .collect();
        let mut coded = [[false; 22]; 2];
        coded[0][15] = true;
        for calibration_pending in [false, true] {
            for pending in [vec![], vec![(0, 15, 2.1), (2, 20, 1.8), (3, 17, 0.42)]] {
                let mut calibration = Calibration {
                    center: -5.,
                    ..Calibration::default()
                };
                send.send(Sampling {
                    budget,
                    calibration,
                    calibration_pending,
                })
                .unwrap();
                let sampled = builder
                    .prepare(
                        57,
                        &mut input.clone(),
                        Buffers::default(),
                        !pending.is_empty(),
                    )
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    matches!(sampled, Precomputed::Complete(_)),
                    pending.is_empty() && !calibration_pending
                );
                if calibration_pending {
                    calibration.bit_scale = 0.93;
                    calibration.distortion_scale = 1.07;
                }
                let actual = sampled
                    .finish(config, 57, budget, calibration, &pending, &coded)
                    .unwrap();
                let mut direct = input.clone();
                for &(u, b, cost) in &pending {
                    direct[u].bands[b].hole_cost =
                        cost * if coded[u % 2][b] { 1.35 } else { 1. / 1.175 };
                }
                let expected = Frame::analyze(config, 57, budget, calibration, &direct).unwrap();
                assert_eq!(actual.next_center(), expected.next_center());
                assert_eq!(actual.prices(), expected.prices());
                assert!(actual.curve().points().eq(expected.curve().points()));
            }
        }
        drop(send);
        assert!(
            builder
                .prepare(58, &mut input.clone(), Buffers::default(), false)
                .unwrap()
                .is_none()
        );
    }
}
