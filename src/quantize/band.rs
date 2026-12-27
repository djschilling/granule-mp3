// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-27. LGPL-2.0-or-later. See NOTICE.md.
// Adapted from fq_build, fq_quant_band and fq_quant_air_c1. LGPL-2.0-or-later.
mod kernel;

use super::{Band, Config, Error, huffman};
use crate::math::{log2, pow};
use std::sync::LazyLock;

pub(super) struct Profile {
    pub side: bool,
    low: f32,
    high: f32,
    hole_scale: f32,
    floor: f32,
    hole_power: f32,
    pub cap: f32,
    fine: f32,
    pub air_target: f32,
    high_profile: bool,
    initial_candidates: usize,
}

impl Profile {
    pub fn new(config: Config) -> Self {
        let rate = usize::from(config.kbps()) / config.channels().count();
        let (low, high, hole_db, hole_power) = match rate {
            ..=24 => (0.93, 1.29, 3.5, 1.0),
            25..=32 => (0.9138, 1.36, 5.776, 1.5),
            33..=40 => (0.9193, 1.2874, 5.776, 1.5),
            41..=48 => (0.9187, 1.3011, 5.866, 1.5),
            49..=64 => (0.98, 1.28, 6.0, 1.5),
            _ => (1.265, 0.0, 3.5, 1.0),
        };
        Self {
            side: false,
            low,
            high,
            hole_scale: -std::f32::consts::LOG10_2 * 10.0 / hole_db,
            floor: 10f32.powf(-0.1 * hole_db),
            hole_power,
            cap: if rate <= 64 { 0.006 } else { 0.005 },
            fine: if rate <= 48 { 0.01 } else { 0.001 },
            air_target: match rate {
                ..=32 => 0.95,
                33..=48 => 0.94,
                _ => 0.0,
            },
            high_profile: config.high_profile(),
            // Higher bitrates sample deeper tables. Reserve whole groups
            // of four plus silence, up to the original 64 slots.
            initial_candidates: match rate {
                ..=40 => 1 + 10 * 4,
                41..=64 => 1 + 13 * 4,
                _ => MAX_STEPS,
            },
        }
    }

    #[inline]
    pub(super) fn penalty(&self, m: &Metric, eq: f32) -> f32 {
        if self.side || m.penalty == 0.0 || eq >= m.energy {
            return 0.0;
        }
        if eq <= m.floor {
            return m.penalty;
        }
        // Keep the division here: a rounded reciprocal would move thresholds.
        let lost = (self.hole_scale * log2(eq / m.energy)).clamp(0.0, 1.0);
        let fraction = if self.hole_power == 1.0 {
            lost
        } else {
            lost * lost.sqrt()
        };
        m.penalty * fraction
    }

    #[inline]
    pub fn distortion(&self, m: &Metric, noise: f32) -> f32 {
        let x = noise * m.inv_mask;
        m.weight * pow(x, self.exponent(x))
    }

    // Only the envelope-aware passes need reconstructed amplitude.
    #[cfg_attr(target_arch = "x86_64", inline(always))]
    #[cfg_attr(not(target_arch = "x86_64"), inline)]
    pub fn measure(&self, m: &Metric, noise: f32, eq: f32, envelope: bool) -> (f32, f32) {
        let effective = if envelope && m.blend != 0.0 {
            let deficit = m.amplitude - eq.sqrt();
            let mut env = deficit * deficit * if eq > m.energy { 2.5 } else { 1.0 };
            if self.high_profile && deficit > 0.0 {
                env += 0.72 * (deficit * m.amplitude - env);
            }
            (1.0 - m.blend) * noise + m.blend * env
        } else {
            noise
        };
        (self.distortion(m, effective), self.penalty(m, eq))
    }

    #[inline(never)]
    fn measure_batch(&self, m: &Metric, choices: &mut [Candidate]) {
        crate::cpu::dispatch(|| self.measure_batch_inner(m, choices))
    }

    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn measure_batch_inner(&self, m: &Metric, choices: &mut [Candidate]) {
        // Both decisions are constant for an entire band. Specialize
        // before entering the SIMD loop so waveform-only batches need
        // neither the envelope square root nor the hole penalty log.
        let penalty = m.penalty != 0. && !self.side;
        let blend = m.blend != 0.;
        match (penalty, blend) {
            (false, false) => self.score_batch::<false, false>(m, choices),
            (false, true) => self.score_batch::<false, true>(m, choices),
            (true, false) => self.score_batch::<true, false>(m, choices),
            (true, true) => self.score_batch::<true, true>(m, choices),
        }
    }

    #[inline(always)]
    fn score_batch<const PENALTY: bool, const BLEND: bool>(
        &self,
        m: &Metric,
        choices: &mut [Candidate],
    ) {
        // A padded slice of complete SIMD groups lets LLVM process
        // four independent candidates at once, including zero-noise lanes.
        debug_assert!(choices.len().is_multiple_of(4));
        for c in choices.as_chunks_mut::<4>().0.as_flattened_mut() {
            let eq = c.effective_bits;
            let mut noise = c.distortion;
            if BLEND {
                let deficit = m.amplitude - eq.sqrt();
                let mut env = deficit * deficit * if eq > m.energy { 2.5 } else { 1. };
                if self.high_profile & (deficit > 0.) {
                    env += 0.72 * (deficit * m.amplitude - env);
                }
                noise = (1. - m.blend) * noise + m.blend * env;
            }
            let penalty = if PENALTY {
                let lost = (self.hole_scale * log2(eq / m.energy)).clamp(0., 1.);
                let frac = if self.hole_power == 1. {
                    lost
                } else {
                    lost * lost.sqrt()
                };
                if eq >= m.energy {
                    0.
                } else if eq <= m.floor {
                    m.penalty
                } else {
                    m.penalty * frac
                }
            } else {
                0.
            };
            c.effective_bits = f32::from(c.bits) + penalty;
            let x = noise * m.inv_mask;
            let exponent = if (self.high > 0.) & (x > 1.) {
                self.high
            } else {
                self.low
            };
            c.distortion = m.weight * pow(x, exponent);
        }
    }

