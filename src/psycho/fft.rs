// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-18. LGPL-2.0-or-later. See NOTICE.md.
/* Original upstream notices from fft.c and fft_pvt.h

/*
 * Modified on 2026-12-11 and 2026-12-16 for FLAME
 * (https://github.com/marcoarment/flame): ARM NEON vectorization of the
 * split-radix FHT inner stages and paired fft_long() butterflies. See
 * CHANGES.patch.
 */
/*
** FFT and FHT routines
**  Copyright 1988, 1993; Ron Mayer
**      Copyright (c) 1999-2000 Takehiro Tominaga
**
**  fht(fz,n);
**      Does a hartley transform of "n" points in the array "fz".
**
** NOTE: This routine uses at least 2 patented algorithms, and may be
**       under the restrictions of a bunch of different organizations.
**       Although I wrote it completely myself; it is kind of a derivative
**       of a routine I once authored and released under the GPL, so it
**       may fall under the free software foundation's restrictions;
**       it was worked on as a Stanford Univ project, so they claim
**       some rights to it; it was further optimized at work here, so
**       I think this company claims parts of it.  The patents are
**       held by R. Bracewell (the FHT algorithm) and O. Buneman (the
**       trig generator), both at Stanford Univ.
**       If it were up to me, I'd say go do whatever you want with it;
**       but it would be polite to give credit to the following people
**       if you use this anywhere:
**           Euler     - probable inventor of the fourier transform.
**           Gauss     - probable inventor of the FFT.
**           Hartley   - probable inventor of the hartley transform.
**           Buneman   - for a really cool trig generator
**           Mayer(me) - for authoring this particular version and
**                       including all the optimizations in one package.
**       Thanks,
**       Ron Mayer; mayer@acuson.com
** and added some optimization by
**           Mather    - idea of using lookup table
**           Takehiro  - some dirty hack for speed up
*/

/*
**  Fast Hartley transform, the part shared by its C and SSE2 forms
**  Copyright 1988, 1993; Ron Mayer
**      Copyright (c) 1999-2000 Takehiro Tominaga
**
**  The notice at the top of fft.c applies to this file.
*/

*/

use std::f64::consts::TAU;

pub(super) struct Transform {
    window: Vec<f32>,
    rotations: Vec<Vec<[f32; 4]>>,
}

fn vectorized_rotations(k: usize) -> usize {
    (k / 2 - 1) / 4 * 4
}

impl Transform {
    pub fn new(n: usize) -> Self {
        let window = (0..n)
            .map(|i| {
                let x = TAU * (i as f64 + 0.5) / n as f64;
                if n == 1024 {
                    (0.42 - 0.5 * x.cos() + 0.08 * (2. * x).cos()) as f32
                } else {
                    (0.5 * (1. - x.cos())) as f32
                }
            })
            .collect();
        let mut rotations = Vec::new();
        let mut k = 4;
        while k < n {
            let (s, c) = (TAU / (4 * k) as f64).sin_cos();
            let (s, c) = (s as f32, c as f32);
            let mut r = (c, s);
            let mut row = vec![];
            for i in 1..k / 2 {
                row.push([r.0, r.1, (-2. * r.1).mul_add(r.1, 1.), 2. * r.1 * r.0]);
                // FLAME generates four rotations at a time using rounded
                // products. Its scalar tail uses fused multiply-adds.
                r = if i <= vectorized_rotations(k) {
                    (r.0 * c - r.1 * s, r.0 * s + r.1 * c)
                } else {
                    (r.0.mul_add(c, -r.1 * s), r.1.mul_add(c, r.0 * s))
                };
            }
            // Each SIMD group consumes one vector per rotation coefficient.
            // Keep the separately rounded scalar tail in its original order.
            for group in row.as_chunks_mut::<4>().0 {
                *group = std::array::from_fn(|j| std::array::from_fn(|i| group[i][j]));
            }
            rotations.push(row);
            k *= 4;
        }
        Self { window, rotations }
    }

