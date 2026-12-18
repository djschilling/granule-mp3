// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-18. LGPL-2.0-or-later. See NOTICE.md.
// Final frame optimization adapted from fq_frame_solve, LGPL-2.0-or-later.
use super::{
    Block, Frame, QuantizedFrame, QuantizedUnit, SLEN,
    band::{Profile, factors},
    huffman,
    rdoq::{State, exponent},
    search::scale_bits,
};
use crate::stereo::Mode;

// Reducing a scalefactor increases the exponent by two or four units per step.
fn capped_exponent(u: &QuantizedUnit, b: usize, cap: u8) -> i32 {
    exponent(u, b) + (2 << u.scalefac_scale as u8) * i32::from(u.scalefactors[b] - cap)
}

fn class(lines: &[i16]) -> usize {
    huffman::family(lines.iter().map(|x| x.unsigned_abs()).max().unwrap_or(0))
}

struct Polish<'a> {
    frame: &'a Frame,
    out: &'a mut QuantizedFrame,
    available: usize,
    future: &'a [f32],
    profile: Profile,
    lp: f32,
    layouts: &'a mut huffman::Layouts,
}

// A trial changes just one unit. The other units' bit counts are fixed
// throughout an entire pass over its neighboring scalefactors.
struct Budget<'a> {
    future: &'a [f32],
    available: usize,
    other: usize,
    part2: usize,
    stereo_limit: usize,
}

impl Budget<'_> {
    fn cost(&self, unit_bits: usize) -> f32 {
        self.future[((self.available - self.other - unit_bits) / 8).min(self.future.len() - 1)]
    }

    // Bound Huffman bits by the first reservoir level that could win.
    fn limit(&self, current: f32, delta: f32) -> Option<usize> {
        let target = current - delta - 1e-6;
        let left = self.future.partition_point(|&v| v >= target);
        if left == self.future.len() || self.other + self.part2 + 8 * left > self.available {
            return None;
        }
        // The separate stereo limit applies only to exact Huffman counts,
        // never to estimated rates used to screen the adjacent scales.
        Some((self.available - self.other - 8 * left).min(4095) - self.part2)
    }
}

