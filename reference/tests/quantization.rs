// SPDX-License-Identifier: LGPL-2.0-or-later
#[path = "../support/oracle.rs"]
mod oracle;
#[path = "../support/signal.rs"]
mod signal;

use granule_mp3::{
    Channels::{Mono, Stereo},
    Config, SAMPLES_PER_FRAME,
    planner::{Curve, DEFAULT_LOOKAHEAD, Point},
    quantize::{Band, Block, Calibration, Frame, QuantizedUnit, Solver, Unit},
    reservoir::Reservoir,
    stereo::Mode,
};
use std::process::Command;

fn fields<'a>(line: &'a str, tag: &str) -> Vec<&'a str> {
    let mut fields = line.split_whitespace();
    assert_eq!(fields.next(), Some(tag));
    fields.collect()
}

fn compare_distortion(actual: f32, expected: &str, context: &str) {
    let expected = expected.parse::<f32>().unwrap();
    assert!(
        (actual - expected).abs() <= 1e-4 * expected.max(1e-6),
        "{context}: distortion {actual} vs {expected}"
    );
}

fn read_band(line: &str) -> Band {
    let v = fields(line, "B");
    let spectrum: Vec<f32> = v[5..].iter().map(|x| x.parse().unwrap()).collect();
    assert_eq!(spectrum.len(), v[0].parse::<usize>().unwrap());
    Band {
        mask: v[1].parse().unwrap(),
        weight: v[2].parse().unwrap(),
        hole_cost: v[3].parse().unwrap(),
        envelope: v[4].parse().unwrap(),
        spectrum,
    }
}

fn compare_unit(actual: &QuantizedUnit, r: &[&str], context: &str) {
    let meta = [
        actual.global_gain,
        actual.scalefac_scale as u8,
        actual.preflag as u8,
        actual.scalefac_compress,
        actual.subblock_gain[0],
        actual.subblock_gain[1],
        actual.subblock_gain[2],
    ];
    let exp = [0, 1, 2, 3, 4, 5, 6].map(|i| r[i].parse::<u8>().unwrap());
    assert_eq!(meta, exp, "{context}");
    assert_eq!(
        actual.estimated_bits,
        r[7].parse::<usize>().unwrap(),
        "{context}"
    );
    compare_distortion(actual.distortion, r[8], context);
    assert_eq!(actual.bits, r[9].parse::<usize>().unwrap(), "{context}");
    let sf: Vec<_> = r[10..r.len() - 576]
        .iter()
        .map(|x| x.parse::<u8>().unwrap())
        .collect();
    assert_eq!(actual.scalefactors, sf, "{context}");
    for (i, (&value, expected)) in actual.lines.iter().zip(&r[r.len() - 576..]).enumerate() {
        assert_eq!(
            value,
            expected.parse::<i16>().unwrap(),
            "{context} coefficient {i}"
        );
    }
}

fn trace_command(count: usize) -> Command {
    let mut command = Command::new(env!("FLAME_TRACE"));
    command
        .env("TRACE_QUANT", count.to_string())
        .env_remove("TRACE_BITSTREAM")
        .env_remove("TRACE_PSY")
        .env_remove("TRACE_RESET")
        .env_remove("TRACE_AHEAD")
        .env_remove("TRACE_ANALYSIS")
        .env_remove("TRACE_PRICES");
    command
}

