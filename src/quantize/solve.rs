// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-27. LGPL-2.0-or-later. See NOTICE.md.
// Two-stage price search adapted from FLAME fq_frame_solve, LGPL-2.0-or-later.
use super::{Error, Frame, QuantizedFrame, huffman::Layouts, polish::polish};
use crate::{planner::Plan, stereo::Mode};

/// Stream-local estimates of the changes in rate and distortion after RDOQ.
#[derive(Clone, Copy, Debug)]
pub struct Solver {
    rate: f32,
    distortion: f32,
}

impl Default for Solver {
    fn default() -> Self {
        Self {
            rate: 1.,
            distortion: 0.98,
        }
    }
}

#[derive(Clone, Copy)]
struct Budget<'a> {
    available: usize,
    target: usize,
    future: &'a [f32],
}
impl Budget<'_> {
    fn cap(self) -> usize {
        self.future.len() - 1
    }
    fn value(self, bits: usize) -> f32 {
        self.future[((self.available - bits) / 8).min(self.cap())]
    }
    // A rejected probe can land across the target, making the next
    // price identical. Retry it only if deepen() can extend the tables.
    fn flat_retry(self, price: f64, bits: usize, previous: f64, floor: f64) -> Option<f64> {
        let next = price + if bits > self.target { -0.125 } else { 0.125 };
        (next != previous || next < floor).then_some(next)
    }

    // Finite differences of the future distortion per bit. One-sided at
    // either boundary, centered around interior reservoir states.
    fn slope(self, r: usize) -> f64 {
        let n = self.cap();
        if n == 0 || r > n {
            return 0.;
        }
        let (a, b) = if r == 0 {
            (0, n.min(2))
        } else if r == n {
            (n.saturating_sub(2), n)
        } else {
            let k = r.min(n - r).min(2);
            (r - k, r + k)
        };
        f64::from((self.future[a] - self.future[b]) / ((b - a) * 8) as f32)
    }
}

struct Estimate {
    candidate: super::search::TrialFrame,
    bits: usize,
    raw_bits: usize,
    raw_d: f32,
    cost: f32,
}

struct Search<'a> {
    frame: &'a mut Frame,
    budget: Budget<'a>,
    ratios: Solver,
    floor: f64,
    best: Option<Estimate>,
}

impl Search<'_> {
    fn probe(&mut self, price: f64) -> Result<Option<usize>, Error> {
        if price < self.floor || price > 100. {
            return Ok(None);
        }
        if self.best.is_some() {
            self.frame.deepen(price);
        }
        let q = self.frame.trial_at(price)?;
        if q.units.iter().any(|u| u.estimated_bits > 4095) {
            return Ok(None);
        }
        let raw_bits = q.units.iter().map(|u| u.estimated_bits).sum::<usize>();
        let bits = (raw_bits as f32).mul_add(self.ratios.rate, 0.5) as usize;
        if bits > self.budget.available {
            return Ok(None);
        }
        let cost = q
            .distortion
            .mul_add(self.ratios.distortion, self.budget.value(bits));
        if self.best.as_ref().is_none_or(|b| cost < b.cost) {
            self.best = Some(Estimate {
                bits,
                raw_bits,
                raw_d: q.distortion,
                candidate: q,
                cost,
            });
        }
        Ok(Some((self.budget.available - bits) / 8))
    }
    fn coarse(&mut self) -> Result<(), Error> {
        let budget = self.budget;
        let mut x = self.frame.price_for(budget.target);
        let Some(r) = self.probe(x)? else {
            let mut step = 0.25;
            while x < 40. && self.best.is_none() {
                x += step;
                self.probe(x)?;
                step *= 1.5;
            }
            return Ok(());
        };
        let scale = f64::from(self.ratios.rate) / f64::from(self.ratios.distortion);
        let slope = budget.slope(r);
        let mut error = x - (slope * scale).log2();
        if r == budget.cap() && slope > 1e-20 && error <= 0.16
            || r == 0 && (slope <= 1e-20 || error >= -0.16)
        {
            return Ok(());
        }
        if r > 0 && r < budget.cap() && slope > 1e-20 {
            // Damped secant iterations toward the marginal price.
            if error.abs() < 0.16 {
                return Ok(());
            }
            let mut next = (x - 0.65 * error.clamp(-0.75, 0.75)).max(self.floor);
            for _ in 0..2 {
                let r = self.probe(next)?.unwrap_or(0);
                if r == 0 || r >= budget.cap() {
                    let center = self.best.as_ref().unwrap().candidate.log2_lambda;
                    for p in [center - 0.125, center + 0.125] {
                        if (p - x).abs() > 0.03 {
                            self.probe(p)?;
                        }
                    }
                    break;
                }
                let s = budget.slope(r);
                if s <= 1e-20 {
                    break;
                }
                let e = next - (s * scale).log2();
                if e.abs() < 0.16 {
                    break;
                }
                let jump = if (e - error) * (next - x) > 1e-6 {
                    -e * (next - x) / (e - error)
                } else {
                    -0.65 * e
                };
                let y = (next + jump.clamp(-0.5, 0.5)).max(self.floor);
                if (y - next).abs() < 0.05 || (y - x).abs() < 0.05 {
                    break;
                }
                (x, error, next) = (next, e, y);
            }
        } else {
            let step = if self.best.as_ref().unwrap().bits > budget.target {
                0.25
            } else {
                -0.25
            };
            for direction in [step, -step] {
                loop {
                    let prev = self.best.as_ref().unwrap().candidate.log2_lambda;
                    self.probe(prev + direction)?;
                    if self.best.as_ref().unwrap().candidate.log2_lambda == prev {
                        break;
                    }
                }
                if self.best.as_ref().unwrap().candidate.log2_lambda != x {
                    break;
                }
            }
            let center = self.best.as_ref().unwrap().candidate.log2_lambda;
            self.probe(center - 0.125)?;
            self.probe(center + 0.125)?;
        }
        Ok(())
    }
}

