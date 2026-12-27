// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-27. LGPL-2.0-or-later. See NOTICE.md.
// Coefficient RDOQ adapted from FLAME fq_rdoq_ex, LGPL-2.0-or-later.
use super::{
    Block, Error, Frame, QuantizedFrame, QuantizedUnit, UnitTable,
    band::{self, POW43, Profile, Selection, Table, factors, signed},
    huffman,
    search::{PRE, TrialFrame},
};
use crate::stereo::Mode;

pub(super) fn exponent(u: &QuantizedUnit, b: usize) -> i32 {
    let pre = if u.preflag { PRE[b] } else { 0 };
    i32::from(u.global_gain)
        - 8 * i32::from(u.subblock_gain[b % 3])
        - (2 << u.scalefac_scale as u8)
            * (i32::from(u.scalefactors.get(b).copied().unwrap_or(0)) + pre)
}

impl Table {
    pub(super) fn range(&self) -> std::ops::Range<usize> {
        self.pos.start..self.pos.start + self.source.spectrum.len()
    }
    fn x(&self, i: usize) -> f32 {
        self.source.spectrum[i - self.pos.start]
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct State {
    noise: f32,
    energy: f32,
    pub d: f32,
    pub penalty: f32,
}

impl State {
    #[inline]
    fn new(t: &Table, p: &Profile, noise: f32, energy: f32, envelope: bool) -> Self {
        let (d, penalty) = p.measure(&t.metric, noise, energy, envelope);
        Self {
            noise,
            energy,
            d,
            penalty,
        }
    }
    fn silent(t: &Table, p: &Profile) -> Self {
        // The unscaled zero candidate already holds waveform distortion.
        if t.source.envelope == 0. {
            return Self {
                noise: t.metric.energy,
                energy: 0.,
                d: t.zero_distortion(),
                penalty: if p.side { 0. } else { t.metric.penalty },
            };
        }
        Self::new(t, p, t.metric.energy, 0., true)
    }

    // Score the first changed neighbor alongside the accepted band. Share
    // the source load, but keep both FMA chains in the original line order.
    pub(super) fn neighbors(
        t: &Table,
        p: &Profile,
        (old, old_step): (&[i16], f32),
        (new, new_step): (&[i16], f32),
    ) -> [Self; 2] {
        debug_assert_eq!(old.len(), t.source.spectrum.len());
        debug_assert_eq!(new.len(), old.len());
        crate::cpu::dispatch(|| {
            let powers = POW43.first_chunk::<8192>().unwrap();
            let (mut old_noise, mut new_noise) = (0., 0.);
            let (mut old_energy, mut new_energy) = (0., 0.);
            let (mut old_mask, mut new_mask) = (0, 0);
            for ((&a, &b), &x) in old.iter().zip(new).zip(&t.source.spectrum) {
                old_mask |= a;
                new_mask |= b;
                let ya = powers[(a.unsigned_abs() & 8191) as usize] * old_step;
                let yb = powers[(b.unsigned_abs() & 8191) as usize] * new_step;
                let da = x.abs() - ya;
                let db = x.abs() - yb;
                old_noise = da.mul_add(da, old_noise);
                new_noise = db.mul_add(db, new_noise);
                old_energy = ya.mul_add(ya, old_energy);
                new_energy = yb.mul_add(yb, new_energy);
            }
            // Silent bands use the table's energy reduction, which can
            // differ from the sequential sum even with zero reconstruction.
            let finish = |mask, noise, energy| {
                if mask == 0 {
                    Self::silent(t, p)
                } else {
                    Self::new(t, p, noise, energy, true)
                }
            };
            [
                finish(old_mask, old_noise, old_energy),
                finish(new_mask, new_noise, new_energy),
            ]
        })
    }

    pub fn from_band(t: &Table, p: &Profile, u: &QuantizedUnit) -> Self {
        Self::with_step(
            t,
            p,
            &u.lines[t.range()],
            factors(exponent(u, t.pos.band)).0,
        )
    }
    pub(super) fn with_step(t: &Table, p: &Profile, lines: &[i16], step: f32) -> Self {
        crate::cpu::dispatch(|| Self::with_step_inner(t, p, lines, step))
    }

    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn with_step_inner(t: &Table, p: &Profile, lines: &[i16], step: f32) -> Self {
        let (groups, rest) = lines.as_chunks::<8>();
        if groups.iter().all(|q| *q == [0; 8]) && rest.iter().all(|&x| x == 0) {
            return Self::silent(t, p);
        }
        let mut noise = 0f32;
        let mut energy = 0f32;
        // Magnitudes are 13-bit values. Reconstruct four at a time,
        // keeping both FMA reductions in their original order.
        let powers = POW43.first_chunk::<8192>().unwrap();
        let (q, rem) = lines.as_chunks::<4>();
        let (x, tail) = t.source.spectrum.as_chunks::<4>();
        for (qs, xs) in q.iter().zip(x) {
            let y = qs.map(|v| powers[(v.unsigned_abs() & 8191) as usize] * step);
            let e = std::array::from_fn::<_, 4, _>(|i| xs[i].abs() - y[i]);
            for i in 0..4 {
                noise = e[i].mul_add(e[i], noise);
                energy = y[i].mul_add(y[i], energy);
            }
        }
        for (&q, &x) in rem.iter().zip(tail) {
            let y = powers[(q.unsigned_abs() & 8191) as usize] * step;
            let err = x.abs() - y;
            noise = err.mul_add(err, noise);
            energy = y.mul_add(y, energy);
        }
        Self::new(t, p, noise, energy, true)
    }
    #[inline]
    fn changed(self, t: &Table, p: &Profile, dn: f32, de: f32, env: bool) -> Self {
        Self::new(
            t,
            p,
            (self.noise + dn).max(0.),
            (self.energy + de).max(0.),
            env,
        )
    }
    pub fn delta(self, old: Self, lp: f32) -> f32 {
        (self.d - old.d) + lp * (self.penalty - old.penalty)
    }
}

// Keep the already evaluated state together with its coefficient edit.
struct Flip {
    mask: usize,
    delta: f32,
    updates: [(usize, State); 2],
}

// Reduce both components in band order, with the same starting
// values as two independent f32 sums.
#[derive(Clone, Copy)]
struct Score {
    distortion: f32,
    penalty: f32,
}

impl Score {
    fn empty() -> Self {
        Self {
            distortion: -0.,
            penalty: -0.,
        }
    }

    fn add(&mut self, state: State) {
        self.distortion += state.d;
        self.penalty += state.penalty;
    }
}

struct Trial<'a> {
    tables: &'a [Table],
    profile: &'a Profile,
    bands: [u8; 576],
    factors: [(f32, f32); 39],
    states: [State; 39],
    selections: &'a [Selection],
    lambda: f32,
    lp: f32,
    q: [u16; 576],
}

fn pattern(q: &[u16]) -> usize {
    q.iter().fold(0, |v, &x| v * 2 + usize::from(x))
}

// The other value in a pair stays fixed during each edit, so its
// linbits cancel. Changes above 15 leave the code and extension width
// unchanged. Row 16 holds zero deltas for every magnitude above 15.
// The transition between 14 and 15 still includes the linbits.
static PAIR_CHANGES: [[[[i8; 2]; 17 * 16]; 2]; 32] = {
    let mut changes = [[[[0; 2]; 17 * 16]; 2]; 32];
    let mut id = 1;
    while id < 32 {
        if id != 4 && id != 14 {
            let (lens, width, lin) = huffman::book(id);
            let mut j = 0;
            while j < lens.len() {
                let x = j / width;
                let y = j % width;
                let mut lane = 0;
                while lane < 2 {
                    let (old, other, stride) = if lane == 0 { (x, y, width) } else { (y, x, 1) };
                    let mut delta = [0, 0];
                    if old > 0 {
                        delta[0] = lens[j - stride] as i8
                            - lens[j] as i8
                            - if old == 15 { lin as i8 } else { 0 };
                    }
                    if old + 1 < width {
                        delta[1] = lens[j + stride] as i8 - lens[j] as i8
                            + if old == 14 { lin as i8 } else { 0 };
                    }
                    changes[id][lane][16 * old + other] = delta;
                    lane += 1;
                }
                j += 1;
            }
        }
        id += 1;
    }
    changes
};

// Count1 stores the first coefficient in the high bit. Visit set bits
// in spectral order to preserve the sequence of fused updates in trim.
fn active_lanes(mut mask: usize) -> impl Iterator<Item = usize> {
    debug_assert!(mask < 16);
    std::iter::from_fn(move || {
        let bit = mask.checked_ilog2()?;
        mask ^= 1 << bit;
        Some(3 - bit as usize)
    })
}

fn quad_edits(allowed: usize, fill: bool) -> impl Iterator<Item = usize> {
    // Earlier masks win ties. Enumerate only subsets of allowed, in
    // descending order for drops and ascending order for fills.
    let mut mask = if fill {
        // Isolate the lowest set bit on Rust 1.91, including the empty mask.
        allowed & allowed.wrapping_neg()
    } else {
        allowed
    };
    std::iter::from_fn(move || {
        while mask != 0 {
            let edit = mask;
            mask = if fill {
                mask.wrapping_sub(allowed) & allowed
            } else {
                (mask - 1) & allowed
            };
            if fill || edit.count_ones() >= 2 {
                return Some(edit);
            }
        }
        None
    })
}

impl Trial<'_> {
    fn score(&self) -> Score {
        let mut score = Score::empty();
        for &state in &self.states[..self.tables.len()] {
            score.add(state);
        }
        score
    }

