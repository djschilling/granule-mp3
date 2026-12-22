// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-22. LGPL-2.0-or-later. See NOTICE.md.
//! Four independent spectral lines per block. Fixed-size arrays let LLVM
//! vectorize the arithmetic on stable Rust without architecture intrinsics.
//! Based on FLAME fq_quant_noise_fits_fast and fq_quant_band, LGPL-2.0-or-later.

use super::{ADJ, POW43, huffman};
use std::sync::LazyLock;

pub(super) struct Score {
    pub noise: f32,
    pub energy: f32,
    pub bits: u16,
}

// The waveform uses two alternating groups of four sums. The envelope
// depends on a serial FMA chain, including the final pair.
#[derive(Default)]
struct ErrorSums {
    lanes: [[f32; 4]; 2],
    extra: f32,
    energy: f32,
}

impl ErrorSums {
    #[inline]
    fn add<const N: usize>(&mut self, source: &[f32; N], y: [f32; N]) {
        self.score::<N, true>(source, y)
    }
    #[cfg_attr(not(target_arch = "x86_64"), inline)]
    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn score<const N: usize, const ENERGY: bool>(&mut self, source: &[f32; N], y: [f32; N]) {
        if N == 4 {
            let next = std::array::from_fn(|i| {
                let d = source[i].abs() - y[i];
                d.mul_add(d, self.lanes[0][i])
            });
            self.lanes = [self.lanes[1], next];
        } else {
            for i in 0..N {
                let d = source[i].abs() - y[i];
                self.extra = d.mul_add(d, self.extra);
            }
        }
        if ENERGY {
            for v in y {
                self.energy = v.mul_add(v, self.energy);
            }
        }
    }

    #[inline]
    fn finish(self, bits: u16) -> Score {
        let lane = |i: usize| self.lanes[0][i] + self.lanes[1][i];
        let noise = ((lane(0) + lane(1)) + (lane(2) + lane(3))) + self.extra;
        Score {
            noise,
            energy: self.energy,
            bits,
        }
    }
}

// Find the first representable input that rounds up. Simply subtracting
// the correction from an integer can be off by one ULP at the tie.
static THRESHOLDS: LazyLock<[[f32; 2]; 2]> = LazyLock::new(|| {
    [1.0f32, 0.75].map(|rho| {
        std::array::from_fn(|i| {
            let next = (i + 1) as f32;
            let mut v = next - rho * ADJ[i];
            while rho.mul_add(ADJ[i], v) < next {
                v = v.next_up();
            }
            while rho.mul_add(ADJ[i], v.next_down()) >= next {
                v = v.next_down();
            }
            v
        })
    })
});

// A binary band's serial energy chain consists of one identical FMA
// per set coefficient. The gain steps have only four significands.
// Scaling by an exact power of two preserves all the intermediate
// rounding while the squared level is normal.
static ONES: LazyLock<[[f32; super::MAX_LINES + 1]; 4]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let v = super::factors(210 + i as i32).0;
        let mut row = [0.; super::MAX_LINES + 1];
        for n in 1..row.len() {
            row[n] = v.mul_add(v, row[n - 1]);
        }
        row
    })
});

#[inline]
fn binary_energy(step: f32, count: usize) -> f32 {
    let exponent = (step.to_bits() >> 23) as i32 - 127;
    if exponent < -63 {
        return (0..count).fold(0., |acc, _| step.mul_add(step, acc));
    }
    // Top three fraction bits of 2^(i/4) for i in 0..4 are 0,1,3,5.
    let slot = ((step.to_bits() >> 20) & 7).div_ceil(2) as usize;
    let scale = f32::from_bits(((exponent * 2 + 127) as u32) << 23);
    ONES[slot][count] * scale
}

struct Small {
    costs: huffman::SmallCosts,
    errors: ErrorSums,
}

impl Small {
    #[inline]
    fn new(max: u16) -> Self {
        Self {
            costs: huffman::SmallCosts::new(max),
            errors: ErrorSums::default(),
        }
    }