fn check(config: Config, count: usize, mut visit: impl FnMut(Frame)) -> (usize, usize) {
    let pcm = signal::signal(config, SAMPLES_PER_FRAME * count);
    let output = oracle::run(trace_command(count), config, &pcm);
    assert!(
        oracle::cli(config, &pcm) == output.stdout,
        "tracing changed MP3 bytes for {config:?}"
    );
    let trace = String::from_utf8(output.stderr).unwrap();
    let mut lines = trace.lines();
    let mut reservoir = Reservoir::new(config);
    let mut total = 0;
    let mut points = 0;
    for index in 0..count {
        let context = format!("{config:?} frame {index}");
        let header = fields(lines.find(|line| line.starts_with("Q ")).unwrap(), "Q");
        let budget = reservoir.frame();
        assert_eq!(budget.main_bits, header[0].parse::<usize>().unwrap());
        assert_eq!(
            budget.main_bits + 8 * budget.capacity_bytes,
            header[1].parse::<usize>().unwrap()
        );
        let calibration = Calibration {
            center: header[2].parse().unwrap(),
            bit_scale: header[3].parse().unwrap(),
            distortion_scale: header[4].parse().unwrap(),
        };
        let price = header[6].parse().unwrap();
        let mut units = Vec::new();
        let mut reference = Vec::new();
        assert_eq!(
            config.channels().count() * 2,
            header[7].parse::<usize>().unwrap()
        );
        for _ in 0..config.channels().count() * 2 {
            let line = lines.next().unwrap();
            if line == "inactive" {
                units.push(Unit {
                    block: Block::Long,
                    bands: vec![],
                });
                reference.push(None);
                continue;
            }
            let u = fields(line, "U");
            let block = match u[0] {
                "0" => Block::Long,
                "1" => Block::Start,
                "2" => Block::Short,
                "3" => Block::Stop,
                _ => panic!("unknown block {line}"),
            };
            let bands = (0..u[1].parse::<usize>().unwrap())
                .map(|_| read_band(lines.next().unwrap()))
                .collect();
            units.push(Unit { block, bands });
            reference.push(Some(fields(lines.next().unwrap(), "X")));
        }
        let frame = Frame::analyze(config, index as u64, budget, calibration, &units).unwrap();
        let prices: Vec<f64> = fields(lines.next().unwrap(), "prices")
            .iter()
            .map(|v| v.parse().unwrap())
            .collect();
        assert_eq!(frame.prices(), prices, "{context}");
        assert_eq!(
            frame.next_center(),
            header[5].parse::<f64>().unwrap(),
            "{context}"
        );
        let expected = fields(lines.next().unwrap(), "curve");
        assert_eq!(
            frame.curve().points().len() * 2,
            expected.len(),
            "{context}"
        );
        for (i, p) in frame.curve().points().enumerate() {
            assert_eq!(
                p.bits,
                expected[2 * i].parse::<u16>().unwrap(),
                "{context} point {i}"
            );
            compare_distortion(p.distortion, expected[2 * i + 1], &context);
            points += 1;
        }
        let result = frame.quantize_at(price).unwrap();
        assert_eq!(result.units.len(), reference.len());
        for (j, (r, actual)) in reference.iter().zip(&result.units).enumerate() {
            let Some(r) = r else {
                assert_eq!(actual.bits, 0);
                assert_eq!(actual.lines, [0; 576]);
                continue;
            };
            total += 1;
            compare_unit(actual, r, &format!("{context} unit {j}"));
        }
        visit(frame);
        // Only the padding phase advances during lookahead analysis.
        reservoir.commit(budget.main_bits, false).unwrap();
    }
    assert!(total > 0);
    (points, total)
}

#[test]
fn curves_and_quantization_match_flame() {
    let mut frames = 0;
    let mut points = 0;
    let mut active = 0;
    for hz in [44100, 48000] {
        for channels in [Mono, Stereo] {
            for kbps in [
                32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
            ] {
                if let Ok(config) = Config::new(hz, channels, kbps) {
                    let (p, u) = check(config, 64, drop);
                    frames += 64;
                    points += p;
                    active += u;
                }
            }
        }
    }
    assert_eq!(frames, 48 * 64);
    eprintln!("Compared {frames} frames, {points} curve points and {active} active units");
}

