// SPDX-License-Identifier: LGPL-2.0-or-later
use super::*;

fn scalar(x: &[u16]) -> Choice {
    let max = x.iter().copied().max().unwrap_or(0);
    let (width, tables, mut ids): (usize, &[&[u8]], [usize; 3]) = match max {
        0 => return Choice::default(),
        1 => (2, &[T1], [1, 0, 0]),
        2 => (3, &[T2, T3], [2, 3, 0]),
        3 => (4, &[T5, T6], [5, 6, 0]),
        4..=5 => (6, &[T7, T8, T9], [7, 8, 9]),
        6..=7 => (8, &[T10, T11, T12], [10, 11, 12]),
        // Cost table 14 is book 16 with a one-bit escape for 15.
        8..=15 => (16, &[T13, T14, T15], [13, 16, 15]),
        _ => (16, &[T16, T24], [16, 24, 0]),
    };
    let mut costs = [0; 3];
    let mut escapes = 0;
    for &[a, b] in x.as_chunks::<2>().0 {
        let idx = usize::from(a.min(15)) * width + usize::from(b.min(15));
        escapes += usize::from(a >= 15) + usize::from(b >= 15);
        for (sum, table) in costs.iter_mut().zip(tables) {
            *sum += usize::from(table[idx]);
        }
    }
    if max > 15 {
        let need = (max - 15).ilog2() as usize + 1;
        for i in 0..2 {
            while LINBITS[ids[i] - 16] < need {
                ids[i] += 1;
            }
            costs[i] += escapes * LINBITS[ids[i] - 16];
        }
    }
    let i = (0..tables.len()).min_by_key(|&i| costs[i]).unwrap();
    Choice {
        bits: costs[i],
        table: ids[i],
    }
}

#[test]
fn packed_costs_match_scalar_books() {
    fn candidate_bits<const ESCAPE: bool>(max: u16, values: &[u16]) -> usize {
        let mut costs = PairCosts::<ESCAPE>::new(max);
        for &[a, b] in values.as_chunks::<2>().0 {
            costs.add(a.into(), b.into());
        }
        costs.bits().into()
    }

    let mut seed = 7u32;
    for max in [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 14, 15, 16, 17, 18, 19, 22, 23, 30, 31, 46, 47, 78, 79, 142,
        143, 270, 271, 526, 527, 1038, 1039, 2062, 2063, 8206,
    ] {
        for len in (0..=576).step_by(2) {
            let mut x = [max; 576];
            for v in x.iter_mut().take(len).skip(1) {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                *v = match seed & 3 {
                    0 => 0,
                    1 => max.min(15),
                    _ => (seed >> 16) as u16 % (max + 1),
                };
            }
            let slice = &x[..len];
            let (a, b) = (select(slice), scalar(slice));
            assert_eq!((a.bits, a.table), (b.bits, b.table), "max {max}, len {len}");
            if max >= 3 && len != 0 {
                let bits = if max > 15 {
                    candidate_bits::<true>(max, slice)
                } else {
                    candidate_bits::<false>(max, slice)
                };
                assert_eq!(bits, b.bits, "max {max}, len {len}");
            }
        }
    }
}

#[test]
fn trailing_zero_quads_can_be_omitted_only_at_the_end() {
    let q = [1, 0, 0, 0, 0, 0, 0, 0];
    assert_eq!(band(&q, 1, true), band(&q[..4], 1, false));
    assert!(band(&q, 1, true) < band(&q, 1, false));
    assert_eq!(band(&[0; 6], 0, false), 0);
}

#[test]
fn escape_tables_charge_linbits_for_both_values() {
    let base = usize::from(T16[255].min(T24[255]));
    assert_eq!(pairs(&[8190, 15]), base + 26);
    assert!(pairs(&[16, 15]) < pairs(&[8190, 15]));
}