    fn hartley(&self, samples: &[f32]) -> Vec<f32> {
        crate::cpu::dispatch(
            #[inline(always)]
            || self.hartley_inner(samples),
        )
    }

    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn hartley_inner(&self, samples: &[f32]) -> Vec<f32> {
        if self.window.len() == 1024 {
            self.prepare::<1024>(samples)
        } else {
            self.prepare::<256>(samples)
        }
    }

    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn prepare<const N: usize>(&self, samples: &[f32]) -> Vec<f32> {
        let n = N;
        let samples = samples.first_chunk::<N>().unwrap();
        let window = self.window.first_chunk::<N>().unwrap();
        let mut data = vec![0.; n];
        // Four adjacent window samples become four groups in bit-reversed
        // order. Keep the two radix-4 levels in lanes until the store.
        const REVERSED: [usize; 4] = [0, 2, 1, 3];
        let groups = n / 16;
        let dst = data.as_chunks_mut::<16>().0;
        for i in 0..groups / 4 {
            let base = i.reverse_bits() >> (usize::BITS - (groups / 4).ilog2());
            let mut work = [[0.; 4]; 16];
            for (g, q) in REVERSED.into_iter().enumerate() {
                let col = 4 * base + q * groups;
                let get = |q: usize| -> [f32; 4] {
                    let p = col + q * n / 4;
                    std::array::from_fn(|k| samples[p + k] * window[p + k])
                };
                let (a, b, c, d) = (get(0), get(2), get(1), get(3));
                for k in 0..4 {
                    let (a, b, c, d) = (a[k], b[k], c[k], d[k]);
                    work[4 * g][k] = (a + b) + (c + d);
                    work[4 * g + 1][k] = (a - b) + (c - d);
                    work[4 * g + 2][k] = (a + b) - (c + d);
                    work[4 * g + 3][k] = (a - b) - (c - d);
                }
            }
            Self::stage4(&mut work, self.rotations[0][0]);
            for (k, q) in REVERSED.into_iter().enumerate() {
                dst[i + q * groups / 4] = std::array::from_fn(|j| work[j][k]);
            }
        }
        Self::stage::<16>(&mut data, &self.rotations[1]);
        Self::stage::<64>(&mut data, &self.rotations[2]);
        if n == 1024 {
            Self::stage::<256>(&mut data, &self.rotations[3]);
        }
        data
    }

    #[inline(always)]
    fn endpoints([x, y, z, w]: [f32; 4], dc: bool) -> [f32; 4] {
        let (u, v) = (x + y, x - y);
        let sqrt2 = |a: f32| (f64::from(a) * std::f64::consts::SQRT_2) as f32;
        let (p, q) = if dc {
            (z + w, z - w)
        } else {
            (sqrt2(z), sqrt2(w))
        };
        [u + p, v + q, u - p, v - q]
    }

    // The first four-point group and the tail of each later group use
    // FLAME's scalar FMA ordering, including the second rotation.
    #[inline(always)]
    fn scalar_pair([x, y, z, w]: [[f32; 2]; 4], [c, s, cc, ss]: [f32; 4]) -> [[f32; 2]; 4] {
        let rotate = |[a, b]: [f32; 2]| (ss.mul_add(b, cc * a), ss.mul_add(a, -cc * b));
        let (a, b) = rotate(y);
        let (f0, f1) = (x[0] + a, x[0] - a);
        let (g0, g1) = (x[1] + b, x[1] - b);
        let (a, b) = rotate(w);
        let (f2, f3) = (z[0] + a, z[0] - a);
        let (g2, g3) = (z[1] + b, z[1] - b);
        let (a, b) = (c.mul_add(f2, s * g3), s.mul_add(f2, -c * g3));
        let (p, q) = (s.mul_add(g2, c * f3), c.mul_add(g2, -s * f3));
        [
            [f0 + a, g0 + p],
            [f1 + q, g1 + b],
            [f0 - a, g0 - p],
            [f1 - q, g1 - b],
        ]
    }

