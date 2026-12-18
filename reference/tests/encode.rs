// SPDX-License-Identifier: LGPL-2.0-or-later
#[path = "../support/oracle.rs"]
mod oracle;
#[path = "../support/signal.rs"]
mod signal;

use flame_reference::{Encoder, Error, encode};
use granule_mp3::{
    Channels::{Mono, Stereo},
    Config, SAMPLES_PER_FRAME, inspect,
};
use signal::signal;

#[test]
fn matches_cli_and_is_independent_of_chunk_boundaries() {
    for (hz, channels, kbps) in [
        (44100, Stereo, 96),
        (48000, Mono, 64),
        (48000, Stereo, 128),
        (44100, Mono, 80),
    ] {
        let config = Config::new(hz, channels, kbps).unwrap();
        let samples = hz as usize * 2 + 17;
        let pcm = signal(config, samples);
        let expected = oracle::cli(config, &pcm);
        let encoded = encode(config, &pcm).unwrap();
        assert_eq!(encoded.len(), expected.len(), "{config:?}");
        let mismatch = encoded.iter().zip(&expected).position(|(a, b)| a != b);
        assert_eq!(mismatch, None, "first difference from C CLI for {config:?}");
        let mut streamed = Vec::new();
        let mut encoder = Encoder::new(config).unwrap();
        for block in pcm.chunks(channels.count() * 173) {
            encoder.push(block, &mut streamed).unwrap();
        }
        let before = streamed.len();
        encoder.finish(&mut streamed).unwrap();
        assert!(streamed.len() - before > 7200);
        assert!(
            encoded == streamed,
            "chunking changed output for {config:?}"
        );
        let info = inspect(config, &encoded).unwrap();
        assert_eq!(info.frames, samples.div_ceil(SAMPLES_PER_FRAME) + 1);
    }
}

#[test]
fn rejects_partial_pair_without_consuming_input() {
    let config = Config::new(44100, Stereo, 96).unwrap();
    let mut encoder = Encoder::new(config).unwrap();
    let mut out = vec![1, 2];
    encoder.push(&[], &mut out).unwrap();
    assert_eq!(
        encoder.push(&[1, 2, 3], &mut out),
        Err(Error::IncompleteStereoPair)
    );
    encoder.push(&[1, 2], &mut out).unwrap();
    assert_eq!(out, [1, 2]);
    encoder.finish(&mut out).unwrap();
    assert_eq!(inspect(config, &out[2..]).unwrap().frames, 2);
}

#[test]
fn flush_handles_maximum_bitrate_and_silence() {
    let config = Config::new(44100, Stereo, 320).unwrap();
    let mut encoder = Encoder::new(config).unwrap();
    let mut out = Vec::new();
    encoder.push(&vec![0; 44100 * 4], &mut out).unwrap();
    let before = out.len();
    encoder.finish(&mut out).unwrap();
    assert!(out.len() - before > 48000);
    inspect(config, &out).unwrap();
}

#[test]
fn all_supported_cbr_profiles_emit_parseable_frames() {
    for hz in [44100, 48000] {
        for channels in [Mono, Stereo] {
            for kbps in [
                32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
            ] {
                if channels == Mono && kbps > 160 {
                    continue;
                }
                let config = Config::new(hz, channels, kbps).unwrap();
                // One full queue, plus a partial PCM frame.
                let samples = 50 * SAMPLES_PER_FRAME + 1;
                let encoded = encode(config, &signal(config, samples)).unwrap();
                let info = inspect(config, &encoded).unwrap();
                assert_eq!(info.frames, 52, "{config:?}");
            }
        }
    }
}

#[test]
fn native_lookahead_and_flush_match_c() {
    for (hz, channels, kbps) in [(44100, Mono, 32), (44100, Stereo, 96), (48000, Stereo, 320)] {
        let config = Config::new(hz, channels, kbps).unwrap();
        let stride = channels.count() * SAMPLES_PER_FRAME;
        for samples in [17, 48 * SAMPLES_PER_FRAME, 55 * SAMPLES_PER_FRAME + 17] {
            let pcm = signal(config, samples);
            let mut reference = Encoder::new(config).unwrap();
            let mut native = granule_mp3::Encoder::new(config);
            let mut expected = Vec::new();
            let mut actual = Vec::new();
            for (i, chunk) in pcm.chunks(stride).enumerate() {
                reference.push(chunk, &mut expected).unwrap();
                native.push(chunk, &mut actual).unwrap();
                if i <= 48 {
                    assert!(expected.is_empty() && actual.is_empty());
                }
            }
            if samples > 54 * SAMPLES_PER_FRAME {
                assert!(!expected.is_empty() && !actual.is_empty());
            }
            reference.finish(&mut expected).unwrap();
            native.finish(&mut actual).unwrap();
            assert_eq!(
                inspect(config, &actual).unwrap().frames,
                inspect(config, &expected).unwrap().frames
            );
            assert_eq!(actual.len(), expected.len());
            let mut pos = 0;
            let mut same = 0;
            while pos < actual.len() {
                let bytes = config.frame_bytes() + ((actual[pos + 2] >> 1) & 1) as usize;
                assert_eq!(
                    &actual[pos..pos + 4],
                    &expected[pos..pos + 4],
                    "{config:?} byte {pos}"
                );
                let side = if channels == Mono { 21 } else { 36 };
                same += usize::from(actual[pos..pos + side] == expected[pos..pos + side]);
                pos += bytes;
            }
            let frames = inspect(config, &actual).unwrap().frames;
            eprintln!(
                "{config:?} {samples} {same}/{frames} identical headers and side information"
            );
            assert!(same > 0);
        }
    }
}

#[test]
fn high_rate_inputs_follow_flame_output_selection() {
    for (hz, channels, target) in [
        (46000, Mono, 44100),
        (88200, Stereo, 44100),
        (96000, Mono, 48000),
        (176400, Mono, 44100),
        (192000, Stereo, 48000),
    ] {
        let config = Config::for_input(hz, channels, 80).unwrap();
        assert_eq!(config.sample_rate(), target);
        let pcm = signal(config, hz as usize + 17);
        let expected = oracle::cli(config, &pcm);
        let wrapped = encode(config, &pcm).unwrap();
        let mut rust = granule_mp3::Encoder::new(config);
        let mut actual = Vec::new();
        rust.push(&pcm, &mut actual).unwrap();
        rust.finish(&mut actual).unwrap();
        let frames = inspect(config, &expected).unwrap().frames;
        assert_eq!(
            inspect(config, &wrapped).unwrap().frames,
            frames,
            "{config:?}"
        );
        assert_eq!(
            inspect(config, &actual).unwrap().frames,
            frames,
            "{config:?}"
        );
        assert_eq!(actual.len(), expected.len());
    }
}