impl<'a> Polish<'a> {
    fn budget(&self, i: usize, comp: u8) -> Budget<'a> {
        let stereo_limit = if self.frame.config.channels().count() == 2 {
            7680 - self.out.units[i ^ 1].bits
        } else {
            4095
        };
        Budget {
            future: self.future,
            available: self.available,
            other: self.out.bits - self.out.units[i].bits,
            part2: scale_bits(false, comp as usize),
            stereo_limit,
        }
    }

    // Score each edit against the current frame and the value of the
    // reservoir left for all following frames. No partial edits on failure.
    fn attempt(
        &mut self,
        i: usize,
        lines: &[i16; 576],
        shorter: Option<(u8, u8)>,
        bands: &[usize],
    ) {
        let u = &self.out.units[i];
        let mut dd = 0.;
        let mut dp = 0.;
        for &b in bands {
            let t = &self.frame.units[i].bands[b];
            let old = State::from_band(t, &self.profile, u);
            let s = if let Some((_, cap)) = shorter {
                capped_exponent(u, b, cap)
            } else {
                exponent(u, b)
            };
            let new = State::with_step(t, &self.profile, &lines[t.range()], factors(s).0);
            dd += new.d - old.d;
            dp += new.penalty - old.penalty;
        }
        let delta = dd + self.lp * dp;
        let comp = shorter.map_or(u.scalefac_compress, |(comp, _)| comp);
        let budget = self.budget(i, comp);
        let cur = budget.cost(u.bits);
        let Some(limit) = budget.limit(cur, delta) else {
            return;
        };
        let magnitudes = lines.map(i16::unsigned_abs);
        let next_layout = huffman::layout(
            &magnitudes,
            Block::Long,
            self.frame.config.band_edges(Block::Long),
        );
        let huff = next_layout.bits;
        if huff > limit || budget.part2 + huff > budget.stereo_limit {
            return;
        }
        let unit_bits = budget.part2 + huff;
        if delta + (budget.cost(unit_bits) - cur) < -1e-6 {
            let u = &mut self.out.units[i];
            u.bits = unit_bits;
            u.distortion = (u.distortion + dd).max(0.);
            u.lines = *lines;
            if let Some((comp, cap)) = shorter {
                u.scalefac_compress = comp;
                for &b in bands {
                    u.scalefactors[b] = cap;
                }
            }
            self.layouts[i] = next_layout;
            self.out.bits = budget.other + unit_bits;
            self.out.distortion = (self.out.distortion + dd).max(0.);
        }
    }

    fn pull(&mut self, i: usize) {
        let mut big = self.layouts[i].ends[2];
        if big == 0 {
            return;
        }
        let edges = self.frame.config.band_edges(Block::Long);
        let last = edges.partition_point(|&v| v < big) - 1;
        for start in (last.saturating_sub(5)..=last).rev() {
            if edges[start] >= big {
                break;
            }
            let mut next = self.out.units[i].lines;
            let mut count = 0;
            let mut affected = [0; 22];
            let mut used = 0;
            for (b, t) in self.frame.units[i].bands.iter().enumerate().skip(start) {
                if t.pos.start >= big {
                    break;
                }
                let mut changed = false;
                for q in &mut next[t.pos.start..t.range().end.min(big)] {
                    if q.unsigned_abs() > 3 {
                        return;
                    }
                    if q.unsigned_abs() > 1 {
                        *q = q.signum();
                        changed = true;
                        count += 1;
                    }
                }
                if changed {
                    affected[used] = b;
                    used += 1;
                }
            }
            if !(1..=10).contains(&count) {
                break;
            }
            self.attempt(i, &next, None, &affected[..used]);
            big = self.layouts[i].ends[2];
        }
    }

    fn scales(&mut self, i: usize) {
        if self.profile.side && self.layouts[i].ends[2] < 32 {
            return;
        }
        let comp = self.out.units[i].scalefac_compress;
        let budget = self.budget(i, comp);
        let (a, b) = SLEN[usize::from(comp)];
        let u = &mut self.out.units[i];
        let mut cur = budget.cost(u.bits);
        // Keep one unsigned spectrum for all trial Huffman searches.
        // Generate only the edited band, leaving the accepted unit intact.
        let mut magnitudes = u.lines.map(i16::unsigned_abs);
        let mut scratch = [0; 192]; // Widest MPEG-1 long band
        for (k, t) in self.frame.units[i].bands.iter().take(21).enumerate() {
            let sf = u.scalefactors[k];
            let width = if k < 11 { a } else { b };
            if width == 0 {
                continue;
            }
            let mut cached = None;
            // Even if the lower neighbor wins, the second trial is still
            // relative to the original scalefactor.
            let mut prev = exponent(u, k);
            let original = prev;
            let gap = 2 << u.scalefac_scale as u8;
            let mut touched = false;
            let q = &mut scratch[..t.range().len()];
            for (new, s) in [
                (sf.wrapping_sub(1), original + gap),
                (sf + 1, original - gap),
            ] {
                if new >= 1 << width || !t.write_normal(s, q) || q == &u.lines[t.range()] {
                    continue;
                }
                let old = *cached.get_or_insert_with(|| {
                    State::with_step(t, &self.profile, &u.lines[t.range()], factors(prev).0)
                });
                let next = State::with_step(t, &self.profile, q, factors(s).0);
                let dd = next.d - old.d;
                let delta = dd + self.lp * (next.penalty - old.penalty);
                let Some(limit) = budget.limit(cur, delta) else {
                    continue;
                };
                let estimate = |value: i32| {
                    t.step((t.zero - value).max(0) as usize)
                        .map(|row| usize::from(row[0].bits))
                };
                if let (Some(a), Some(b)) = (estimate(prev), estimate(s))
                    && b + u.bits > limit + budget.part2 + a + 3
                {
                    continue;
                }
                touched = true;
                for (m, x) in magnitudes[t.range()].iter_mut().zip(q.iter()) {
                    *m = x.unsigned_abs();
                }
                let layout = self.layouts[i];
                let end = t.range().end;
                let family = class(q);
                // FLAME first prices an aligned binary edit at the current
                // split. Only accepted edits may benefit from a new zero run.
                if t.pos.start >= layout.ends[2]
                    && family <= 1
                    && let Some(bits) = layout.tail_bits(&magnitudes, end)
                    && (bits > limit
                        || bits + budget.part2 > budget.stereo_limit
                        || delta + (budget.cost(bits + budget.part2) - cur) >= -1e-6)
                {
                    continue;
                }
                if end < layout.ends[2] || (end == layout.ends[2] && family > 1) {
                    let margin = if family == class(&u.lines[t.range()]) {
                        1
                    } else {
                        4
                    };
                    if layout.fixed_bits(&magnitudes, t.range()) > limit + margin {
                        continue;
                    }
                }
                let next_layout = huffman::layout(
                    &magnitudes,
                    Block::Long,
                    self.frame.config.band_edges(Block::Long),
                );
                let bits = budget.part2 + next_layout.bits;
                if next_layout.bits > limit || bits > budget.stereo_limit {
                    continue;
                }
                let value = budget.cost(bits);
                if delta + (value - cur) < -1e-6 {
                    u.lines[t.range()].copy_from_slice(q);
                    u.scalefactors[k] = new;
                    debug_assert_eq!(exponent(u, k), s);
                    u.bits = bits;
                    u.distortion = (u.distortion + dd).max(0.);
                    self.layouts[i] = next_layout;
                    self.out.bits = budget.other + bits;
                    self.out.distortion = (self.out.distortion + dd).max(0.);
                    touched = false;
                    cur = value;
                    prev = s;
                    cached = Some(next);
                }
            }
            // A second trial overwrites the first one. Only restore after
            // the final unsuccessful edit of this band.
            if touched {
                for (m, x) in magnitudes[t.range()].iter_mut().zip(&u.lines[t.range()]) {
                    *m = x.unsigned_abs();
                }
            }
            debug_assert!(
                magnitudes[t.range()]
                    .iter()
                    .copied()
                    .eq(u.lines[t.range()].iter().copied().map(i16::unsigned_abs))
            );
        }
    }

    fn shorten(&mut self, i: usize) {
        'groups: for group in 0..2 {
            let u = &self.out.units[i];
            let comp = u.scalefac_compress as usize;
            let (a, b) = SLEN[comp];
            let width = [a, b][group];
            if width == 0 {
                continue;
            }
            let cap = (1 << (width - 1)) - 1;
            let (this, other) = if group == 0 {
                (0..11, 11..21)
            } else {
                (11..21, 0..11)
            };
            let max = *u.scalefactors[other].iter().max().unwrap();
            let Some(new) = (0..16)
                .filter(|&j| {
                    let (x, y) = SLEN[j];
                    [x, y][group] == width - 1 && max < 1 << [y, x][group]
                })
                .min_by_key(|&j| scale_bits(false, j))
            else {
                continue;
            };
            if scale_bits(false, new) >= scale_bits(false, comp) {
                continue;
            }
            let mut over = [0; 3];
            let mut n = 0;
            for k in this {
                if u.scalefactors[k] > cap {
                    if n == over.len() {
                        continue 'groups;
                    }
                    over[n] = k;
                    n += 1;
                }
            }
            if n == 0 {
                continue;
            }
            let mut lines = u.lines;
            for &k in &over[..n] {
                let t = &self.frame.units[i].bands[k];
                if !t.write_normal(capped_exponent(u, k, cap), &mut lines[t.range()]) {
                    continue 'groups;
                }
            }
            self.attempt(i, &lines, Some((new as u8, cap)), &over[..n]);
        }
    }
}