    #[inline(always)]
    fn stage4(v: &mut [[f32; 4]; 16], rot: [f32; 4]) {
        for k in 0..4 {
            for i in [0, 2] {
                let col = [v[i][k], v[i + 4][k], v[i + 8][k], v[i + 12][k]];
                [v[i][k], v[i + 4][k], v[i + 8][k], v[i + 12][k]] = Self::endpoints(col, i == 0);
            }
            let pairs = std::array::from_fn(|j| [v[4 * j + 1][k], v[4 * j + 3][k]]);
            for (j, [a, b]) in Self::scalar_pair(pairs, rot).into_iter().enumerate() {
                v[4 * j + 1][k] = a;
                v[4 * j + 3][k] = b;
            }
        }
    }

    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn stage<const K: usize>(data: &mut [f32], row: &[[f32; 4]]) {
        let groups = data.as_chunks_mut::<K>().0.as_chunks_mut::<4>().0;
        let vector = vectorized_rotations(K);
        for [x, y, z, w] in groups {
            for i in [0, K / 2] {
                [x[i], y[i], z[i], w[i]] = Self::endpoints([x[i], y[i], z[i], w[i]], i == 0);
            }
            for (g, rot) in row[..vector].as_chunks::<4>().0.iter().enumerate() {
                let base = g * 4 + 1;
                let pair = |v: &[f32; K]| -> [[f32; 4]; 2] {
                    let mut right: [f32; 4] = v[K - base - 3..=K - base].try_into().unwrap();
                    right.reverse();
                    [v[base..base + 4].try_into().unwrap(), right]
                };
                let mut out = [pair(x), pair(y), pair(z), pair(w)];
                Self::butterflies(&mut out, rot);
                for (v, [left, mut right]) in
                    [&mut *x, &mut *y, &mut *z, &mut *w].into_iter().zip(out)
                {
                    right.reverse();
                    v[base..base + 4].copy_from_slice(&left);
                    v[K - base - 3..=K - base].copy_from_slice(&right);
                }
            }
            for (offset, &rot) in row[vector..K / 2 - 1].iter().enumerate() {
                let i = vector + 1 + offset;
                let j = K - i;
                let pairs = [[x[i], x[j]], [y[i], y[j]], [z[i], z[j]], [w[i], w[j]]];
                [[x[i], x[j]], [y[i], y[j]], [z[i], z[j]], [w[i], w[j]]] =
                    Self::scalar_pair(pairs, rot);
            }
        }
    }

    #[cfg_attr(not(target_arch = "x86_64"), inline(never))]
    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn butterflies(data: &mut [[[f32; 4]; 2]; 4], rot: &[[f32; 4]; 4]) {
        let [x, y, z, w] = data;
        for i in 0..4 {
            let [c, s, cc, ss] = rot.map(|v| v[i]);
            let rotate = |a: f32, b: f32, cos: f32, sin: f32| {
                (sin.mul_add(b, cos * a), (-cos).mul_add(b, sin * a))
            };
            let (a, b) = rotate(y[0][i], y[1][i], cc, ss);
            let (f0, f1) = (x[0][i] + a, x[0][i] - a);
            let (g0, g1) = (x[1][i] + b, x[1][i] - b);
            let (a, b) = rotate(w[0][i], w[1][i], cc, ss);
            let (f2, f3) = (z[0][i] + a, z[0][i] - a);
            let (g2, g3) = (z[1][i] + b, z[1][i] - b);
            let (a, b) = rotate(f2, g3, c, s);
            (x[0][i], z[0][i]) = (f0 + a, f0 - a);
            (y[1][i], w[1][i]) = (g1 + b, g1 - b);
            let (a, b) = rotate(g2, f3, s, c);
            (x[1][i], z[1][i]) = (g0 + a, g0 - a);
            (y[0][i], w[0][i]) = (f1 + b, f1 - b);
        }
    }

    // Separate input and output arrays let LLVM issue four vector FMAs
    // without depending on stores to the original Hartley arrays.
    #[inline(always)]
    fn power4(l: &[f32; 4], r: &[f32; 4], lr: &[f32; 4], rr: &[f32; 4]) -> [[f32; 4]; 4] {
        let mut out = [[0.; 4]; 4];
        let norm = std::f32::consts::FRAC_1_SQRT_2;
        let power = |a: f32, b: f32| b.mul_add(b, a * a) * 0.5;
        for i in 0..4 {
            let (a, b, c, d) = (l[i], r[i], lr[3 - i], rr[3 - i]);
            out[2][i] = power((a + b) * norm, (c + d) * norm);
            out[3][i] = power((a - b) * norm, (c - d) * norm);
            out[0][i] = power(a, c);
            out[1][i] = power(b, d);
        }
        out
    }

