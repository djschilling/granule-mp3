// SPDX-License-Identifier: LGPL-2.0-or-later
#[path = "../support/oracle.rs"]
mod oracle;
#[path = "../support/signal.rs"]
mod signal;

use granule_mp3::{
    Channels::{Mono, Stereo},
    Config, SAMPLES_PER_FRAME,
    psycho::Model,
    quantize::Block,
    stereo::{Mode, Processor},
};
use std::process::Command;

#[derive(Default)]
struct Stats {
    modes: [usize; 3],
    overrides: usize,
    feedback: usize,
    bands: usize,
    max: [f32; 6],
    envelope_squared: f64,
}

impl Stats {
    fn verify(&self) {
        let rms = (self.envelope_squared / self.bands as f64).sqrt();
        assert!(rms < 3e-6, "envelope RMS {rms}");
        eprintln!(
            "mono/LR/MS {:?}, {} near-mono overrides, {} feedback updates, {} bands, max errors {:?} (side fraction, mask, weight, hole cost, envelope, spectrum), envelope RMS {rms:e}",
            self.modes, self.overrides, self.feedback, self.bands, self.max
        );
    }
}

fn check(config: Config, pcm: &[i16], stats: &mut Stats) {
    let count = (pcm.len() / config.channels().count()).div_ceil(SAMPLES_PER_FRAME) + 1;
    let mut cmd = Command::new(env!("FLAME_TRACE"));
    cmd.env("TRACE_QUANT", count.to_string())
        .env_remove("TRACE_BITSTREAM")
        .env_remove("TRACE_PSY")
        .env_remove("TRACE_RESET")
        .env_remove("TRACE_ANALYSIS")
        .env_remove("TRACE_PRICES")
        .env_remove("TRACE_AHEAD");
    let output = oracle::run(cmd, config, pcm);
    assert!(
        oracle::cli(config, pcm) == output.stdout,
        "tracing changed MP3 bytes for {config:?}"
    );
    let text = String::from_utf8(output.stderr).unwrap();
    let mut trace = text
        .lines()
        .filter(|l| {
            ["T ", "U ", "B ", "F ", "inactive"]
                .iter()
                .any(|tag| l.starts_with(tag))
        })
        .peekable();
    let mut model = Model::new(config);
    let mut processor = Processor::new(config);
    let mut frames = model.push(pcm).unwrap();
    frames.extend(model.finish());
    assert_eq!(frames.len(), count);
    assert_eq!(
        granule_mp3::inspect(config, &output.stdout).unwrap().frames,
        count
    );
    let mut offset = 0;
    let mut emitted = 0;
    for (i, input) in frames.into_iter().enumerate() {
        while trace.peek().is_some_and(|line| line.starts_with("F ")) {
            let mut fields = trace.next().unwrap().split_whitespace().skip(1);
            assert_eq!(fields.next().unwrap().parse::<usize>().unwrap(), emitted);
            emitted += 1;
            stats.feedback += 1;
        }
        let frame = processor.prepare(input).unwrap();
        let mut fields = trace.next().unwrap().split_whitespace();
        assert_eq!(fields.next(), Some("T"));
        for mode in [frame.entropy_mode, frame.mode] {
            let expected = match (config.channels(), fields.next().unwrap()) {
                (Mono, "0") => Mode::Mono,
                (Stereo, "0") => Mode::LeftRight,
                (Stereo, "2") => Mode::MidSide,
                _ => panic!(),
            };
            assert_eq!(mode, expected, "{config:?} frame {i}");
        }
        let header = &output.stdout[offset..offset + 4];
        let signalled = match header[3] >> 4 {
            12 => Mode::Mono,
            4 => Mode::LeftRight,
            6 => Mode::MidSide,
            _ => panic!("unexpected channel mode: {header:?}"),
        };
        assert_eq!(
            frame.mode, signalled,
            "header mismatch {config:?} frame {i}"
        );
        offset += config.frame_bytes() + usize::from(header[2] >> 1 & 1);
        stats.modes[frame.mode as usize] += 1;
        stats.overrides += usize::from(frame.mode != frame.entropy_mode);
        let mut compare = |k: usize, j: usize, b: usize, x: f32, y: f32, scale: f32| {
            let err = if x == y { 0. } else { (x - y).abs() / scale };
            stats.max[k] = stats.max[k].max(err);
            // Tonality is a peak/mean ratio, sensitive to cancellation
            // in very quiet side bands. Bound both peak and RMS errors.
            if k == 4 {
                stats.envelope_squared += f64::from(err).powi(2);
            }
            let limit = [1e-6, 5e-5, 5e-5, 0., 5e-4, 1e-6][k];
            let name = [
                "side fraction",
                "mask",
                "weight",
                "hole cost",
                "envelope",
                "spectrum",
            ][k];
            assert!(
                x.is_finite() && y.is_finite() && err <= limit,
                "{config:?} frame {i} unit {j} band {b} {name} Rust {x:e} C {y:e} error {err:e}"
            );
        };
        compare(
            0,
            0,
            0,
            frame.side_fraction,
            fields.next().unwrap().parse().unwrap(),
            1.,
        );
        for (j, u) in frame.units.iter().enumerate() {
            let line = trace.next().unwrap();
            if line == "inactive" {
                assert!(u.bands.is_empty(), "{config:?} {i} {j}");
                continue;
            }
            let mut fields = line.split_whitespace();
            assert_eq!(fields.next(), Some("U"));
            let block = [Block::Long, Block::Start, Block::Short, Block::Stop]
                [fields.next().unwrap().parse::<usize>().unwrap()];
            assert_eq!(block, u.block);
            assert_eq!(
                fields.next().unwrap().parse::<usize>().unwrap(),
                u.bands.len(),
                "{config:?} frame {i} unit {j}"
            );
            // A band with no hole penalty is never scaled, even if its
            // energy happens to exceed a near-zero masking threshold.
            let eligible = u.bands.iter().enumerate().fold(0u32, |mask, (b, band)| {
                if b < 22 && band.hole_cost > 0. {
                    mask | (1 << b)
                } else {
                    mask
                }
            });
            assert_eq!(
                frame.steady[j] & eligible,
                fields.next().unwrap().parse::<u32>().unwrap() & eligible,
                "{config:?} frame {i} unit {j}"
            );
            let n = config.channels().count();
            // The side can be arbitrarily quiet. Normalize coefficient
            // errors to the peak of the entire granule, across channels.
            let peak = frame.units[j / n * n..(j / n + 1) * n]
                .iter()
                .flat_map(|u| &u.bands)
                .flat_map(|b| &b.spectrum)
                .map(|x| x.abs())
                .fold(0., f32::max);
            for (b, band) in u.bands.iter().enumerate() {
                let mut fields = trace.next().unwrap().split_whitespace();
                assert_eq!(fields.next(), Some("B"));
                assert_eq!(
                    fields.next().unwrap().parse::<usize>().unwrap(),
                    band.spectrum.len()
                );
                stats.bands += 1;
                for (idx, x) in [band.mask, band.weight, band.hole_cost, band.envelope]
                    .into_iter()
                    .enumerate()
                {
                    let y = fields.next().unwrap().parse::<f32>().unwrap();
                    compare(idx + 1, j, b, x, y, if idx == 3 { 1. } else { y });
                }
                for &x in &band.spectrum {
                    compare(5, j, b, x, fields.next().unwrap().parse().unwrap(), peak);
                }
                assert!(fields.next().is_none());
            }
        }
    }
    assert_eq!(offset, output.stdout.len());
    assert!(trace.all(|l| l.starts_with("F ")));
}