    fn exponent(&self, x: f32) -> f32 {
        if self.high > 0.0 && x > 1.0 {
            self.high
        } else {
            self.low
        }
    }
}

// LAME rounds halfway between *reconstructed* magnitudes. Round the
// powers to float before computing the midpoint, just as quantize_pvt does.
pub(super) static POW43: LazyLock<Vec<f32>> = LazyLock::new(|| {
    (0..=8191)
        .map(|i| (i as f64).powf(4.0 / 3.0) as f32)
        .collect()
});
pub(super) static ADJ: LazyLock<Vec<f32>> = LazyLock::new(|| {
    POW43
        .windows(2)
        .enumerate()
        .map(|(i, p)| (i as f64 + 1.0 - (0.5 * f64::from(p[0] + p[1])).powf(0.75)) as f32)
        .collect()
});

#[derive(Clone, Copy)]
pub(super) struct Position {
    pub start: usize,
    pub band: usize,
    pub short: bool,
    pub last: bool,
    pub seed: u32,
}

pub(super) const MAX_STEPS: usize = 64;
// Only maxima <= 2 admit extra variants. The scaled peak at step one
// is at least 0.5945 and grows by 2^(3/16) per step. At step 16 it
// already exceeds 4. A lower-clamped zero has only one step available.
const INDEXED_STEPS: usize = 16;
// Recycled tables retain their capacity. Grow by three groups at a
// time so a single deep probe does not double it for the whole stream.
const EXTRA_CANDIDATES: usize = 3 * 4;
// Reserve step zero for silence and up to 28 speculative steps. The
// solver still sets the exact depth once the preceding price arrives.
pub(super) const PREFIX: usize = 29;
// The widest MPEG-1 band is the final 48 kHz long band.
pub(super) const MAX_LINES: usize = 192;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
enum Rounding {
    #[default]
    Normal,
    Wide,
    Fill,
}

// A selected step remains valid when later price probes extend the table.
// Step zero always represents silence, regardless of the scale factor.
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Selection {
    pub k: u8,
    rounding: Rounding,
}

impl Selection {
    pub fn normal(self) -> bool {
        self.rounding == Rounding::Normal
    }
}

pub(super) fn signed(x: f32, v: u16) -> i16 {
    if x < 0. { -(v as i16) } else { v as i16 }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Candidate {
    // At most 96 pairs, each shorter than 64 bits including escapes.
    pub bits: u16,
    pub distortion: f32,
    // The batch scorer replaces raw reconstructed energy with the rounded
    // sum of Huffman bits and the hole penalty, shared by all price probes.
    pub effective_bits: f32,
    pub selection: Selection,
}

// Shared by the frontier, coefficient search and final band edits.
pub(super) struct Metric {
    pub energy: f32,
    amplitude: f32,
    inv_mask: f32,
    weight: f32,
    blend: f32,
    floor: f32,
    pub penalty: f32,
}

impl Metric {
    fn new(b: &Band, energy: f32, p: &Profile) -> Self {
        Self {
            energy,
            amplitude: energy.sqrt(),
            inv_mask: b.mask.recip(),
            weight: b.weight,
            blend: b.envelope,
            floor: energy * p.floor,
            penalty: if energy > b.mask { b.hole_cost } else { 0.0 },
        }
    }
}

pub(super) struct Table {
    pub source: Band,
    pub metric: Metric,
    pub pos: Position,
    pub zero: i32,
    // |x|^(3/4) is independent of the quantizer and shared by all steps.
    pub powers: Box<[f32]>,
    air_energy: f32,
    candidates: Vec<Candidate>,
    ends: [u8; INDEXED_STEPS],
    peak: f32,
    pub can_extend: bool,
    pub active: usize,
    pub(super) cap: f32,
}

// Match the reduction order of the Apple Silicon reference. A one-ulp
// difference at energy == mask switches the entire hole penalty on or off.
#[cfg_attr(target_arch = "x86_64", inline(always))]
fn band_energy(spectrum: &[f32]) -> f32 {
    let (blocks, tail) = spectrum.as_chunks::<16>();
    let mut acc = [0.0; 16];
    for block in blocks {
        for (sum, &x) in acc.iter_mut().zip(block) {
            *sum = x.mul_add(x, *sum);
        }
    }
    let reduce = |v: [f32; 4]| (v[0] + v[1]) + (v[2] + v[3]);
    let sum = reduce(std::array::from_fn(|i| {
        (acc[i] + acc[i + 4]) + (acc[i + 8] + acc[i + 12])
    }));
    let mut lanes = [sum, 0.0, 0.0, 0.0];
    let (quads, tail) = tail.as_chunks::<4>();
    for quad in quads {
        for (sum, &x) in lanes.iter_mut().zip(quad) {
            *sum = x.mul_add(x, *sum);
        }
    }
    tail.iter().fold(reduce(lanes), |sum, &x| x.mul_add(x, sum))
}

// The frontier covers -130..=298, including all legal MPEG-1 gain
// and scalefactor combinations. Round once, exactly as in the scalar path.
const MIN_STEP: i32 = -130;
const MAX_STEP: i32 = 298;
type Factors = [(f32, f32); (MAX_STEP - MIN_STEP + 1) as usize];
static FACTORS: LazyLock<Factors> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let v = f64::from(MIN_STEP + i as i32 - 210);
        ((v * 0.25).exp2() as f32, (-v * 0.1875).exp2() as f32)
    })
});

#[inline]
pub(super) fn factors(s: i32) -> (f32, f32) {
    FACTORS[(s - MIN_STEP) as usize]
}