    fn cost(&self, score: Score, bits: usize) -> f32 {
        score.distortion + self.lambda * bits as f32 + self.lp * score.penalty
    }

    fn may_raise_zero(&self, i: usize) -> bool {
        let b = self.bands[i] as usize;
        if b >= self.tables.len() {
            return false;
        }
        let threshold = if self.states[b].penalty > 0. {
            0.25
        } else {
            0.5945
        };
        let t = &self.tables[b];
        t.powers[i - t.pos.start] * self.factors[b].1 >= threshold
    }

    // Keep the table fixed while changing a pair. The second lane sees
    // the first lane's accepted value, including any escape and sign bits.
    #[inline(never)]
    fn pairs(&mut self, region: std::ops::Range<usize>, id: usize) {
        crate::cpu::dispatch(|| self.pairs_inner(region, id))
    }

    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn pairs_inner(&mut self, region: std::ops::Range<usize>, id: usize) {
        if id == 0 {
            return;
        }
        let (_, width, lin) = huffman::book(id);
        let max = if lin == 0 {
            width - 1
        } else {
            (14 + (1 << lin)).min(8191)
        } as u16;

        // All bands and region boundaries are aligned to pairs.
        if region.is_empty() {
            return;
        }
        let first = self.bands[region.start] as usize;
        let last = self.bands[region.end - 1] as usize;
        for b in first..=last {
            let t = &self.tables[b];
            let start = t.range().start.max(region.start);
            let end = t.range().end.min(region.end);
            if self.selections[b].normal() && t.source.envelope == 0. {
                self.pair_band::<true>(b, start..end, id, max);
            } else {
                self.pair_band::<false>(b, start..end, id, max);
            }
        }
    }

