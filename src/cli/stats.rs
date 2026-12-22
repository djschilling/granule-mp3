// SPDX-License-Identifier: LGPL-2.0-or-later
use crate::Job;
use granule_mp3::Config;
use std::fmt::Write;
use std::time::Duration;

pub struct Stats {
    pub config: Config,
    pub serial: bool,
    pub samples: u64,
    pub bytes: u64,
    pub elapsed: Duration,
}

// JSON string literals differ from Rust debug strings for control characters.
// Escape paths and diagnostics so every result occupies exactly one line.
fn quote(text: &str) -> String {
    let mut value = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => {
                value.push('\\');
                value.push(c);
            }
            '\0'..='\u{1f}' => write!(value, "\\u{:04x}", c as u32).unwrap(),
            _ => value.push(c),
        }
    }
    value.push('"');
    value
}

fn paths(job: &Job) -> String {
    format!(
        r#""input":{},"output":{}"#,
        quote(&job.input.to_string_lossy()),
        quote(&job.output.to_string_lossy())
    )
}

pub fn error(job: Option<&Job>, message: &str) {
    let fields = job
        .map(|job| format!("{},", paths(job)))
        .unwrap_or_default();
    eprintln!(r#"{{{fields}"ok":false,"error":{}}}"#, quote(message));
}

impl Stats {
    pub fn print(&self, job: &Job, json: bool) {
        let hz = self.config.input_sample_rate();
        let rate = self.config.sample_rate();
        let channels = self.config.channels().count();
        let kbps = self.config.kbps();
        let mode = if self.serial { "serial" } else { "parallel" };
        let samples = self.samples;
        let bytes = self.bytes;
        let seconds = samples as f64 / f64::from(hz);
        let elapsed = self.elapsed.as_secs_f64().max(1e-9);
        let speed = seconds / elapsed;
        if json {
            eprintln!(
                concat!(
                    r#"{{{},"ok":true,"mode":"{}","samples_per_channel":{},"duration_seconds":{},"#,
                    r#""input_hz":{},"output_hz":{},"channels":{},"bitrate_kbps":{},"#,
                    r#""output_bytes":{},"elapsed_seconds":{},"speed":{}}}"#
                ),
                paths(job),
                mode,
                samples,
                seconds,
                hz,
                rate,
                channels,
                kbps,
                bytes,
                elapsed,
                speed
            );
        } else {
            eprintln!(
                "{mode}, {samples} samples/channel, {seconds:.3} s, {hz} -> {rate} Hz, {channels} ch, {kbps} kbit/s, {bytes} bytes, {elapsed:.3} s elapsed, {speed:.2}x realtime"
            );
        }
    }
}