// Keep the budget search independent. Ask fq_search/fq_realize to replay
// its exact prices, without giving Rust any of FLAME's quantizer decisions.
#[test]
fn replay_rust_budget_prices_in_flame() {
    const COUNT: usize = 16;
    for (hz, channels, kbps) in [(44100, Stereo, 96), (48000, Mono, 64), (44100, Stereo, 320)] {
        let config = Config::new(hz, channels, kbps).unwrap();
        let mut frames = Vec::new();
        check(config, COUNT, |f| frames.push(f));
        let curves: Vec<_> = frames.iter().map(|f| f.curve().clone()).collect();
        let mut reservoir = Reservoir::new(config);
        let mut last = 0.0;
        let mut results = vec![];
        let mut prices = vec![];
        for (i, f) in frames.iter().enumerate() {
            let plan = reservoir.plan(&curves[i..], last, None).unwrap();
            let q = f.quantize(&plan, reservoir.frame().available_bits).unwrap();
            reservoir.commit(q.bits, false).unwrap();
            last = q.log2_lambda;
            prices.push(last.to_string());
            results.push(q);
        }
        let mut command = trace_command(COUNT);
        command.env("TRACE_PRICES", prices.join(" "));
        let pcm = signal::signal(config, SAMPLES_PER_FRAME * COUNT);
        let output = oracle::run(command, config, &pcm);
        let trace = String::from_utf8(output.stderr).unwrap();
        let mut lines = trace.lines();
        for (i, q) in results.iter().enumerate() {
            let header = fields(lines.find(|s| s.starts_with("Q ")).unwrap(), "Q");
            assert_eq!(q.log2_lambda, header[6].parse::<f64>().unwrap());
            for (j, u) in q.units.iter().enumerate() {
                let line = lines
                    .find(|s| s.starts_with("X ") || *s == "inactive")
                    .unwrap();
                if line == "inactive" {
                    assert_eq!(u.bits, 0);
                } else {
                    compare_unit(
                        u,
                        &fields(line, "X"),
                        &format!("{config:?} frame {i} unit {j}"),
                    );
                }
            }
        }
    }
}

#[test]
fn rdoq_and_lookahead() {
    let (mut frames, mut active, mut changed) = (0, 0, 0);
    for hz in [44100, 48000] {
        for channels in [Mono, Stereo] {
            for kbps in [
                32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
            ] {
                if let Ok(config) = Config::new(hz, channels, kbps) {
                    let (f, a, c) = compare_rdoq(config);
                    frames += f;
                    active += a;
                    changed += c;
                }
            }
        }
    }
    assert_eq!(frames, 48 * 54);
    assert!(changed > 0);
    eprintln!(
        "Compared {frames} optimized frames and {active} active units, {changed} altered by coefficient RDOQ"
    );
}