    // Pack four two-bit indices and reconstruct directly from masks.
    // A final pair occupies the high nibble, with two implicit zeroes.
    #[cfg_attr(not(target_arch = "x86_64"), inline)]
    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn block<const N: usize, const BINARY: bool>(
        &mut self,
        x: [f32; N],
        source: &[f32; N],
        thresholds: [f32; 2],
        levels: [f32; 2],
        weights: &[u32; 4],
    ) -> u8 {
        let one = x.map(|v| u32::from(v >= thresholds[0]).wrapping_neg());
        let two = x.map(|v| u32::from(!BINARY && v >= thresholds[1]).wrapping_neg());
        // The second mask is a subset of the first. XOR switches the
        // reconstructed value from level one to level two in those lanes.
        let lo = levels[0].to_bits();
        let change = lo ^ levels[1].to_bits();
        let y = std::array::from_fn(|i| f32::from_bits((one[i] & lo) ^ (two[i] & change)));
        if BINARY {
            self.errors.score::<N, false>(source, y);
        } else {
            self.errors.add(source, y);
        }
        // A two-bit lane starts at 00. The first threshold sets 01,
        // the second flips both bits to 10. The lane fields do not overlap.
        let codes: [u32; N] = std::array::from_fn(|i| {
            let bit = weights[i];
            (one[i] & bit) ^ (two[i] & (bit * 3))
        });
        codes.into_iter().sum::<u32>() as u8
    }

    #[inline]
    fn finish(self, max: u16, trim: bool, tail: Option<u8>) -> Score {
        self.errors.finish(self.costs.bits(max, trim, tail))
    }
}

// Non-escape pairs use one nibble per line in the Huffman index. Reuse that
// index to load both reconstruction factors together (2 KiB in total).
static PAIR43: LazyLock<[[f32; 2]; 256]> = LazyLock::new(|| {
    let powers = &*POW43;
    std::array::from_fn(|i| [powers[i >> 4], powers[i & 15]])
});

pub(super) struct Kernel<'a> {
    need_energy: bool,
    powers: &'a [f32],
    source: &'a [f32],
    pairs: &'static [[f32; 2]; 256],
    adj: &'static [f32; 8191],
    pow43: &'static [f32; 8192],
    thresholds: &'static [[f32; 2]; 2],
    // Keep the four disjoint bit weights together so the compiler can
    // sum all lanes with a single horizontal add on AArch64.
    weights: &'static [u32; 4],
}

impl<'a> Kernel<'a> {
    pub fn new(powers: &'a [f32], source: &'a [f32], need_energy: bool) -> Self {
        debug_assert_eq!(powers.len(), source.len());
        debug_assert!(powers.len().is_multiple_of(2));
        Self {
            need_energy,
            powers,
            source,
            pairs: &PAIR43,
            adj: ADJ.first_chunk().unwrap(),
            pow43: POW43.first_chunk().unwrap(),
            thresholds: &THRESHOLDS,
            weights: &[64, 16, 4, 1],
        }
    }

    #[cfg_attr(not(target_arch = "x86_64"), inline)]
    #[cfg_attr(target_arch = "x86_64", inline(always))]
    pub fn score(
        &self,
        step: f32,
        inv: f32,
        max: u16,
        other: u16,
        trim: bool,
    ) -> (Score, Option<Score>) {
        // Specialize the binary loop for the last band so that other
        // bands need no bookkeeping for trailing zeros. With a maximum
        // of two the wide variant always has at least one nonzero line.
        match max {
            1 if other != 0 => {
                if trim {
                    self.small::<true, true>(step, inv, max, other, true)
                } else {
                    self.small::<true, true>(step, inv, max, other, false)
                }
            }
            0..=1 => {
                if trim {
                    self.small::<true, false>(step, inv, max, other, true)
                } else {
                    self.small::<true, false>(step, inv, max, other, false)
                }
            }
            2 => self.small::<false, true>(step, inv, max, other, false),
            3..=15 => (self.large::<false>(step, inv, max), None),
            _ => (self.large::<true>(step, inv, max), None),
        }
    }