fn fits(q: &QuantizedFrame, available: usize) -> bool {
    q.bits <= available
        && q.units.iter().all(|u| u.bits <= 4095)
        && q.units
            .chunks_exact(q.units.len() / 2)
            .all(|g| g.iter().map(|u| u.bits).sum::<usize>() <= 7680)
}

impl Frame {
    fn deepen(&mut self, price: f64) {
        if price < self.floor {
            self.floor -= 2.;
            let p = super::band::Profile::new(self.config);
            let floor = self.floor.exp2() as f32;
            for t in self.units.iter_mut().flat_map(|u| &mut u.bands) {
                t.extend(floor, &p);
            }
        }
    }
}

impl Solver {
    /// Select a price with the full reservoir value curve, refine coefficients,
    /// then polish scalefactors on the winning frame only. Call in output order.
    #[cfg(any(test, feature = "unstable-internals"))]
    pub fn quantize(
        &mut self,
        frame: &mut Frame,
        mode: Mode,
        plan: &Plan,
        available: usize,
    ) -> Result<QuantizedFrame, Error> {
        self.quantize_with_layouts(frame, mode, plan, available)
            .map(|(frame, _)| frame)
    }

    /// Keep the exact winning Huffman layouts through polishing and
    /// writing. No external mutation can invalidate the cached choices.
    pub(crate) fn quantize_with_layouts(
        &mut self,
        frame: &mut Frame,
        mode: Mode,
        plan: &Plan,
        available: usize,
    ) -> Result<(QuantizedFrame, Layouts), Error> {
        frame.validate_plan(plan, available)?;
        if (mode == Mode::Mono) != (frame.units.len() == 2) {
            return Err(Error::Layout);
        }
        // With no bands every probe produces zero bits and zero error.
        // Ties keep the first price, and neither ratio can be updated.
        // Use the ordinary realization path to preserve block metadata.
        if frame.units.iter().all(|u| u.bands.is_empty()) {
            return frame.refine_at(frame.price_for(plan.target_bits), mode, true);
        }
        let mut budget = Budget {
            available,
            target: plan.target_bits,
            future: &plan.future_costs,
        };
        let mut trial = *self;
        let (mut q, mut layouts) = trial.solve(frame, mode, budget)?;
        // Some decoders need a full 32-bit read from the beginning of the
        // last nonempty unit. Rebase the cost curve on a four-byte reserve.
        if let Some(last) = q.units.iter().rev().find(|u| u.bits > 0)
            && available - q.bits + last.bits < 32
        {
            budget.available -= 32;
            budget.future = &budget.future[budget.cap().min(4)..];
            trial = *self;
            (q, layouts) = trial.solve(frame, mode, budget)?;
        }
        *self = trial;
        Ok((q, layouts))
    }

