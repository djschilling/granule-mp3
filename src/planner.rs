// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-18. LGPL-2.0-or-later. See NOTICE.md.
//! Native rate-distortion planning, adapted from FLAME's flame_quant.h
//! (fq_frame_points, fq_plan), LGPL-2.0-or-later. See COPYING and README.md.

use crate::reservoir::{MAX_BYTES, Reservoir};
use std::fmt;

/// Number of future frames used when planning the current frame.
pub const DEFAULT_LOOKAHEAD: usize = 48;
/// Maximum number of future frames accepted by the planner.
pub const MAX_LOOKAHEAD: usize = 64;
const STATES: usize = MAX_BYTES + 1;
const BIG: f32 = 1e30;

/// An estimated cost and error for one way to encode a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    /// Estimated number of main data bits.
    pub bits: u16,
    /// Estimated perceptual error at this rate.
    pub distortion: f32,
}

/// Failure to allocate a bit budget across the lookahead window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanError {
    /// A frame has invalid rate or distortion estimates.
    InvalidCurve,
    /// The planning window is empty or too long.
    InvalidWindow,
    /// The estimated cost of a bit after the window is invalid.
    InvalidPrice,
}

impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidCurve => "expected 1–48 points with decreasing bits and increasing finite, nonnegative distortion",
            Self::InvalidWindow => "expected the current frame and up to 64 future frames",
            Self::InvalidPrice => "invalid terminal bit price",
        })
    }
}

impl std::error::Error for PlanError {}

/// One frame's rate-distortion frontier, ordered from most to fewest bits.
/// Odd indices hold interpolated points used only for the two finest grids.
#[derive(Clone, Debug)]
pub struct Curve(Box<[Point]>);

impl Curve {
    /// Original frontier points without the interpolated planning midpoints.
    pub fn points(&self) -> impl ExactSizeIterator<Item = Point> + '_ {
        self.0.iter().step_by(2).copied()
    }
    /// Validate the descending bit counts and increasing errors, then interpolate midpoints.
    pub fn new(points: &[Point]) -> Result<Self, PlanError> {
        if !(1..=48).contains(&points.len())
            || points.iter().any(|p| !(0.0..BIG).contains(&p.distortion))
            || points
                .windows(2)
                .any(|p| p[0].bits <= p[1].bits || p[0].distortion >= p[1].distortion)
        {
            return Err(PlanError::InvalidCurve);
        }
        let mut dense = Vec::with_capacity(points.len() * 2 - 1);
        dense.push(points[0]);
        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let distortion = if a.distortion == 0.0 {
                b.distortion * 0.5
            } else {
                let product = a.distortion * b.distortion;
                if !product.is_finite() {
                    return Err(PlanError::InvalidCurve);
                }
                product.sqrt()
            };
            dense.push(Point {
                bits: a.bits - (a.bits - b.bits) / 2,
                distortion,
            });
            dense.push(b);
        }
        Ok(Self(dense.into_boxed_slice()))
    }
}

/// The quantizer can deviate from the target up to the physical frame limit.
/// Entry r is the cost of the future if r bytes are left after this frame.
#[derive(Clone, Debug)]
pub struct Plan {
    /// Suggested main data budget for the current frame in bits.
    pub target_bits: usize,
    /// Expected future distortion indexed by the bytes saved after this frame.
    pub future_costs: Vec<f32>,
}

fn grid(offset: usize, count: usize, capacity: usize) -> usize {
    if capacity >= 256 && count > 18 && offset > 16 {
        16
    } else if capacity >= 128 && count > 10 && offset > 8 {
        8
    } else if capacity >= 64 && count > 5 && offset > 3 {
        4
    } else {
        2
    }
}

