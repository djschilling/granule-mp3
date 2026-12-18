// SPDX-License-Identifier: LGPL-2.0-or-later
use crate::{
    Channels::{Mono, Stereo},
    Config,
    planner::{Curve, MAX_LOOKAHEAD, PlanError, Point},
    reservoir::{Constraint, Reservoir, Settlement},
};

fn stereo() -> Reservoir {
    Reservoir::new(Config::new(48000, Stereo, 96).unwrap())
}

fn curve(points: &[(u16, f32)]) -> Curve {
    let points: Vec<_> = points
        .iter()
        .map(|&(bits, distortion)| Point { bits, distortion })
        .collect();
    Curve::new(&points).unwrap()
}

#[test]
fn padding_is_exact_and_failed_commits_do_not_advance_it() {
    let mut res = Reservoir::new(Config::new(44100, Stereo, 96).unwrap());
    assert!(!res.frame().padded);
    assert_eq!(res.frame().main_bits, 2216);
    for _ in 0..100 {
        let mut pads = 0;
        for _ in 0..49 {
            let frame = res.frame();
            assert!(res.commit(frame.available_bits + 1, false).is_err());
            assert_eq!(res.frame(), frame);
            pads += usize::from(frame.padded);
            res.commit(frame.main_bits, false).unwrap();
        }
        assert_eq!(pads, 23);
    }
}

#[test]
fn byte_alignment_spill_borrow_and_reset() {
    let mut res = stereo();
    assert_eq!(res.frame().main_bits, 2016);
    assert_eq!(
        res.commit(1, false).unwrap(),
        Settlement {
            main_data_begin: 0,
            drain_pre_bits: 0,
            drain_post_bits: 7,
            remaining_bytes: 251,
        }
    );
    res.commit(0, false).unwrap();
    // The next empty frame exceeds the nine-bit limit by 244 bytes.
    assert_eq!(
        res.commit(0, false).unwrap(),
        Settlement {
            main_data_begin: 259,
            drain_pre_bits: 244 * 8,
            drain_post_bits: 0,
            remaining_bytes: 511,
        }
    );
    assert_eq!(res.frame().available_bits, 2016 + 4088);
    assert_eq!(res.commit(2016 + 80, false).unwrap().remaining_bytes, 501);
    let reset = res.commit(2000, true).unwrap();
    assert_eq!(reset.main_data_begin, 0);
    assert_eq!(reset.drain_pre_bits, 501 * 8);
    assert_eq!(reset.drain_post_bits, 16);
    assert_eq!(res.saved_bytes(), 0);
}

#[test]
fn disabled_and_strict_reservoirs_limit_borrowing() {
    let config = Config::new(44100, Stereo, 256).unwrap();
    let mut strict = Reservoir::with_constraint(config, Constraint::Strict);
    let saved = strict.commit(0, false).unwrap().remaining_bytes;
    assert_eq!(saved, 1044 - 835);
    let padded = strict.frame();
    assert_eq!(padded.capacity_bytes, saved - 1);
    // The byte unavailable for borrowing survives in the reservoir.
    let paid = strict.commit(padded.available_bits, false).unwrap();
    assert_eq!(paid.remaining_bytes, 1);
    assert_eq!(paid.drain_pre_bits, 0);

    let mut off = Reservoir::with_constraint(config, Constraint::Disabled);
    let main = off.frame().main_bits;
    assert_eq!(off.commit(13, false).unwrap().drain_post_bits, main - 13);
    assert_eq!(off.saved_bytes(), 0);
}

#[test]
fn anticipation_saves_bits_for_expensive_audio_unless_a_segment_ends() {
    let mut res = stereo();
    let window = [
        curve(&[(2016, 1.0), (1888, 9.0)]),
        curve(&[(2144, 1.0), (2016, 100.0)]),
    ];
    assert_eq!(
        res.plan(&window[..1], -20.0, None).unwrap().target_bits,
        2016
    );
    assert_eq!(res.plan(&window, -20.0, Some(0)).unwrap().target_bits, 2016);
    let plan = res.plan(&window, -20.0, None).unwrap();
    assert_eq!(plan.target_bits, 1888);
    assert_eq!(plan.future_costs[0], 100.0);
    assert_eq!(plan.future_costs[8], 10.0);
    assert_eq!(plan.future_costs[16], 1.0);
    // The quantizer can miss the planned target. Only actual bits are charged.
    res.commit(1891, false).unwrap();
    assert_eq!(res.saved_bytes(), 15);
}

#[test]
fn unaffordable_curves_and_ties() {
    let res = stereo();
    let hard = curve(&[(2048, 32.0)]);
    let plan = res.plan(&[hard.clone(), hard], 0.0, None).unwrap();
    assert_eq!(plan.target_bits, 2016);
    assert_eq!(plan.future_costs[0], 34.0);
    assert_eq!(plan.future_costs[4], 32.0);
    // At lambda=1 all three points tie. FLAME keeps the first.
    let tie = curve(&[(2016, 0.0), (2000, 16.0)]);
    assert_eq!(res.plan(&[tie], 0.0, None).unwrap().target_bits, 2016);
}

#[test]
fn rejects_malformed_planner_inputs() {
    let res = stereo();
    assert!(Curve::new(&[]).is_err());
    for d in [f32::NAN, f32::INFINITY, -1.0] {
        assert!(
            Curve::new(&[Point {
                bits: 1,
                distortion: d
            }])
            .is_err()
        );
    }
    assert!(
        Curve::new(
            &[Point {
                bits: 1,
                distortion: 0.0
            }; 2]
        )
        .is_err()
    );
    assert_eq!(
        res.plan(&[], 0.0, None).unwrap_err(),
        PlanError::InvalidWindow
    );
    let window = vec![curve(&[(0, 0.0)]); MAX_LOOKAHEAD + 2];
    assert_eq!(
        res.plan(&window, 0.0, None).unwrap_err(),
        PlanError::InvalidWindow
    );
    assert_eq!(
        res.plan(&window[..1], f64::NAN, None).unwrap_err(),
        PlanError::InvalidPrice
    );
    assert!(res.plan(&window[1..], 0.0, None).is_ok());
}

#[test]
fn replay_original_c_streams_using_only_mp3_side_information() {
    for (hz, channels, rate, mut data) in [
        (
            44100,
            Stereo,
            96,
            &include_bytes!("../fixtures/stereo-44100-96.mp3")[..],
        ),
        (
            48000,
            Mono,
            64,
            &include_bytes!("../fixtures/mono-48000-64.mp3")[..],
        ),
    ] {
        let config = Config::new(hz, channels, rate).unwrap();
        let mut res = Reservoir::new(config);
        while !data.is_empty() {
            let frame = res.frame();
            assert_eq!(frame.padded, data[2] & 2 != 0);
            let side = &data[4..];
            let back = usize::from(u16::from_be_bytes([side[0], side[1]]) >> 7);
            // 9-bit pointer, private flags, then four scfsi flags per channel.
            // Each MPEG-1 granule/channel has 59 bits starting with part2_3_length.
            let first = if channels == Mono { 18 } else { 20 };
            let mut used = 0;
            for unit in 0..2 * channels.count() {
                let start = first + unit * 59;
                let length = (start..start + 12).fold(0, |acc, i| {
                    (acc << 1) | usize::from(side[i / 8] >> (7 - i % 8) & 1)
                });
                used += length;
            }
            assert_eq!(res.commit(used, false).unwrap().main_data_begin, back);
            data = &data[config.frame_bytes() + usize::from(frame.padded)..];
        }
    }
}