    // With normal rounding and no envelope offset, edits can only win
    // by saving bits or raising the energy to reduce a hole penalty.
    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn pair_band<const NORMAL_WAVEFORM: bool>(
        &mut self,
        b: usize,
        range: std::ops::Range<usize>,
        id: usize,
        max: u16,
    ) {
        let t = &self.tables[b];
        let delta = &PAIR_CHANGES[id];
        let (step, inv) = self.factors[b];
        let normal = self.selections[b].normal();
        let sub = (range.start - t.pos.start)..(range.end - t.pos.start);
        let freqs = &t.source.spectrum[sub.clone()];
        let scales = &t.powers[sub];
        debug_assert!(range.start.is_multiple_of(2) && range.end.is_multiple_of(2));
        let lines = &mut self.q[range];
        let pow = POW43.first_chunk::<8192>().unwrap();
        let mut s = self.states[b];
        let mut bound = None;
        // Walk the band in spectral order. Toggling the low bit finds
        // the adjacent line, including an edit just made to the first lane.
        for i in 0..lines.len() {
            let j = i & 1;
            let old = lines[i];
            let other = lines[i ^ 1].min(15);
            let [down, up] = delta[j][((old.min(16) << 4) | other) as usize];
            let threshold = if s.penalty > 0. { 0.25 } else { 0.5945 };
            let eligible = !((old == 0) & (scales[i] * inv < threshold));
            let bounded = NORMAL_WAVEFORM || (normal & (bound == Some(0.)));
            let lower = (old != 0) & (!bounded | (down < 0));
            let raise = eligible & (old < max) & (!bounded | (up < 0) | (s.penalty != 0.));

            let x = freqs[i].abs();
            let y = pow[(old & 8191) as usize] * step;
            let mut best = (-1e-7, old, s);
            // Visit just the legal directions in the original order, down then up.
            for k in usize::from(!lower)..1 + usize::from(raise) {
                let (v, db) = if k == 1 {
                    (old + 1, up)
                } else {
                    (old.wrapping_sub(1), down)
                };
                let z = pow[(v & 8191) as usize] * step;
                let dn = (x - z) * (x - z) - (x - y) * (x - y);
                let de = z * z - y * y;
                let price = self.lambda * f32::from(db);
                if NORMAL_WAVEFORM {
                    if (db >= 0) & (de <= 0.) {
                        continue;
                    }
                } else if (db >= 0) & ((de <= 0.) | (s.penalty == 0.)) & ((dn >= 0.) | normal) {
                    if t.source.envelope == 0. {
                        continue;
                    }
                    let offset = *bound
                        .get_or_insert_with(|| self.profile.distortion(&t.metric, s.noise) - s.d);
                    if offset + price >= best.0 {
                        continue;
                    }
                }
                let noise = (s.noise + dn).max(0.);
                let energy = (s.energy + de).max(0.);
                let d = self.profile.distortion(&t.metric, noise);
                // The new penalty is nonnegative. Even eliminating the
                // old one must beat the best edit before evaluating log2.
                if (d - s.d) - self.lp * s.penalty + price >= best.0 {
                    continue;
                }
                let penalty = self.profile.penalty(&t.metric, energy);
                let next = State {
                    noise,
                    energy,
                    d,
                    penalty,
                };
                let change = next.delta(s, self.lp) + price;
                if change < best.0 {
                    best = (change, v, next);
                }
            }
            // The waveform offset vanishes after the first edit.
            if best.1 != old {
                bound = Some(0.);
            }
            lines[i] = best.1;
            s = best.2;
        }
        self.states[b] = s;
    }