// Slow oracle for long blocks. Charge each slice independently, including
// the shortened last region, without assuming monotone costs.
fn scalar_layout(x: &[u16; 576], bands: &[usize]) -> Layout {
    let end = x
        .as_chunks::<2>()
        .0
        .iter()
        .rposition(|p| *p != [0, 0])
        .map_or(0, |i| 2 * i + 2);
    let quads = x[..end]
        .rchunks_exact(4)
        .take_while(|q| q.iter().all(|&v| v < 2))
        .count();
    let big = end - 4 * quads;
    let suffix = |start, big, end| Suffix {
        last: scalar(&x[start..big]),
        tail: count1(&x[big..end]),
        big,
        end,
    };
    if big == 0 {
        return suffix(0, 0, end).layout(Choice::default(), Choice::default(), [0, 0], [0, 0]);
    }
    let n = bands.partition_point(|&v| v < big);
    let (a, b) = DIV[n];
    let mut i = a + 1;
    while i > 1 && bands[i] > big {
        i -= 1;
    }
    let mut j = i + b + 1;
    while j > i + 1 && bands[j] > big {
        j -= 1;
    }
    let (p, q) = (bands[i].min(big), bands[j].min(big));
    let mut best = suffix(q, big, end).layout(
        scalar(&x[..p]),
        scalar(&x[p..q]),
        [p, q],
        [i - 1, j - i - 1],
    );
    let mut tails = [Suffix::default(); 23];
    for k in 2..n {
        let start = bands[k];
        let mut s = suffix(start, big, end);
        if end < 576 && start < big - 2 && x[big - 2..big].iter().all(|&v| v <= 1) {
            let other = suffix(start, big - 2, end + 2);
            if other.bits() < s.bits() {
                s = other;
            }
        }
        tails[k] = s;
    }
    for i in 1..n.saturating_sub(1).min(17) {
        let prefix = scalar(&x[..bands[i]]);
        let last = (i + 8).min(n - 1);
        for j in i + 1..=last {
            let middle = scalar(&x[bands[i]..bands[j]]);
            let candidate =
                tails[j].layout(prefix, middle, [bands[i], bands[j]], [i - 1, j - i - 1]);
            if candidate.bits < best.bits {
                best = candidate;
            }
        }
    }
    best
}

#[test]
fn incremental_regions_match_scalar_search_and_band_edits() {
    let mut seed = 41_u32;
    let mut random = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 16) as u16
    };
    for hz in [44100, 48000] {
        let bands = crate::Config::new(hz, crate::Channels::Stereo, 96)
            .unwrap()
            .band_edges(Block::Long);
        let mut shifted = 0;
        for end in (0..=576).step_by(2) {
            for alternate in [false, true] {
                let mut x = [0; 576];
                for w in bands.windows(2) {
                    let caps = [0, 0, 1, 2, 3, 5, 7, 15, 16, 31, 143, 8206];
                    let cap = caps[random() as usize % caps.len()];
                    for v in &mut x[w[0]..w[1]] {
                        *v = random() % (cap + 1);
                    }
                }
                x[end..].fill(0);
                if end >= 2 {
                    x[end - 1] = 2;
                }
                if alternate && end >= 4 {
                    let tail = 2 + 4 * (random() as usize % (end / 4).min(8));
                    x[end - tail - 1] = 16;
                    for v in &mut x[end - tail..end] {
                        *v = random() & 1;
                    }
                    x[end - 1] = 1;
                }
                let actual = layout(&x, Block::Long, bands);
                assert_eq!(actual, scalar_layout(&x, bands), "{hz} {end} {alternate}");
                shifted += usize::from(actual.count1_end > end);
                let [a, b, c] = actual.ends;
                for w in bands.windows(2).take_while(|w| w[1] <= c) {
                    let mut edited = x;
                    edited[w[0]..w[1]].fill(if random() & 1 == 0 { 0 } else { 8206 });
                    let expected = scalar(&edited[..a]).bits
                        + scalar(&edited[a..b]).bits
                        + scalar(&edited[b..c]).bits
                        + count1(&edited[c..actual.count1_end]).bits;
                    assert_eq!(actual.fixed_bits(&edited, w[0]..w[1]), expected);
                }
            }
        }
        assert!(shifted > 0);
    }
}

#[test]
fn equal_cost_splits_keep_initial_regions() {
    // Every pair is identical, so all splits have the same total length.
    let bands = crate::Config::new(44100, crate::Channels::Stereo, 96)
        .unwrap()
        .band_edges(Block::Long);
    let result = layout(&[2; 576], Block::Long, bands);
    assert_eq!(result.regions, [6, 7]);
    assert_eq!(result.ends, [bands[7], bands[15], 576]);
    assert_eq!(result.bits, scalar(&[2; 576]).bits);
}

