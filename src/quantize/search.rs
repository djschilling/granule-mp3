// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-27. LGPL-2.0-or-later. See NOTICE.md.
// Adapted from fq_set_lambda, fqi_search and fq_realize. LGPL-2.0-or-later.
use super::{
    Block, Error, Frame, UnitTable,
    band::{MAX_STEPS, Selection, Table},
    huffman,
};
use crate::planner::Plan;

pub(super) const PRE: [i32; 22] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 3, 2, 0,
];
pub(crate) const SLEN: [(usize, usize); 16] = [
    (0, 0),
    (0, 1),
    (0, 2),
    (0, 3),
    (3, 0),
    (1, 1),
    (1, 2),
    (1, 3),
    (2, 1),
    (2, 2),
    (2, 3),
    (3, 1),
    (3, 2),
    (3, 3),
    (4, 2),
    (4, 3),
];

/// Coding parameters and quantized spectrum for one granule and channel.
#[derive(Debug, Clone)]
pub struct QuantizedUnit {
    /// Window sequence carried in the side information.
    pub block: Block,
    /// Eight-bit index for the overall quantization step.
    pub global_gain: u8,
    /// Use the larger of the two MPEG-1 scalefactor step sizes.
    pub scalefac_scale: bool,
    /// Apply the MPEG-1 high-band preemphasis table.
    pub preflag: bool,
    /// Gain adjustments for the three short windows.
    pub subblock_gain: [u8; 3],
    /// Index selecting the pair of scalefactor bit widths.
    pub scalefac_compress: u8,
    /// Scalefactor values in bitstream order.
    pub scalefactors: Vec<u8>,
    /// Signed indices in the same reordered spectral layout as the input.
    pub lines: [i16; 576],
    /// Weighted distortion for this unit.
    pub distortion: f32,
    /// Estimated cost before the exact Huffman region search.
    #[cfg(feature = "unstable-internals")]
    pub estimated_bits: usize,
    /// Scalefactors plus the region and count1 Huffman costs.
    pub bits: usize,
}

/// Quantization result for an entire frame.
#[derive(Debug, Clone)]
pub struct QuantizedFrame {
    /// Units in granule order, with channels adjacent within each granule.
    pub units: Vec<QuantizedUnit>,
    /// Total payload bits across the units, excluding headers and side information.
    pub bits: usize,
    /// Sum of the units' perceptual distortion scores.
    pub distortion: f32,
    /// Base-two logarithm of the bit price used for this frame.
    pub log2_lambda: f64,
}

// Sixteen scalefactors at stride four span 60 additional prices.
const WIDTH: usize = SHORT_LANES + 15 * 4;
type Scratch = [[f32; WIDTH]; 2];

// Sums indexed by scalefac_scale, scalefactor bit width, and gain lane.
type Sums<const N: usize, const L: usize> = [[[f32; N]; L]; 2];

// Reuse the same rows across the units of a price probe. Explicit
// candidate indices are needed only before the single-option suffix.
// Steps that tie or lose to silence are never selected.
#[derive(Clone, Copy)]
struct Row {
    zero: i32,
    active: usize,
    suffix: usize,
    costs: [f32; MAX_STEPS],
    options: [u8; MAX_STEPS],
    optimum: Option<i32>,
}

// Silence is a valid, nonnegative fallback for every step. Only a
// strictly cheaper candidate can replace it, so neither NaNs nor negative
// costs reach the reductions. Unsigned order agrees with cost order and
// lets the compiler vectorize minima without floating-point NaN checks.
#[inline]
fn min_cost(a: f32, b: f32) -> f32 {
    f32::from_bits(a.to_bits().min(b.to_bits()))
}

impl Row {
    // price_inner writes the suffix before any option lookup. An all-zero
    // initializer lets LLVM clear all 39 rows in one operation per probe.
    const EMPTY: Self = Self {
        zero: 0,
        active: 0,
        suffix: 0,
        costs: [0.; MAX_STEPS],
        options: [0; MAX_STEPS],
        optimum: None,
    };