    // A band boundary can only fall between the two pairs. Combine
    // all changes to one band before scoring its nonlinear distortion.
    #[cfg_attr(not(target_arch = "x86_64"), inline)]
    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn flip(&self, i: usize, mask: usize, fill: bool) -> Flip {
        debug_assert_ne!(mask, 0);
        if self.bands[i] == self.bands[i + 3] {
            let (delta, update) = self.segment::<4>(i, mask, fill);
            Flip {
                mask,
                delta,
                updates: [update, (usize::MAX, State::default())],
            }
        } else {
            let (left, a) = self.segment::<2>(i, mask >> 2, fill);
            let (right, b) = self.segment::<2>(i + 2, mask & 3, fill);
            Flip {
                mask,
                delta: left + right,
                updates: [a, b],
            }
        }
    }

    #[cfg_attr(not(target_arch = "x86_64"), inline)]
    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn segment<const N: usize>(&self, i: usize, mask: usize, fill: bool) -> (f32, (usize, State)) {
        if mask == 0 {
            return (0., (usize::MAX, State::default()));
        }
        let b = self.bands[i] as usize;
        let t = &self.tables[b];
        let step = self.factors[b].0;
        let v = if fill { step } else { -step };
        let j = i - t.pos.start;
        let mut dn = 0.;
        let mut de = 0.;
        // Align a pair to the high bits of the four-line count1 mask.
        // Set bits must contribute to both sums in spectral order.
        let xs = &t.source.spectrum[j..j + N];
        for lane in active_lanes(mask << (4 - N)) {
            dn += v * (step - 2. * xs[lane].abs());
            de += v * step;
        }
        let old = self.states[b];
        let new = old.changed(t, self.profile, dn, de, true);
        (new.delta(old, self.lp), (b, new))
    }

    fn apply(&mut self, i: usize, edit: Flip) {
        for (b, s) in edit.updates {
            if b != usize::MAX {
                self.states[b] = s;
            }
        }
        for lane in 0..4 {
            self.q[i + lane] ^= ((edit.mask >> (3 - lane)) & 1) as u16;
        }
    }

    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn quad(&mut self, i: usize, lens: &[u8], fill: bool) {
        let mut old = pattern(&self.q[i..i + 4]);
        let lambda = self.lambda;
        let price = |a: usize, b: usize| lambda * (f32::from(lens[b]) - f32::from(lens[a]));
        if !fill {
            if old == 0 && self.bands[i] == self.bands[i + 3] {
                let b = self.bands[i] as usize;
                if b >= self.tables.len()
                    || (self.selections[b].normal()
                        && self.states[b].penalty == 0.
                        && self.tables[b].source.envelope == 0.)
                {
                    return;
                }
            }
            for lane in 0..4 {
                let mask = 8 >> lane;
                let b = self.bands[i + lane] as usize;
                if old & mask == 0
                    && (!self.may_raise_zero(i + lane)
                        || (self.selections[b].normal()
                            && self.states[b].penalty == 0.
                            && self.tables[b].source.envelope == 0.))
                {
                    continue;
                }
                // Each single-line edit touches just one band's state.
                let k = i + lane;
                let t = &self.tables[b];
                let step = self.factors[b].0;
                let v = if old & mask == 0 { step } else { -step };
                let prev = self.states[b];
                let next = prev.changed(
                    t,
                    self.profile,
                    v * (step - 2. * t.x(k).abs()),
                    v * step,
                    true,
                );
                if next.delta(prev, self.lp) + price(old, old ^ mask) < -1e-7 {
                    self.states[b] = next;
                    self.q[k] ^= 1;
                    old ^= mask;
                }
            }
            if old.count_ones() < 2 {
                return;
            }
        } else if old == 0 || old == 15 {
            return;
        }
        // Test joint drops, then (on low-rate profiles) high-band fills.
        let mut allowed = old;
        if fill {
            allowed = 0;
            for lane in 0..4 {
                let b = self.bands[i + lane] as usize;
                if old & (8 >> lane) == 0
                    && b >= 15
                    && b < self.tables.len()
                    && self.tables[b].source.envelope > 0.01
                    && self.states[b].energy < self.tables[b].metric.energy * 0.98
                {
                    allowed |= 8 >> lane;
                }
            }
        }
        let mut best = (-1e-7, None);
        for mask in quad_edits(allowed, fill) {
            let edit = self.flip(i, mask, fill);
            let cost = edit.delta + price(old, old ^ mask);
            if cost < best.0 {
                best = (cost, Some(edit));
            }
        }
        if let Some(edit) = best.1 {
            self.apply(i, edit);
        }
    }

    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn trim(&mut self, start: usize, end: usize, lens: &[u8]) -> usize {
        if start == end {
            return end;
        }
        // The reverse pass visits disjoint quads. Only band states
        // carry over, so defer coefficient writes to the winning trim.
        let backup = self.states;
        let (mut distortion, mut penalty, mut bits) = (0., 0., 0u32);
        let mut best = (-1e-7, end);
        for i in (start..end).step_by(4).rev() {
            let mask = pattern(&self.q[i..i + 4]);
            bits += u32::from(lens[mask]);
            if mask != 0 {
                // Update energy one line at a time. Fusing the subtraction
                // matters near zero because envelope cost uses sqrt(energy).
                let mut changed = 0u64;
                for lane in active_lanes(mask) {
                    let line = i + lane;
                    let b = self.bands[line] as usize;
                    let t = &self.tables[b];
                    let x = t.source.spectrum[line - t.pos.start].abs();
                    let step = self.factors[b].0;
                    let s = &mut self.states[b];
                    let err = x - step;
                    s.noise = (-err).mul_add(err, x.mul_add(x, s.noise)).max(0.);
                    s.energy = (-step).mul_add(step, s.energy).max(0.);
                    changed |= 1 << b;
                }
                while changed != 0 {
                    let b = changed.trailing_zeros() as usize;
                    changed &= changed - 1;
                    let old = self.states[b];
                    let new =
                        State::new(&self.tables[b], self.profile, old.noise, old.energy, true);
                    distortion += new.d - old.d;
                    penalty += new.penalty - old.penalty;
                    self.states[b] = new;
                }
            }
            let accumulated = distortion + self.lp * penalty - self.lambda * bits as f32;
            if accumulated < best.0 {
                best = (accumulated, i);
            }
        }
        self.states = backup;

        for i in (best.1..end).step_by(4) {
            let mask = pattern(&self.q[i..i + 4]);
            if mask != 0 {
                self.apply(i, self.flip(i, mask, false));
            }
        }
        best.1
    }