fn compare_rdoq(config: Config) -> (usize, usize, usize) {
    let count = 54;
    let pcm = signal::signal(config, SAMPLES_PER_FRAME * count);
    let mut command = trace_command(count);
    command.env("TRACE_BITSTREAM", "1");
    let output = oracle::run(command, config, &pcm);
    assert!(oracle::cli(config, &pcm) == output.stdout);
    let trace = String::from_utf8(output.stderr).unwrap();
    let mut lines = trace.lines();
    let mut reservoir = Reservoir::new(config);
    // Use the reference's input frontiers to isolate planning and the solver
    // from floating-point differences in the PCM analysis. Rust maintains
    // its own reservoir, price history and two-stage search calibration.
    let curves: Vec<_> = trace
        .lines()
        .filter(|l| l.starts_with("curve "))
        .map(|l| {
            let v = fields(l, "curve");
            let points: Vec<_> = v
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| Point {
                    bits: p[0].parse().unwrap(),
                    distortion: p[1].parse().unwrap(),
                })
                .collect();
            Curve::new(&points).unwrap()
        })
        .collect();
    let mut total = 0;
    let mut changed = 0;
    let mut outputs = trace.lines().filter(|l| {
        l.starts_with("plan ") || l.starts_with("S ") || l.starts_with("W ") || l.starts_with("V ")
    });
    let mut solver = Solver::default();
    let mut feedback = granule_mp3::quantize::Feedback::default();
    let mut last_price = 0.;
    for index in 0..count {
        let mid_side = fields(lines.find(|s| s.starts_with("T ")).unwrap(), "T")[1] == "2";
        let header = fields(lines.find(|s| s.starts_with("Q ")).unwrap(), "Q");
        let calibration = Calibration {
            center: header[2].parse().unwrap(),
            bit_scale: header[3].parse().unwrap(),
            distortion_scale: header[4].parse().unwrap(),
        };
        let price = header[6].parse().unwrap();
        let mut units = Vec::new();
        let mut reference = Vec::new();
        let mut steady = [0; 4];
        for mask in &mut steady[..config.channels().count() * 2] {
            let line = lines.next().unwrap();
            if line == "inactive" {
                units.push(Unit {
                    block: Block::Long,
                    bands: vec![],
                });
                reference.push(None);
                continue;
            }
            let u = fields(line, "U");
            *mask = u[2].parse().unwrap();
            let block = [Block::Long, Block::Start, Block::Short, Block::Stop]
                [u[0].parse::<usize>().unwrap()];
            let bands = (0..u[1].parse::<usize>().unwrap())
                .map(|_| read_band(lines.next().unwrap()))
                .collect();
            units.push(Unit { block, bands });
            let raw = fields(lines.next().unwrap(), "X");
            let r = fields(lines.next().unwrap(), "R");
            reference.push(Some((raw, r)));
        }
        let budget = reservoir.frame();
        let mut f = Frame::analyze(config, index as u64, budget, calibration, &units).unwrap();
        let mode = if config.channels() == Mono {
            Mode::Mono
        } else if mid_side {
            Mode::MidSide
        } else {
            Mode::LeftRight
        };
        let ctx = format!("{config:?} frame {index}");
        let expected = fields(outputs.next().unwrap(), "plan");
        assert_eq!(
            reservoir.saved_bytes() * 8,
            expected[3].parse::<usize>().unwrap(),
            "{ctx}"
        );
        let plan = reservoir
            .plan(&curves[index..=index + DEFAULT_LOOKAHEAD], last_price, None)
            .unwrap();
        assert_eq!(
            plan.target_bits,
            expected[6].parse::<usize>().unwrap(),
            "{ctx}"
        );
        let result = f.rdoq_at(price, mode).unwrap();
        for (j, (u, r)) in result.units.iter().zip(reference).enumerate() {
            let Some((raw, r)) = r else {
                assert_eq!(u.bits, 0);
                continue;
            };
            total += 1;
            changed += usize::from(raw[raw.len() - 576..] != r[2..]);
            assert_eq!(
                u.bits,
                r[0].parse::<usize>().unwrap(),
                "{ctx} RDOQ unit {j}"
            );
            compare_distortion(u.distortion, r[1], &ctx);
            assert_eq!(r.len(), 578);
            for (k, (&x, y)) in u.lines.iter().zip(&r[2..]).enumerate() {
                assert_eq!(x, y.parse::<i16>().unwrap(), "{ctx} RDOQ unit {j} line {k}");
            }
        }
        feedback.apply(&mut f, steady);
        let q = solver
            .quantize(&mut f, mode, &plan, budget.available_bits)
            .unwrap();
        let h = fields(outputs.next().unwrap(), "S");
        assert_eq!(h[2].parse::<usize>().unwrap(), DEFAULT_LOOKAHEAD);
        let price = h[0].parse::<f64>().unwrap();
        assert!(
            (price - q.log2_lambda).abs() < 1e-3,
            "{ctx} price {price} vs {}",
            q.log2_lambda
        );
        compare_distortion(q.distortion, h[1], &ctx);
        let w = fields(outputs.next().unwrap(), "W");
        assert_eq!(q.bits, w[1].parse::<usize>().unwrap(), "{ctx}");
        for (j, u) in q.units.iter().enumerate() {
            let v = fields(outputs.next().unwrap(), "V");
            assert_eq!(
                u.bits,
                v[8].parse::<usize>().unwrap(),
                "{ctx} final unit {j}"
            );
            if !units[j].bands.is_empty() {
                let meta = [
                    u.block as u8,
                    u.global_gain,
                    u.scalefac_scale as u8,
                    u.preflag as u8,
                    u.scalefac_compress,
                    u.subblock_gain[0],
                    u.subblock_gain[1],
                    u.subblock_gain[2],
                ];
                assert_eq!(
                    meta,
                    std::array::from_fn(|k| v[k].parse::<u8>().unwrap()),
                    "{ctx} final unit {j}"
                );
                let sf: Vec<_> = v[9..v.len() - 576]
                    .iter()
                    .map(|x| x.parse::<u8>().unwrap())
                    .collect();
                assert_eq!(u.scalefactors, sf, "{ctx} final unit {j}");
            }
            for (k, (&x, y)) in u.lines.iter().zip(&v[v.len() - 576..]).enumerate() {
                assert_eq!(
                    x,
                    y.parse::<i16>().unwrap(),
                    "{ctx} final unit {j} line {k}"
                );
            }
        }
        feedback.observe(&f, &q);
        last_price = q.log2_lambda;
        reservoir.commit(q.bits, false).unwrap();
    }
    (count, total, changed)
}