    #[inline(always)]
    fn small<const BINARY: bool, const DUAL: bool>(
        &self,
        step: f32,
        inv: f32,
        max: u16,
        other: u16,
        trim: bool,
    ) -> (Score, Option<Score>) {
        let (powers, rest) = self.powers.as_chunks::<4>();
        let (source, tail) = self.source.as_chunks::<4>();
        let levels = [step, self.pow43[2] * step];
        let [first, second] = *self.thresholds;
        let mut normal = Small::new(max);
        let mut wide = Small::new(other);
        let mut diff = 0;
        for (&p, x) in powers.iter().zip(source) {
            let v = p.map(|a| a * inv);
            let a = normal.block::<4, BINARY>(v, x, first, levels, self.weights);
            normal.costs.add(a, trim);
            if DUAL {
                let b = wide.block::<4, BINARY>(v, x, second, levels, self.weights);
                wide.costs.add(b, false);
                diff |= a ^ b;
            }
        }
        let mut last = None;
        let mut last_wide = None;
        if let (Some(p), Some(x)) = (rest.first_chunk::<2>(), tail.first_chunk::<2>()) {
            let v = p.map(|a| a * inv);
            let a = normal.block::<2, BINARY>(v, x, first, levels, self.weights);
            last = Some(a);
            if DUAL {
                let b = wide.block::<2, BINARY>(v, x, second, levels, self.weights);
                diff |= a ^ b;
                last_wide = Some(b);
            }
        }
        if BINARY && self.need_energy {
            normal.errors.energy = binary_energy(step, normal.costs.count(last));
            if DUAL && diff != 0 {
                wide.errors.energy = binary_energy(step, wide.costs.count(last_wide));
            }
        }
        (
            normal.finish(max, trim, last),
            (diff != 0).then(|| wide.finish(other, false, last_wide)),
        )
    }

    #[inline]
    fn coefficient<const ESCAPE: bool>(&self, v: f32) -> u32 {
        // The corrected rounding never decreases the integer part of v.
        // In non-escape bands both it and the resulting index fit four bits.
        let i = if ESCAPE {
            (v as u32).min(8190)
        } else {
            v as u32 & 15
        };
        (v + self.adj[i as usize]) as u32
    }

    #[inline]
    fn pair<const ESCAPE: bool>(
        &self,
        costs: &mut huffman::PairCosts<ESCAPE>,
        a: u32,
        b: u32,
    ) -> [f32; 2] {
        costs.add(a, b);
        if ESCAPE {
            [a, b].map(|i| self.pow43[(i & 8191) as usize])
        } else {
            self.pairs[((a << 4 | b) & 255) as usize]
        }
    }

    // Select once per step. A waveform-only band has no use for
    // the serial chain of FMAs that sums reconstructed energy.
    #[inline(always)]
    fn large<const ESCAPE: bool>(&self, step: f32, inv: f32, max: u16) -> Score {
        if self.need_energy {
            self.scaled::<ESCAPE, true>(step, inv, max)
        } else {
            self.scaled::<ESCAPE, false>(step, inv, max)
        }
    }
    #[inline(always)]
    fn scaled<const ESCAPE: bool, const ENERGY: bool>(
        &self,
        step: f32,
        inv: f32,
        max: u16,
    ) -> Score {
        let mut costs = huffman::PairCosts::new(max);
        let mut errors = ErrorSums::default();
        let (powers, rest) = self.powers.as_chunks::<4>();
        let (source, tail) = self.source.as_chunks::<4>();
        for (&p, x) in powers.iter().zip(source) {
            let q = p.map(|a| self.coefficient::<ESCAPE>(a * inv));
            let [a, b] = self.pair::<ESCAPE>(&mut costs, q[0], q[1]);
            let [c, d] = self.pair::<ESCAPE>(&mut costs, q[2], q[3]);
            errors.score::<4, ENERGY>(x, [a, b, c, d].map(|v| v * step));
        }
        if let (Some(p), Some(x)) = (rest.first_chunk::<2>(), tail.first_chunk::<2>()) {
            let q = p.map(|a| self.coefficient::<ESCAPE>(a * inv));
            let y = self.pair::<ESCAPE>(&mut costs, q[0], q[1]);
            errors.score::<2, ENERGY>(x, y.map(|v| v * step));
        }
        errors.finish(costs.bits())
    }

    // A fill variant is only considered for a maximum of zero or one.
    // Reuse the same rounded boundary as the binary scoring loop.
    #[inline]
    pub fn binary(&self, inv: f32, dst: &mut [u16]) {
        let lower = self.thresholds[0][0];
        for (out, &p) in dst.iter_mut().zip(self.powers) {
            *out = u16::from(p * inv >= lower);
        }
    }