pub(super) fn polish(
    frame: &Frame,
    out: &mut QuantizedFrame,
    layouts: &mut huffman::Layouts,
    mode: Mode,
    available: usize,
    future: &[f32],
) {
    let n = frame.config.channels().count();
    let profile = Profile::new(frame.config);
    let lp = (out.log2_lambda.exp2() as f32).min(profile.cap);
    let mut work = Polish {
        frame,
        out,
        available,
        future,
        profile,
        lp,
        layouts,
    };
    // FLAME visits channels first, completing each pass on both granules
    // before proceeding to the next pass.
    for pass in [Polish::pull, Polish::scales, Polish::shorten] {
        for ch in 0..n {
            work.profile.side = ch == 1 && mode == Mode::MidSide;
            for i in [ch, n + ch] {
                if frame.units[i].block == Block::Long && !frame.units[i].bands.is_empty() {
                    pass(&mut work, i);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimated_rate_uses_reservoir_limit_before_stereo_check() {
        let budget = Budget {
            available: 7696,
            other: 3900,
            part2: 40,
            stereo_limit: 7680 - 3900,
            future: &[5., 4., 3., 2.],
        };
        // Two bytes remain at the stereo limit. A better distortion
        // allows spending one of them for the preliminary estimate,
        // even though the exact count must still meet the stereo cap.
        let current = budget.cost(budget.stereo_limit);
        assert_eq!(current, 3.);
        assert_eq!(budget.limit(current, -1.5), Some(3780 + 8 - 40));
        assert_eq!(budget.limit(current, 0.), Some(3780 - 8 - 40));
        assert_eq!(budget.limit(current, 1.), None);
    }
}