impl Table {
    pub fn zero_distortion(&self) -> f32 {
        self.candidates[0].distortion
    }

    // Contiguous, in step order, with up to three variants per step.
    pub fn candidates(&self) -> &[Candidate] {
        &self.candidates
    }

    // Beyond the indexed prefix every step has exactly one candidate.
    // Count backwards from the current end, including after truncation.
    fn start_of_step(&self, k: usize) -> usize {
        if k == 0 {
            0
        } else if k <= INDEXED_STEPS {
            self.ends[k - 1] as usize
        } else {
            self.candidates.len() - self.active + k
        }
    }

    pub fn step(&self, k: usize) -> Option<&[Candidate]> {
        if k >= self.active {
            return None;
        }
        Some(&self.candidates[self.start_of_step(k)..self.start_of_step(k + 1)])
    }

    // Normal rounding is also used for adjacent scales during final
    // polishing. A proposed scale can lie beyond the sampled frontier.
    pub fn write_normal(&self, s: i32, dst: &mut [i16]) -> bool {
        debug_assert_eq!(dst.len(), self.powers.len());
        if s >= self.zero {
            dst.fill(0);
            return true;
        }
        let inv = factors(s).1;
        if self.peak * inv > 8190.0 {
            return false;
        }
        // A 32-bit conversion after applying the sign truncates toward
        // zero on either side. The peak bound guarantees a 13-bit result.
        let adj: &[f32; 8191] = ADJ.first_chunk().unwrap();
        for ((q, &power), &x) in dst.iter_mut().zip(&self.powers).zip(&self.source.spectrum) {
            let v = power * inv;
            *q = (v + adj[(v as u32).min(8190) as usize]).copysign(x) as i32 as i16;
        }
        true
    }

    pub fn write(&self, selection: Selection, dst: &mut [i16]) {
        debug_assert_eq!(dst.len(), self.powers.len());
        let s = self.zero - i32::from(selection.k);
        match selection.rounding {
            Rounding::Normal => {
                assert!(self.write_normal(s, dst));
            }
            Rounding::Wide => {
                let inv = factors(s).1;
                let adj: &[f32; 8191] = ADJ.first_chunk().unwrap();
                for ((q, &power), &x) in dst.iter_mut().zip(&self.powers).zip(&self.source.spectrum)
                {
                    let v = power * inv;
                    *q = 0.75f32
                        .mul_add(adj[(v as u32).min(8190) as usize], v)
                        .copysign(x) as i32 as i16;
                }
            }
            Rounding::Fill => {
                let (step, inv) = factors(s);
                let mut q = [0; MAX_LINES];
                let q = &mut q[..dst.len()];
                kernel::quantize(&self.powers, inv, ADJ.first_chunk().unwrap(), q);
                fill_quads(
                    q,
                    &self.powers,
                    &self.pos,
                    0.26792127 / inv,
                    self.air_energy / (step * step),
                );
                for ((out, &v), &x) in dst.iter_mut().zip(q.iter()).zip(&self.source.spectrum) {
                    *out = signed(x, v);
                }
            }
        }
    }

    #[cfg_attr(target_arch = "x86_64", inline(always))]
    pub fn cost(&self, c: &Candidate, lambda: f32) -> f32 {
        if self.metric.penalty == 0.0 {
            return lambda.mul_add(c.effective_bits, c.distortion);
        }
        let lp = lambda.min(self.cap);
        let b = c.bits as f32;
        lp.mul_add(c.effective_bits, (lambda - lp).mul_add(b, c.distortion))
    }

    #[cfg_attr(target_arch = "x86_64", inline(always))]
    pub fn best(&self, lambda: f32) -> &Candidate {
        let mut best = &self.candidates[0];
        let mut cost = self.cost(best, lambda);
        for c in &self.candidates[1..] {
            let v = self.cost(c, lambda);
            if v < cost {
                best = c;
                cost = v;
            }
        }
        best
    }

    #[cfg(test)]
    pub fn new(b: &Band, pos: Position, p: &Profile) -> Result<Self, Error> {
        Self::prepare(&mut b.clone(), pos, p, None)
    }

    pub fn prepare(
        b: &mut Band,
        pos: Position,
        p: &Profile,
        old: Option<&mut Self>,
    ) -> Result<Self, Error> {
        crate::cpu::dispatch(|| Self::prepare_inner(b, pos, p, old))
    }

    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn prepare_inner(
        b: &mut Band,
        pos: Position,
        p: &Profile,
        old: Option<&mut Self>,
    ) -> Result<Self, Error> {
        if !(1e-30..=1e20).contains(&b.mask)
            || !(0.0..=1e12).contains(&b.weight)
            || !(0.0..=1e6).contains(&b.hole_cost)
            || !(0.0..=1.0).contains(&b.envelope)
        {
            return Err(Error::Spectrum);
        }
        // The absolute-value bits are ordered by magnitude. Infinities
        // and all NaNs sort above the largest permitted input, so peak
        // detection and input validation require just one reduction.
        let magnitude = b
            .spectrum
            .iter()
            .map(|x| x.abs().to_bits())
            .max()
            .unwrap_or(0);
        if magnitude > 1e10f32.to_bits() {
            return Err(Error::Spectrum);
        }
        let max = f32::from_bits(magnitude);
        let energy = band_energy(&b.spectrum);
        let peak = (max * max.sqrt()).sqrt();
        let metric = Metric::new(b, energy, p);
        let empty = Candidate {
            bits: 0,
            distortion: p.distortion(&metric, energy),
            effective_bits: 0. + metric.penalty,
            selection: Selection::default(),
        };
        if !empty.distortion.is_finite() {
            return Err(Error::Spectrum);
        }
        let (mut powers, mut candidates) = if let Some(old) = old {
            (
                std::mem::take(&mut old.powers),
                std::mem::take(&mut old.candidates),
            )
        } else {
            (Box::default(), Vec::with_capacity(p.initial_candidates))
        };
        candidates.clear();
        let data = &b.spectrum;
        if powers.len() != data.len() {
            powers = vec![0.; data.len()].into_boxed_slice();
        }
        for (y, x) in powers.iter_mut().zip(data) {
            *y = (x.abs() * x.abs().sqrt()).sqrt();
        }
        let mut table = Self {
            source: Band {
                spectrum: std::mem::take(&mut b.spectrum),
                ..*b
            },
            metric,
            zero: 0,
            powers,
            air_energy: p.air_target * energy,
            candidates,
            ends: [1; INDEXED_STEPS],
            peak,
            can_extend: false,
            active: 1,
            cap: p.cap,
            pos,
        };
        table.candidates.push(empty);
        if peak < 1e-12 {
            return Ok(table);
        }

        // The estimate only seeds the search. Both adjacent steps
        // are checked below with the exact reference threshold.
        let mut zero = (210.0 + 16.0 / 3.0 * log2(peak / 0.5946))
            .ceil()
            .clamp(-129.0, 298.0) as i32;
        while zero > -129 && peak * factors(zero - 1).1 < 0.5945 {
            zero -= 1;
        }
        while zero < 298 && peak * factors(zero).1 >= 0.5945 {
            zero += 1;
        }
        table.zero = zero;
        table.can_extend = table.has_next(&FACTORS);
        Ok(table)
    }

