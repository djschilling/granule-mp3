// SPDX-License-Identifier: LGPL-2.0-or-later
// Build with rustc against the same release library as the CLI. Keep
// allocation, worker startup, flushing and teardown inside the timed region.
use granule_mp3::{Channels, Config, Encoder};
use std::time::Instant;

fn encode(config: Config, pcm: &[i16], serial: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    if serial {
        let mut enc = Encoder::new(config);
        enc.push(pcm, &mut bytes).unwrap();
        enc.finish(&mut bytes).unwrap();
    } else {
        let mut enc = Encoder::parallel(config).unwrap();
        enc.push(pcm, &mut bytes).unwrap();
        enc.finish(&mut bytes).unwrap();
    }
    bytes
}

fn main() {
    let mut args = std::env::args().skip(1);
    let hz = args.next().unwrap().parse().unwrap();
    let channels = match args.next().unwrap().as_str() {
        "1" => Channels::Mono,
        "2" => Channels::Stereo,
        _ => panic!("expected 1 or 2 channels"),
    };
    let kbps = args.next().unwrap().parse().unwrap();
    let config = Config::for_input(hz, channels, kbps).unwrap();
    let rounds: usize = args.next().unwrap().parse().unwrap();
    for (index, path) in args.enumerate() {
        let raw = std::fs::read(path).unwrap();
        let pcm: Vec<i16> = raw
            .chunks_exact(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        let expected = encode(config, &pcm, true);
        let mut timings = [Vec::new(), Vec::new()];
        for round in 0..=rounds {
            for turn in 0..2 {
                let mode = (round + turn + index) % 2;
                let start = Instant::now();
                let result = encode(config, &pcm, mode == 0);
                let elapsed = start.elapsed().as_nanos();
                assert!(expected == result, "different output at input {index}");
                if round > 0 {
                    timings[mode].push(elapsed);
                }
            }
        }
        for times in &mut timings {
            times.sort_unstable();
        }
        println!("{} {}", timings[0][rounds / 2], timings[1][rounds / 2]);
    }
}
