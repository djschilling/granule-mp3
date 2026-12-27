// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-27. LGPL-2.0-or-later. See NOTICE.md.
// Adapted from fq_proxy_frame_batch and fq_frame_points. LGPL-2.0-or-later.
use super::{Calibration, Curve, Error, UnitTable, band::Profile};
use crate::planner::Point;

pub(super) fn extend(units: &mut [UnitTable], floor: f64, profile: &Profile) -> bool {
    let price = floor.exp2() as f32;
    let mut any = false;
    for table in units.iter_mut().flat_map(|u| &mut u.bands) {
        if table.can_extend {
            any = true;
            table.extend(price, profile);
        }
    }
    any
}

fn proxy(units: &[UnitTable], price: f64) -> (usize, f32) {
    crate::cpu::dispatch(|| proxy_inner(units, price))
}

#[cfg_attr(target_arch = "x86_64", inline(always))]
fn proxy_inner(units: &[UnitTable], price: f64) -> (usize, f32) {
    let mut bits = 0;
    let mut distortion = 0.0;
    let lambda = price.exp2() as f32;
    for band in units.iter().flat_map(|u| &u.bands) {
        let c = band.best(lambda);
        bits += usize::from(c.bits);
        distortion += c.distortion;
    }
    (bits, distortion)
}

impl Calibration {
    pub(super) const MIN_CENTER: f64 = -64.;
    pub(super) const MAX_CENTER: f64 = 64.;

    /// Update the running cost ratios when a frame leaves the lookahead queue.
    /// The sampling center is advanced independently at analysis time.
    pub fn observe(&mut self, frame: &super::Frame, result: &super::QuantizedFrame) {
        if !frame.may_update_calibration() || result.bits == 0 || result.distortion <= 0.0 {
            return;
        }
        let (bits, distortion) = proxy(&frame.units, result.log2_lambda);
        if bits > 32 {
            let ratio = result.bits as f32 / bits as f32;
            if ratio > 0.70 && ratio < 1.50 {
                self.bit_scale = 0.92 * self.bit_scale + 0.08 * ratio;
            }
        }
        if distortion > 1e-8 {
            let ratio = result.distortion / distortion;
            if ratio > 0.50 && ratio < 2.00 {
                self.distortion_scale = 0.92 * self.distortion_scale + 0.08 * ratio;
            }
        }
    }
}

fn estimate(
    units: &[UnitTable],
    price: f64,
    scale: Calibration,
    round: bool,
) -> Result<Point, Error> {
    let (bits, distortion) = proxy(units, price);
    point(bits, distortion, scale, round)
}

// The reference samples six half-octave steps in each direction and
// then changes to two-octave steps. The first eight upward prices and
// six downward prices use the same table depth as the center. Use the
// last free lane for the ninth upward price if the table stays unchanged.
const DISTANCES: [f64; 10] = [0.5, 1., 1.5, 2., 2.5, 3., 5., 7., 9., 11.];
const UP: usize = 9;
const DOWN: usize = 6;
const CENTER: usize = UP + DOWN;
const LANES: usize = 16;

fn prices(center: f64) -> [f64; LANES] {
    std::array::from_fn(|i| {
        if i < UP {
            center + DISTANCES[i]
        } else if i < CENTER {
            center - DISTANCES[i - UP]
        } else {
            center
        }
    })
}

// A worker knows the next price center before the previous frame has
// finished quantizing. Delay calibration and the sum over bands until
// the previous frame's coded-band flags are known.
struct Prices {
    lambda: [f32; LANES],
    lp: [f32; LANES],
    delta: [f32; LANES],
    cap: f32,
}

#[derive(Default)]
pub(super) struct Totals {
    rate: [u32; LANES],
    error: [f32; LANES],
}

impl Prices {
    fn new(center: f64, cap: f32) -> Self {
        let lambda = prices(center).map(|p| p.exp2() as f32);
        let lp = lambda.map(|l| l.min(cap));
        let delta = std::array::from_fn(|i| lambda[i] - lp[i]);
        Self {
            lambda,
            lp,
            delta,
            cap,
        }
    }

