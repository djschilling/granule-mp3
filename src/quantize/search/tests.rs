// SPDX-License-Identifier: LGPL-2.0-or-later
use super::*;
use crate::{
    Channels, Config,
    quantize::{
        Band,
        band::{Position, Profile},
    },
};

// Compare each lane with a direct scan, including gains beyond both
// ends of the candidate table, pre-emphasis and the unscaled final band.
fn check_minima<const N: usize, const L: usize>(pre: Option<usize>) {
    let mut scratch = [[f32::NAN; WIDTH]; 2];
    // Reuse scratch across changing table lengths. An unwritten suffix
    // from a previous level must never enter a later minimum.
    for active in (2..=MAX_STEPS).rev() {
        let row = Row {
            zero: 190,
            active,
            costs: std::array::from_fn(|i| if i == 0 { 20.0 } else { (i * 13 % 19) as f32 }),
            optimum: Some(189),
            ..Row::EMPTY
        };
        for top in [0, 129, 169, 189, 190, 191, 211, 255] {
            let mut sums = [[[0.5; N]; L]; 2];
            if let Some(offset) = pre {
                let mut regular = [[[0.; N]; L]; 2];
                row.accumulate(top, &mut scratch, &mut regular, Some((&mut sums, offset)));
            } else {
                row.accumulate(top, &mut scratch, &mut sums, None);
            }
            for (scale, levels) in sums.iter().enumerate() {
                let stride = 2 << scale;
                for (level, values) in levels.iter().enumerate() {
                    for (lane, &got) in values.iter().enumerate() {
                        let expected = (0..1 << level)
                            .map(|sf| {
                                let step = top - (lane + stride * (sf + pre.unwrap_or(0))) as i32;
                                row.costs[row.index(step)]
                            })
                            .fold(f32::INFINITY, f32::min);
                        assert_eq!(got, 0.5 + expected);
                    }
                }
            }
        }
    }
}

#[test]
fn gain_lanes_match_exhaustive_scalefactors() {
    fn check<const N: usize>() {
        check_minima::<N, 1>(None);
        check_minima::<N, 4>(None);
        check_minima::<N, 5>(None);
    }
    check::<LONG_LANES>();
    check::<SHORT_LANES>();
    for offset in 0..=3 {
        check_minima::<LONG_LANES, 4>(Some(offset));
    }
}

#[test]
fn last_scalefactor_can_win_at_every_level() {
    // For gain 190, every extra scalefactor reaches a cheaper step.
    // At width four and scale one the last choice is 60 steps away.
    let row = Row {
        zero: 190,
        active: MAX_STEPS,
        costs: std::array::from_fn(|i| (MAX_STEPS - i) as f32),
        optimum: Some(190 - (MAX_STEPS - 1) as i32),
        ..Row::EMPTY
    };
    let mut scratch = [[f32::NAN; WIDTH]; 2];
    let mut sums = [[[0.; LONG_LANES]; 5]; 2];
    row.accumulate(190, &mut scratch, &mut sums, None);
    for (scale, levels) in sums.iter().enumerate() {
        for (width, lanes) in levels.iter().enumerate() {
            let last = ((1 << width) - 1) * (2 << scale);
            assert_eq!(lanes[0], row.costs[last]);
        }
    }
}

#[test]
fn equal_candidate_prices_keep_the_silent_step() {
    let p = Profile::new(Config::new(44100, Channels::Stereo, 64).unwrap());
    let pos = Position {
        start: 418,
        band: 21,
        short: false,
        last: true,
        seed: 17,
    };
    let band = Band {
        spectrum: (0..158).map(|i| i as f32 - 40.).collect(),
        mask: 1e-6,
        weight: 0.,
        hole_cost: 0.,
        envelope: 0.5,
    };
    let mut table = Table::new(&band, pos, &p).unwrap();
    table.extend(0., &p);
    assert!(table.active > 1);
    let mut row = Row::EMPTY;
    row.price(&table, 0.);
    assert!(row.costs[..row.active].iter().all(|&cost| cost == 0.));
    assert_eq!(row.optimum, None);
    assert!(std::ptr::eq(table.best(0.), &table.candidates()[0]));
}

