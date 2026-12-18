// SPDX-License-Identifier: LGPL-2.0-or-later
#[path = "../support/signal.rs"]
mod signal;

use flame_reference::encode;
use granule_mp3::{Channels, Config, inspect};
use std::time::Instant;

fn main() {
    const SECONDS: usize = 10;
    println!("FLAME reference, 44.1 kHz, {SECONDS} s synthetic PCM, median of 5 runs after warmup");
    for (channels, kbps) in [
        (Channels::Mono, 64),
        (Channels::Stereo, 64),
        (Channels::Stereo, 96),
        (Channels::Stereo, 128),
    ] {
        let config = Config::new(44100, channels, kbps).unwrap();
        let pcm = signal::signal(config, 44100 * SECONDS);
        let baseline = encode(config, &pcm).unwrap();
        let info = inspect(config, &baseline).unwrap();
        let mut times = [0.0; 5];
        for elapsed in &mut times {
            let start = Instant::now();
            let out = encode(config, &pcm).unwrap();
            *elapsed = start.elapsed().as_secs_f64();
            assert!(out == baseline, "non-deterministic output for {config:?}");
        }
        times.sort_by(f64::total_cmp);
        let t = times[2];
        println!(
            "{channels:?} {kbps:3} kbps   {:6.1} ms   {:6.1}x realtime   {} bytes   {} frames",
            t * 1000.0,
            SECONDS as f64 / t,
            baseline.len(),
            info.frames
        );
    }
}