    fn rescue(&mut self, mut end: usize, edges: &[usize], layout: &mut huffman::Layout) {
        for (b, t) in self.tables.iter().enumerate().skip(17) {
            let s = self.states[b];
            if t.source.envelope <= 0.20
                || t.metric.energy <= 1e-18
                || self.q[t.range()].iter().any(|&v| v != 0)
                || s.d + self.lp * s.penalty
                    <= self.lambda * (2 + t.pos.start.saturating_sub(end) / 4) as f32
            {
                continue;
            }
            let (step, inv) = self.factors[b];
            let powers = &t.powers;
            let peak = powers.iter().copied().fold(0., f32::max) * inv;
            if !(0.26792127..1.7).contains(&peak) {
                continue;
            }
            let before = self.cost(self.score(), layout.bits);
            let q = &mut self.q[t.range()];
            for (v, &power) in q.iter_mut().zip(powers) {
                let x = power * inv;
                *v = (x + band::ADJ[x as usize]) as u16;
            }
            if q.iter().any(|&v| v > 1) {
                q.fill(0);
                continue;
            }
            band::fill_quads(
                q,
                powers,
                &t.pos,
                0.26792127 / inv,
                self.profile.air_target * t.metric.energy / (step * step),
            );
            let mut noise = 0.;
            let mut eq = 0.;
            for (&v, &x) in q.iter().zip(&t.source.spectrum) {
                let y = f32::from(v) * step;
                noise += (x.abs() - y).powi(2);
                eq += y * y;
            }
            self.states[b] = State::new(t, self.profile, noise, eq, true);
            let next = huffman::layout(&self.q, Block::Long, edges);
            if self.cost(self.score(), next.bits) < before - 1e-7 {
                *layout = next;
                end = end.max(t.range().end);
            } else {
                self.q[t.range()].fill(0);
                self.states[b] = s;
            }
        }
    }
}