#[test]
fn reused_row_matches_independent_step_prices() {
    let p = Profile::new(Config::new(44100, Channels::Stereo, 64).unwrap());
    let pos = Position {
        start: 418,
        band: 21,
        short: false,
        last: true,
        seed: 17,
    };
    let mut row = Row::EMPTY;
    let mut variants = false;
    let mut dense = false;
    // Alternate capped and uncapped bands on the same row. The empty
    // band must also reset the suffix after a long, multi-option table.
    for (amp, hole_cost) in [
        (1., 3.),
        (0., 3.),
        (0.001, 3.),
        (12., 3.),
        (12., 0.),
        (1., 3.),
    ] {
        let b = Band {
            spectrum: (0..158).map(|i| amp * (i as f32 - 40.)).collect(),
            mask: 1e-6,
            weight: 1.,
            hole_cost,
            envelope: 0.5,
        };
        let mut table = Table::new(&b, pos, &p).unwrap();
        for floor in [1e4, 1e-12] {
            table.extend(floor, &p);
            for lambda in [
                0.,
                0.001,
                1e10,
                p.cap.next_down(),
                p.cap,
                p.cap.next_up(),
                0.01,
            ] {
                row.price(&table, lambda);
                assert_eq!(row.option(0, table.candidates().len()), 0);
                if table.active == 1 {
                    assert_eq!(row.suffix, 1);
                }
                dense |= row.suffix < row.active;
                for k in row.suffix..row.active {
                    let step = table.step(k).unwrap();
                    assert_eq!(step.len(), 1);
                    assert!(std::ptr::eq(
                        &step[0],
                        &table.candidates()[row.option(k, table.candidates().len())]
                    ));
                }
                let mut best = table.cost(&table.step(0).unwrap()[0], lambda);
                let mut optimum = None;
                let none = best;
                for k in 0..table.active {
                    let step = table.step(k).unwrap();
                    variants |= step.len() > 1;
                    let winner = step
                        .iter()
                        .min_by(|a, b| table.cost(a, lambda).total_cmp(&table.cost(b, lambda)))
                        .unwrap();
                    let cost = table.cost(winner, lambda);
                    assert_eq!(row.costs[k].to_bits(), none.min(cost).to_bits());
                    if k == 0 || cost < none {
                        assert!(std::ptr::eq(
                            winner,
                            &table.candidates()[row.option(k, table.candidates().len())]
                        ));
                    }
                    if cost.total_cmp(&best).is_lt() {
                        optimum = Some(table.zero - k as i32);
                        best = cost;
                    }
                }
                assert_eq!(row.optimum, optimum);
            }
        }
    }
    assert!(variants);
    assert!(dense);
}

// No shared minima or gain lanes. Visit every legal choice in bitstream
// search order and evaluate each band's scalefactors independently.
fn exhaustive(rows: &[Row], short: bool, lambda: f32) -> Choice {
    let mut best = Choice {
        gain: 210,
        ..Choice::default()
    };
    let Some(center) = rows.iter().filter_map(|row| row.optimum).max() else {
        return best;
    };
    let (split, nsf, windows) = if short { (18, 36, 3) } else { (11, 21, 1) };
    let mut best_cost = f32::INFINITY;
    for scale in 0..=1 {
        for pre in [false, true] {
            if short && pre {
                continue;
            }
            for gain in (center - 10).max(0)..=(center + 4).min(255 - scale) {
                for (comp, (a, b)) in SLEN.into_iter().enumerate() {
                    let mut sub = [0; 3];
                    let mut score = 0.;
                    for (w, selected) in sub.iter_mut().enumerate().take(windows) {
                        let mut min = f32::INFINITY;
                        for sbg in 0..if short { 8 } else { 1 } {
                            let mut sums = [0.; 3];
                            for i in (w..rows.len()).step_by(windows) {
                                let row = &rows[i];
                                if row.active == 1 {
                                    continue;
                                }
                                let (group, bits) = if i < split {
                                    (0, a)
                                } else if i < nsf {
                                    (1, b)
                                } else {
                                    (2, 0)
                                };
                                let base =
                                    gain - 8 * sbg - if pre { PRE[i] * (2 << scale) } else { 0 };
                                let mut value = f32::INFINITY;
                                for sf in 0..1 << bits {
                                    let k = row.index(base - sf * (2 << scale));
                                    value = value.min(row.costs[k]);
                                }
                                sums[group] += value;
                            }
                            let cost = sums[0] + sums[1] + sums[2];
                            if cost < min {
                                *selected = sbg as u8;
                                min = cost;
                            }
                        }
                        score += min;
                    }
                    score += lambda * scale_bits(short, comp) as f32;
                    if score < best_cost {
                        best_cost = score;
                        best = Choice {
                            gain,
                            scale,
                            pre,
                            sub,
                            comp,
                        };
                    }
                }
            }
        }
    }
    best
}

#[test]
fn choices_match_exhaustive_search_at_gain_limits_and_ties() {
    let mut seed = 1152u32;
    for n in [21, 22, 36, 39] {
        let short = n >= 36;
        let mut rows = vec![Row::EMPTY; n];
        for center in [-5, -4, 0, 9, 147, 198, 250, 251, 254, 255, 265, 266] {
            for (b, row) in rows.iter_mut().enumerate() {
                row.zero = center + 1 - (b as i32 * 7 % 43);
                row.active = if b % 7 == 6 { 1 } else { MAX_STEPS };
                row.costs[0] = 100.;
                for cost in &mut row.costs[1..] {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    *cost = if b % 5 == 4 {
                        100.
                    } else if center == 198 {
                        1.
                    } else {
                        ((seed >> 16) % 211) as f32 / 3.
                    };
                }
                row.optimum = (row.active > 1 && b % 5 != 4).then_some(row.zero - 1);
            }
            let lambda = if center == 198 { 0. } else { 0.123 };
            assert_eq!(
                search(&rows, short, lambda),
                exhaustive(&rows, short, lambda),
                "bands={n} center={center}"
            );
        }
    }
}
