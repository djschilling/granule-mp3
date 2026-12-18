// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-18. LGPL-2.0-or-later. See NOTICE.md.
// Adapted from FLAME flame_quant.h, LGPL-2.0-or-later.
// FLAME polynomial approximations. Matching them avoids changing close
// rate/distortion decisions near the masking threshold.
#[inline]
pub(crate) fn log2(x: f32) -> f32 {
    let v = x.to_bits().wrapping_add(0x004afb0d);
    let e = (v >> 23) as i32 - 127;
    let f = f32::from_bits((v & 0x7fffff) + 0x3f3504f3) - 1.0;
    let f2 = f * f;
    let p0 = f.mul_add(-0.72120845, 1.4427018);
    let p1 = f.mul_add(-0.36641327, 0.47979388);
    let p2 = f.mul_add(-0.20685811, 0.31840712);
    f.mul_add(f2.mul_add(f2.mul_add(p2, p1), p0), e as f32)
}

#[inline]
pub(crate) fn pow(x: f32, p: f32) -> f32 {
    exp2_inner(p * log2(x), x <= 0.)
}

#[inline]
pub(crate) fn exp2(x: f32) -> f32 {
    exp2_inner(x, false)
}

// Select at the end so four independent candidates can share the
// polynomial evaluation, including lanes with zero noise.
#[inline]
fn exp2_inner(x: f32, zero: bool) -> f32 {
    let v = x.min(127.0);
    // Keep FLAME's rounded addition before truncation. Compute the
    // polynomial argument independently of the integer exponent bits.
    let shifted = v + 126.0;
    let f = v - (shifted.trunc() - 126.0);
    let scale = f32::from_bits(((shifted as u32) + 1) << 23);
    let f2 = f * f;
    let poly = f2.mul_add(
        f2.mul_add(0.01367031, f.mul_add(0.051745, 0.24160436)),
        f.mul_add(0.6929729, 1.0000035),
    );
    if (v < -126.) | zero { 0. } else { poly * scale }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Original scalar range reduction. In particular, adding 126 can
    // round a value just below an integer up to the next integer.
    fn scalar_exp2(x: f32) -> f32 {
        let v = x.min(127.);
        if v < -126. {
            return 0.;
        }
        let i = (v + 126.) as i32 - 126;
        let f = v - i as f32;
        let f2 = f * f;
        let poly = f2.mul_add(
            f2.mul_add(0.01367031, f.mul_add(0.051745, 0.24160436)),
            f.mul_add(0.6929729, 1.0000035),
        );
        poly * f32::from_bits(((i + 127) as u32) << 23)
    }

    #[test]
    fn exp2_matches_scalar_at_range_boundaries() {
        for i in -127..=128 {
            let v = i as f32;
            for x in [v.next_down(), v, v.next_up(), v - 0.000001, v + 0.5] {
                assert_eq!(exp2(x).to_bits(), scalar_exp2(x).to_bits(), "{x}");
            }
        }
        let mut seed = 42u32;
        for _ in 0..65536 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let x = seed as i32 as f32 / 16777216.;
            assert_eq!(exp2(x).to_bits(), scalar_exp2(x).to_bits(), "{x}");
        }
    }
}
