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
fn near_silence_followed_by_louder_audio_survives_streaming() {
    let config = Config::new(48000, Mono, 40).unwrap();
    // At this level a 100 Hz tone drove the sampling center below -64
    // within the first dozen frames. Keep the low bits of the float input.
    let pcm: Vec<f32> = (0..80 * N)
        .map(|i| {
            let amplitude = if i < 64 * N { 1.0 / 1048576.0 } else { 0.25 };
            (amplitude * (std::f64::consts::TAU * i as f64 / 480.0).sin()) as f32
        })
        .collect();
    let expected = granule_mp3::encode_f32(&pcm, config).unwrap();
    assert_eq!(inspect(config, &expected).unwrap().frames, 81);

    let mut parallel = Encoder::parallel(config).unwrap();
    let mut actual = Vec::new();
    for chunk in pcm.chunks(401) {
        parallel.push_f32(chunk, &mut actual).unwrap();
    }
    parallel.finish(&mut actual).unwrap();
    assert!(actual == expected);
}

#[test]
fn parallel_resumes_after_pauses_that_span_the_lookahead() {
    let config = Config::new(44100, Stereo, 80).unwrap();
    let mut pcm = vec![0i16; 2 * N * (4 * DEFAULT_LOOKAHEAD + 3)];
    for frame in [0, 47, 53, 54, 117, 129] {
        let start = 2 * N * frame;
        // Include one silent channel and a partly active final granule.
        for (i, pair) in pcm[start..start + 2 * 617]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .enumerate()
        {
            pair[frame % 2] = ((i * 43) % 31001) as i16;
        }
    }
    let mut serial = Encoder::new(config);
    let mut expected = Vec::new();
    serial.push(&pcm, &mut expected).unwrap();
    serial.finish(&mut expected).unwrap();
    for chunk in [317, N, 7 * N] {
        let mut parallel = Encoder::parallel(config).unwrap();
        let mut actual = Vec::new();
        for part in pcm.chunks(2 * chunk) {
            parallel.push(part, &mut actual).unwrap();
        }
        parallel.finish(&mut actual).unwrap();
        assert!(actual == expected, "{chunk} samples per channel");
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

#[test]
fn random_chunks_and_downsampling_preserve_the_stream_across_lookahead() {
    let mut seed = 0x5eeda11u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed >> 16
    };
    for (rate, channels, kbps, frames, delta) in [
        (44100, Mono, 32, 1, -1),
        (48000, Stereo, 320, DEFAULT_LOOKAHEAD, 0),
        (88200, Stereo, 64, DEFAULT_LOOKAHEAD, 1),
        (96000, Mono, 160, DEFAULT_LOOKAHEAD + 4, -1),
        (50000, Stereo, 80, 2 * DEFAULT_LOOKAHEAD, 1),
        (192000, Stereo, 96, 3 * DEFAULT_LOOKAHEAD, -1),
    ] {
        let cfg = Config::for_input(rate, channels, kbps).unwrap();
        let hz = cfg.sample_rate() as u64;
        let len = (frames as u64 * N as u64 * rate as u64 / hz)
            .checked_add_signed(delta)
            .unwrap();
        let samples = (len * hz).div_ceil(rate as u64);
        let width = channels.count();
        let pcm: Vec<_> = (0..len as usize * width)
            .map(|i| match i / width % (N * 7) {
                0 => i16::MIN,
                1 => i16::MAX,
                2..N => 0,
                _ => next() as i16,
            })
            .collect();
        let mut serial = Encoder::new(cfg);
        let mut expected = Vec::new();
        serial.push(&pcm, &mut expected).unwrap();
        serial.finish(&mut expected).unwrap();
        let info = inspect(cfg, &expected).unwrap();
        assert_eq!(info.frames, (samples as usize).div_ceil(N) + 1, "{cfg:?}");

        let mut parallel = Encoder::parallel(cfg).unwrap();
        let mut pending = pcm.as_slice();
        let mut output = Vec::new();
        let mut offset = 0;
        while !pending.is_empty() {
            let n = width * (1 + next() as usize % (3 * N));
            let (block, rest) = pending.split_at(n.min(pending.len()));
            pending = rest;
            parallel.push(&[], &mut output).unwrap();
            parallel.push(block, &mut output).unwrap();
            assert!(
                expected[offset..].starts_with(&output),
                "{cfg:?} at {offset}"
            );
            offset += output.len();
            output.clear();
        }
        parallel.finish(&mut output).unwrap();
        assert!(output == expected[offset..], "{cfg:?} at flush");
    }
}

#[test]
fn high_precision_inputs_preserve_low_bits_and_reject_bad_blocks_atomically() {
    for rate in [44100, 96000] {
        let config = Config::for_input(rate, Stereo, 192).unwrap();
        let pcm: Vec<i32> = (0..2 * (N * 55 + 13))
            .map(|i| ((i.wrapping_mul(180001)) % (1 << 24)) as i32 - (1 << 23))
            .collect();
        let floats: Vec<_> = pcm.iter().map(|&s| s as f32 / 8388608.).collect();
        let mut serial = Encoder::new(config);
        let mut parallel = Encoder::parallel(config).unwrap();
        let (mut expected, mut actual) = (Vec::new(), Vec::new());
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut bad = floats.clone();
            *bad.last_mut().unwrap() = v;
            assert!(matches!(
                parallel.push_f32(&bad, &mut actual),
                Err(EncodeError::InvalidSample)
            ));
        }
        for v in [-8388609, 8388608] {
            let mut bad = pcm.clone();
            *bad.last_mut().unwrap() = v;
            assert!(matches!(
                serial.push_i24(&bad, &mut expected),
                Err(EncodeError::InvalidSample)
            ));
        }
        assert!(matches!(
            serial.push_f32(&[0.], &mut expected),
            Err(EncodeError::IncompletePair)
        ));
        assert!(matches!(
            parallel.push_i24(&[0], &mut actual),
            Err(EncodeError::IncompletePair)
        ));
        assert!(expected.is_empty() && actual.is_empty());
        serial.push_i24(&pcm, &mut expected).unwrap();
        serial.finish(&mut expected).unwrap();
        for part in floats.chunks(202) {
            parallel.push_f32(part, &mut actual).unwrap();
        }
        parallel.finish(&mut actual).unwrap();
        assert!(actual == expected);

        let mut reduced = Vec::new();
        let truncated: Vec<_> = pcm.iter().map(|x| (x >> 8) as i16).collect();
        let mut enc = Encoder::new(config);
        enc.push(&truncated, &mut reduced).unwrap();
        enc.finish(&mut reduced).unwrap();
        assert!(actual != reduced);
    }
}
