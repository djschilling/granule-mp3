// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-27. LGPL-2.0-or-later. See NOTICE.md.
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

// Index by the group being shortened, its requested width, and the
// minimum width of the other group. The edited width is fixed, so the
// smallest sufficient width in the other group costs the fewest bits.
const fn shorter(group: usize, width: usize, need: usize) -> Option<usize> {
    let mut best = None;
    let mut minimum = usize::MAX;
    let mut i = 0;
    while i < SLEN.len() {
        let (a, b) = SLEN[i];
        let other = [b, a][group];
        if [a, b][group] == width && other >= need && other < minimum {
            best = Some(i);
            minimum = other;
        }
        i += 1;
    }
    best
}

const SHORTER: [[[Option<usize>; 5]; 4]; 2] = {
    let mut choices = [[[None; 5]; 4]; 2];
    let mut width = 0;
    while width < 4 {
        let mut need = 0;
        while need < 5 {
            choices[0][width][need] = shorter(0, width, need);
            choices[1][width][need] = shorter(1, width, need);
            need += 1;
        }
        width += 1;
    }
    choices
};

struct Polish<'a> {
    frame: &'a Frame,
    out: &'a mut QuantizedFrame,
    available: usize,
    future: &'a [f32],
    profile: Profile,
    lp: f32,
    layouts: &'a mut huffman::Layouts,
    ordered: bool,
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

    // On a nonincreasing curve the first affordable byte count is at
    // or below the remaining reservoir exactly when its cost passes
    // the same strict threshold. Preserve the partition search for
    // irregular curves and unordered comparisons.
    fn screen(&self, current: f32, delta: f32, ordered: bool) -> impl Fn(usize) -> bool + '_ {
        let target = current - delta - 1e-6;
        let first =
            (!ordered || target.is_nan()).then(|| self.future.partition_point(|&v| v >= target));
        move |bits| {
            let total = self.part2 + bits;
            if total > 4095 || self.other + total > self.available {
                return false;
            }
            let left = ((self.available - self.other - total) / 8).min(self.future.len() - 1);
            match first {
                Some(minimum) => left >= minimum,
                None => self.future[left] < target,
            }
        }
    }

    #[cfg(test)]
    // Original limit search used as a differential oracle.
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
    ) -> bool {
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
        let fits = budget.screen(cur, delta, self.ordered);
        if !fits(0) {
            return false;
        }
        let magnitudes = lines.map(i16::unsigned_abs);
        let next_layout = huffman::layout(
            &magnitudes,
            Block::Long,
            self.frame.config.band_edges(Block::Long),
        );
        let huff = next_layout.bits;
        if !fits(huff) || budget.part2 + huff > budget.stereo_limit {
            return false;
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
            return true;
        }
        false
    }

    fn pull(&mut self, i: usize) {
        let mut big = self.layouts[i].ends[2];
        if big == 0 {
            return;
        }
        let edges = self.frame.config.band_edges(Block::Long);
        let last = edges.partition_point(|&v| v < big) - 1;
        let mut rejected = 0;
        // Extend the same trial after a rejection. After acceptance
        // next is the new spectrum and the region split can change.
        let mut next = self.out.units[i].lines;
        let mut affected = [0; 22];
        let mut first = affected.len();
        for start in (last.saturating_sub(5)..=last).rev() {
            if edges[start] >= big {
                break;
            }
            let mut count = rejected;
            let end = if rejected != 0 {
                start + 1
            } else {
                edges.partition_point(|&v| v < big)
            };
            // Prepend indices so attempt still adds changes in band order.
            for b in (start..end).rev() {
                let t = &self.frame.units[i].bands[b];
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
                    first -= 1;
                    affected[first] = b;
                }
            }
            if !(1..=10).contains(&count) {
                break;
            }
            // Each trial extends the preceding suffix by one band.
            // After a rejection the spectrum and budget are unchanged.
            // An equal count means the extra band added no edits.
            if count == rejected {
                continue;
            }
            if self.attempt(i, &next, None, &affected[first..]) {
                first = affected.len();
                big = self.layouts[i].ends[2];
                rejected = 0;
            } else {
                rejected = count;
            }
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
                let step = factors(s).0;
                let [old, next] = if let Some(old) = cached {
                    [old, State::with_step(t, &self.profile, q, step)]
                } else {
                    let states = State::neighbors(
                        t,
                        &self.profile,
                        (&u.lines[t.range()], factors(prev).0),
                        (q, step),
                    );
                    cached = Some(states[0]);
                    states
                };
                let dd = next.d - old.d;
                let delta = dd + self.lp * (next.penalty - old.penalty);
                let fits = budget.screen(cur, delta, self.ordered);
                let estimate = |value: i32| {
                    t.step((t.zero - value).max(0) as usize)
                        .map(|row| usize::from(row[0].bits))
                };
                // Keep the original three-bit margin. Only the exact
                // Huffman count must also fit the stereo limit.
                let minimum = match (estimate(prev), estimate(s)) {
                    (Some(a), Some(b)) => (b + u.bits).saturating_sub(budget.part2 + a + 3),
                    _ => 0,
                };
                if !fits(minimum) {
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
                    && (!fits(bits)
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
                    if !fits(
                        layout
                            .fixed_bits(&magnitudes, t.range())
                            .saturating_sub(margin),
                    ) {
                        continue;
                    }
                }
                let next_layout = huffman::layout(
                    &magnitudes,
                    Block::Long,
                    self.frame.config.band_edges(Block::Long),
                );
                let bits = budget.part2 + next_layout.bits;
                if !fits(next_layout.bits) || bits > budget.stereo_limit {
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
            let need = (u8::BITS - max.leading_zeros()) as usize;
            let Some(new) = SHORTER[group][width - 1][need] else {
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

fn ordered_curve(future: &[f32]) -> bool {
    future
        .windows(2)
        .fold(true, |ordered, pair| ordered & (pair[0] >= pair[1]))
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
        // Check the curve once per frame. A full reduction lets LLVM
        // compare independent groups of neighboring costs in parallel.
        ordered: ordered_curve(future),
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
    use crate::{
        Channels, Config,
        quantize::{Band, Calibration, Unit},
        reservoir::Reservoir,
    };

    fn pull_trial(setup: impl FnOnce(&mut [Band], &mut [i16; 576], &[usize])) -> [i16; 576] {
        trial(setup, |pass| {
            assert_eq!(pass.out.units[0].global_gain, 210);
            pass.pull(0);
        })
    }

    fn trial(
        setup: impl FnOnce(&mut [Band], &mut [i16; 576], &[usize]),
        run: impl FnOnce(&mut Polish<'_>),
    ) -> [i16; 576] {
        let config = Config::new(44100, Channels::Mono, 96).unwrap();
        let edges = config.band_edges(Block::Long);
        let mut bands = edges
            .windows(2)
            .map(|w| Band {
                spectrum: vec![0.; w[1] - w[0]],
                mask: 1.,
                weight: 1.,
                hole_cost: 0.,
                envelope: 0.,
            })
            .collect::<Vec<_>>();
        let mut lines = [0; 576];
        setup(&mut bands, &mut lines, edges);
        let input = [
            Unit {
                block: Block::Long,
                bands,
            },
            Unit {
                block: Block::Long,
                bands: Vec::new(),
            },
        ];
        let frame = Frame::analyze(
            config,
            0,
            Reservoir::new(config).frame(),
            Calibration::default(),
            &input,
        )
        .unwrap();
        let mut out = frame.quantize_at(90.).unwrap();
        let u = &mut out.units[0];
        u.lines = lines;
        let mut layouts = huffman::Layouts::default();
        layouts[0] = huffman::layout(&u.lines.map(i16::unsigned_abs), Block::Long, edges);
        u.bits = layouts[0].bits;
        out.bits = u.bits;
        run(&mut Polish {
            frame: &frame,
            out: &mut out,
            available: 4096,
            future: &[0.],
            profile: Profile::new(config),
            lp: 0.,
            layouts: &mut layouts,
            ordered: true,
        });
        out.units[0].lines
    }

    #[test]
    fn second_neighbor_uses_the_original_scale_and_the_latest_score() {
        // Both neighbors beat a silent band. The lower scale reconstructs
        // approximately 1.414, the upper one 1.782. Only the second input
        // should replace the lower neighbor after it has been accepted.
        for (x, scale, line) in [(1.42, 0, 1), (1.78, 2, 2)] {
            trial(
                |bands, _, _| bands[0].spectrum[0] = x,
                |pass| {
                    let u = &mut pass.out.units[0];
                    u.global_gain = 212;
                    u.scalefac_scale = false;
                    u.scalefac_compress = 9;
                    u.scalefactors.fill(0);
                    u.scalefactors[0] = 1;
                    u.bits = scale_bits(false, 9);
                    pass.out.bits = u.bits;
                    pass.scales(0);
                    let u = &pass.out.units[0];
                    assert_eq!((u.scalefactors[0], u.lines[0]), (scale, line));
                    assert_eq!(u.bits, scale_bits(false, 9) + pass.layouts[0].bits);
                },
            );
        }
    }

    #[test]
    fn pull_retries_after_a_gap_and_resets_after_acceptance() {
        let edges = Config::new(44100, Channels::Mono, 96)
            .unwrap()
            .band_edges(Block::Long);
        let lines = pull_trial(|bands, lines, edges| {
            // At step 1, reducing the last 2 to 1 hurts. Band 7 adds
            // nothing, then band 6 makes the joint edit worthwhile.
            // Band 5 must still get its own one-line trial after that win.
            for (b, x) in [(5, 1.), (6, 1.), (8, 2.)] {
                bands[b].spectrum[0] = x;
                lines[edges[b]] = 2;
            }
        });
        for b in [5, 6, 8] {
            assert_eq!(lines[edges[b]], 1);
        }
    }

    #[test]
    fn pull_counts_rejected_lines_toward_the_ten_edit_limit() {
        for edits in [10, 11] {
            let lines = pull_trial(|bands, lines, edges| {
                // Both upper bands tie the unchanged spectrum. Only adding
                // band 8 improves distortion, if the full suffix still fits.
                bands[9].weight = 0.;
                bands[10].weight = 0.;
                let start = edges[10] - 4;
                lines[start..start + edits - 1].fill(-2);
                bands[8].spectrum[0] = 1.;
                lines[edges[8]] = 2;
            });
            let expected = if edits == 10 { 1 } else { 2 };
            assert_eq!(lines.iter().filter(|&&q| q == expected).count(), 1);
            assert_eq!(lines.iter().filter(|&&q| q == -expected).count(), edits - 1);
        }
    }

    #[test]
    fn shorter_codes_match_exhaustive_search() {
        for (group, widths) in SHORTER.iter().enumerate() {
            for (width, choices) in widths.iter().enumerate() {
                for max in 0u8..=15 {
                    let expected = (0..SLEN.len())
                        .filter(|&j| {
                            let (x, y) = SLEN[j];
                            [x, y][group] == width && max < 1 << [y, x][group]
                        })
                        .min_by_key(|&j| scale_bits(false, j));
                    let need = (u8::BITS - max.leading_zeros()) as usize;
                    assert_eq!(choices[need], expected, "{group} {width} {max}");
                }
            }
        }
    }

    #[test]
    fn screening_matches_limit_search_at_every_bit_boundary() {
        let descending: Vec<_> = (0..512).rev().map(|n| (n / 3) as f32 - 60.).collect();
        for (future, ordered) in [
            (&descending[..], true),
            (&[0.][..], true),
            (&[5., 4., 4., 4., 2.][..], true),
            (&[5., 4., 5., 2.][..], false),
        ] {
            assert_eq!(ordered_curve(future), ordered);
            for (available, other, part2) in
                [(80, 40, 40), (104, 51, 10), (4096, 1, 0), (8192, 0, 40)]
            {
                let budget = Budget {
                    future,
                    available,
                    other,
                    part2,
                    stereo_limit: 3800,
                };
                for delta in [-200., -1.5, 0., 1., 4., 60., 200., f32::NAN] {
                    let current = 4.0_f32 + 1e-6;
                    for price in [current.next_down(), current, current.next_up()] {
                        let limit = budget.limit(price, delta);
                        let fits = budget.screen(price, delta, ordered);
                        for bits in 0..=4100 {
                            assert_eq!(fits(bits), limit.is_some_and(|max| bits <= max));
                        }
                    }
                }
            }
        }
    }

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
        let fits = budget.screen(current, -1.5, true);
        assert!(fits(3780 + 8 - 40));
        assert!(!fits(3780 + 9 - 40));
        assert_eq!(budget.limit(current, 0.), Some(3780 - 8 - 40));
        assert_eq!(budget.limit(current, 1.), None);
    }
}
