// SPDX-License-Identifier: LGPL-2.0-or-later
use granule_mp3::{
    Channels::{Mono, Stereo},
    Config, EncodeError, Encoder, SAMPLES_PER_FRAME as N, encode, encode_f32, encode_i24, wav,
};
use std::io::{self, ErrorKind, Write};

fn signal(count: usize) -> Vec<i16> {
    (0..count).map(|i| (i * 997) as i16).collect()
}

#[test]
fn separate_channels_and_writers_preserve_all_pcm_formats() {
    let config = Config::for_input(50000, Stereo, 128).unwrap();
    let pcm = signal((N * 65 + 1) * 2);
    let ints: Vec<_> = pcm.iter().map(|&x| (i32::from(x) << 8) + 71).collect();
    let floats: Vec<_> = ints.iter().map(|&x| x as f32 / 8388608.).collect();
    macro_rules! compare {
        ($src:expr, $complete:ident, $push:ident, $stereo:ident) => {{
            let left: Vec<_> = $src.iter().step_by(2).copied().collect();
            let right: Vec<_> = $src.iter().skip(1).step_by(2).copied().collect();
            let expected = $complete(&$src, config).unwrap();
            macro_rules! check {
                ($encoder:expr) => {{
                    let mut encoder = $encoder;
                    let mut out = vec![];
                    for (l, r) in left.chunks(1987).zip(right.chunks(1987)) {
                        let max = encoder.max_push_bytes(l.len());
                        let before = out.len();
                        encoder.$stereo(l, r, &mut out).unwrap();
                        assert!(out.len() - before <= max);
                    }
                    encoder.finish(&mut out).unwrap();
                    assert!(out == expected);
                    let mut writer = $encoder.into_writer(Vec::new());
                    writer.$stereo(&left, &right).unwrap();
                    assert!(writer.finish().unwrap() == expected);
                    let mut writer = $encoder.into_writer(Vec::new());
                    writer.$push(&$src).unwrap();
                    assert!(writer.finish().unwrap() == expected);
                }};
            }
            check!(Encoder::new(config));
            check!(Encoder::parallel(config).unwrap());
        }};
    }
    compare!(pcm, encode, push, push_stereo);
    compare!(ints, encode_i24, push_i24, push_stereo_i24);
    compare!(floats, encode_f32, push_f32, push_stereo_f32);
}

#[test]
fn rejects_entire_invalid_blocks_before_first_write() {
    let config = Config::new(48000, Stereo, 64).unwrap();
    let mut mono = Encoder::new(Config::new(48000, Mono, 64).unwrap());
    assert!(matches!(
        mono.push_stereo(&[1], &[2], &mut vec![]),
        Err(EncodeError::IncompletePair)
    ));
    assert!(matches!(
        encode(&[1], config),
        Err(EncodeError::IncompletePair)
    ));
    let mut bad = vec![0.; N * 62];
    *bad.last_mut().unwrap() = f32::NAN;
    let mut enc = Encoder::new(config);
    let mut out = vec![42];
    assert!(matches!(
        enc.push_stereo(&[1], &[], &mut out),
        Err(EncodeError::IncompletePair)
    ));
    assert!(matches!(
        enc.push_stereo_f32(&vec![0.; bad.len()], &bad, &mut out),
        Err(EncodeError::InvalidSample)
    ));
    assert_eq!(enc.pending_frames(), 0);
    assert_eq!(out, [42]);
    let mut writer = Encoder::parallel(config).unwrap().into_writer(Vec::new());
    let mut ints = vec![0; N * 130];
    *ints.last_mut().unwrap() = 8388608;
    for err in [
        writer.push(&[0]),
        writer.push_f32(&bad),
        writer.push_i24(&ints),
        writer.push_stereo(&[], &[1]),
        writer.push_stereo_i24(&ints, &ints),
        writer.push_stereo_f32(&bad, &bad),
    ] {
        assert_eq!(err.unwrap_err().kind(), ErrorKind::InvalidInput);
    }
    writer.push(&[1, 2]).unwrap();
    assert_eq!(writer.finish().unwrap(), encode(&[1, 2], config).unwrap());
}

#[derive(Default, Debug)]
struct Sink {
    bytes: Vec<u8>,
    fail_at: Option<usize>,
    flush_error: bool,
    flushed: bool,
    interrupted: bool,
}

