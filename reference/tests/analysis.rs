// SPDX-License-Identifier: LGPL-2.0-or-later
#[path = "../support/oracle.rs"]
mod oracle;
#[path = "../support/signal.rs"]
mod signal;

use granule_mp3::{
    Channels::{Mono, Stereo},
    Config, SAMPLES_PER_FRAME,
    analysis::{Analysis, Block, Filterbank, Mdct, Spectrum},
    inspect,
};
use std::process::Command;

#[derive(Default)]
struct Comparison {
    peak_error: f64,
    power: f64,
    error_power: f64,
    count: usize,
}

impl Comparison {
    // Normalize to the reference granule's peak, so near-zero coefficients
    // are tested without dividing by the value of an individual line.
    fn observe(&mut self, actual: &[f32], expected: &[f32], context: &str) {
        assert_eq!(actual.len(), 576);
        assert_eq!(actual.len(), expected.len());
        let peak = expected.iter().copied().map(f32::abs).fold(0.0, f32::max);
        for (i, (&x, &y)) in actual.iter().zip(expected).enumerate() {
            let err = f64::from((x - y).abs());
            assert!(
                err <= 1e-6 * f64::from(peak),
                "{context} line {i}: {x} vs {y}, peak {peak}"
            );
            self.power += f64::from(y).powi(2);
            self.error_power += err * err;
            self.count += 1;
            if peak > 0.0 {
                self.peak_error = self.peak_error.max(err / f64::from(peak));
            }
        }
    }

    fn verify(&self, label: &str) {
        assert!(self.count > 0);
        let rms = (self.error_power / self.power.max(f64::MIN_POSITIVE)).sqrt();
        eprintln!(
            "{label}: {} values, max error relative to granule peak {:.3e}, relative RMS {rms:.3e}",
            self.count, self.peak_error
        );
        assert!(rms <= 3e-7, "{label}: {rms}");
    }
}

#[derive(Default)]
struct Stats {
    filter: Comparison,
    mdct: Comparison,
    stream: Comparison,
    frames: usize,
    blocks: [usize; 4],
}

impl Stats {
    fn verify(&self) {
        eprintln!(
            "{} frames, {:?} long/start/short/stop",
            self.frames, self.blocks
        );
        self.filter.verify("Filterbank");
        self.mdct.verify("MDCT with C subbands");
        self.stream.verify("PCM to MDCT");
    }
}