    #[inline(never)]
    fn price(&mut self, t: &Table, lambda: f32) {
        crate::cpu::dispatch(|| self.price_inner(t, lambda))
    }

    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn price_inner(&mut self, t: &Table, lambda: f32) {
        let all = t.candidates();
        let none = t.cost(&all[0], lambda);
        self.zero = t.zero;
        self.active = t.active;
        self.options[0] = 0;
        self.costs[0] = none;
        if t.active == 1 {
            self.optimum = None;
            self.suffix = 1;
            return;
        }

        // Wide and fill alternatives cluster near silence. Try a split
        // after twelve nonzero steps, then verify it from the candidate
        // counts. Since each step occurs at least once, exactly one slot
        // per remaining step proves there are no more alternatives.
        let capped = t.metric.penalty != 0. && lambda > t.cap;
        let mut dense = self.active.min(13);
        let mut start = all.len() - (self.active - dense);
        if usize::from(all[start - 1].selection.k) + 1 != dense || capped {
            dense = self.active;
            start = all.len();
        }
        let (prefix, tail) = all.split_at(start);
        self.suffix = dense;

        // Adjacent candidates for one step share its current minimum.
        // Begin every new step at the silence cost. A tied option never
        // replaces the earlier one.
        let mut prev = 0;
        let mut last_cost = none;
        let mut last_i = 0;
        let mut best = none;
        let mut step = 0;
        for (i, c) in prefix.iter().enumerate().skip(1) {
            let cost = t.cost(c, lambda);
            let k = c.selection.k as usize;
            if cost < best {
                step = k;
                best = cost;
            }
            let previous = if k == prev { last_cost } else { none };
            last_i = if cost < previous { i as u8 } else { last_i };
            last_cost = if cost < previous { cost } else { previous };
            self.options[k] = last_i;
            self.costs[k] = last_cost;
            prev = k;
        }

        // With no cap adjustment the price is a single fused operation.
        // The suffix can stream directly into the remaining cost slots.
        let dst = &mut self.costs[dense..self.active];
        for (i, (c, v)) in tail.iter().zip(dst).enumerate() {
            let cost = lambda.mul_add(c.effective_bits, c.distortion);
            *v = if cost < none { cost } else { none };
            if cost < best {
                step = i + dense;
                best = cost;
            }
        }
        self.optimum = (step != 0).then_some(self.zero - step as i32);
    }

    fn option(&self, k: usize, count: usize) -> usize {
        if k < self.suffix {
            self.options[k] as usize
        } else {
            count - self.active + k
        }
    }

    fn index(&self, step: i32) -> usize {
        let k = (self.zero - step) as usize;
        if k < self.active { k } else { 0 }
    }

    // Build both scalefac_scale rows together. The minimum over 2^l
    // values spaced by two is the minimum over two interleaved rows of
    // 2^(l-1) values spaced by four. Both scales also share the input
    // range, padded with the silence cost outside the active steps.
    #[inline]
    fn accumulate<const N: usize, const L: usize>(
        &self,
        top: i32,
        scratch: &mut Scratch,
        sums: &mut Sums<N, L>,
        mut pre: Option<(&mut Sums<N, L>, usize)>,
    ) {
        if self.active == 1 {
            return;
        }
        let none = self.costs[0];
        if self.optimum.is_none() {
            // A uniform row still contributes to rounding of subsequent sums.
            for level in sums.iter_mut().flatten() {
                for cost in level {
                    *cost += none;
                }
            }
            if let Some((other, _)) = pre {
                for level in other.iter_mut().flatten() {
                    for cost in level {
                        *cost += none;
                    }
                }
            }
            return;
        }
        // The largest PRE offset is three scale steps of width four.
        let lanes = N + if pre.is_some() { 3 * 4 } else { 0 };
        let width = 1 << (L - 1);
        let len = lanes + 4 * (width - 1);
        let [buffer, other] = scratch;
        let next = &mut other[..len];
        let prices = &mut buffer[..len];
        prices.fill(none);
        let offset = self.zero - top;
        let src = offset.max(0) as usize;
        let dst = (-offset).max(0) as usize;
        let count = self.active.saturating_sub(src).min(len.saturating_sub(dst));
        if count > 0 {
            prices[dst..dst + count].copy_from_slice(&self.costs[src..src + count]);
        }
        for i in 0..N {
            sums[0][0][i] += prices[i];
            sums[1][0][i] += prices[i];
        }
        if let Some((other, shift)) = &mut pre {
            for (scale, levels) in other.iter_mut().enumerate() {
                let off = *shift * (2 << scale);
                for (sum, &v) in levels[0].iter_mut().zip(&prices[off..off + N]) {
                    *sum += v;
                }
            }
        }

        // A level doubles the number of scalefactors considered per gain.
        // Fixed shifts and slice lengths let the compiler vectorize each
        // reduction. Alternate the two buffers so the input stays intact.
        #[inline(always)]
        fn extend<const N: usize, const L: usize>(
            level: usize,
            prices: &[f32],
            next: &mut [f32],
            sums: &mut Sums<N, L>,
            pre: &mut Option<(&mut Sums<N, L>, usize)>,
        ) {
            // Complete the narrow scale before replacing the old minima.
            for i in 0..N {
                sums[0][level][i] += min_cost(prices[i], prices[i + 2]);
            }
            if let Some((other, shift)) = pre.as_mut() {
                let off = 2 * *shift;
                let row = &prices[off..off + N + 2];
                for i in 0..N {
                    other[0][level][i] += min_cost(row[i], row[i + 2]);
                }
            }
            // Separate input and output allow SIMD even at the shortest
            // shift. Only the prefix needed by the next level is written.
            let shift = 4 << (level - 1);
            let n = prices.len() - 4 * ((1 << level) - 1);
            for i in 0..n {
                next[i] = min_cost(prices[i], prices[i + shift]);
            }

            for i in 0..N {
                sums[1][level][i] += next[i];
            }
            if let Some((other, shift)) = pre.as_mut() {
                let off = 4 * *shift;
                let row = &next[off..off + N];
                for i in 0..N {
                    other[1][level][i] += row[i];
                }
            }
        }
        // The unscaled band uses only level zero. SLEN permits at most
        // four extra levels in the first group and three in the second.
        const { assert!(L >= 1 && L <= 5) }
        if L > 1 {
            extend(1, prices, next, sums, &mut pre);
        }
        if L > 2 {
            extend(2, next, prices, sums, &mut pre);
        }
        if L > 3 {
            extend(3, prices, next, sums, &mut pre);
        }
        if L > 4 {
            extend(4, next, prices, sums, &mut pre);
        }
    }
}