    fn solve(
        &mut self,
        frame: &mut Frame,
        mode: Mode,
        budget: Budget<'_>,
    ) -> Result<(QuantizedFrame, Layouts), Error> {
        let floor = frame.prices[0] - 4.;
        let mut search = Search {
            frame,
            budget,
            ratios: *self,
            floor,
            best: None,
        };
        search.coarse()?;
        let ((mut best, mut layouts), estimate) = if let Some(e) = search.best {
            (
                frame.refine_candidate(e.candidate, mode, true),
                Some((e.raw_bits, e.raw_d)),
            )
        } else {
            (
                frame.refine_at(frame.price_for(budget.target), mode, true)?,
                None,
            )
        };
        let mut price = best.log2_lambda;
        if let Some((raw_bits, raw_d)) = estimate
            && best.units.iter().all(|u| u.bits <= 4095)
        {
            let rate = best.bits as f32 / raw_bits as f32;
            let d = best.distortion / raw_d;
            if rate > 0.80 && rate < 1.20 {
                self.rate = 0.95 * self.rate + 0.05 * rate;
            }
            if d > 0.75 && d < 1.15 {
                self.distortion = 0.95 * self.distortion + 0.05 * d;
            }
        }
        if !fits(&best, budget.available) {
            let mut step = 0.25;
            while !fits(&best, budget.available) && price < 100. {
                price = (price + step).min(100.);
                (best, layouts) = frame.refine_at(price, mode, true)?;
                step *= 1.5;
            }
            if !fits(&best, budget.available) {
                return Err(Error::Budget);
            }
        } else if best.distortion > 1e-12 {
            let left = (budget.available - best.bits) / 8;
            let slope = budget.slope(left);
            let diff = slope.log2() - price;
            let next =
                if left > budget.cap() || (left == budget.cap() && left > 0 && slope <= 1e-20) {
                    Some(price - 0.125)
                } else if slope > 1e-20
                    && ((left > 0 && diff < -0.50) || (left < budget.cap() && diff > 0.50))
                {
                    Some(price + (0.8 * diff).clamp(-0.30, 0.30))
                } else if left > 0 && left < budget.cap() && slope <= 1e-20 {
                    Some(
                        price
                            + if best.bits > budget.target {
                                0.125
                            } else {
                                -0.125
                            },
                    )
                } else {
                    None
                };
            let mut probe = next;
            for pass in 0..2 {
                let Some(p) = probe.filter(|&p| p >= floor) else {
                    break;
                };
                frame.deepen(p);
                let (trial, trial_layouts) = frame.refine_at(p, mode, true)?;
                if fits(&trial, budget.available)
                    && trial.distortion + budget.value(trial.bits)
                        < best.distortion + budget.value(best.bits)
                {
                    best = trial;
                    layouts = trial_layouts;
                    break;
                }
                // A flat interior segment gives no marginal price. Probe
                // the other direction if the first trial did not improve.
                if pass == 0 && left > 0 && left < budget.cap() && slope <= 1e-20 {
                    probe = budget.flat_retry(price, trial.bits, p, frame.floor);
                } else {
                    break;
                }
            }
        }
        polish(
            frame,
            &mut best,
            &mut layouts,
            mode,
            budget.available,
            budget.future,
        );
        Ok((best, layouts))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Channels, Config,
        quantize::{Block, Calibration, Unit},
        reservoir::Reservoir,
    };

    #[test]
    fn flat_retry_skips_only_a_rejected_price_at_unchanged_depth() {
        let budget = Budget {
            available: 240,
            target: 200,
            future: &[1.; 8],
        };
        let price = -12.;
        let low = price - 0.125;
        let high = price + 0.125;
        for (bits, next, other) in [(199, high, low), (200, high, low), (201, low, high)] {
            assert_eq!(budget.flat_retry(price, bits, next, next), None);
            assert_eq!(budget.flat_retry(price, bits, next, next - 2.), None);
            assert_eq!(
                budget.flat_retry(price, bits, next, next.next_up()),
                Some(next)
            );
            assert_eq!(budget.flat_retry(price, bits, other, next), Some(next));
        }
    }

    #[test]
    fn empty_frame_keeps_first_price_and_solver_state() {
        for mode in [Mode::Mono, Mode::LeftRight, Mode::MidSide] {
            let channels = if mode == Mode::Mono {
                Channels::Mono
            } else {
                Channels::Stereo
            };
            let config = Config::new(48000, channels, 96).unwrap();
            let budget = Reservoir::new(config).frame();
            let input: Vec<_> = [Block::Long, Block::Short, Block::Start, Block::Stop]
                .into_iter()
                .take(2 * channels.count())
                .map(|block| Unit {
                    block,
                    bands: Vec::new(),
                })
                .collect();
            for center in [-23.25, 0., 17.5] {
                let calibration = Calibration {
                    center,
                    ..Calibration::default()
                };
                let mut frame = Frame::analyze(config, 71, budget, calibration, &input).unwrap();
                let plan = Plan {
                    target_bits: budget.main_bits,
                    future_costs: vec![10., 4., 1.],
                };
                let mut fast = Solver {
                    rate: 1.07,
                    distortion: 0.91,
                };
                let mut full = fast;
                let (expected, layouts) = full
                    .solve(
                        &mut frame,
                        mode,
                        Budget {
                            available: budget.available_bits,
                            target: plan.target_bits,
                            future: &plan.future_costs,
                        },
                    )
                    .unwrap();
                let (actual, got) = fast
                    .quantize_with_layouts(&mut frame, mode, &plan, budget.available_bits)
                    .unwrap();
                assert_eq!(
                    (actual.bits, actual.distortion),
                    (expected.bits, expected.distortion)
                );
                assert_eq!(actual.log2_lambda, expected.log2_lambda);
                assert_eq!(actual.log2_lambda, center);
                assert_eq!(got, layouts);
                assert_eq!((fast.rate, fast.distortion), (full.rate, full.distortion));
                for (a, b) in actual.units.iter().zip(&expected.units) {
                    assert_eq!(
                        (a.block, a.global_gain, a.bits),
                        (b.block, b.global_gain, b.bits)
                    );
                    assert_eq!(a.scalefactors, b.scalefactors);
                    assert_eq!(a.lines, b.lines);
                }
            }
        }
    }
}
