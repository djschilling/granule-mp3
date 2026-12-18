// SPDX-License-Identifier: LGPL-2.0-or-later
#[path = "../support/oracle.rs"]
mod oracle;
#[path = "../support/signal.rs"]
mod signal;

use granule_mp3::{Channels, Config, inspect};
use std::path::Path;

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures");
    std::fs::create_dir_all(&dir).unwrap();
    for (hz, channels, kbps, name) in [
        (44100, Channels::Stereo, 96, "stereo-44100-96.mp3"),
        (48000, Channels::Mono, 64, "mono-48000-64.mp3"),
    ] {
        let config = Config::new(hz, channels, kbps).unwrap();
        let pcm = signal::signal(config, hz as usize * 2 + 17);
        let data = oracle::cli(config, &pcm);
        let info = inspect(config, &data).unwrap();
        println!("{name} {} bytes {info:?}", data.len());
        std::fs::write(dir.join(name), data).unwrap();
    }
}
