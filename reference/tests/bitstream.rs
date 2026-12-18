// SPDX-License-Identifier: LGPL-2.0-or-later
#[path = "../support/oracle.rs"]
mod oracle;
#[path = "../support/signal.rs"]
mod signal;

use granule_mp3::{
    Channels::{Mono, Stereo},
    Config, SAMPLES_PER_FRAME,
    bitstream::Writer,
    inspect,
    quantize::{Block, QuantizedFrame, QuantizedUnit},
    reservoir::Constraint,
    stereo::Mode,
};
use std::process::Command;

fn read_unit(line: &str) -> QuantizedUnit {
    let mut fields = line.split_whitespace();
    assert_eq!(fields.next(), Some("V"));
    let mut values = fields.map(|s| s.parse::<i16>().unwrap());
    let mut byte = || u8::try_from(values.next().unwrap()).unwrap();
    let block = [Block::Long, Block::Start, Block::Short, Block::Stop][usize::from(byte())];
    let global_gain = byte();
    let scalefac_scale = byte() != 0;
    let preflag = byte() != 0;
    let scalefac_compress = byte();
    let subblock_gain = std::array::from_fn(|_| byte());
    let bits = usize::try_from(values.next().unwrap()).unwrap();
    let count = if block == Block::Short { 36 } else { 21 };
    let scalefactors = values
        .by_ref()
        .take(count)
        .map(|v| u8::try_from(v).unwrap())
        .collect();
    let lines = std::array::from_fn(|_| values.next().unwrap());
    assert!(values.next().is_none());
    QuantizedUnit {
        block,
        global_gain,
        scalefac_scale,
        preflag,
        scalefac_compress,
        subblock_gain,
        scalefactors,
        lines,
        bits,
        estimated_bits: 0,
        distortion: 0.,
    }
}

#[derive(Default, Debug)]
struct Stats {
    frames: usize,
    bytes: usize,
    blocks: [usize; 4],
    escapes: usize,
    backrefs: usize,
    pre: usize,
    post: usize,
}

impl Stats {
    fn verify(&self, frames: usize) {
        eprintln!("{self:?}");
        assert_eq!(self.frames, frames);
        assert!(self.blocks.iter().all(|&count| count > 0));
        assert!(self.escapes > 0 && self.backrefs > 0);
        assert!(self.pre > 0 && self.post > 0);
    }
}

fn check(
    config: Config,
    pcm: &[i16],
    constraint: Constraint,
    reset: Option<usize>,
    stats: &mut Stats,
) {
    let mut cmd = Command::new(env!("FLAME_TRACE"));
    cmd.env("TRACE_BITSTREAM", "1")
        .env_remove("TRACE_PRICES")
        .env_remove("TRACE_AHEAD")
        .env_remove("TRACE_RESET")
        .env_remove("TRACE_QUANT")
        .env_remove("TRACE_PSY")
        .env_remove("TRACE_ANALYSIS");
    if let Some(index) = reset {
        cmd.env("TRACE_RESET", (index + 1).to_string());
    }
    match constraint {
        Constraint::Maximum => {}
        Constraint::Default1440 => {
            cmd.args(["--buffer-constraint", "default"]);
        }
        Constraint::Strict => {
            cmd.args(["--buffer-constraint", "strict"]);
        }
        Constraint::Disabled => {
            cmd.arg("--nores");
        }
    }
    let output = oracle::run(cmd, config, pcm);
    if constraint == Constraint::Maximum && reset.is_none() {
        assert!(
            oracle::cli(config, pcm) == output.stdout,
            "tracing changed MP3 bytes for {config:?}"
        );
    }
    let reference = &output.stdout;
    let count = inspect(config, reference).unwrap().frames;
    let text = String::from_utf8(output.stderr).unwrap();
    let mut trace = text
        .lines()
        .filter(|l| l.starts_with("W ") || l.starts_with("V ") || l.starts_with("end "));
    let mut writer = Writer::with_constraint(config, constraint).with_reference_padding();
    let mut bytes = vec![];
    for index in 0..count {
        let mut fields = trace.next().unwrap().split_whitespace();
        assert_eq!(fields.next(), Some("W"));
        let mode = match (config.channels(), fields.next().unwrap()) {
            (Mono, "0") => Mode::Mono,
            (Stereo, "0") => Mode::LeftRight,
            (Stereo, "2") => Mode::MidSide,
            _ => panic!(),
        };
        let bits = fields.next().unwrap().parse().unwrap();
        let units = (0..config.channels().count() * 2)
            .map(|_| read_unit(trace.next().unwrap()))
            .collect();
        let frame = QuantizedFrame {
            units,
            bits,
            distortion: 0.,
            log2_lambda: 0.,
        };
        for u in &frame.units {
            stats.blocks[u.block as usize] += 1;
            stats.escapes += u.lines.iter().filter(|x| x.unsigned_abs() > 15).count();
        }
        let line = trace.next().unwrap();
        assert!(line.starts_with("end "));
        let end: Vec<usize> = line
            .split_whitespace()
            .skip(1)
            .map(|s| s.parse().unwrap())
            .collect();
        assert_eq!(end[0], frame.bits);
        stats.backrefs += usize::from(end[1] > 0);
        stats.pre += usize::from(end[2] > 0);
        stats.post += usize::from(end[3] > 0);
        let chunk = writer
            .write_frame(mode, &frame, reset == Some(index))
            .unwrap_or_else(|e| panic!("{config:?} frame {index}: {e}"));
        assert_eq!(writer.reservoir().saved_bytes() * 8, end[4]);
        bytes.extend(chunk);
    }
    bytes.extend(writer.finish());
    assert!(trace.next().is_none());
    assert_eq!(bytes.len(), reference.len());
    if let Some(pos) = bytes.iter().zip(reference).position(|(x, y)| x != y) {
        let mut start = 0;
        let mut index = 0;
        loop {
            let end = start + config.frame_bytes() + usize::from(reference[start + 2] >> 1 & 1);
            if pos < end {
                break;
            }
            start = end;
            index += 1;
        }
        panic!(
            "{config:?} {constraint:?} {reset:?} frame {index} byte {} offset {pos}, rust {:02x?} C {:02x?}",
            pos - start,
            &bytes[pos..(pos + 12).min(bytes.len())],
            &reference[pos..(pos + 12).min(bytes.len())]
        );
    }
    stats.frames += count;
    stats.bytes += bytes.len();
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
                        &signal::signal(config, SAMPLES_PER_FRAME * 53 + 17),
                        Constraint::Maximum,
                        None,
                        &mut stats,
                    );
                }
            }
        }
    }
    stats.verify(48 * 55);
}

#[test]
fn reservoir_limits_and_silence() {
    let mut stats = Stats::default();
    for (rate, ch, kbps) in [
        (44100, Mono, 32),
        (48000, Stereo, 128),
        (44100, Stereo, 320),
    ] {
        let config = Config::new(rate, ch, kbps).unwrap();
        let mut pcm = signal::signal(config, SAMPLES_PER_FRAME * 25);
        pcm.resize(pcm.len() + SAMPLES_PER_FRAME * ch.count() * 12, 0);
        for constraint in [
            Constraint::Maximum,
            Constraint::Default1440,
            Constraint::Strict,
            Constraint::Disabled,
        ] {
            check(config, &pcm, constraint, None, &mut stats);
        }
        check(config, &pcm, Constraint::Maximum, Some(12), &mut stats);
    }
    stats.verify(3 * 5 * 38);
}