    fn has_next(&self, steps: &Factors) -> bool {
        let s = self.zero - self.active as i32;
        self.active < MAX_STEPS
            && s >= MIN_STEP
            && self.peak * steps[(s - MIN_STEP) as usize].1 <= 8190.0
    }

    // Stop after two costs below the current price, just as in the
    // frontier sampler. Resume here if the sampler or solver goes deeper.
    pub fn extend(&mut self, price: f32, p: &Profile) {
        self.build(price, p, None, 0);
    }

    // The sample depth depends on the previous frame. A worker can
    // evaluate steps before that price is known and keep the exact
    // stop metric, which differs from the envelope distortion.
    pub fn precompute(&mut self, p: &Profile, waveform: &mut [f32]) {
        self.build(0., p, Some(waveform), 0);
        if self.metric.blend != 0. {
            crate::cpu::dispatch(|| {
                for noise in &mut waveform[1..self.active] {
                    *noise = p.distortion(&self.metric, *noise);
                }
            });
        }
    }

    pub fn select_depth(&mut self, price: f32, waveform: &[f32], p: &Profile) {
        let depth = if self.metric.penalty == 0. && self.zero_distortion() < price {
            1
        } else {
            let mut below = 0;
            let mut depth = self.active;
            for (k, &wave) in waveform[..self.active].iter().enumerate().skip(1) {
                let v = if self.metric.blend == 0. {
                    self.candidates[self.start_of_step(k)].distortion
                } else {
                    wave
                };
                below += usize::from(v < price);
                if below == 2 {
                    depth = k + 1;
                    break;
                }
            }
            if below < 2 && self.can_extend {
                self.build(price, p, None, below);
                return;
            }
            depth
        };
        if depth < self.active {
            self.candidates.truncate(self.start_of_step(depth));
            self.active = depth;
            self.can_extend = true;
        }
    }

    pub fn scale_hole_cost(&mut self, scale: f32) {
        if self.metric.penalty > 0. {
            self.source.hole_cost *= scale;
            self.metric.penalty *= scale;
            for c in &mut self.candidates {
                // Preserve the original f32 round trip through a standalone
                // penalty before caching the adjusted rate again.
                let bits = c.bits as f32;
                let penalty = (bits + scale * (c.effective_bits - bits)) - bits;
                c.effective_bits = bits + penalty;
            }
        }
    }

