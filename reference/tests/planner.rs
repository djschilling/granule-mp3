// SPDX-License-Identifier: LGPL-2.0-or-later
#[path = "../support/oracle.rs"]
mod oracle;
#[path = "../support/signal.rs"]
mod signal;

use granule_mp3::{
    Channels::{Mono, Stereo},
    Config, SAMPLES_PER_FRAME, inspect,
    planner::{Curve, DEFAULT_LOOKAHEAD, Point},
    reservoir::{Constraint, Reservoir},
};
use std::process::Command;

fn compare(config: Config, policy: Constraint, ahead: usize, reset: Option<usize>) -> usize {
    let pcm = signal::signal(config, SAMPLES_PER_FRAME * 53 + 17);
    let mut cmd = Command::new(env!("FLAME_TRACE"));
    cmd.env("TRACE_AHEAD", ahead.to_string())
        .env_remove("TRACE_BITSTREAM")
        .env_remove("TRACE_QUANT")
        .env_remove("TRACE_ANALYSIS")
        .env_remove("TRACE_PSY")
        .env_remove("TRACE_RESET");
    if let Some(i) = reset {
        cmd.env("TRACE_RESET", (i + 1).to_string());
    }
    match policy {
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
    let output = oracle::run(cmd, config, &pcm);
    if policy == Constraint::Maximum && ahead == DEFAULT_LOOKAHEAD && reset.is_none() {
        let baseline = oracle::cli(config, &pcm);
        assert!(
            baseline == output.stdout,
            "tracing altered the bitstream for {config:?}"
        );
    }
    let frames = inspect(config, &output.stdout).unwrap().frames;
    let trace = String::from_utf8(output.stderr).unwrap();
    let mut reservoir = Reservoir::with_constraint(config, policy);
    let mut curves = Vec::new();
    let mut index = 0;
    let mut offset = 0;
    let mut planned = false;
    for line in trace.lines() {
        let mut fields = line.split_whitespace();
        let kind = fields.next().unwrap();
        let context =
            || format!("{config:?} {policy:?} ahead={ahead} reset={reset:?} frame={index}");
        match kind {
            "curve" => {
                let mut points = Vec::new();
                while let Some(bits) = fields.next() {
                    points.push(Point {
                        bits: bits.parse().unwrap(),
                        distortion: fields.next().unwrap().parse().unwrap(),
                    });
                }
                curves.push(Curve::new(&points).unwrap());
            }
            "plan" => {
                assert!(!planned);
                planned = true;
                let frame = reservoir.frame();
                for expected in [
                    index,
                    frame.main_bits,
                    usize::from(frame.padded),
                    8 * reservoir.saved_bytes(),
                    8 * frame.capacity_bytes,
                ] {
                    assert_eq!(
                        expected,
                        fields.next().unwrap().parse::<usize>().unwrap(),
                        "{}: {line}",
                        context()
                    );
                }
                assert_eq!(curves.len(), ahead + index + 1);
                let log2_lambda = fields.next().unwrap().parse().unwrap();
                let plan = reservoir
                    .plan(
                        &curves[index..],
                        log2_lambda,
                        reset.and_then(|i| i.checked_sub(index)),
                    )
                    .unwrap();
                assert_eq!(
                    plan.target_bits,
                    fields.next().unwrap().parse::<usize>().unwrap(),
                    "{}: budget",
                    context()
                );
                for (i, &rust) in plan.future_costs.iter().enumerate() {
                    let c = fields.next().unwrap().parse::<f32>().unwrap();
                    assert!(
                        (rust - c).abs() <= 1e-5 * c.abs().max(1.0),
                        "{}: future[{i}] rust={rust} c={c}",
                        context()
                    );
                }
                assert!(fields.next().is_none());
            }
            "end" => {
                assert!(planned);
                planned = false;
                let frame = reservoir.frame();
                let used = fields.next().unwrap().parse().unwrap();
                let paid = reservoir.commit(used, reset == Some(index)).unwrap();
                for expected in [
                    paid.main_data_begin,
                    paid.drain_pre_bits,
                    paid.drain_post_bits,
                    8 * paid.remaining_bytes,
                ] {
                    assert_eq!(
                        expected,
                        fields.next().unwrap().parse::<usize>().unwrap(),
                        "{}: {line}",
                        context()
                    );
                }
                // Independent cross-check against the encoded nine-bit back pointer.
                let side = &output.stdout[offset + 4..];
                let written = usize::from(u16::from_be_bytes([side[0], side[1]]) >> 7);
                assert_eq!(paid.main_data_begin, written, "{}", context());
                offset += config.frame_bytes() + usize::from(frame.padded);
                index += 1;
            }
            _ => panic!("unexpected trace: {line}"),
        }
    }
    assert_eq!(index, frames);
    assert_eq!(offset, output.stdout.len());
    assert!(!planned);
    frames
}

#[test]
fn budget_and_reservoir_match_flame() {
    let mut count = 0;
    for hz in [44100, 48000] {
        for channels in [Mono, Stereo] {
            for kbps in [
                32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
            ] {
                if let Ok(config) = Config::new(hz, channels, kbps) {
                    count += compare(config, Constraint::Maximum, DEFAULT_LOOKAHEAD, None);
                }
            }
        }
    }
    assert_eq!(count, 48 * 55);
    eprintln!("Compared {count} default-profile frames");
}

#[test]
fn alternate_windows_limits_and_resets_match_flame() {
    let mut count = 0;
    for (kbps, policy, ahead, reset) in [
        (96, Constraint::Maximum, 0, None),
        (96, Constraint::Maximum, 4, Some(21)),
        (128, Constraint::Maximum, 7, None),
        (96, Constraint::Maximum, 14, Some(32)),
        (64, Constraint::Maximum, 48, Some(42)),
        (128, Constraint::Disabled, 48, None),
        (320, Constraint::Default1440, 48, None),
        (256, Constraint::Strict, 48, None),
        (192, Constraint::Strict, 48, None),
        (320, Constraint::Strict, 48, None),
    ] {
        count += compare(
            Config::new(44100, Stereo, kbps).unwrap(),
            policy,
            ahead,
            reset,
        );
    }
    eprintln!("Compared {count} additional frames");
}