#[test]
fn full_granule_prefix_rows_keep_each_book_independent() {
    // Repeating the same index stresses each lane's capacity and
    // includes double escapes and the book 14 cost alias.
    for index in 0..256 {
        let x =
            std::array::from_fn::<_, 576, _>(|i| if i % 2 == 0 { index >> 4 } else { index & 15 });
        let costs = RegionCosts::new(&x, &[0, 576]);
        for class in [3, 2, 1, 7, 6, 5, 4] {
            let expected = BOOKS[class][index as usize] * 288;
            assert_eq!(costs.sum(0, 1, class), expected);
        }
    }
}

#[test]
fn region_minima_match_scalar_at_every_mpeg_magnitude() {
    // Merging two regions must select the rule of the higher maximum.
    let mut previous = RegionRule::default();
    for max in 0..=8206 {
        let rule = RegionRule::new(max);
        assert!(rule >= previous);
        previous = rule;
        let x = [max, 0, max.min(1), max.min(15), max, max];
        let costs = RegionCosts::new(&x, &[0, 2, 6]);
        let expected = scalar(&x);
        assert_eq!(costs.bits(0, 2, rule), expected.bits);
        assert_eq!(costs.region(0, 2, rule), expected);
    }
    // Both lanes escape on every pair. No extension cost may spill
    // into the neighboring book or compete with the third lane.
    for max in [16, 30, 270, 8206] {
        let x = [max; 576];
        let costs = RegionCosts::new(&x, &[0, 576]);
        let expected = scalar(&x);
        assert_eq!(costs.bits(0, 1, costs.rules[0]), expected.bits);
        assert_eq!(costs.region(0, 1, costs.rules[0]), expected);
    }
}

#[test]
fn sparse_high_pairs_skip_zero_bands_and_keep_quad_alignment() {
    for hz in [44100, 48000] {
        let bands = crate::Config::new(hz, crate::Channels::Stereo, 80)
            .unwrap()
            .band_edges(Block::Long);
        // Include the six trailing lines after a multiple of eight in the
        // 54-line bands at both sample rates.
        for high in [301, 302, 323, 324, 329, 335, 336, 341, 405, 512, 573, 575] {
            let mut x = [0; 576];
            x[high] = 1;
            let split = high & !1;
            let actual = layout(&x, Block::Long, bands);
            let end = split + 2;
            if end == 576 {
                assert_eq!(actual, scalar_layout(&x, bands));
            } else {
                assert_eq!(actual.ends[2], split);
                assert_eq!(actual.count1_end, end + 2);
                assert_eq!(actual.region_bits, [0; 3]);
                assert_eq!(actual.bits, count1(&x[split..end + 2]).bits);
                assert!(actual.bits < scalar_layout(&x, bands).bits);
            }
            assert!(layout(&x, Block::Short, bands).ends[2] <= 2);
            x[0] = 4;
            x[high - 4] = 1;
            let used = layout(&x, Block::Long, bands);
            assert!(used.bits <= scalar_layout(&x, bands).bits);
            assert!((used.count1_end - used.ends[2]).is_multiple_of(4));
        }
    }
}

#[test]
fn shifting_the_last_pair_can_make_an_earlier_split_cheaper() {
    // Synthetic regression for FLAME #5. The old cutoff at band 8
    // discarded the 101-bit split at band 7 and kept a 102-bit layout.
    let bands = crate::Config::new(48000, crate::Channels::Mono, 80)
        .unwrap()
        .band_edges(Block::Long);
    let mut x = [0; 576];
    for i in [12, 20, 31, 32] {
        x[i] = 1;
    }
    x[34] = 2;
    for group in x[38..110].as_chunks_mut::<8>().0 {
        group[0] = 1;
        group[6] = 1;
    }
    let result = layout(&x, Block::Long, bands);
    assert_eq!(result.bits, 101);
    assert_eq!(result.ends, [12, 30, 36]);
    assert_eq!(result.count1_end, 112);
    assert_eq!(result, scalar_layout(&x, bands));
}