fn refine(
    u: &mut QuantizedUnit,
    layout: huffman::Layout,
    table: &UnitTable,
    selections: &[Selection],
    p: &Profile,
    lambda: f32,
    edges: &[usize],
) -> huffman::Layout {
    let q = u.lines.map(i16::unsigned_abs);
    if layout.count1_end == 0 {
        return layout;
    }
    let mut work = Trial {
        tables: &table.bands,
        profile: p,
        bands: [u8::MAX; 576],
        selections,
        states: [State::default(); 39],
        factors: [(0., 0.); 39],
        lambda,
        lp: lambda.min(p.cap),
        q,
    };
    // Accumulate the original score during reconstruction.
    let mut score = Score::empty();
    for (b, t) in table.bands.iter().enumerate() {
        work.bands[t.range()].fill(b as u8);
        work.factors[b] = factors(exponent(u, b));
        let state = State::with_step(t, p, &u.lines[t.range()], work.factors[b].0);
        work.states[b] = state;
        score.add(state);
    }
    let original = work.cost(score, layout.bits);
    u.distortion = score.distortion;
    let mut start = 0;
    for (end, id) in layout.ends.into_iter().zip(layout.tables) {
        // The switched-block counter still holds LAME's cost-only alias
        // 14 here. It has no codewords for the pair pass. Resolve it to
        // book 16 only when counting/writing the final spectrum.
        let alias =
            u.block != Block::Long && id == 16 && work.q[start..end].iter().all(|&v| v <= 15);
        if !alias {
            work.pairs(start..end, id);
        }
        start = end;
    }
    let lens = huffman::book(32 + layout.count1_table).0;
    let end = crate::cpu::dispatch(
        #[inline(always)]
        || {
            for fill in [false, true] {
                if fill && p.air_target == 0. {
                    continue;
                }
                for i in (start..layout.count1_end).step_by(4) {
                    work.quad(i, lens, fill);
                }
            }
            work.trim(start, layout.count1_end, lens)
        },
    );
    // Only a changed spectrum needs a fresh layout. Keep the latest
    // accepted one while trying high-frequency rescue edits.
    let mut next = if q == work.q {
        layout
    } else {
        huffman::layout(&work.q, u.block, edges)
    };
    if p.air_target > 0. && !p.side && u.block == Block::Long {
        work.rescue(end, edges, &mut next);
    }
    // Roll back unless the exact rate-distortion cost improved.
    let score = work.score();
    if work.cost(score, next.bits) < original {
        for t in &table.bands {
            for ((q, &x), &v) in u.lines[t.range()]
                .iter_mut()
                .zip(&t.source.spectrum)
                .zip(&work.q[t.range()])
            {
                *q = signed(x, v);
            }
        }
        u.bits = u.bits - layout.bits + next.bits;
        u.distortion = score.distortion;
        next
    } else {
        layout
    }
}

impl Frame {
    /// Apply coefficient RDOQ at a fixed price, before frame-level polish.
    /// Like quantize_at, this diagnostic operation has no budget limit.
    #[cfg(any(test, feature = "unstable-internals"))]
    pub fn rdoq_at(&self, price: f64, mode: Mode) -> Result<QuantizedFrame, Error> {
        if (mode == Mode::Mono) != (self.units.len() == 2) {
            return Err(Error::Layout);
        }
        self.refine_at(price, mode, false).map(|(frame, _)| frame)
    }

    pub(super) fn refine_at(
        &self,
        price: f64,
        mode: Mode,
        limited: bool,
    ) -> Result<(QuantizedFrame, huffman::Layouts), Error> {
        let out = self.trial_at(price)?;
        Ok(self.refine_candidate(out, mode, limited))
    }

