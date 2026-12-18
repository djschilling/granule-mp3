// SPDX-License-Identifier: LGPL-2.0-or-later
use granule_mp3::{
    Channels::{Mono, Stereo},
    Config, DEFAULT_LOOKAHEAD, EncodeError, Encoder, SAMPLES_PER_FRAME as N, inspect,
};

#[test]
fn full_window_delays_output_and_flushes_only_real_frames() {
    let cfg = Config::new(48000, Mono, 160).unwrap();
    let mut enc = Encoder::new(cfg);
    let mut out = vec![];
    enc.push(&[0; 224], &mut out).unwrap();
    for i in 1..=DEFAULT_LOOKAHEAD {
        enc.push(&[0; N], &mut out).unwrap();
        assert_eq!(enc.pending_frames(), i);
        assert!(out.is_empty());
    }
    for _ in 0..3 {
        enc.push(&[0; N], &mut out).unwrap();
        assert_eq!(enc.pending_frames(), DEFAULT_LOOKAHEAD);
    }
    assert!(!out.is_empty());
    enc.finish(&mut out).unwrap();
    assert_eq!(inspect(cfg, &out).unwrap().frames, DEFAULT_LOOKAHEAD + 5);
}

#[test]
fn incomplete_pairs_and_chunking_do_not_change_pcm_output() {
    let cfg = Config::new(44100, Stereo, 96).unwrap();
    let pcm: Vec<_> = (0..N * 9 + 17)
        .flat_map(|i| {
            let v = ((i % 109) as i16 - 54) * 500;
            [v, if i % 2000 == 0 { i16::MIN } else { -v }]
        })
        .collect();
    let encode = |chunk| {
        let mut enc = Encoder::new(cfg);
        let mut out = Vec::new();
        for part in pcm.chunks(chunk) {
            assert!(matches!(
                enc.push(&[1], &mut out),
                Err(EncodeError::IncompletePair)
            ));
            enc.push(part, &mut out).unwrap();
        }
        assert!(out.is_empty());
        enc.finish(&mut out).unwrap();
        assert_eq!(inspect(cfg, &out).unwrap().frames, 11);
        out
    };
    assert_eq!(encode(2 * 173), encode(pcm.len()));
}

#[test]
fn parallel_matches_serial_across_feedback_and_flush_boundaries() {
    for (hz, channels, kbps, len) in [
        (48000, Mono, 160, 0),
        (44100, Stereo, 320, 1),
        (44100, Mono, 32, N * 49),
        (48000, Stereo, 96, N * 64 + 223),
        (44100, Stereo, 64, N * 106 + 1),
        (48000, Stereo, 320, N * 119 + 224),
        (44100, Mono, 48, N * 120 + 223),
    ] {
        let config = Config::new(hz, channels, kbps).unwrap();
        let pcm: Vec<_> = (0..len)
            .flat_map(|i| {
                let v = match i / N % 17 {
                    0..=2 => 0,
                    _ if i % 2003 == 0 => i16::MAX,
                    _ => ((i % 79) as i32 * 701 - 27100) as i16,
                };
                [v, if i / N % 7 < 2 { v } else { -v }]
                    .into_iter()
                    .take(channels.count())
            })
            .collect();
        let mut serial = Encoder::new(config);
        let mut expected = Vec::new();
        serial.push(&pcm, &mut expected).unwrap();
        serial.finish(&mut expected).unwrap();

        let mut parallel = Encoder::parallel(config).unwrap();
        let mut actual = Vec::new();
        for piece in pcm.chunks(channels.count() * 401) {
            if channels == Stereo {
                assert!(matches!(
                    parallel.push(&[1], &mut actual),
                    Err(EncodeError::IncompletePair)
                ));
            }
            parallel.push(piece, &mut actual).unwrap();
        }
        if len > 100 * N {
            assert!(!actual.is_empty());
        }
        parallel.finish(&mut actual).unwrap();
        assert!(actual == expected, "{config:?}, {len} samples");
    }
}