fn check(config: Config, pcm: &[i16], stats: &mut Stats) {
    let channels = config.channels().count();
    let frames = (pcm.len() / channels).div_ceil(SAMPLES_PER_FRAME) + 1;
    let mut cmd = Command::new(env!("FLAME_TRACE"));
    cmd.env("TRACE_ANALYSIS", frames.to_string())
        .env_remove("TRACE_BITSTREAM")
        .env_remove("TRACE_QUANT")
        .env_remove("TRACE_PSY")
        .env_remove("TRACE_RESET")
        .env_remove("TRACE_AHEAD");
    let output = oracle::run(cmd, config, pcm);
    assert_eq!(inspect(config, &output.stdout).unwrap().frames, frames);
    assert!(
        oracle::cli(config, pcm) == output.stdout,
        "tracing changed the bitstream"
    );
    let text = String::from_utf8(output.stderr).unwrap();
    let mut lines = text
        .lines()
        .filter(|l| l.starts_with("S ") || l.starts_with("M "));
    let mut bank = vec![Filterbank::new(config); channels];
    let mut mdct = vec![Mdct::new(config); channels];
    let mut spectra = vec![
        Spectrum {
            block: Block::Long,
            lines: [0.0; 576]
        };
        frames * channels * 2
    ];
    for frame in 0..frames {
        for ch in 0..channels {
            let mut reference = [[[0.0; 32]; 18]; 2];
            for (g, bands) in reference.iter_mut().enumerate() {
                let mut fields = lines.next().unwrap().split_whitespace();
                assert_eq!(fields.next(), Some("S"));
                for expected in [frame, ch, g] {
                    assert_eq!(fields.next().unwrap().parse::<usize>().unwrap(), expected);
                }
                let kind = fields.next().unwrap().parse::<usize>().unwrap();
                spectra[(frame * 2 + g) * channels + ch].block =
                    [Block::Long, Block::Start, Block::Short, Block::Stop][kind];
                stats.blocks[kind] += 1;
                assert_eq!(fields.next(), Some("0"), "unexpected mixed block");
                for x in bands.as_flattened_mut() {
                    *x = fields.next().unwrap().parse().unwrap();
                }
                assert!(fields.next().is_none());
                let samples = std::array::from_fn(|i| {
                    pcm.get(((frame * 2 + g) * 576 + i) * channels + ch)
                        .copied()
                        .unwrap_or(0)
                });
                let rust = bank[ch].analyze(&samples);
                stats.filter.observe(
                    rust.as_flattened(),
                    bands.as_flattened(),
                    &format!("filter {config:?} {frame}/{ch}/{g}"),
                );
            }
            // Feed C's own subbands to the MDCT to isolate transform errors.
            for (g, bands) in reference.into_iter().enumerate() {
                let mut fields = lines.next().unwrap().split_whitespace();
                assert_eq!(fields.next(), Some("M"));
                for expected in [frame, ch, g] {
                    assert_eq!(fields.next().unwrap().parse::<usize>().unwrap(), expected);
                }
                let spectrum = &mut spectra[(frame * 2 + g) * channels + ch];
                for x in &mut spectrum.lines {
                    *x = fields.next().unwrap().parse().unwrap();
                }
                assert!(fields.next().is_none());
                stats.mdct.observe(
                    &mdct[ch].transform(bands, spectrum.block),
                    &spectrum.lines,
                    &format!("MDCT {config:?} {frame}/{ch}/{g}"),
                );
            }
        }
    }
    assert!(lines.next().is_none());

    // Run the complete native path as well, including partial interleaved
    // chunks, startup delay, channel history, final padding and block switches.
    let mut stream = Analysis::new(config);
    let select = |g: usize, ch: usize| spectra[g * channels + ch].block;
    let mut results = vec![];
    for chunk in pcm.chunks(257 * channels) {
        results.extend(stream.push(chunk, select).unwrap());
    }
    results.extend(stream.finish(select));
    assert_eq!(results.len(), spectra.len());
    for (i, (actual, expected)) in results.iter().zip(&spectra).enumerate() {
        assert_eq!(actual.block, expected.block);
        stats.stream.observe(
            &actual.lines,
            &expected.lines,
            &format!("stream {config:?} unit {i}"),
        );
    }
    stats.frames += frames;
}

#[test]
fn all_cbr_profiles_match_flame() {
    let mut stats = Stats::default();
    for hz in [44100, 48000] {
        for ch in [Mono, Stereo] {
            for kbps in [
                32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
            ] {
                if let Ok(config) = Config::new(hz, ch, kbps) {
                    check(config, &signal::signal(config, 1152 * 8 + 173), &mut stats);
                }
            }
        }
    }
    assert_eq!(stats.frames, 48 * 10);
    assert!(stats.blocks.iter().all(|&n| n > 0));
    stats.verify();
}

#[test]
fn impulses_silence_and_full_scale_match_flame() {
    let mut stats = Stats::default();
    let config = Config::new(48000, Stereo, 128).unwrap();
    for n in [1, 575, 576, 577, 1151, 1152, 1153, 3 * 1152] {
        let mut pcm = vec![0; 2 * n];
        pcm[0] = i16::MAX;
        pcm[2 * n - 1] = i16::MIN;
        check(config, &pcm, &mut stats);
    }
    let mono = Config::new(44100, Mono, 96).unwrap();
    check(mono, &[0; 1152], &mut stats);
    let mut state = 1u32;
    let noise: Vec<_> = (0..1152 * 12)
        .map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 16) as i16
        })
        .collect();
    check(mono, &noise, &mut stats);
    stats.verify();
}