    // Filling sparse quads depends on the energy of the entire normal
    // candidate. Only this extra variant needs a materialized band.
    #[cfg_attr(target_arch = "x86_64", inline(always))]
    pub fn filled(&self, q: &[u16], step: f32, trim: bool) -> Score {
        let (quads, rest) = q.as_chunks::<4>();
        let (source, tail) = self.source.as_chunks::<4>();
        let mut sums = Small::new(1);
        for (&v, x) in quads.iter().zip(source) {
            let [a, b, c, d] = v;
            let code = ((a << 6) | (b << 4) | (c << 2) | d) as u8;
            sums.errors.add(x, v.map(|i| f32::from(i) * step));
            sums.costs.add(code, trim);
        }
        let last = rest
            .first_chunk::<2>()
            .zip(tail.first_chunk::<2>())
            .map(|(p, x)| {
                sums.errors.add(x, p.map(|i| f32::from(i) * step));
                ((p[0] << 6) | (p[1] << 4)) as u8
            });
        sums.finish(1, trim, last)
    }
}

// The adjusted rounding is monotone. For each integer n and x in
// [n,n+1), the result is n or n+1, in that order. Both maxima can
// therefore be obtained directly from the scaled peak of this band.
#[inline]
pub(super) fn maxima(peak: f32, adj: &[f32; 8191]) -> (u16, u16) {
    // A scaled peak is at most 8190. Narrow after conversion to use
    // the same 32-bit conversion as for the individual coefficients.
    let a = adj[peak as usize];
    (
        (peak + a) as u32 as u16,
        0.75f32.mul_add(a, peak) as u32 as u16,
    )
}

// Small coefficients admit a second rounding option. Both variants use
// the same scale and correction. The peak bound permits just three entries.
#[cfg(test)]
pub(super) fn dual(xp: &[f32], istep: f32, adj: &[f32; 8191], q: &mut [u16], alt: &mut [u16]) {
    debug_assert_eq!(xp.len(), q.len());
    debug_assert_eq!(xp.len(), alt.len());
    debug_assert!(xp.iter().all(|&x| x * istep < 3.0));
    let (src, rest) = xp.as_chunks::<4>();
    let (dst, tail) = q.as_chunks_mut::<4>();
    let (other, end) = alt.as_chunks_mut::<4>();
    for ((values, a), b) in src.iter().zip(dst).zip(other) {
        for j in 0..4 {
            let x = values[j] * istep;
            let c = if x < 1.0 {
                adj[0]
            } else if x < 2.0 {
                adj[1]
            } else {
                adj[2]
            };
            a[j] = (x + c) as u32 as u16;
            b[j] = 0.75f32.mul_add(c, x) as u32 as u16;
        }
    }
    for ((&v, a), b) in rest.iter().zip(tail).zip(end) {
        let x = v * istep;
        let c = adj[x as usize];
        *a = (x + c) as u16;
        *b = 0.75f32.mul_add(c, x) as u16;
    }
}

/// has_next bounds every scaled magnitude by 8190. Use 32-bit conversion
/// lanes throughout the lookup and narrow only the final quantized indices.
#[inline]
pub(super) fn quantize(xp: &[f32], istep: f32, adj: &[f32; 8191], out: &mut [u16]) {
    debug_assert_eq!(xp.len(), out.len());
    debug_assert!(xp.iter().all(|&x| x * istep <= 8190.0));
    let (src, rest) = xp.as_chunks::<4>();
    let (dst, tail) = out.as_chunks_mut::<4>();
    for (&values, result) in src.iter().zip(dst) {
        let x = values.map(|v| v * istep);
        let offsets = x.map(|v| v as u32);
        let correction = offsets.map(|i| adj[i.min(8190) as usize]);
        for i in 0..4 {
            result[i] = (correction[i] + x[i]) as u32 as u16;
        }
    }
    for (&v, result) in rest.iter().zip(tail) {
        let x = v * istep;
        *result = (adj[x as usize] + x) as u16;
    }
}