impl Write for Sink {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if !self.interrupted {
            self.interrupted = true;
            return Err(ErrorKind::Interrupted.into());
        }
        let left = self.fail_at.unwrap_or(usize::MAX) - self.bytes.len();
        if left == 0 {
            return Err(ErrorKind::BrokenPipe.into());
        }
        let n = left.min(7).min(data.len());
        self.bytes.extend_from_slice(&data[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flushed = true;
        if self.flush_error {
            return Err(ErrorKind::PermissionDenied.into());
        }
        Ok(())
    }
}

#[test]
fn writer_handles_short_writes_and_propagates_final_errors() {
    let config = Config::new(44100, Stereo, 320).unwrap();
    let pcm = signal(2 * N * 80);
    for parallel in [false, true] {
        let start = |dest| {
            if parallel {
                Encoder::parallel(config).unwrap().into_writer(dest)
            } else {
                Encoder::new(config).into_writer(dest)
            }
        };
        let mut writer = start(Sink::default());
        writer.push(&pcm).unwrap();
        let sink = writer.finish().unwrap();
        assert!(sink.flushed && sink.bytes == encode(&pcm, config).unwrap());

        let broken = || Sink {
            fail_at: Some(3),
            ..Sink::default()
        };
        let mut writer = start(broken());
        assert_eq!(writer.push(&pcm).unwrap_err().kind(), ErrorKind::BrokenPipe);
        assert!(writer.push(&[]).is_err());
        assert!(writer.finish().is_err());

        let mut writer = start(broken());
        writer.push(&pcm[..128]).unwrap();
        assert_eq!(writer.finish().unwrap_err().kind(), ErrorKind::BrokenPipe);
        let writer = start(Sink {
            flush_error: true,
            ..Sink::default()
        });
        assert_eq!(
            writer.finish().unwrap_err().kind(),
            ErrorKind::PermissionDenied
        );
    }
}

#[test]
fn output_bounds_cover_full_queues_reservoir_padding_and_resampling() {
    for rate in [44100, 48000, 44101, 96000, 100000] {
        for kbps in [
            32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
        ] {
            for channels in [Mono, Stereo] {
                let Ok(config) = Config::for_input(rate, channels, kbps) else {
                    continue;
                };
                let n = channels.count();
                let count = ((N * 63 + 215) as u64 * u64::from(rate))
                    .div_ceil(u64::from(config.sample_rate())) as usize;
                let mut pcm = vec![0i16; n * count];
                // Long silence fills the reservoir, then an attack spends it.
                let end = pcm.len();
                pcm[end - 3 * N * n..].copy_from_slice(&signal(3 * N * n));
                macro_rules! check {
                    ($encoder:expr) => {{
                        let mut enc = $encoder;
                        let mut out = vec![1, 2, 3];
                        assert_eq!(enc.max_push_bytes(0), 0);
                        assert!(enc.max_push_bytes(usize::MAX) >= enc.max_push_bytes(2 * N));
                        let mut pos = 0;
                        for len in [0, 1, N - 1, 224, 2 * N + 1, 50 * N, 3 * N, N - 1, 1, count] {
                            let next = (pos + len).min(count);
                            let bound = enc.max_push_bytes(next - pos);
                            let before = out.len();
                            enc.push(&pcm[pos * n..next * n], &mut out).unwrap();
                            assert!(out.len() - before <= bound, "{config:?} {pos}..{next}");
                            pos = next;
                        }
                        let before = out.len();
                        let bound = enc.max_finish_bytes();
                        out.reserve_exact(bound);
                        let capacity = out.capacity();
                        enc.finish(&mut out).unwrap();
                        assert!(out.len() - before <= bound, "{config:?}");
                        assert_eq!(out.capacity(), capacity);
                        assert_eq!(out[..3], [1, 2, 3]);
                        out
                    }};
                }
                let serial = check!(Encoder::new(config));
                let parallel = check!(Encoder::parallel(config).unwrap());
                assert!(serial == parallel, "{config:?}");
            }
        }
    }
}

#[test]
fn wav_decoding_preserves_integer_precision_and_float_values() {
    use wav::Format::*;
    for (format, bytes) in [
        (S16, vec![0, 128, 255, 127]),
        (S24, vec![0, 0, 128, 255, 255, 127]),
        (S24In32, vec![77, 0, 0, 128, 33, 255, 255, 127]),
        (
            F32,
            [(-1.25f32).to_le_bytes(), 2.5f32.to_le_bytes()].concat(),
        ),
    ] {
        let got: Vec<_> = format.decode(&bytes).unwrap().collect();
        let expected = match format {
            S16 => [-1., 32767. / 32768.],
            S24 | S24In32 => [-1., 8388607. / 8388608.],
            F32 => [-1.25, 2.5],
        };
        assert_eq!(got, expected);
        assert!(format.decode(&bytes[1..]).is_err());
    }
}

#[test]
fn finish_bounds_include_delay_on_empty_and_partial_input() {
    for rate in [44100, 44101, 88200] {
        let config = Config::for_input(rate, Stereo, 320).unwrap();
        for len in [0, 1, 16, N - 1, N, N + 1, N + 223, N + 224, N * 2 + 32] {
            let pcm = signal(len * 2);
            let expected = encode(&pcm, config).unwrap();
            macro_rules! check {
                ($encoder:expr) => {{
                    let mut e = $encoder;
                    let mut out = Vec::new();
                    e.push(&pcm, &mut out).unwrap();
                    let bound = e.max_finish_bytes();
                    e.finish(&mut out).unwrap();
                    assert!(out.len() <= bound);
                    assert!(out == expected);
                }};
            }
            check!(Encoder::new(config));
            check!(Encoder::parallel(config).unwrap());
        }
    }
}

#[test]
fn automatic_writer_uses_total_input_duration_and_preserves_samples() {
    use granule_mp3::EncoderWriter;
    for hz in [44100, 48000, 88200, 96000, 100000] {
        for (channels, ms) in [(Mono, 50), (Stereo, 25)] {
            let config = Config::for_input(hz, channels, 96).unwrap();
            let cutoff = u64::from(hz) * ms / 1000;
            assert!(!config.prefers_parallel(0));
            assert!(!config.prefers_parallel(cutoff));
            assert!(config.prefers_parallel(cutoff + 1));
            assert!(config.prefers_parallel(u64::MAX));
            // An inaccurate hint or a different block length cannot change the MP3.
            let pcm = signal((cutoff as usize + 1) * channels.count());
            let expected = encode(&pcm, config).unwrap();
            for hint in [cutoff, cutoff + 1] {
                let mut writer = EncoderWriter::auto(config, hint, Vec::new()).unwrap();
                for chunk in pcm.chunks(127 * channels.count()) {
                    writer.push(chunk).unwrap();
                }
                assert_eq!(writer.finish().unwrap(), expected);
            }
        }
    }
}