#[test]
fn all_cbr_profiles() {
    let mut stats = Stats::default();
    for rate in [44100, 48000] {
        for channels in [Mono, Stereo] {
            for kbps in [
                32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
            ] {
                if let Ok(config) = Config::new(rate, channels, kbps) {
                    check(
                        config,
                        &signal::signal(config, SAMPLES_PER_FRAME * 64),
                        &mut stats,
                    );
                }
            }
        }
    }
    assert_eq!(stats.modes.iter().sum::<usize>(), 48 * 65);
    assert!(stats.modes.iter().all(|&x| x > 0));
    assert!(stats.feedback > 0);
    stats.verify();
}

#[test]
fn silence_phase_changes_and_independent_channels() {
    let mut stats = Stats::default();
    let mut seed = 98765u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        ((seed as i32) >> 18) as i16
    };
    let mut pcm = Vec::new();
    for i in 0..SAMPLES_PER_FRAME * 64 {
        let (a, b) = (noise(), noise());
        pcm.extend(match i / (SAMPLES_PER_FRAME * 8) {
            0 => [0, 0],
            1 => [a, a],
            2 => [a, -a],
            3 => [a, 0],
            4 => [a, b],
            5 => [a, a + b / 4],
            6 => [0, b],
            _ => [a + b / 8, a - b / 8],
        });
    }
    for rate in [44100, 48000] {
        for kbps in [32, 64, 80, 96, 128, 192, 320] {
            check(Config::new(rate, Stereo, kbps).unwrap(), &pcm, &mut stats);
        }
    }
    assert!(stats.modes[1] > 0 && stats.modes[2] > 0);
    stats.verify();
}
#[test]
fn tonal_side_below_common_noise() {
    let mut stats = Stats::default();
    let mut seed = 30301u32;
    let mut pcm = Vec::new();
    for i in 0..SAMPLES_PER_FRAME * 32 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let a = ((seed as i32) >> 17) as i16;
        let b = (((i % 128) as i16 - 64).abs() - 32) * 64;
        pcm.extend([a + b, a - b]);
    }
    check(Config::new(44100, Stereo, 96).unwrap(), &pcm, &mut stats);
    assert_eq!(stats.modes[2], 33);
    stats.verify();
}

#[test]
fn near_mono_overrides_entropy_choice() {
    let mut stats = Stats::default();
    let mut seed = 30301u32;
    let mut pcm = Vec::new();
    for _ in 0..SAMPLES_PER_FRAME * 32 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let a = ((seed as i32) >> 18) as i16;
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        pcm.extend([a, a - a / 4]);
    }
    check(Config::new(44100, Stereo, 96).unwrap(), &pcm, &mut stats);
    assert!(stats.overrides > 0);
    stats.verify();
}