#[cfg(test)]
pub(super) fn reconstruct(
    q: &[u16],
    spectrum: &[f32],
    step: f32,
    pow43: &[f32; 8192],
) -> (f32, f32) {
    debug_assert_eq!(q.len(), spectrum.len());
    // All candidate magnitudes fit 13 bits. Make that bound visible to
    // LLVM so it can issue independent loads before the vector multiply.
    debug_assert!(q.iter().all(|&i| i < 8192));
    let mut error = [[0.0; 4]; 2];
    let mut eq = 0.0;
    let (quads, rest) = q.as_chunks::<4>();
    let (source, tail) = spectrum.as_chunks::<4>();
    for (&indices, &x) in quads.iter().zip(source) {
        let y = indices.map(|v| pow43[usize::from(v & 8191)] * step);
        let delta: [f32; 4] = std::array::from_fn(|j| x[j].abs() - y[j]);
        // Alternate the two sets of four sums without indexing by lane.
        let next = std::array::from_fn(|j| delta[j].mul_add(delta[j], error[0][j]));
        error = [error[1], next];
        // The envelope decision depends on the exact serial FMA chain.
        for value in y {
            eq = value.mul_add(value, eq);
        }
    }
    let mut extra = 0.0;
    for (&v, &x) in rest.iter().zip(tail) {
        let y = pow43[usize::from(v & 8191)] * step;
        let delta = x.abs() - y;
        extra = delta.mul_add(delta, extra);
        eq = y.mul_add(y, eq);
    }
    let lane = |i: usize| error[0][i] + error[1][i];
    let noise = ((lane(0) + lane(1)) + (lane(2) + lane(3))) + extra;
    (noise, eq)
}

#[cfg(test)]
mod tests {
    use super::super::{ADJ, MAX_LINES, POW43};
    use super::*;

    // The unfused implementation remains the oracle, including its
    // reduction order and its treatment of duplicate wide variants.
    fn compare_scores(powers: &[f32], source: &[f32], step: f32, inv: f32, trim: bool) {
        let kernel = Kernel::new(powers, source, true);
        let mut q = vec![0; source.len()];
        let mut alt = vec![0; source.len()];
        let peak = powers.iter().copied().fold(0., f32::max);
        let (max, other) = maxima(peak * inv, kernel.adj);
        let dual_rounding = max <= 2 && other != 0;
        if dual_rounding {
            dual(powers, inv, kernel.adj, &mut q, &mut alt);
        } else {
            quantize(powers, inv, kernel.adj, &mut q);
        }
        let check = |score: Score, indices: &[u16], max, trim| {
            let (noise, energy) = reconstruct(indices, source, step, kernel.pow43);
            assert_eq!(score.noise.to_bits(), noise.to_bits());
            assert_eq!(score.energy.to_bits(), energy.to_bits());
            assert_eq!(usize::from(score.bits), huffman::band(indices, max, trim));
        };
        let (base, wide) = kernel.score(step, inv, max, other, trim);
        let (wave, other_wave) =
            Kernel::new(powers, source, false).score(step, inv, max, other, trim);
        assert_eq!(
            (wave.noise.to_bits(), wave.bits),
            (base.noise.to_bits(), base.bits)
        );
        let waveform = |s: &Score| (s.noise.to_bits(), s.bits);
        assert_eq!(
            other_wave.as_ref().map(waveform),
            wide.as_ref().map(waveform)
        );
        check(base, &q, max, trim);
        assert_eq!(wide.is_some(), dual_rounding && q != alt);
        if let Some(wide) = wide {
            check(wide, &alt, other, false);
        }
        if max == 1 {
            check(kernel.filled(&q, step, trim), &q, max, trim);
        }
    }

    #[test]
    fn binary_energy_matches_every_serial_fma() {
        for &(step, _) in super::super::FACTORS.iter() {
            let mut sum = 0.;
            for count in 0..=MAX_LINES {
                assert_eq!(
                    binary_energy(step, count).to_bits(),
                    f32::to_bits(sum),
                    "{step} {count}"
                );
                sum = step.mul_add(step, sum);
            }
        }
    }