    fn build(&mut self, price: f32, p: &Profile, record: Option<&mut [f32]>, below: usize) {
        crate::cpu::dispatch(
            #[inline(always)]
            || self.build_inner(price, p, record, below),
        )
    }

    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn build_inner(
        &mut self,
        price: f32,
        p: &Profile,
        mut record: Option<&mut [f32]>,
        mut below: usize,
    ) {
        if !self.can_extend
            || (self.active == 1
                && self.metric.penalty == 0.0
                && self.candidates[0].distortion < price)
        {
            return;
        }
        let b = &self.source;
        let pos = &self.pos;
        let m = &self.metric;
        let energy = m.energy;
        let peak = self.peak;
        let xp = &self.powers;
        let begin = self.candidates.len();
        // Invert the price once per band to reject values far from
        // the cutoff. The one-percent guard is deliberately much wider
        // than the polynomial and reciprocal rounding errors. Recheck
        // close calls, zero weights and extreme prices in forward order.
        let limit = price / m.weight;
        let stop = if (1e-20..=1e20).contains(&limit) {
            pow(limit, p.exponent(limit).recip())
        } else {
            f32::NAN
        };
        let lower = stop * 0.99;
        let upper = stop * 1.01;

        let air =
            p.air_target > 0.0 && b.envelope > 0.01 && pos.band >= if pos.short { 27 } else { 14 };
        let kernel = kernel::Kernel::new(xp, &b.spectrum, m.blend != 0. || m.penalty != 0.);
        let adj = ADJ.first_chunk().unwrap();
        let trim = pos.last && !pos.short;
        let steps = &*FACTORS;
        let first = (self.zero - MIN_STEP) as usize;
        let end = first.min(MAX_STEPS - 1);
        let mut active = self.active;
        let fine = b.mask * p.fine;
        self.can_extend = false;
        for (k, &(step, istep)) in (active..=end).zip(steps[..=first - active].iter().rev()) {
            let bound = peak * istep;
            if bound > 8190. {
                break;
            }
            let mut make = |score: kernel::Score, rounding| {
                // Store the two raw sums until measure_batch converts
                // them in place, keeping variants in insertion order.
                if self.candidates.len() == self.candidates.capacity() {
                    self.candidates.reserve_exact(EXTRA_CANDIDATES);
                }
                self.candidates.push(Candidate {
                    bits: score.bits,
                    distortion: score.noise,
                    effective_bits: score.energy,
                    selection: Selection {
                        k: k as u8,
                        rounding,
                    },
                });
            };
            let (max, other) = kernel::maxima(bound, adj);
            let (normal, wide) = kernel.score(step, istep, max, other, trim);
            let (noise, eq) = (normal.noise, normal.energy);
            make(normal, Rounding::Normal);
            if let Some(wide) = wide {
                make(wide, Rounding::Wide);
            }
            if air && max <= 1 && eq < energy * 0.90 {
                let target = self.air_energy;
                let skip =
                    max == 1 && (!pos.short || !pos.last) && target - eq < 0.49 * step * step;
                if !skip && peak >= 0.26792127 / istep {
                    let mut q = [0; MAX_LINES];
                    let q = &mut q[..xp.len()];
                    kernel.binary(istep, q);
                    let changed =
                        fill_quads(q, xp, pos, 0.26792127 / istep, target / (step * step));
                    if changed || max != 0 {
                        // An unchanged fill can still have different trimming costs.
                        let rounding = if changed {
                            Rounding::Fill
                        } else {
                            Rounding::Normal
                        };
                        make(kernel.filled(q, step, pos.last), rounding);
                    }
                }
            }
            // At most three options per step, hence fewer than 256 total.
            if k < INDEXED_STEPS {
                self.ends[k] = self.candidates.len() as u8;
            } else {
                debug_assert!(max > 2);
            }
            active = k + 1;
            // The stop test always uses pure waveform distortion.
            if let Some(row) = &mut record {
                if m.blend != 0. {
                    row[k] = noise;
                }
                if active == row.len() {
                    self.active = active;
                    self.can_extend = noise >= fine && self.has_next(steps);
                    break;
                }
            } else {
                let x = noise * m.inv_mask;
                let cheap = if (x < lower) | (x > upper) {
                    x < lower
                } else {
                    p.distortion(m, noise) < price
                };
                debug_assert_eq!(cheap, p.distortion(m, noise) < price);
                below += usize::from(cheap);
                if below == 2 {
                    self.active = active;
                    self.can_extend = noise >= fine && self.has_next(steps);
                    break;
                }
            }
            if noise < fine {
                break;
            }
        }
        self.active = active;
        let n = self.candidates.len();
        let padded = begin + (n - begin).next_multiple_of(4);
        // Padding alone can also trigger a reallocation.
        if padded > self.candidates.capacity() {
            self.candidates.reserve_exact(EXTRA_CANDIDATES);
        }
        self.candidates.resize(padded, Candidate::default());
        p.measure_batch(m, &mut self.candidates[begin..]);
        self.candidates.truncate(n);
    }
}