    #[cfg_attr(not(target_arch = "x86_64"), inline)]
    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn band(&self, band: &super::band::Table) -> Totals {
        let Self {
            lambda,
            lp,
            delta,
            cap,
        } = *self;
        let options = band.candidates();
        let zero = &options[0];
        let mut costs = lp.map(|l| l.mul_add(zero.effective_bits, zero.distortion));
        let mut rate = [0u32; LANES];
        let mut error = [zero.distortion; LANES];
        // Match Table::cost including both fused operations whenever
        // a price exceeds the cap. The last upward lane is the largest.
        let capped = band.metric.penalty != 0. && lambda[UP - 1] > cap;
        for c in &options[1..] {
            let b = f32::from(c.bits);
            let bp = c.effective_bits;
            let d = c.distortion;
            for j in 0..LANES {
                let v = if capped {
                    lp[j].mul_add(bp, delta[j].mul_add(b, d))
                } else {
                    lambda[j].mul_add(bp, d)
                };
                let better = v < costs[j];
                rate[j] = if better { u32::from(c.bits) } else { rate[j] };
                error[j] = if better { d } else { error[j] };
                costs[j] = if better { v } else { costs[j] };
            }
        }
        Totals { rate, error }
    }
}

impl Totals {
    fn add(&mut self, band: &Self) {
        for j in 0..LANES {
            self.rate[j] += band.rate[j];
            self.error[j] += band.error[j];
        }
    }

    fn points(&self, scale: Calibration) -> [Result<Point, Error>; LANES] {
        std::array::from_fn(|j| point(self.rate[j] as usize, self.error[j], scale, j == CENTER))
    }
}

pub(super) fn totals(units: &[UnitTable], center: f64, cap: f32) -> Totals {
    crate::cpu::dispatch(|| totals_inner(units, center, cap))
}

#[cfg_attr(target_arch = "x86_64", inline(always))]
fn totals_inner(units: &[UnitTable], center: f64, cap: f32) -> Totals {
    let prices = Prices::new(center, cap);
    let mut total = Totals::default();
    for t in units.iter().flat_map(|u| &u.bands) {
        total.add(&prices.band(t));
    }
    total
}

fn estimates(units: &[UnitTable], scale: Calibration, cap: f32) -> [Result<Point, Error>; LANES] {
    totals(units, scale.center, cap).points(scale)
}

fn point(bits: usize, distortion: f32, scale: Calibration, round: bool) -> Result<Point, Error> {
    let raw = (bits as f32).mul_add(scale.bit_scale, if round { 0.5 } else { 0.0 });
    if raw >= 65536.0 {
        return Err(Error::Curve);
    }
    Ok(Point {
        bits: raw as u16,
        distortion: distortion * scale.distortion_scale,
    })
}