// Double the grid into the other work buffer. Each adjacent coarse
// pair yields two independent outputs. Odd limits need extrapolation.
fn expand(values: &[f32; STATES], out: &mut [f32; STATES], limit: usize) {
    let last = limit / 2;
    for (pair, src) in out[..2 * last]
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(values.windows(2))
    {
        pair[0] = src[0];
        pair[1] = 0.5 * (src[0] + src[1]);
    }
    out[2 * last] = values[last];
    if !limit.is_multiple_of(2) {
        out[limit] = if last == 0 {
            values[0]
        } else {
            values[last] + 0.5 * (values[last] - values[last - 1])
        };
    }
}

// Full reservoir grids have a multiple of 32 states. Keep each block's
// best scores in registers while visiting the choices. Infinity below
// zero makes a deficit infeasible, and the last value above the grid
// models a full reservoir. This keeps both edges out of the SIMD loop.
#[inline(never)]
fn full_grid<const N: usize>(curve: &Curve, main: usize, next: &[f32; STATES], out: &mut [f32]) {
    const LANES: usize = 32;
    debug_assert_eq!(out.len(), N);
    debug_assert!(N.is_multiple_of(LANES));
    let spacing = STATES / N;
    let mut tmp = [[0.; N]; 3];
    tmp[0].fill(f32::INFINITY);
    tmp[1].copy_from_slice(&next[..N]);
    tmp[2].fill(next[N - 1]);
    let row = tmp.as_flattened();
    let stride = if spacing == 2 { 1 } else { 2 };
    let shift_bits = (8 * spacing).trailing_zeros();
    for (k, chunk) in out.as_chunks_mut::<LANES>().0.iter_mut().enumerate() {
        let mut best = [BIG; LANES];
        // Shifts arrive in ascending order. Ignore unaffordable choices
        // and retain the first point for each distinct shift.
        let base = (k * LANES) as i32;
        let mut previous = -(LANES as i32);
        for point in curve.0.iter().step_by(stride) {
            let shift = base + ((main as i32 - i32::from(point.bits)) >> shift_bits);
            if shift <= previous {
                continue;
            }
            previous = shift;
            let start = (N as i32 + shift.min(N as i32 - 1)) as usize;
            let cost = point.distortion;
            let block = &row[start..start + LANES];
            for i in 0..LANES {
                best[i] = best[i].min(cost + block[i]);
            }
            // The coarse grids visit only original points, with strictly
            // increasing distortion. Once all lanes saturate, later
            // choices lead to the same state at a higher price.
            if spacing > 2 && shift >= N as i32 - 1 {
                break;
            }
        }
        *chunk = best;
    }
}

fn partial_grid(
    curve: &Curve,
    main: usize,
    spacing: usize,
    reset: bool,
    next: &mut [f32; STATES],
    out: &mut [f32],
) {
    let quantum = (8 * spacing) as i32;
    let limit = out.len() - 1;
    let cap = if reset { 0 } else { limit };
    // At least two bytes per grid cell, leaving the upper half of the
    // buffer free. Saturate once here instead of clamping every lookup.
    let full = next[cap];
    next[cap + 1..=2 * limit].fill(full);
    let mut previous = i32::MIN;
    out.fill(BIG);
    let stride = if spacing == 2 { 1 } else { 2 };
    for point in curve.0.iter().step_by(stride) {
        let shift = (main as i32 - i32::from(point.bits)) >> quantum.trailing_zeros();
        if previous == shift {
            continue;
        }
        previous = shift;
        let start = (-shift).max(0) as usize;
        if start > limit {
            continue;
        }
        let offset = shift.clamp(0, cap as i32) as usize;
        let dst = &mut out[start..];
        let src = &next[offset..offset + dst.len()];
        for (value, &future) in dst.iter_mut().zip(src) {
            *value = value.min(point.distortion + future);
        }
    }
}