// FLAME favors completing sparse count1 quads. Dither is deterministic
// across frames and independent of the order in which prices are sampled.
pub(super) fn fill_quads(
    q: &mut [u16],
    xp: &[f32],
    pos: &Position,
    threshold: f32,
    target: f32,
) -> bool {
    debug_assert!(q.iter().all(|&v| v <= 1));
    let nz = q.iter().copied().sum::<u16>() as usize;
    let need = (target.round() as usize)
        .min(q.len() * 3 / 4)
        .saturating_sub(nz);
    if need == 0 {
        return false;
    }
    // Keep candidates in a flat list. For these finite, nonnegative
    // scores the high word orders by score, the low word by index.
    // Thus ties still select the last line of the last matching quad.
    let mut keys = [0u64; MAX_LINES];
    let mut unoccupied = 0u64;
    let mut len = 0;
    let offset = pos.start % 4;
    let mut i = 0;
    while i < q.len() {
        let group = (offset + i) / 4;
        let end = (i + 4 - (offset + i) % 4).min(q.len());
        let present = q[i..end].iter().copied().sum::<u16>();
        let sum: f32 = if present == 0 {
            unoccupied |= 1 << group;
            xp[i..end].iter().filter(|&&v| v >= threshold).sum()
        } else {
            0.
        };
        for j in i..end {
            if q[j] != 0 || xp[j] < threshold {
                continue;
            }
            let mut h = pos.seed ^ ((pos.start + j) as u32).wrapping_mul(2654435761);
            h ^= h >> 16;
            h = h.wrapping_mul(2246822519);
            h ^= h >> 13;
            let dither = 1.0 + 0.25 * ((h & 65535) as f32 / 65536.0 - 0.5);
            let score = match present {
                0 => xp[j] + 1.05 * (sum - xp[j]),
                1 => xp[j] * 4.0,
                _ => xp[j] * 4.75,
            };
            keys[len] = (u64::from((score * dither).to_bits()) << 32) | j as u64;
            len += 1;
        }
        i = end;
    }
    // If all eligible lines will be set, tie order and the score
    // adjustment after the first insertion in a quad cannot matter.
    if len <= need {
        for &k in &keys[..len] {
            q[k as u32 as usize] = 1;
        }
        return len != 0;
    }
    for _ in 0..need {
        let mut best = 0;
        for i in 1..len {
            if keys[i] > keys[best] {
                best = i;
            }
        }
        let j = keys[best] as u32 as usize;
        q[j] = 1;
        len -= 1;
        keys[best] = keys[len];
        let group = (offset + j) / 4;
        if unoccupied & (1 << group) != 0 {
            unoccupied &= !(1 << group);
            for k in &mut keys[..len] {
                let idx = *k as u32;
                if (offset + idx as usize) / 4 == group {
                    let score = f32::from_bits((*k >> 32) as u32) * 4.;
                    *k = (u64::from(score.to_bits()) << 32) | u64::from(idx);
                }
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BITRATES, Channels};

    fn original_fill(
        q: &mut [u16],
        xp: &[f32],
        pos: &Position,
        threshold: f32,
        target: f32,
    ) -> bool {
        let nz = q.iter().filter(|&&v| v != 0).count();
        let need = (target.round() as usize)
            .min(q.len() * 3 / 4)
            .saturating_sub(nz);
        if need == 0 {
            return false;
        }
        let mut groups = Vec::new();
        let mut i = 0;
        while i < q.len() {
            let end = (i + 4 - (pos.start + i) % 4).min(q.len());
            let present = q[i..end].iter().filter(|&&v| v != 0).count();
            let sum: f32 = xp[i..end].iter().filter(|&&v| v >= threshold).sum();
            let mut candidates = Vec::new();
            for j in i..end {
                if q[j] != 0 || xp[j] < threshold {
                    continue;
                }
                let mut h = pos.seed ^ ((pos.start + j) as u32).wrapping_mul(2654435761);
                h ^= h >> 16;
                h = h.wrapping_mul(2246822519);
                h ^= h >> 13;
                let dither = 1.0 + 0.25 * ((h & 65535) as f32 / 65536.0 - 0.5);
                let score = match present {
                    0 => xp[j] + 1.05 * (sum - xp[j]),
                    1 => xp[j] * 4.0,
                    _ => xp[j] * 4.75,
                };
                candidates.push((score * dither, j));
            }
            if !candidates.is_empty() {
                candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
                groups.push((present == 0, candidates));
            }
            i = end;
        }
        let changed = !groups.is_empty();
        for _ in 0..need {
            let Some((empty, items)) = groups
                .iter_mut()
                .filter(|(_, v)| !v.is_empty())
                .max_by(|a, b| a.1.last().unwrap().0.total_cmp(&b.1.last().unwrap().0))
            else {
                break;
            };
            let (_, i) = items.pop().unwrap();
            q[i] = 1;
            if *empty {
                for (score, _) in items {
                    *score *= 4.0;
                }
                *empty = false;
            }
        }
        changed
    }

    #[test]
    fn flat_quad_fill_preserves_group_selection_and_ties() {
        let mut seed = 0x8123_u32;
        for start in [0, 2] {
            for len in (2..=MAX_LINES).step_by(2) {
                for rounds in [1, 4, len] {
                    let pos = Position {
                        start,
                        short: false,
                        last: false,
                        band: 14,
                        seed,
                    };
                    let values: Vec<f32> = (0..len)
                        .map(|_| {
                            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                            (seed >> 28) as f32
                        })
                        .collect();
                    let mut a: Vec<_> = values.iter().map(|&v| u16::from(v > 12.)).collect();
                    let mut b = a.clone();
                    let target = rounds as f32;
                    assert_eq!(
                        fill_quads(&mut a, &values, &pos, 3., target),
                        original_fill(&mut b, &values, &pos, 3., target)
                    );
                    assert_eq!(a, b);
                }
            }
        }
    }

    // Rebuild every sampled step as in the original eager table. Include
    // options that the price search might never pick for a real recording.
    #[test]
    fn deferred_lines_match_eager_steps() {
        let p = Profile::new(Config::new(48000, Channels::Stereo, 96).unwrap());
        let adj = ADJ.first_chunk().unwrap();
        let mut seed = 92u32;
        let mut seen = [false; 3];
        for len in (2..=MAX_LINES).step_by(2) {
            let b = Band {
                spectrum: (0..len)
                    .map(|i| {
                        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                        if i % 9 == 0 {
                            -0.0
                        } else {
                            (seed as i32) as f32 * 1e-8
                        }
                    })
                    .collect(),
                mask: 1e-9,
                weight: 1.,
                hole_cost: 3.,
                envelope: 0.6,
            };
            let pos = Position {
                start: 576 - len,
                band: 30,
                short: len <= 56,
                last: true,
                seed,
            };
            let mut t = Table::new(&b, pos, &p).unwrap();
            let mut actual = vec![1; len];
            t.write(t.step(0).unwrap()[0].selection, &mut actual);
            assert_eq!(actual, vec![0; len]);
            // Extension after a probe must not invalidate its selection.
            t.extend(f32::MAX, &p);
            let first = t.step(1).unwrap()[0].selection;
            t.extend(0., &p);
            let powers: Vec<_> = b
                .spectrum
                .iter()
                .map(|x| (x.abs() * x.abs().sqrt()).sqrt())
                .collect();
            for k in 1..t.active {
                let (step, inv) = factors(t.zero - k as i32);
                let mut q = vec![0; len];
                let mut alt = vec![0; len];
                let (max, other) = kernel::maxima(t.peak * inv, adj);
                let dual = max <= 2 && other != 0;
                if dual {
                    kernel::dual(&powers, inv, adj, &mut q, &mut alt);
                } else {
                    kernel::quantize(&powers, inv, adj, &mut q);
                }
                let row = t.step(k).unwrap();
                assert!(!row.is_empty());
                assert!(row.iter().all(|c| usize::from(c.selection.k) == k));
                if k >= INDEXED_STEPS {
                    assert_eq!(row.len(), 1);
                }
                for (i, c) in row.iter().enumerate() {
                    let expected = if i == 0 {
                        &q
                    } else if i == 1 && dual && alt != q {
                        &alt
                    } else {
                        alt.copy_from_slice(&q);
                        fill_quads(
                            &mut alt,
                            &powers,
                            &pos,
                            0.26792127 / inv,
                            p.air_target * t.metric.energy / (step * step),
                        );
                        &alt
                    };
                    let selected = if k == 1 && i == 0 { first } else { c.selection };
                    seen[selected.rounding as usize] = true;
                    assert_eq!(selected.normal(), *expected == q);
                    t.write(selected, &mut actual);
                    for ((&out, &v), &x) in actual.iter().zip(expected).zip(&b.spectrum) {
                        assert_eq!(
                            out,
                            if x < 0. { -(v as i16) } else { v as i16 },
                            "{len} {k} {i}"
                        );
                    }
                }
            }
        }
        assert!(seen.into_iter().all(|v| v));
    }

    #[test]
    fn price_cutoff_matches_full_waveform_at_adjacent_floats() {
        let pos = Position {
            start: 0,
            band: 14,
            short: false,
            last: false,
            seed: 42,
        };
        for kbps in [32, 64, 80, 96, 128, 320] {
            let p = Profile::new(Config::new(44100, Channels::Stereo, kbps).unwrap());
            for weight in [0., 1e-12, 0.835, 1e12] {
                let b = Band {
                    spectrum: vec![-1., 2., -3., 0., 0.07, 0.4, 1., 1.5],
                    mask: 0.18,
                    weight,
                    hole_cost: 1.,
                    envelope: 0.35,
                };
                let mut all = Table::new(&b, pos, &p).unwrap();
                let mut waveform = [0.; MAX_STEPS];
                all.precompute(&p, &mut waveform);
                for &cutoff in &waveform[1..all.active] {
                    for price in [cutoff.next_down().max(0.), cutoff, cutoff.next_up()] {
                        let mut t = Table::new(&b, pos, &p).unwrap();
                        t.extend(price, &p);
                        let expected = waveform[1..all.active]
                            .iter()
                            .enumerate()
                            .filter(|(_, x)| **x < price)
                            .nth(1)
                            .map_or(all.active, |(k, _)| k + 2);
                        assert_eq!(
                            t.active, expected,
                            "kbps={kbps} weight={weight} price={price}"
                        );
                        for (a, b) in t.candidates().iter().zip(all.candidates()) {
                            assert_eq!(a.distortion.to_bits(), b.distortion.to_bits());
                            assert_eq!(a.effective_bits.to_bits(), b.effective_bits.to_bits());
                            assert_eq!(a.bits, b.bits);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn speculative_prefix_can_stop_or_resume_at_the_same_step() {
        let pos = Position {
            start: 0,
            band: 14,
            short: false,
            last: false,
            seed: 42,
        };
        let mut resumed = false;
        let mut stopped = false;
        for kbps in [32, 96, 320] {
            let profile = Profile::new(Config::new(44100, Channels::Stereo, kbps).unwrap());
            // An unpenalized band may be predicted either way. Check both
            // paths at the zero-step threshold, including stale scratch
            // space when the worker waited for the exact price.
            for (envelope, hole_cost, speculate) in [
                (0., 1., true),
                (0.35, 1., true),
                (0., 0., true),
                (0.35, 0., true),
                (0., 0., false),
                (0.35, 0., false),
            ] {
                let b = Band {
                    spectrum: vec![-1., 2., -3., 0., 0.07, 0.4, 1., 1.5],
                    mask: 1e-5,
                    weight: 0.835,
                    hole_cost,
                    envelope,
                };
                let make = || Table::new(&b, pos, &profile).unwrap();
                let mut all = make();
                let mut waveform = [f32::NAN; MAX_STEPS];
                all.precompute(&profile, &mut waveform);
                // The worker sometimes reaches the price with exactly
                // one hit. Its continuation must stop at the very next hit.
                for (k, &wave) in waveform[..all.active].iter().enumerate() {
                    let cutoff = if k == 0 {
                        all.zero_distortion()
                    } else if envelope == 0. {
                        all.step(k).unwrap()[0].distortion
                    } else {
                        wave
                    };
                    for price in [cutoff.next_down().max(0.), cutoff, cutoff.next_up()] {
                        let mut direct = make();
                        let mut worker = make();
                        let mut scratch = [f32::NAN; PREFIX];
                        if speculate {
                            let len = if hole_cost == 0. {
                                crate::quantize::parallel::HINT_PREFIX
                            } else {
                                PREFIX
                            };
                            worker.precompute(&profile, &mut scratch[..len]);
                        }
                        let prefix = worker.active;
                        worker.select_depth(price, &scratch, &profile);
                        resumed |= speculate && worker.active > prefix;
                        stopped |= worker.active < prefix;
                        for (i, p) in [price, price * 0.25, 0.].into_iter().enumerate() {
                            direct.extend(p, &profile);
                            if i != 0 {
                                worker.extend(p, &profile);
                            }
                            assert_eq!(
                                (direct.active, direct.can_extend),
                                (worker.active, worker.can_extend)
                            );
                            assert_eq!(direct.candidates.len(), worker.candidates.len());
                            for (a, b) in direct.candidates.iter().zip(&worker.candidates) {
                                assert_eq!(
                                    (a.bits, a.selection.k, a.selection.rounding),
                                    (b.bits, b.selection.k, b.selection.rounding)
                                );
                                assert_eq!(a.effective_bits.to_bits(), b.effective_bits.to_bits());
                                assert_eq!(a.distortion.to_bits(), b.distortion.to_bits());
                            }
                        }
                    }
                }
            }
        }
        assert!(resumed && stopped);
    }

    #[test]
    fn unindexed_steps_cannot_offer_wide_or_fill_rounding() {
        let adj = ADJ.first_chunk().unwrap();
        for zero in MIN_STEP + INDEXED_STEPS as i32..=MAX_STEP {
            // Use a conservative lower bound, including rounding at the
            // first non-silent step. Every subsequent inverse is larger.
            let peak = 0.5945f32.next_down() / factors(zero - 1).1;
            let bound = peak * factors(zero - INDEXED_STEPS as i32).1;
            assert!(kernel::maxima(bound, adj).0 > 2, "zero={zero}");
        }
    }

    #[test]
    fn cached_steps_preserve_both_factors() {
        for s in MIN_STEP..=MAX_STEP {
            let v = f64::from(s - 210);
            let (step, inv) = factors(s);
            assert_eq!(step.to_bits(), ((v * 0.25).exp2() as f32).to_bits());
            assert_eq!(inv.to_bits(), ((-v * 0.1875).exp2() as f32).to_bits());
        }
    }

    // Independent scalar oracle for the original distortion and hole penalty.
    fn reference(
        p: &Profile,
        b: &Band,
        energy: f32,
        noise: f32,
        eq: f32,
        env: bool,
        db: f32,
    ) -> (f32, f32) {
        let penalty = if !p.side && energy > b.mask {
            b.hole_cost
        } else {
            0.
        };
        let deficit = energy.sqrt() - eq.sqrt();
        let mut error = deficit * deficit * if eq > energy { 2.5 } else { 1. };
        if p.high_profile && deficit > 0. {
            error += 0.72 * (deficit * energy.sqrt() - error);
        }
        let blended = (1. - b.envelope) * noise + b.envelope * error;
        let lost = if eq >= energy {
            0.
        } else if eq <= energy * p.floor {
            1.
        } else {
            (-std::f32::consts::LOG10_2 * 10. / db * log2(eq / energy)).clamp(0., 1.)
        };
        let pen = penalty
            * if p.hole_power == 1. {
                lost
            } else {
                lost * lost.sqrt()
            };
        let x = if env { blended } else { noise } * b.mask.recip();
        (b.weight * pow(x, p.exponent(x)), pen)
    }

    #[test]
    fn prices_match_separate_penalties_through_feedback_and_capping() {
        let pos = Position {
            band: 18,
            start: 238,
            short: false,
            last: false,
            seed: 1,
        };
        for kbps in [64, 320] {
            let p = Profile::new(Config::new(44100, Channels::Stereo, kbps).unwrap());
            for hole_cost in [0., 0.00001, 3.16, 100000.] {
                let band = Band {
                    spectrum: vec![1.; 50],
                    mask: 0.125,
                    weight: 0.9,
                    hole_cost,
                    envelope: 0.25,
                };
                let mut t = Table::new(&band, pos, &p).unwrap();
                let energies = [0., t.metric.floor.next_up(), 43., 50.];
                let mut penalties = energies.map(|eq| p.penalty(&t.metric, eq));
                let mut batch = std::array::from_fn::<_, 4, _>(|i| Candidate {
                    bits: [0, 1, 237, 6000][i],
                    distortion: 0.127,
                    effective_bits: energies[i],
                    ..Candidate::default()
                });
                p.measure_batch(&t.metric, &mut batch);
                t.candidates = batch.to_vec();
                for scale in [None, Some(1.35), Some(1. / 1.175)] {
                    if let Some(scale) = scale {
                        t.scale_hole_cost(scale);
                        for (c, penalty) in t.candidates().iter().zip(&mut penalties) {
                            let bits = f32::from(c.bits);
                            *penalty = (bits + scale * ((bits + *penalty) - bits)) - bits;
                        }
                    }
                    for (c, penalty) in t.candidates().iter().zip(penalties) {
                        let b = f32::from(c.bits);
                        assert_eq!(c.effective_bits.to_bits(), (b + penalty).to_bits());
                        for lambda in [0., p.cap.next_down(), p.cap, p.cap.next_up(), 0.1, 1e10] {
                            let lp = lambda.min(p.cap);
                            let expected = if hole_cost == 0. {
                                lambda.mul_add(b, c.distortion)
                            } else {
                                lp.mul_add(b + penalty, (lambda - lp).mul_add(b, c.distortion))
                            };
                            assert_eq!(t.cost(c, lambda).to_bits(), expected.to_bits());
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn distortion_and_penalty_match_at_mask_and_envelope_thresholds() {
        for hz in [44100, 48000] {
            for kbps in BITRATES {
                let mut p = Profile::new(Config::new(hz, Channels::Stereo, kbps).unwrap());
                let db = match kbps / 2 {
                    25..=40 => 5.776,
                    41..=48 => 5.866,
                    49..=64 => 6.,
                    _ => 3.5,
                };
                for energy in [0.0f32, 1e-18, 0.371, 1e10] {
                    let center = energy.max(1e-18);
                    for mask in [center.next_down(), center, center.next_up()] {
                        for envelope in [0., 0.39, 1.] {
                            let b = Band {
                                spectrum: vec![],
                                mask,
                                weight: 0.817,
                                hole_cost: 3.16,
                                envelope,
                            };
                            let m = Metric::new(&b, energy, &p);
                            for side in [false, true] {
                                p.side = side;
                                for eq in [
                                    0.,
                                    m.floor,
                                    m.floor.next_up(),
                                    energy * 0.85,
                                    energy,
                                    energy.next_up(),
                                ] {
                                    let mut batch = [0., mask.next_down(), mask, mask.next_up()]
                                        .map(|noise| Candidate {
                                            distortion: noise,
                                            effective_bits: eq,
                                            ..Candidate::default()
                                        });
                                    p.measure_batch(&m, &mut batch);
                                    for (c, noise) in batch.iter().zip([
                                        0.,
                                        mask.next_down(),
                                        mask,
                                        mask.next_up(),
                                    ]) {
                                        let (d, pen) = p.measure(&m, noise, eq, true);
                                        assert_eq!(c.distortion.to_bits(), d.to_bits());
                                        assert_eq!(c.effective_bits.to_bits(), pen.to_bits());
                                        for env in [false, true] {
                                            let (d, pen) = p.measure(&m, noise, eq, env);
                                            let (want, cost) =
                                                reference(&p, &b, energy, noise, eq, env, db);
                                            assert_eq!(d.to_bits(), want.to_bits());
                                            assert_eq!(pen.to_bits(), cost.to_bits());
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