    pub fn energy(&self, pcm: &[[f32; 1024]], start: usize) -> Vec<Vec<f32>> {
        crate::cpu::dispatch(|| self.energy_inner(pcm, start))
    }

    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn energy_inner(&self, pcm: &[[f32; 1024]], start: usize) -> Vec<Vec<f32>> {
        let n = self.window.len();
        let mut left = self.hartley(&pcm[0][start..]);
        let half = n / 2;
        if pcm.len() == 1 {
            let (lo, hi) = left.split_at_mut(half);
            lo[0] *= lo[0];
            hi[0] *= hi[0];
            for (dst, &v) in lo[1..].iter_mut().zip(hi[1..].iter().rev()) {
                *dst = v.mul_add(v, *dst * *dst) * 0.5;
            }
            left.truncate(half + 1);
            return vec![left];
        }
        let mut right = self.hartley(&pcm[1][start..]);
        let mut mid = vec![0.; half + 1];
        let mut side = vec![0.; half + 1];
        let norm = std::f32::consts::FRAC_1_SQRT_2;
        for i in [0, half] {
            let m = (left[i] + right[i]) * norm;
            let s = (left[i] - right[i]) * norm;
            mid[i] = m * m;
            side[i] = s * s;
            left[i] *= left[i];
            right[i] *= right[i];
        }
        // The reflected Hartley bins can be discarded once all four
        // spectra have consumed them. Only store each power once.
        let (l, lr) = left.split_at_mut(half);
        let (r, rr) = right.split_at_mut(half);
        let power = |a: f32, b: f32| b.mul_add(b, a * a) * 0.5;
        let lr = &lr[..half];
        let rr = &rr[..half];
        let r = &mut r[..half];
        // Interior frequencies come in reflected pairs. The first three
        // bins leave a multiple of four with no mid-loop bounds checks.
        for i in 1..4 {
            let j = half - i;
            mid[i] = power((l[i] + r[i]) * norm, (lr[j] + rr[j]) * norm);
            side[i] = power((l[i] - r[i]) * norm, (lr[j] - rr[j]) * norm);
            l[i] = power(l[i], lr[j]);
            r[i] = power(r[i], rr[j]);
        }
        let count = half / 4 - 1;
        let l = &mut l[4..].as_chunks_mut::<4>().0[..count];
        let r = &mut r[4..].as_chunks_mut::<4>().0[..count];
        let lr = &lr[1..].as_chunks::<4>().0[..count];
        let rr = &rr[1..].as_chunks::<4>().0[..count];
        let m = &mut mid[4..].as_chunks_mut::<4>().0[..count];
        let s = &mut side[4..].as_chunks_mut::<4>().0[..count];
        for i in 0..count {
            let j = count - 1 - i;
            [l[i], r[i], m[i], s[i]] = Self::power4(&l[i], &r[i], &lr[j], &rr[j]);
        }
        left.truncate(half + 1);
        right.truncate(half + 1);
        vec![left, right, mid, side]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_powers_match_scalar_reflected_bins() {
        let input: [[f32; 1024]; 2] = std::array::from_fn(|ch| {
            std::array::from_fn(|i| ((i * (73 + ch * 16) + 13 * ch) % 739) as f32 - 369.)
        });
        for (n, start) in [(256, 384), (1024, 0)] {
            let fft = Transform::new(n);
            let power = fft.energy(&input, start);
            let left = fft.hartley(&input[0][start..]);
            let right = fft.hartley(&input[1][start..]);
            let at = |i: usize| {
                let (l, r) = (left[i], right[i]);
                let scale = std::f32::consts::FRAC_1_SQRT_2;
                [l, r, (l + r) * scale, (l - r) * scale]
            };
            for (i, _) in power[0].iter().enumerate() {
                let positive = at(i);
                let negative = at((n - i) % n);
                for ch in 0..4 {
                    let a = positive[ch];
                    let b = negative[ch];
                    let expected = if i == 0 || i == n / 2 {
                        a * a
                    } else {
                        b.mul_add(b, a * a) * 0.5
                    };
                    assert_eq!(
                        power[ch][i].to_bits(),
                        expected.to_bits(),
                        "n={n} bin={i} ch={ch}"
                    );
                }
            }
        }
    }

    #[test]
    fn hartley_power_matches_direct_fourier_sum() {
        let input: [f32; 1024] = std::array::from_fn(|i| ((i * 2791 + 137) % 173) as f32 - 86.);
        for (n, start) in [(256, 384), (1024, 0)] {
            let fft = Transform::new(n);
            let power = fft.energy(&[input], start);
            assert_eq!(power[0].len(), n / 2 + 1);
            let peak = power[0].iter().copied().fold(0., f32::max);
            for (k, &energy) in power[0].iter().enumerate() {
                let (mut re, mut im) = (0., 0.);
                for (j, &sample) in input[start..start + n].iter().enumerate() {
                    let phase = TAU * (j as f64 + 0.5) / n as f64;
                    let window = if n == 1024 {
                        0.42 - 0.5 * phase.cos() + 0.08 * (2. * phase).cos()
                    } else {
                        0.5 - 0.5 * phase.cos()
                    };
                    let (sin, cos) = (TAU * (j * k) as f64 / n as f64).sin_cos();
                    re += f64::from(sample) * window * cos;
                    im -= f64::from(sample) * window * sin;
                }
                let expected = re * re + im * im;
                assert!(
                    (f64::from(energy) - expected).abs() <= 1e-5 * f64::from(peak),
                    "n={n}, bin={k}, {energy} vs {expected}"
                );
            }
        }
    }
}