pub(super) fn scale_bits(short: bool, comp: usize) -> usize {
    let (a, b) = SLEN[comp];
    if short { 18 * (a + b) } else { 11 * a + 10 * b }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct Choice {
    gain: i32,
    scale: i32,
    pre: bool,
    sub: [u8; 3],
    comp: usize,
}

impl Choice {
    fn base(&self, b: usize) -> i32 {
        self.gain
            - 8 * i32::from(self.sub[b % 3])
            - if self.pre {
                PRE[b] * (2 << self.scale)
            } else {
                0
            }
    }
}

// The 15 global gains overlap across all eight short-block subblock
// gains (spacing 8). Round lane counts up to multiples of eight.
const LONG_LANES: usize = 16;
const SHORT_LANES: usize = 72;

struct Gains {
    top: i32,
    count: usize,
    penalty: [f32; 16],
    best: Choice,
    cost: f32,
}

impl Gains {
    // At scale 1, gain 255 is excluded. Keep both grids aligned
    // and ignore that lane only during the final choice.
    fn first_lane(&self, scale: usize) -> usize {
        usize::from(self.top == 255 && scale == 1)
    }

    // Keep only the best cost per lane. Resolve the compression index
    // just for the winner, using ascending gain and compression on ties.
    #[inline]
    fn winner(
        &mut self,
        scale: usize,
        score: impl Fn(usize, usize) -> f32,
    ) -> Option<(usize, usize)> {
        let start = self.first_lane(scale);
        // Compression zero has no scalefactor bits and hence no penalty.
        let mut best: [f32; LONG_LANES] = std::array::from_fn(|i| score(0, i));
        for (comp, &penalty) in self.penalty.iter().enumerate().skip(1) {
            for (i, cost) in best.iter_mut().enumerate() {
                let v = score(comp, i) + penalty;
                *cost = min_cost(*cost, v);
            }
        }
        let mut win = None;
        for i in (start..self.count).rev() {
            if best[i] < self.cost {
                self.cost = best[i];
                win = Some(i);
            }
        }
        let lane = win?;
        let comp = (0..SLEN.len())
            .find(|&comp| score(comp, lane) + self.penalty[comp] == self.cost)
            .unwrap();
        Some((lane, comp))
    }

    fn long(&mut self, rows: &[Row]) {
        let mut scratch = [[0.; WIDTH]; 2];
        let mut first = [[[0.; LONG_LANES]; 5]; 2];
        let mut second = [[[0.; LONG_LANES]; 4]; 2];
        let mut emphasized = second;
        let mut last = [[[0.; LONG_LANES]]; 2];
        for row in &rows[..11] {
            row.accumulate(self.top, &mut scratch, &mut first, None);
        }
        for (row, &offset) in rows[11..21].iter().zip(&PRE[11..]) {
            row.accumulate(
                self.top,
                &mut scratch,
                &mut second,
                Some((&mut emphasized, offset as usize)),
            );
        }
        if let Some(row) = rows.get(21) {
            row.accumulate(self.top, &mut scratch, &mut last, None);
        }
        for scale in 0..2 {
            for (pre, high) in [(false, &second), (true, &emphasized)] {
                let score = |comp: usize, i: usize| {
                    let (a, b) = SLEN[comp];
                    first[scale][a][i] + high[scale][b][i] + last[scale][0][i]
                };
                if let Some((lane, comp)) = self.winner(scale, score) {
                    self.best = Choice {
                        gain: self.top - lane as i32,
                        scale: scale as i32,
                        pre,
                        comp,
                        sub: [0; 3],
                    };
                }
            }
        }
    }

    fn short(&mut self, rows: &[Row]) {
        let mut scratch = [[0.; WIDTH]; 2];
        let mut costs = [[[0.; LONG_LANES]; 16]; 2];
        let mut sub = [[[[0u8; LONG_LANES]; 16]; 2]; 3];
        for (w, window) in sub.iter_mut().enumerate() {
            let mut first = [[[0.; SHORT_LANES]; 5]; 2];
            let mut second = [[[0.; SHORT_LANES]; 4]; 2];
            let mut last = [[[0.; SHORT_LANES]]; 2];
            for row in rows[w..18].iter().step_by(3) {
                row.accumulate(self.top, &mut scratch, &mut first, None);
            }
            for row in rows[18 + w..36].iter().step_by(3) {
                row.accumulate(self.top, &mut scratch, &mut second, None);
            }
            if let Some(row) = rows.get(36 + w) {
                row.accumulate(self.top, &mut scratch, &mut last, None);
            }
            for scale in 0..2 {
                add_window(
                    &first[scale],
                    &second[scale],
                    &last[scale][0],
                    &mut costs[scale],
                    &mut window[scale],
                );
            }
        }
        for (scale, row) in costs.iter().enumerate() {
            if let Some((lane, comp)) = self.winner(scale, |comp, i| row[comp][i]) {
                self.best = Choice {
                    gain: self.top - lane as i32,
                    scale: scale as i32,
                    pre: false,
                    comp,
                    sub: std::array::from_fn(|w| sub[w][scale][comp][lane]),
                };
            }
        }
    }
}

fn add_window(
    first: &[[f32; SHORT_LANES]; 5],
    second: &[[f32; SHORT_LANES]; 4],
    last: &[f32; SHORT_LANES],
    costs: &mut [[f32; LONG_LANES]; 16],
    sub: &mut [[u8; LONG_LANES]; 16],
) {
    for (comp, &(a, b)) in SLEN.iter().enumerate() {
        // Lane i and lane i+8 share seven of the eight subblock
        // gains. Compare their common middle once, then add the
        // two endpoints. On a tie the earlier gain must win.
        let at = |i: usize| first[a][i] + second[b][i] + last[i];
        let mut middle: [f32; 8] = std::array::from_fn(|i| at(8 + i));
        let mut index = [1u32; 8];
        for g in 2..8 {
            for i in 0..8 {
                let v = at(g * 8 + i);
                index[i] = if v < middle[i] { g as u32 } else { index[i] };
                middle[i] = if v < middle[i] { v } else { middle[i] };
            }
        }
        for i in 0..8 {
            let left = at(i);
            let right = at(64 + i);
            sub[comp][i] = if middle[i] < left { index[i] as u8 } else { 0 };
            sub[comp][8 + i] = if right < middle[i] {
                7
            } else {
                (index[i] - 1) as u8
            };
            costs[comp][i] += min_cost(left, middle[i]);
            costs[comp][8 + i] += min_cost(middle[i], right);
        }
    }
}

fn search(rows: &[Row], short: bool, lambda: f32) -> Choice {
    let best = Choice {
        gain: 210,
        ..Choice::default()
    };
    let Some(center) = rows.iter().filter_map(|row| row.optimum).max() else {
        return best;
    };
    let top = (center + 4).min(255);
    let bottom = (center - 10).max(0);
    if bottom > top {
        return best;
    }
    let mut gains = Gains {
        top,
        count: (top - bottom + 1) as usize,
        penalty: std::array::from_fn(|i| lambda * scale_bits(short, i) as f32),
        best,
        cost: f32::INFINITY,
    };
    if short {
        gains.short(rows);
    } else {
        gains.long(rows);
    }
    gains.best
}

// Even the longest short-block layout has only 13 bands per window.
// Keep the probe small and independent of the growing candidate vectors.
pub(super) struct TrialUnit {
    choice: Choice,
    scalefactors: [u8; 36],
    selections: [Selection; 39],
    distortion: f32,
    pub estimated_bits: usize,
}

fn select(unit: &UnitTable, lambda: f32, scratch: &mut [Row; 39]) -> TrialUnit {
    let rows = &mut scratch[..unit.bands.len()];
    for (row, t) in rows.iter_mut().zip(&unit.bands) {
        row.price(t, lambda);
    }
    let short = unit.block == Block::Short;
    let (nsf, split) = if short { (36, 18) } else { (21, 11) };
    let choice = search(rows, short, lambda);
    let mut out = TrialUnit {
        choice,
        scalefactors: [0; 36],
        selections: [Selection::default(); 39],
        distortion: 0.0,
        estimated_bits: scale_bits(short, choice.comp),
    };
    let (a, z) = SLEN[choice.comp];
    for (b, (row, t)) in rows.iter().zip(&unit.bands).enumerate() {
        let width = if b >= nsf {
            0
        } else if b < split {
            a
        } else {
            z
        };
        let mut k = 0;
        if row.optimum.is_some() {
            let base = choice.base(b);
            let mut best_sf = 0;
            let mut cost = row.costs[0];
            for sf in 0..1 << width {
                let j = row.index(base - (2 << choice.scale) * sf);
                if row.costs[j] < cost {
                    k = j;
                    best_sf = sf;
                    cost = row.costs[j];
                }
            }
            if b < nsf {
                out.scalefactors[b] = best_sf as u8;
            }
        }
        let candidates = t.candidates();
        let c = &candidates[row.option(k, candidates.len())];
        out.selections[b] = c.selection;
        out.distortion += c.distortion;
        out.estimated_bits += usize::from(c.bits);
    }
    out
}

impl TrialUnit {
    fn realize(&self, unit: &UnitTable) -> QuantizedUnit {
        let short = unit.block == Block::Short;
        let (nsf, split) = if short { (36, 18) } else { (21, 11) };
        let mut out = QuantizedUnit {
            block: unit.block,
            global_gain: self.choice.gain as u8,
            scalefac_scale: self.choice.scale != 0,
            preflag: self.choice.pre,
            subblock_gain: self.choice.sub,
            scalefac_compress: self.choice.comp as u8,
            scalefactors: self.scalefactors[..nsf].to_vec(),
            lines: [0; 576],
            distortion: self.distortion,
            #[cfg(feature = "unstable-internals")]
            estimated_bits: self.estimated_bits,
            bits: 0,
        };
        for (t, &selection) in unit.bands.iter().zip(&self.selections) {
            if selection.k != 0 {
                t.write(selection, &mut out.lines[t.range()]);
            }
        }
        // Tighten representation after zeroed bands have lost their scalefactors.
        if !short && !out.preflag && (11..21).all(|b| out.scalefactors[b] >= PRE[b] as u8) {
            out.preflag = true;
            for (sf, pre) in out.scalefactors.iter_mut().zip(PRE) {
                *sf -= pre as u8;
            }
        }
        let max1 = *out.scalefactors[..split].iter().max().unwrap();
        let max2 = *out.scalefactors[split..].iter().max().unwrap();
        let comp = (0..16)
            .filter(|&i| max1 < 1 << SLEN[i].0 && max2 < 1 << SLEN[i].1)
            .min_by_key(|&i| scale_bits(short, i))
            .unwrap();
        out.scalefac_compress = comp as u8;
        out
    }
}

// Coarse probes use only estimated_bits. Defer the exact region search
// until a probe is selected, then pass that same layout straight to RDOQ.
pub(super) struct TrialFrame {
    // Keep the exact rounded price used to select these units for RDOQ.
    pub lambda: f32,
    pub units: Vec<TrialUnit>,
    pub distortion: f32,
    pub log2_lambda: f64,
}

impl TrialFrame {
    pub fn count(
        self,
        frame: &Frame,
        mut refine: impl FnMut(usize, &mut QuantizedUnit, huffman::Layout, &[Selection]),
    ) -> QuantizedFrame {
        let edges = frame.config.band_edges(Block::Long);
        let mut units = Vec::with_capacity(self.units.len());
        for (i, trial) in self.units.iter().enumerate() {
            let mut u = trial.realize(&frame.units[i]);
            let layout = huffman::layout(&u.lines.map(i16::unsigned_abs), u.block, edges);
            u.bits =
                scale_bits(u.block == Block::Short, u.scalefac_compress as usize) + layout.bits;
            refine(i, &mut u, layout, &trial.selections);
            units.push(u);
        }
        QuantizedFrame {
            bits: units.iter().map(|u| u.bits).sum(),
            distortion: units.iter().map(|u| u.distortion).sum(),
            units,
            log2_lambda: self.log2_lambda,
        }
    }
}

impl Frame {
    /// Quantize at a shared price before any optional coefficient polishing.
    /// This diagnostic operation does not enforce a frame budget.
    #[cfg(any(test, feature = "unstable-internals"))]
    pub fn quantize_at(&self, log2_lambda: f64) -> Result<QuantizedFrame, Error> {
        Ok(self.trial_at(log2_lambda)?.count(self, |_, _, _, _| {}))
    }

    #[inline(never)]
    pub(super) fn trial_at(&self, log2_lambda: f64) -> Result<TrialFrame, Error> {
        if !(-100.0..=100.0).contains(&log2_lambda) {
            return Err(Error::Parameters);
        }
        let lambda = log2_lambda.exp2() as f32;
        let mut scratch = [Row::EMPTY; 39];
        let units: Vec<_> = self
            .units
            .iter()
            .map(|u| select(u, lambda, &mut scratch))
            .collect();
        Ok(TrialFrame {
            lambda,
            distortion: units.iter().map(|u| u.distortion).sum(),
            units,
            log2_lambda,
        })
    }

    pub(super) fn price_for(&self, bits: usize) -> f64 {
        let mut points = self.curve.points().zip(&self.prices);
        let (mut prev, mut level) = points.next().unwrap();
        if bits >= usize::from(prev.bits) {
            return *level;
        }
        for (next, l) in points {
            if bits >= usize::from(next.bits) {
                let weight =
                    (usize::from(prev.bits) - bits) as f64 / f64::from(prev.bits - next.bits);
                return level + weight * (l - level);
            }
            (prev, level) = (next, l);
        }
        *level
    }

    pub(super) fn validate_plan(&self, plan: &Plan, available_bits: usize) -> Result<(), Error> {
        if !(self.main_bits..=self.capacity_bits).contains(&available_bits)
            || !available_bits.is_multiple_of(8)
            || plan.target_bits > available_bits
            || plan.future_costs.is_empty()
            || plan.future_costs.len() > 512
            || plan.future_costs.iter().any(|v| !v.is_finite())
        {
            return Err(Error::Budget);
        }
        Ok(())
    }

    /// Search near the plan's implied price. Charge actual Huffman costs and
    /// value leftover bytes using the plan. Reject unrepresentable granules.
    #[cfg(any(test, feature = "unstable-internals"))]
    pub fn quantize(&self, plan: &Plan, available_bits: usize) -> Result<QuantizedFrame, Error> {
        self.validate_plan(plan, available_bits)?;
        let start = self.price_for(plan.target_bits);
        let mut best = None;
        let mut score = f32::INFINITY;
        for offset in [
            0.0, -0.25, 0.25, -0.5, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0,
        ] {
            if offset > 1.0 && best.is_some() {
                break;
            }
            let result = self.quantize_at((start + offset).min(100.0))?;
            if result.bits > available_bits
                || result.units.iter().any(|u| u.bits > 4095)
                || result
                    .units
                    .chunks(self.config.channels().count())
                    .any(|g| g.iter().map(|u| u.bits).sum::<usize>() > 7680)
            {
                continue;
            }
            let left = available_bits - result.bits;
            // Leave enough data for decoders that read 32 bits ahead when
            // starting the last nonempty Huffman region.
            let last = result
                .units
                .iter()
                .rev()
                .find(|u| u.bits > 0)
                .map_or(0, |u| u.bits);
            if last != 0 && left + last < 32 {
                continue;
            }
            let cost =
                result.distortion + plan.future_costs[(left / 8).min(plan.future_costs.len() - 1)];
            if cost < score {
                score = cost;
                best = Some(result);
            }
        }
        best.ok_or(Error::Budget)
    }
}

#[cfg(test)]
mod tests;