    #[test]
    fn fused_scores_match_separate_passes() {
        let mut seed = 0x8327u32;
        let mut rand = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / 16777216.
        };
        for len in (2..=MAX_LINES).step_by(2) {
            let source: Vec<_> = (0..len).map(|_| (rand() - 0.5) * 50.).collect();
            for peak in [
                0., 0.6, 0.9, 1.65, 2.1, 3., 4., 5., 6., 7., 8., 14., 15., 16., 17., 18., 30., 31.,
                270., 271., 8190.,
            ] {
                let mut powers: Vec<_> = (0..len).map(|_| rand() * peak).collect();
                powers[0] = peak;
                compare_scores(&powers, &source, 1., 1., false);
                let (step, inv) = super::super::factors(217);
                compare_scores(&powers, &source, step, inv, true);
            }
        }
        for thresholds in *THRESHOLDS {
            for v in thresholds {
                let x = [v.next_down(), v, v.next_up(), 0., v.next_down(), v];
                compare_scores(&x, &[-1., 2., -3., 0., 4., -5.], 1., 1., true);
            }
        }
    }

    #[test]
    fn every_pair_matches_scalar_reconstruction_and_bit_count() {
        for a in 0..16 {
            for b in 0..16 {
                let (a, b) = (a as f32, b as f32);
                // Check the pair in each half of a quad and in the tail.
                // The leading 15 forces the non-escape pair path for all codes.
                let source = [-0.5, 0.25, 1., -2., 4., -8., 16., -32., 64., -128.];
                let p = [15., 0., a, b, a, b, b, a, a, b];
                compare_scores(&p, &source, 1., 1., false);
            }
        }
    }

    #[test]
    fn binary_quads_and_half_groups_match_with_trailing_zeroes() {
        for len in (2..=12).step_by(2) {
            for pattern in 0..1u32 << len {
                let powers: Vec<_> = (0..len).map(|i| ((pattern >> i) & 1) as f32).collect();
                for trim in [false, true] {
                    compare_scores(&powers, &powers, 1., 1., trim);
                }
            }
        }
    }

    fn check_rounding(input: &[f32], istep: f32) {
        let adj = ADJ.first_chunk().unwrap();
        let scalar = |rho: f32| {
            input
                .iter()
                .map(|&v| {
                    let x = v * istep;
                    rho.mul_add(adj[x as usize], x) as u16
                })
                .collect::<Vec<_>>()
        };
        let peak = input.iter().copied().fold(0., f32::max) * istep;
        let (max, other) = maxima(peak, adj);
        let mut q = vec![0; input.len()];
        quantize(input, istep, adj, &mut q);
        assert_eq!(q, scalar(1.0));
        assert_eq!(max, *q.iter().max().unwrap());
        if max <= 2 {
            let mut alt = vec![0; input.len()];
            q.fill(u16::MAX);
            dual(input, istep, adj, &mut q, &mut alt);
            assert_eq!(q, scalar(1.0));
            assert_eq!(alt, scalar(0.75));
            assert_eq!(other, *alt.iter().max().unwrap());
        }
    }

    #[test]
    fn both_roundings_match_scalar_near_transitions() {
        for (i, &a) in ADJ.iter().enumerate() {
            assert!((0.0..1.0).contains(&a));
            for rho in [1.0, 0.75] {
                let x = i as f32;
                let mid = (x + 1.0) - rho * a;
                let values = [x, mid.next_down(), mid, mid.next_up(), x, mid];
                check_rounding(&values.map(|v| v.min(8190.)), 1.0);
            }
        }
        check_rounding(&[0., 0.125, 0.5, 0.75, 0.9, 1.], 2.375);
    }

    #[test]
    fn reconstruction_preserves_serial_energy_and_noise_bits() {
        let mut seed = 1234567u32;
        for len in (2..=MAX_LINES).step_by(2) {
            let mut q = Vec::new();
            let mut source = Vec::new();
            for i in 0..len {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                q.push((seed >> 19) as u16);
                source.push(if i == 0 {
                    -0.0
                } else {
                    (seed as i32) as f32 * 0.0001
                });
            }
            for step in [0.0625, 1.1892071, 91.25] {
                let mut error = [0.; 8];
                let mut tail = 0.;
                let mut energy = 0.;
                for (i, (&x, &v)) in source.iter().zip(&q).enumerate() {
                    let y = POW43[v as usize] * step;
                    let delta = x.abs() - y;
                    if i < (len & !3) {
                        error[i % 8] = delta.mul_add(delta, error[i % 8]);
                    } else {
                        tail = delta.mul_add(delta, tail);
                    }
                    energy = y.mul_add(y, energy);
                }
                let lane = |i: usize| error[i] + error[i + 4];
                let noise = ((lane(0) + lane(1)) + (lane(2) + lane(3))) + tail;
                let (d, e) = reconstruct(&q, &source, step, POW43.first_chunk().unwrap());
                assert_eq!(d.to_bits(), noise.to_bits());
                assert_eq!(e.to_bits(), energy.to_bits());
            }
        }
    }
}