pub(super) fn sample(
    units: &mut [UnitTable],
    main: usize,
    max: usize,
    cal: Calibration,
    profile: &Profile,
    preview: Option<&Totals>,
) -> Result<(Curve, Vec<f64>, f64, f64), Error> {
    let mut start = cal.center;
    let mut floor = start - 3.0;
    let mut batch = preview.map_or_else(|| estimates(units, cal, profile.cap), |p| p.points(cal));
    let mut first = batch[CENTER]?;
    if usize::from(first.bits) > max {
        while usize::from(first.bits) > max && start < 40.0 {
            start += if usize::from(first.bits) > 2 * max {
                4.0
            } else {
                1.0
            };
            first = estimate(units, start, cal, true)?;
        }
    } else if first.bits == 0 && first.distortion > 0.0 {
        while start > -24.0 && first.bits == 0 {
            start -= 4.0;
            if start < floor {
                let deeper = start.min(floor - 2.0);
                if extend(units, deeper, profile) {
                    floor = deeper;
                }
            }
            first = estimate(units, start, cal, true)?;
            if usize::from(first.bits) > max {
                let (mut lo, mut hi) = (start, start + 4.0);
                start = hi;
                for _ in 0..4 {
                    let mid = (lo + hi) * 0.5;
                    let p = estimate(units, mid, cal, true)?;
                    if usize::from(p.bits) > max {
                        lo = mid;
                    } else {
                        hi = mid;
                        if p.bits > 0 {
                            start = mid;
                        }
                    }
                }
                first = estimate(units, start, cal, true)?;
                break;
            }
        }
    }
    // The zero-bit recovery may return to the original center after
    // extending the tables. In that case the old prices are stale.
    if first.bits != 0 && start == cal.center && floor < start - 3.0 {
        batch = estimates(units, cal, profile.cap);
    }
    let mut samples = Vec::with_capacity(21);
    samples.push((start, first));
    let mut p = first;
    for (i, distance) in DISTANCES.into_iter().enumerate() {
        if p.bits == 0 || usize::from(p.bits) >= max {
            break;
        }
        let l2 = start - distance;
        if l2 < floor {
            let deeper = l2.min(floor - 2.0);
            if usize::from(p.bits) * 2 >= main * 3 || !extend(units, deeper, profile) {
                break;
            }
            floor = deeper;
        }
        p = if start == cal.center && i < DOWN {
            batch[i + UP]?
        } else {
            estimate(units, l2, cal, false)?
        };
        samples.push((l2, p));
    }
    samples.reverse();
    p = first;
    for (i, distance) in DISTANCES.into_iter().enumerate() {
        if usize::from(p.bits) <= main / 10 {
            break;
        }
        let l2 = start + distance;
        // Unlike the first eight probes, the ninth must see candidates
        // added during the downward sweep. Reuse it only at the original depth.
        p = if start == cal.center && i < UP && (i < UP - 1 || floor == start - 3.) {
            batch[i]?
        } else {
            estimate(units, l2, cal, false)?
        };
        samples.push((l2, p));
    }
    let mut points = Vec::<Point>::with_capacity(samples.len());
    let mut prices = Vec::with_capacity(samples.len());
    for (l2, p) in samples {
        if points
            .last()
            .is_some_and(|last| p.bits >= last.bits || p.distortion <= last.distortion)
        {
            continue;
        }
        points.push(p);
        prices.push(l2);
    }
    let mut center = cal.center;
    let top = usize::from(points[0].bits);
    if top > main {
        center = points
            .iter()
            .position(|p| usize::from(p.bits) <= main)
            .map_or(prices[prices.len() - 1] + 0.5, |i| prices[i]);
    } else if points.len() > 1
        && prices[0] < cal.center - 1.0
        && top > main / 4
        && top > usize::from(points[1].bits) * 17 / 16
    {
        center = prices[0];
    }
    let curve = Curve::new(&points).map_err(|_| Error::Curve)?;
    // Near silence can move the search below the next frame's valid range.
    // Bound only the feedback, preserving this frame's prices and curve.
    let center = center.clamp(Calibration::MIN_CENTER, Calibration::MAX_CENTER);
    Ok((curve, prices, center, floor))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Channels, Config,
        quantize::{
            Band, Block,
            band::{Position, Table},
        },
    };

    #[test]
    fn near_silence_bounds_only_the_next_sampling_center() {
        let profile = Profile::new(Config::new(48000, Channels::Mono, 40).unwrap());
        // The lowest price gives a better estimate but still fits the budget.
        let mut preview = Totals {
            rate: [60; LANES],
            error: [2.; LANES],
        };
        preview.rate[UP + DOWN - 1] = 500;
        preview.error[UP + DOWN - 1] = 1.;
        for (center, expected) in [(-60.5, -63.5), (-61., -64.), (-62., -64.), (-64., -64.)] {
            let cal = Calibration {
                center,
                bit_scale: 1.,
                distortion_scale: 1.,
            };
            let (_, prices, next, floor) =
                sample(&mut [], 792, 1024, cal, &profile, Some(&preview)).unwrap();
            assert_eq!(prices, [center - 3., center - 2.5]);
            assert_eq!(floor, center - 3.);
            assert_eq!(next, expected);
        }
    }

    #[test]
    fn ninth_upward_probe_is_invalidated_by_deeper_tables() {
        let profile = Profile::new(Config::new(48000, Channels::Mono, 64).unwrap());
        let band = Band {
            spectrum: vec![1.; 4],
            mask: 1e-6,
            weight: 1.,
            hole_cost: 0.,
            envelope: 0.,
        };
        let pos = Position {
            start: 0,
            band: 0,
            short: false,
            last: false,
            seed: 1,
        };
        let mut units = [UnitTable {
            block: Block::Long,
            bands: vec![Table::new(&band, pos, &profile).unwrap()],
        }];
        let cal = Calibration {
            center: 0.,
            bit_scale: 1.,
            distortion_scale: 1.,
        };
        // Make an accidental read observable even if the frontier would
        // eventually discard the point. Keep all earlier probes in range.
        let mut preview = Totals {
            rate: [100; LANES],
            error: [1.; LANES],
        };
        preview.rate[8] = 65536;
        // At the smaller budget the downward sweep stops before extending.
        assert!(matches!(
            sample(&mut units, 50, 1024, cal, &profile, Some(&preview)),
            Err(Error::Curve)
        ));
        let (_, _, _, floor) =
            sample(&mut units, 100, 1024, cal, &profile, Some(&preview)).unwrap();
        assert!(floor < cal.center - 3.);
    }

    #[test]
    fn every_price_matches_independent_candidate_selection() {
        let mut seed = 121u32;
        let mut saw_overflow = false;
        for kbps in [64, 128, 320] {
            let config = Config::new(48000, Channels::Stereo, kbps).unwrap();
            let profile = Profile::new(config);
            let mut units: Vec<_> = (0..4)
                .map(|u| {
                    let bands = config
                        .band_edges(Block::Long)
                        .windows(2)
                        .enumerate()
                        .map(|(i, e)| {
                            let spectrum = (e[0]..e[1])
                                .map(|_| {
                                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                                    (seed as i32) as f32 * if i == 0 { 0. } else { 1e-8 }
                                })
                                .collect();
                            let b = Band {
                                spectrum,
                                mask: 1e-8,
                                weight: 0.31,
                                hole_cost: if (i + u) % 3 == 0 { 0. } else { 2.35 },
                                envelope: 0.48,
                            };
                            let pos = Position {
                                start: e[0],
                                band: i,
                                short: false,
                                last: e[1] == 576,
                                seed,
                            };
                            Table::new(&b, pos, &profile).unwrap()
                        })
                        .collect();
                    UnitTable {
                        block: Block::Long,
                        bands,
                    }
                })
                .collect();
            for floor in [12., -7., -64.] {
                extend(&mut units, floor, &profile);
                let cap = f64::from(profile.cap).log2();
                // At cap - 8 only the ninth upward price exceeds the cap.
                for center in [-64., -30., cap - 8., -8., cap, 2., 64.] {
                    for bit_scale in [0.01, 1.05, 10.] {
                        let cal = Calibration {
                            center,
                            bit_scale,
                            distortion_scale: 0.98,
                        };
                        let batch = estimates(&units, cal, profile.cap);
                        for (i, p) in prices(center).into_iter().enumerate() {
                            let scalar = estimate(&units, p, cal, i == CENTER);
                            saw_overflow |= scalar == Err(Error::Curve);
                            assert_eq!(
                                batch[i].map(|v| (v.bits, v.distortion.to_bits())),
                                scalar.map(|v| (v.bits, v.distortion.to_bits()))
                            );
                        }
                    }
                }
            }
        }
        assert!(saw_overflow);
    }
}