    pub(super) fn refine_candidate(
        &self,
        out: TrialFrame,
        mode: Mode,
        limited: bool,
    ) -> (QuantizedFrame, huffman::Layouts) {
        let lambda = out.lambda;
        let mut p = Profile::new(self.config);
        let edges = self.config.band_edges(Block::Long);
        let mut layouts = huffman::Layouts::default();
        let frame = out.count(self, |i, u, layout, selections| {
            // Reject overlong short candidates before coefficient RDOQ.
            if limited && u.block == Block::Short && u.bits > 4095 {
                return;
            }
            p.side = mode == Mode::MidSide && i % 2 == 1;
            layouts[i] = refine(u, layout, &self.units[i], selections, &p, lambda, edges);
        });
        (frame, layouts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_visits_nonzero_lines_in_spectral_order() {
        for mask in 0..16 {
            let lines = [8, 4, 2, 1].map(|bit| u16::from(mask & bit != 0));
            let expected = (0..4).filter(|&i| lines[i] != 0);
            assert!(active_lanes(pattern(&lines)).eq(expected), "{mask:04b}");
        }
    }

    #[test]
    fn joint_edits_match_a_scalar_scan_for_whole_and_split_quads() {
        use crate::{Channels, Config, quantize::Band};
        let profile = Profile::new(Config::new(48000, Channels::Stereo, 80).unwrap());
        let band = Band {
            spectrum: vec![0.12, -0.5, 0.00001, 0.37, -0.91, 0.24],
            mask: 0.2,
            weight: 1.,
            hole_cost: 3.,
            envelope: 0.15,
        };
        let pos = band::Position {
            start: 4,
            band: 0,
            short: false,
            last: false,
            seed: 1,
        };
        let tables = [Table::new(&band, pos, &profile).unwrap()];
        let step = 0.3;
        let old = State::new(&tables[0], &profile, 1., 0.7, true);
        let trial = Trial {
            tables: &tables,
            profile: &profile,
            bands: [0; 576],
            factors: [(step, 1.); 39],
            states: [old; 39],
            selections: &[Selection::default()],
            lambda: 0.1,
            lp: profile.cap,
            q: [0; 576],
        };
        for (start, width) in [(6, 4), (6, 2), (8, 2)] {
            for fill in [false, true] {
                let v = if fill { step } else { -step };
                for mask in 1..1 << width {
                    let mut dn = 0.;
                    let mut de = 0.;
                    for lane in 0..width {
                        if mask & (1 << (width - 1 - lane)) != 0 {
                            let x = band.spectrum[start + lane - pos.start];
                            dn += v * (step - 2. * x.abs());
                            de += v * step;
                        }
                    }
                    let expected = old.changed(&tables[0], &profile, dn, de, true);
                    let (delta, (b, got)) = if width == 4 {
                        trial.segment::<4>(start, mask, fill)
                    } else {
                        trial.segment::<2>(start, mask, fill)
                    };
                    assert_eq!(b, 0);
                    assert_eq!(got.noise.to_bits(), expected.noise.to_bits());
                    assert_eq!(got.energy.to_bits(), expected.energy.to_bits());
                    assert_eq!(delta.to_bits(), expected.delta(old, profile.cap).to_bits());
                }
            }
        }
    }

    #[test]
    fn second_lane_uses_the_accepted_first_lane_in_a_partial_band() {
        use crate::{Channels, Config, quantize::Band};
        let profile = Profile::new(Config::new(48000, Channels::Stereo, 320).unwrap());
        let band = Band {
            spectrum: vec![1., 1., 0.5, 1., 1., 1.],
            mask: 1.,
            weight: 1.,
            hole_cost: 0.,
            envelope: 0.,
        };
        let pos = band::Position {
            start: 4,
            band: 0,
            short: false,
            last: false,
            seed: 1,
        };
        let tables = [Table::new(&band, pos, &profile).unwrap()];
        let mut trial = Trial {
            tables: &tables,
            profile: &profile,
            bands: [0; 576],
            factors: [(1., 1.); 39],
            states: [State::default(); 39],
            selections: &[Selection::default()],
            lambda: 0.45,
            lp: profile.cap,
            q: [1; 576],
        };
        trial.states[0] = State::new(&tables[0], &profile, 0.25, 6., true);
        // Book 1 saves one bit for (1,1) -> (0,1) at unchanged noise.
        // Dropping the second line now saves three bits. A stale first
        // line would save only two, too little to cover the extra noise.
        let extra = profile.distortion(&tables[0].metric, 1.25) - trial.states[0].d;
        assert!(2. * trial.lambda < extra && extra < 3. * trial.lambda);
        trial.pairs(6..8, 1);
        assert_eq!(trial.q[4..10], [1, 1, 0, 0, 1, 1]);
        assert_eq!(trial.states[0].noise, 1.25);
        assert_eq!(trial.states[0].energy, 4.);
    }

    #[test]
    fn scores_match_separate_sums_in_band_order() {
        // Adding the small terms together first would change the total.
        let mut states = [State::default(); 39];
        for (i, state) in states.iter_mut().enumerate() {
            state.d = if i == 0 { 1. } else { f32::EPSILON / 2. };
            state.penalty = if i == 6 { 2. } else { f32::EPSILON };
        }
        for n in [0, 21, 22, 36, 39] {
            let bands = &states[..n];
            let mut score = Score::empty();
            for &state in bands {
                score.add(state);
            }
            let d: f32 = bands.iter().map(|s| s.d).sum();
            let penalty: f32 = bands.iter().map(|s| s.penalty).sum();
            assert_eq!(score.distortion.to_bits(), d.to_bits());
            assert_eq!(score.penalty.to_bits(), penalty.to_bits());
        }
    }

    #[test]
    fn quad_edits_keep_exhaustive_search_order() {
        for allowed in 0..16 {
            for fill in [false, true] {
                let expected = (0usize..16)
                    .filter(|s| s & !allowed == 0)
                    .map(|s| if fill { s } else { allowed ^ s })
                    .filter(|&m| m != 0 && (fill || m.count_ones() >= 2));
                assert!(quad_edits(allowed, fill).eq(expected));
            }
        }
    }

    #[test]
    fn reconstruction_checks_silence_in_full_groups_and_the_remainder() {
        use crate::{Channels, Config, quantize::Band};
        let profile = Profile::new(Config::new(48000, Channels::Stereo, 96).unwrap());
        let pos = band::Position {
            start: 0,
            band: 0,
            short: false,
            last: false,
            seed: 1,
        };
        for n in [2, 6, 8, 10, 12, 14, 16, 158, 192] {
            let b = Band {
                spectrum: vec![1.; n],
                mask: 0.1,
                weight: 1.,
                hole_cost: 3.,
                envelope: 0.,
            };
            let table = Table::new(&b, pos, &profile).unwrap();
            let mut lines = vec![0; n];
            let state = State::with_step(&table, &profile, &lines, 1.);
            assert_eq!((state.noise, state.energy), (n as f32, 0.));
            for i in 0..n {
                lines[i] = -1;
                let state = State::with_step(&table, &profile, &lines, 1.);
                assert_eq!((state.noise, state.energy), ((n - 1) as f32, 1.));
                lines[i] = 0;
            }
        }
    }

    #[test]
    fn neighbor_scores_match_two_independent_reconstructions() {
        use crate::{Channels, Config, quantize::Band};
        let pos = band::Position {
            start: 0,
            band: 0,
            short: false,
            last: false,
            seed: 1,
        };
        let mut p = Profile::new(Config::new(44100, Channels::Stereo, 96).unwrap());
        let bits = |s: State| [s.noise, s.energy, s.d, s.penalty].map(f32::to_bits);
        for n in [2, 4, 6, 8, 10, 14, 16, 158, 192] {
            let zero = vec![0; n];
            let mut last = zero.clone();
            last[n - 1] = -1;
            let mixed: Vec<_> = [8191, -8191, 0, 3, 1, -2, 15, 16, -14, 511]
                .into_iter()
                .cycle()
                .take(n)
                .collect();
            for (side, envelope) in [(false, 0.), (true, 0.), (false, 0.25), (true, 0.25)] {
                p.side = side;
                let b = Band {
                    spectrum: [0.1, -0.5, 1., -2., 0.25, 0.6, -0.375]
                        .into_iter()
                        .cycle()
                        .take(n)
                        .collect(),
                    mask: 0.2,
                    weight: 1.,
                    hole_cost: 5.,
                    envelope,
                };
                let t = Table::new(&b, pos, &p).unwrap();
                for (a, b) in [
                    (&zero, &mixed),
                    (&last, &zero),
                    (&mixed, &last),
                    (&last, &mixed),
                ] {
                    for gap in [-4, -2, 2, 4] {
                        let sa = factors(164).0;
                        let sb = factors(164 + gap).0;
                        let result = State::neighbors(&t, &p, (a, sa), (b, sb));
                        let expected = [
                            State::with_step(&t, &p, a, sa),
                            State::with_step(&t, &p, b, sb),
                        ];
                        assert_eq!(result.map(bits), expected.map(bits));
                    }
                }
            }
        }
    }

    #[test]
    fn reconstruction_preserves_fma_order_and_tail() {
        use crate::{Channels, Config, quantize::Band};
        let p = Profile::new(Config::new(48000, Channels::Stereo, 320).unwrap());
        let pos = band::Position {
            start: 0,
            band: 0,
            short: false,
            last: false,
            seed: 1,
        };
        let lines = [8191i16, -8191, 0, 3, 1, -2, 15, 16, -14, 511];
        let spectrum = [0.1, -0.5, 1., -2., 0.25, 0.6, -0.375, 0.1, -1.5, 1.25];
        for n in (2..=lines.len()).step_by(2) {
            let b = Band {
                spectrum: spectrum[..n].to_vec(),
                mask: 0.2,
                weight: 1.,
                hole_cost: 5.,
                envelope: 0.25,
            };
            let t = Table::new(&b, pos, &p).unwrap();
            for step in [0.000003, 0.25, 1.] {
                let mut noise = 0.;
                let mut energy = 0.;
                for (&q, &x) in lines.iter().zip(&b.spectrum) {
                    let y = POW43[q.unsigned_abs() as usize] * step;
                    let err = x.abs() - y;
                    noise = err.mul_add(err, noise);
                    energy = y.mul_add(y, energy);
                }
                let got = State::with_step(&t, &p, &lines[..n], step);
                assert_eq!(got.noise.to_bits(), noise.to_bits());
                assert_eq!(got.energy.to_bits(), energy.to_bits());
            }
        }
    }

    #[test]
    fn pair_deltas_match_direct_code_lengths() {
        for (id, changes) in PAIR_CHANGES.iter().enumerate() {
            if matches!(id, 0 | 4 | 14) {
                continue;
            }
            let (lens, width, lin) = huffman::book(id);
            let max = if lin == 0 { width - 1 } else { 16 };
            for (lane, row) in changes.iter().enumerate() {
                for old in 0..=max {
                    for other in 0..=max {
                        let length = |new: usize| {
                            let (a, b) = if lane == 0 {
                                (new, other)
                            } else {
                                (other, new)
                            };
                            lens[a.min(15) * width + b.min(15)] as i32
                                + (i32::from(a >= 15) + i32::from(b >= 15)) * lin as i32
                        };
                        let [down, up] = row[old * 16 + other.min(15)];
                        if old != 0 {
                            assert_eq!(i32::from(down), length(old - 1) - length(old));
                        }
                        if old < max {
                            assert_eq!(i32::from(up), length(old + 1) - length(old));
                        }
                    }
                }
            }
        }
    }
}
