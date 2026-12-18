// SPDX-License-Identifier: LGPL-2.0-or-later
use granule_mp3::{Channels, Config};
use std::io::Write;
use std::process::{Command, Output, Stdio};

/// Use the upstream frontend as a separate oracle for input layout and flushing.
pub fn cli(config: Config, pcm: &[i16]) -> Vec<u8> {
    run(Command::new(env!("FLAME_CLI")), config, pcm).stdout
}

pub fn run(mut command: Command, config: Config, pcm: &[i16]) -> Output {
    let mode = if config.channels() == Channels::Mono {
        "m"
    } else {
        "j"
    };
    command.args([
        "--silent",
        "--noreplaygain",
        "-t",
        "--cbr",
        "-q",
        "2",
        "-m",
        mode,
        "-b",
        &config.kbps().to_string(),
    ]);
    if config.input_sample_rate() == config.sample_rate() {
        command.args(["--resample", &config.sample_rate().to_string()]);
    }
    let mut child = command
        .args([
            "-r",
            "-s",
            &config.input_sample_rate().to_string(),
            "--signed",
            "--little-endian",
            "--bitwidth",
            "16",
            "-",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let bytes: Vec<_> = pcm.iter().flat_map(|x| x.to_le_bytes()).collect();
    let writer = std::thread::spawn(move || stdin.write_all(&bytes));
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}