#[test]
fn parallel_streaming_lags_serial_by_four_frames_including_reservoir_output() {
    let config = Config::new(44100, Stereo, 96).unwrap();
    let mut serial = Encoder::new(config);
    let mut parallel = Encoder::parallel(config).unwrap();
    let mut expected = Vec::new();
    let mut actual = Vec::new();
    let mut lengths = [0; 4];
    let mut pcm = [0; 2 * N];
    let mut seed = 193u32;
    for frame in 0..127 {
        for sample in &mut pcm {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *sample = if frame % 11 < 3 {
                0
            } else {
                (seed >> 16) as i16
            };
        }
        serial.push(&pcm, &mut expected).unwrap();
        parallel.push(&pcm, &mut actual).unwrap();
        // Compare the entire prefix, even when the writer withholds bytes
        // for the reservoir or releases several frames in one call.
        let end = std::mem::replace(&mut lengths[frame % 4], expected.len());
        assert!(actual == expected[..end], "after input frame {frame}");
    }
    assert!(!actual.is_empty());
    serial.finish(&mut expected).unwrap();
    parallel.finish(&mut actual).unwrap();
    assert!(actual == expected);
}

#[test]
fn dropping_parallel_encoder_with_pending_work_joins_the_workers() {
    for frames in [0, 1, 9, 70, 71] {
        let mut encoder = Encoder::parallel(Config::new(48000, Mono, 64).unwrap()).unwrap();
        encoder.push(&vec![0; frames * N], &mut vec![]).unwrap();
        drop(encoder);
    }
}

#[test]
fn concurrent_streams_match_serial_for_bursts_and_single_samples() {
    // Cross both the 48-frame startup and a full buffer reuse cycle.
    let config = Config::new(44100, Stereo, 80).unwrap();
    let mut seed = 0x9e3779b9_u32;
    let pcm: Vec<_> = (0..113 * N + 59)
        .flat_map(|i| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let x = (seed as i32 >> 17) as i16;
            match (i / N) % 9 {
                0 => [0, 0],
                1..=4 => [x, x],
                _ => [x, -x],
            }
        })
        .collect();
    let mut expected = Vec::new();
    let mut serial = Encoder::new(config);
    serial.push(&pcm, &mut expected).unwrap();
    serial.finish(&mut expected).unwrap();

    std::thread::scope(|threads| {
        for shift in 0..3 {
            let pcm = &pcm[..];
            let expected = &expected;
            threads.spawn(move || {
                let mut encoder = Encoder::parallel(config).unwrap();
                let mut actual = Vec::new();
                let mut rest = pcm;
                for frames in [1, N - 1, 13 * N + 7, 37, 2 * N, 4096]
                    .into_iter()
                    .cycle()
                    .skip(shift)
                {
                    if rest.is_empty() {
                        break;
                    }
                    let (piece, tail) = rest.split_at((2 * frames).min(rest.len()));
                    encoder.push(piece, &mut actual).unwrap();
                    rest = tail;
                }
                encoder.finish(&mut actual).unwrap();
                assert!(actual == *expected);
            });
        }
    });
}

#[test]
fn public_error_types_preserve_the_cause_and_budget() {
    use granule_mp3::{BitstreamError, Overspent, PlanError, QuantizationError};
    use std::error::Error;

    let budget = Overspent {
        used_bits: 241,
        available_bits: 240,
    };
    let err = EncodeError::Bitstream(BitstreamError::Budget(budget));
    let cause = err.source().unwrap();
    assert!(cause.is::<BitstreamError>());
    assert_eq!(
        cause.source().unwrap().downcast_ref::<Overspent>(),
        Some(&budget)
    );
    assert!(
        EncodeError::Planning(PlanError::InvalidPrice)
            .source()
            .unwrap()
            .is::<PlanError>()
    );
    assert!(
        EncodeError::Quantization(QuantizationError::Budget)
            .source()
            .unwrap()
            .is::<QuantizationError>()
    );
    assert!(EncodeError::IncompletePair.source().is_none());
}