// Each choice moves to a different fill level. Round deficits away from
// zero so a choice is affordable only when its entire bit cost fits.
fn step(
    curve: &Curve,
    main: usize,
    spacing: usize,
    reset: bool,
    next: &mut [f32; STATES],
    out: &mut [f32],
) {
    let quantum = (8 * spacing) as i32;
    debug_assert!(spacing.is_power_of_two());
    match (spacing, out.len(), reset) {
        (16, 32, false) => full_grid::<32>(curve, main, next, out),
        (8, 64, false) => full_grid::<64>(curve, main, next, out),
        (4, 128, false) => full_grid::<128>(curve, main, next, out),
        (2, 256, false) => full_grid::<256>(curve, main, next, out),
        _ => partial_grid(curve, main, spacing, reset, next, out),
    }
    // If even the cheapest bitrate cannot fit, extrapolate its distortion
    // for the unsampled deficit and leave an empty reservoir.
    let last = curve.0.last().unwrap();
    let inv = 4.0 / f32::from(last.bits.max(1));
    for (r, value) in out.iter_mut().enumerate() {
        if *value < BIG {
            break;
        }
        let deficit = i32::from(last.bits) - main as i32 - quantum * r as i32;
        *value = last.distortion * (1.0 + deficit as f32 * inv) + next[0];
    }
}

impl Reservoir {
    /// Plan without consuming input. The first curve belongs to the current
    /// frame. Supply the previous quantizer's log2(lambda), initially 0.
    /// A zero-based reset offset of 0 drains after the current frame.
    /// FLAME's default terminal price multiplier is 1.
    #[cfg(any(test, feature = "unstable-internals"))]
    pub fn plan(
        &self,
        curves: &[Curve],
        last_log2_lambda: f64,
        reset_after: Option<usize>,
    ) -> Result<Plan, PlanError> {
        self.plan_window(curves.len(), |i| &curves[i], last_log2_lambda, reset_after)
    }

