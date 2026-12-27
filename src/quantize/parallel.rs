// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-27. LGPL-2.0-or-later. See NOTICE.md.
//! Worker-local candidate calculation and ordered feedback for one stream.
use super::{Buffers, Calibration, Config, Error, Frame, Unit, UnitTable, band, rate};
use crate::reservoir::FrameBudget;
use std::sync::mpsc::Receiver;

// Limit optional speculation to step zero and 24 nonzero steps.
pub(super) const HINT_PREFIX: usize = 25;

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
    preview: rate::Totals,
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
    // Each builder receives one ordered price per job after warmup.
    deferred_prices: usize,
    // A work estimate only. The solver supplies the actual price in order.
    last_cutoff: f32,
    profile: band::Profile,
    waveforms: Vec<[f32; band::PREFIX]>,
}

impl Builder {
    pub fn new(config: Config, sampling: Receiver<Sampling>) -> Self {
        Self {
            config,
            sampling,
            deferred_prices: 0,
            last_cutoff: f32::INFINITY,
            profile: band::Profile::new(config),
            waveforms: vec![[0.; band::PREFIX]; 2 * config.channels().count() * 39],
        }
    }

    pub fn prepare(
        &mut self,
        index: u64,
        units: &mut [Unit],
        buffers: Buffers,
    ) -> Result<Option<Precomputed>, Error> {
        let config = self.config;
        let profile = &self.profile;
        let mut tables = Frame::tables(config, index, units, profile, buffers)?;
        let startup = Sampling::is_warming_up(index);
        // Empty units have zero rate and distortion at every price.
        // Forward those totals immediately. The solver still samples the
        // curve with the correct center and calibration in frame order.
        if !startup && tables.iter().all(|t| t.bands.is_empty()) {
            self.deferred_prices += 1;
            // Keep the notification backlog bounded even during long pauses.
            while self.deferred_prices > 0 && self.sampling.try_recv().is_ok() {
                self.deferred_prices -= 1;
            }
            return Ok(Some(Precomputed::Partial(PartialFrame {
                tables,
                preview: rate::Totals::default(),
            })));
        }
        // Never apply a delayed price for a silent frame to an active one.
        while self.deferred_prices > 0 {
            if self.sampling.recv().is_err() {
                return Ok(None);
            }
            self.deferred_prices -= 1;
        }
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
                // Startup leaves deferred work to the solver. Afterwards,
                // prioritize bands that must go past zero, then use this
                // worker's last cutoff to anticipate other active bands.
                if startup || t.metric.penalty != 0. {
                    t.precompute(profile, &mut self.waveforms[ahead]);
                } else if t.zero_distortion() >= self.last_cutoff {
                    t.precompute(profile, &mut self.waveforms[ahead][..HINT_PREFIX]);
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
        // Recheck every band, including those skipped by the hint.
        self.last_cutoff = cutoff(params.calibration.center);
        apply_price(
            &mut tables,
            &self.waveforms[..ahead],
            self.last_cutoff,
            profile,
        );
        // The arriving frame's padding and center are already final.
        // Calibration can still depend on the outgoing frame.
        if !params.calibration_pending {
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
        let preview = rate::totals(&tables, params.calibration.center, profile.cap);
        Ok(Some(Precomputed::Partial(PartialFrame { tables, preview })))
    }
}

fn cutoff(center: f64) -> f32 {
    (center - 3.).exp2() as f32
}

fn apply_price(
    tables: &mut [UnitTable],
    prefix: &[[f32; band::PREFIX]],
    price: f32,
    profile: &band::Profile,
) {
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
    ) -> Result<Frame, Error> {
        let profile = band::Profile::new(config);
        let (tables, totals) = match self {
            Self::Complete(frame) => return Ok(frame),
            Self::Initial(mut early) => {
                apply_price(
                    &mut early.tables,
                    &early.waveforms,
                    cutoff(calibration.center),
                    &profile,
                );
                (early.tables, None)
            }
            Self::Partial(part) => (part.tables, Some(part.preview)),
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
    fn delayed_silence_prices_never_reach_the_next_active_frame() {
        let config = Config::new(44100, Channels::Mono, 64).unwrap();
        let budget = Reservoir::new(config).frame();
        let (send, recv) = mpsc::channel();
        let mut builder = Builder::new(config, recv);
        let empty = Unit {
            block: Block::Long,
            bands: Vec::new(),
        };
        let notify = |center| {
            send.send(Sampling {
                budget,
                calibration: Calibration {
                    center,
                    ..Calibration::default()
                },
                calibration_pending: false,
            })
            .unwrap()
        };
        // One worker receives alternate frame indices. Supply the first
        // price early and the next two only after both jobs are done.
        notify(6.);
        for index in [48, 50, 52] {
            let frame = builder
                .prepare(
                    index,
                    &mut [empty.clone(), empty.clone()],
                    Buffers::default(),
                )
                .unwrap()
                .unwrap()
                .finish(config, index, budget, Calibration::default())
                .unwrap();
            assert_eq!(frame.curve().points().len(), 1);
            assert_eq!(frame.curve().points().next().unwrap().bits, 0);
        }
        assert_eq!(builder.deferred_prices, 2);
        notify(4.);
        notify(2.);
        notify(-5.);
        drop(send);
        let mut input = [empty.clone(), empty];
        input[1].bands = config
            .band_edges(Block::Long)
            .windows(2)
            .map(|w| Band {
                spectrum: vec![1.; w[1] - w[0]],
                mask: 0.9,
                weight: 0.31,
                hole_cost: 1.,
                envelope: 0.38,
            })
            .collect();
        let calibration = Calibration {
            center: -5.,
            ..Calibration::default()
        };
        let expected = Frame::analyze(config, 54, budget, calibration, &input).unwrap();
        let actual = builder
            .prepare(54, &mut input, Buffers::default())
            .unwrap()
            .unwrap()
            .finish(config, 54, budget, calibration)
            .unwrap();
        assert_eq!(builder.deferred_prices, 0);
        assert_eq!(actual.prices(), expected.prices());
        assert!(actual.curve().points().eq(expected.curve().points()));
    }

    #[test]
    fn early_sampling_preserves_order_after_recalibration() {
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
        for calibration_pending in [false, true] {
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
                .prepare(57, &mut input.clone(), Buffers::default())
                .unwrap()
                .unwrap();
            assert_eq!(
                matches!(sampled, Precomputed::Complete(_)),
                !calibration_pending
            );
            if calibration_pending {
                calibration.bit_scale = 0.93;
                calibration.distortion_scale = 1.07;
            }
            let actual = sampled.finish(config, 57, budget, calibration).unwrap();
            let expected = Frame::analyze(config, 57, budget, calibration, &input).unwrap();
            assert_eq!(actual.next_center(), expected.next_center());
            assert_eq!(actual.prices(), expected.prices());
            assert!(actual.curve().points().eq(expected.curve().points()));
        }
        drop(send);
        assert!(
            builder
                .prepare(58, &mut input.clone(), Buffers::default())
                .unwrap()
                .is_none()
        );
    }
}
