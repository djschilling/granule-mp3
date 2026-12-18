// SPDX-License-Identifier: LGPL-2.0-or-later
#[path = "../support/oracle.rs"]
mod oracle;
#[path = "../support/signal.rs"]
mod signal;
use granule_mp3::{
    Channels::{Mono, Stereo},
    Config, SAMPLES_PER_FRAME,
    analysis::Block,
    inspect,
    psycho::Model,
};
use std::process::Command;

#[derive(Default)]
struct Stats {
    blocks: [usize; 4],
    frames: usize,
    worst: [f32; 7],
    comparisons: usize,
}

impl Stats {
    fn verify(&self) {
        assert!(self.blocks.iter().all(|&n| n > 0));
        eprintln!(
            "{} frames, {:?} long/start/short/stop, {} values, max relative errors {:?} (ATH, energy, threshold, base xmin, FLAME xmin, side fraction, entropy)",
            self.frames, self.blocks, self.comparisons, self.worst
        );
    }
}

fn check(config: Config, pcm: &[i16], stats: &mut Stats) {
    let mut model = Model::new(config);
    let mut frames = vec![];
    for chunk in pcm.chunks(257 * config.channels().count()) {
        frames.extend(model.push(chunk).unwrap());
    }
    frames.extend(model.finish());
    assert_eq!(
        frames.len(),
        (pcm.len() / config.channels().count()).div_ceil(SAMPLES_PER_FRAME) + 1
    );
    stats.frames += frames.len();
    let mut cmd = Command::new(env!("FLAME_TRACE"));
    cmd.env("TRACE_PSY", frames.len().to_string())
        .env_remove("TRACE_BITSTREAM")
        .env_remove("TRACE_QUANT")
        .env_remove("TRACE_ANALYSIS")
        .env_remove("TRACE_RESET")
        .env_remove("TRACE_AHEAD");
    let output = oracle::run(cmd, config, pcm);
    assert_eq!(
        inspect(config, &output.stdout).unwrap().frames,
        frames.len()
    );
    assert!(
        output.stdout == oracle::cli(config, pcm),
        "tracing changed the bitstream"
    );
    let trace = String::from_utf8(output.stderr).unwrap();
    let mut rows = trace
        .lines()
        .filter(|l| l.starts_with("P ") || l.starts_with("Y ") || l.starts_with("E "));
    for (i, frame) in frames.iter().enumerate() {
        let mut compare = |k: usize, g: usize, c: usize, b: usize, x: f32, y: f32| {
            let err = if x == y { 0. } else { (x - y).abs() / y.abs() };
            assert!(
                x.is_finite() && y.is_finite() && err <= 5e-5,
                "{config:?} frame {i} granule {g} channel {c} band {b} quantity {k}, Rust {x:e}, C {y:e}, relative error {err:e}"
            );
            stats.worst[k] = stats.worst[k].max(err);
            stats.comparisons += 1;
        };
        let h = rows.next().unwrap();
        assert!(h.starts_with("P "));
        compare(
            0,
            0,
            0,
            0,
            frame.ath_adjust,
            h.split_whitespace().nth(1).unwrap().parse().unwrap(),
        );
        for (g, gr) in frame.granules.iter().enumerate() {
            assert_eq!(gr.channels.len(), config.channels().count());
            assert_eq!(gr.stereo.is_some(), config.channels() == Stereo);
            if let Some(stereo) = &gr.stereo {
                let mut fields = rows.next().unwrap().split_whitespace();
                assert_eq!(fields.next(), Some("E"));
                compare(
                    5,
                    g,
                    0,
                    0,
                    stereo.side_fraction,
                    fields.next().unwrap().parse().unwrap(),
                );
                for (c, &value) in stereo.entropy.iter().enumerate() {
                    compare(6, g, c, 0, value, fields.next().unwrap().parse().unwrap());
                }
                assert!(fields.next().is_none());
            }
            for c in 0..if gr.stereo.is_some() { 4 } else { 1 } {
                let mut fields = rows.next().unwrap().split_whitespace();
                assert_eq!(fields.next(), Some("Y"));
                for expected in [g, c] {
                    assert_eq!(fields.next().unwrap().parse::<usize>().unwrap(), expected);
                }
                let kind = fields.next().unwrap().parse::<usize>().unwrap();
                let block = [Block::Long, Block::Start, Block::Short, Block::Stop][kind];
                if c == 0 {
                    stats.blocks[kind] += 1;
                }
                assert_eq!(gr.channels[c % 2].block, block, "{config:?} {i}/{g}/{c}");
                let masks = if c < 2 {
                    &gr.channels[c].masks
                } else {
                    &gr.stereo.as_ref().unwrap().mid_side[c - 2]
                };
                let n = if block == Block::Short { 39 } else { 22 };
                assert_eq!(masks.len(), n);
                for (b, m) in masks.iter().enumerate() {
                    compare(
                        1,
                        g,
                        c,
                        b,
                        m.energy,
                        fields.next().unwrap().parse().unwrap(),
                    );
                    compare(
                        2,
                        g,
                        c,
                        b,
                        m.threshold,
                        fields.next().unwrap().parse().unwrap(),
                    );
                }
                if c < 2 {
                    assert_eq!(gr.channels[c].base_xmin.len(), n);
                    assert_eq!(gr.channels[c].xmin.len(), n);
                    for (b, &x) in gr.channels[c].base_xmin.iter().enumerate() {
                        compare(3, g, c, b, x, fields.next().unwrap().parse().unwrap());
                    }
                    for (b, &x) in gr.channels[c].xmin.iter().enumerate() {
                        compare(4, g, c, b, x, fields.next().unwrap().parse().unwrap());
                    }
                }
                assert!(fields.next().is_none());
            }
        }
    }
    assert!(rows.next().is_none());
}
#[test]
fn all_cbr_profiles() {
    let mut stats = Stats::default();
    for rate in [44100, 48000] {
        for ch in [Mono, Stereo] {
            for kbps in [
                32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
            ] {
                if let Ok(config) = Config::new(rate, ch, kbps) {
                    check(config, &signal::signal(config, 1152 * 32 + 113), &mut stats);
                }
            }
        }
    }
    assert_eq!(stats.frames, 48 * 34);
    stats.verify();
}
#[test]
fn silence_and_antiphase_impulses() {
    let mut stats = Stats::default();
    for rate in [44100, 48000] {
        let config = Config::new(rate, Stereo, 128).unwrap();
        let mut pcm = vec![0; 2 * 1152 * 11];
        check(config, &pcm, &mut stats);
        for i in [0, 575, 576, 1151, 1152, 4607, 4608, 8064, 11520] {
            pcm[i * 2] = 30000;
            pcm[i * 2 + 1] = -30000;
        }
        check(config, &pcm, &mut stats);
    }
    stats.verify();
}

#[test]
fn uneven_stereo_bursts() {
    let mut stats = Stats::default();
    let mut seed = 127u32;
    let mut pcm = Vec::new();
    for i in 0..(16 * 1152 + 1) {
        let mut sample = |shift| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            ((seed as i32) >> shift) as i16
        };
        let left = sample([16, 21, 24, 17, 26, 20][i / 680 % 6]);
        let right = sample([25, 16, 19, 23, 20][i / 857 % 5]);
        pcm.extend([left, right]);
    }
    for rate in [44100, 48000] {
        for kbps in [32, 96, 112, 128, 192, 320] {
            check(Config::new(rate, Stereo, kbps).unwrap(), &pcm, &mut stats);
        }
    }
    stats.verify();
}