    pub(crate) fn plan_window<'a>(
        &self,
        n: usize,
        curve: impl Fn(usize) -> &'a Curve,
        last_log2_lambda: f64,
        reset_after: Option<usize>,
    ) -> Result<Plan, PlanError> {
        if !(1..=MAX_LOOKAHEAD + 1).contains(&n) {
            return Err(PlanError::InvalidWindow);
        }
        let price = last_log2_lambda.exp2() as f32;
        if !last_log2_lambda.is_finite() || !(0.0..BIG / 4096.0).contains(&price) {
            return Err(PlanError::InvalidPrice);
        }
        let frame = self.frame();
        let capacity = frame.capacity_bytes;
        let mut slots = self.slots;
        let mut main = [0; MAX_LOOKAHEAD + 1];
        for bits in &mut main[..n] {
            let (_, bytes) = slots.advance();
            *bits = slots.main_bits(bytes);
        }

        let mut a = [0.0; STATES];
        let mut b = [0.0; STATES];
        let (mut next, mut out) = (&mut a, &mut b);
        let mut spacing = grid(n - 1, n, capacity);
        for (r, cost) in next[..=capacity / spacing].iter_mut().enumerate() {
            *cost = -price * (8 * spacing) as f32 * r as f32;
        }
        for i in (1..n).rev() {
            let finer = grid(i, n, capacity);
            if finer < spacing {
                spacing = finer;
                expand(next, out, capacity / spacing);
                std::mem::swap(&mut next, &mut out);
            }
            step(
                curve(i),
                main[i],
                spacing,
                reset_after == Some(i),
                next,
                &mut out[..=capacity / spacing],
            );
            std::mem::swap(&mut next, &mut out);
        }
        // The current decision always uses individual bytes, even when
        // the future was evaluated on a coarse grid.
        expand(next, out, capacity);
        let next = out;
        let cap = if reset_after == Some(0) { 0 } else { capacity };
        let mut best = BIG;
        let mut saved = 0;
        for point in &curve(0).0 {
            if let Some(left) = frame.available_bits.checked_sub(usize::from(point.bits)) {
                let r = (left / 8).min(cap);
                let cost = point.distortion + next[r];
                if cost < best {
                    best = cost;
                    saved = r;
                }
            }
        }
        Ok(Plan {
            target_bits: frame.available_bits - 8 * saved,
            future_costs: next[..=cap].to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_grid_matches_variable_grid_at_block_boundaries() {
        let points: Vec<_> = (0..48)
            .map(|i| Point {
                bits: 5 * (47 - i) * (47 - i),
                distortion: i as f32 * 0.125,
            })
            .collect();
        let curve = Curve::new(&points).unwrap();
        let future: [f32; STATES] = std::array::from_fn(|i| ((i * 13 + 19) % 97) as f32 - 50.25);
        fn check<const N: usize>(curve: &Curve, future: &[f32; STATES]) {
            for main in [8, 504, 512, 520, 2048, 4088, 4096, 4104, 8192, 15360] {
                let mut slow = [0.; N];
                let mut fast = [0.; N];
                let mut copy = *future;
                partial_grid(curve, main, STATES / N, false, &mut copy, &mut slow);
                full_grid::<N>(curve, main, future, &mut fast);
                assert_eq!(fast.map(f32::to_bits), slow.map(f32::to_bits));
            }
        }
        check::<32>(&curve, &future);
        check::<64>(&curve, &future);
        check::<128>(&curve, &future);
        check::<256>(&curve, &future);
    }

    #[test]
    fn interpolation_matches_each_reservoir_size() {
        let coarse: [_; STATES] = std::array::from_fn(|i| (i as f32 - 60.25) * 0.317);
        let mut fine = [0.; STATES];
        for limit in 0..STATES {
            fine.fill(f32::NAN);
            expand(&coarse, &mut fine, limit);
            for (r, &got) in fine[..=limit].iter().enumerate() {
                let k = r / 2;
                let expected = if r % 2 == 0 || limit == 1 {
                    coarse[k]
                } else if r == limit {
                    coarse[k] + 0.5 * (coarse[k] - coarse[k - 1])
                } else {
                    0.5 * (coarse[k] + coarse[k + 1])
                };
                assert_eq!(got.to_bits(), expected.to_bits());
            }
        }
    }

    #[test]
    fn contiguous_transitions_match_individually_clamped_costs() {
        let curve = Curve::new(
            &[65535, 5005, 2065, 2049, 2048, 2047, 2025, 1879, 129, 91]
                .into_iter()
                .enumerate()
                .map(|(i, bits)| Point {
                    bits,
                    distortion: (1 + i * i) as f32 * 0.31,
                })
                .collect::<Vec<_>>(),
        )
        .unwrap();
        for spacing in [2, 4, 8, 16] {
            let quantum = (8 * spacing) as i32;
            for limit in [0, 1, 2, 7, 8, 15, 16, 19, MAX_BYTES / spacing] {
                for main in [0, 80, 2048, 8192] {
                    for reset in [false, true] {
                        let cap = if reset { 0 } else { limit };
                        let costs: [_; STATES] = std::array::from_fn(|i| {
                            if i > limit {
                                f32::NAN
                            } else {
                                0.337 * (45. - i as f32)
                            }
                        });
                        let mut next = costs;
                        let mut got = vec![f32::NAN; limit + 1];
                        step(&curve, main, spacing, reset, &mut next, &mut got);
                        for (r, &value) in got.iter().enumerate() {
                            let mut best = BIG;
                            for p in curve.0.iter().step_by(if spacing == 2 { 1 } else { 2 }) {
                                let shift = (main as i32 - i32::from(p.bits)).div_euclid(quantum);
                                let end = r as i32 + shift;
                                if end >= 0 {
                                    best = best.min(p.distortion + costs[(end as usize).min(cap)]);
                                }
                            }
                            if best == BIG {
                                let p = curve.0.last().unwrap();
                                let deficit = i32::from(p.bits) - main as i32 - quantum * r as i32;
                                best = p.distortion
                                    * (1. + deficit as f32 * (4. / f32::from(p.bits)))
                                    + costs[0];
                            }
                            assert_eq!(
                                value.to_bits(),
                                best.to_bits(),
                                "spacing={spacing}, limit={limit}, main={main}, reset={reset}, r={r}"
                            );
                        }
                    }
                }
            }
        }
    }
}
