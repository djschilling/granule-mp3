// SPDX-License-Identifier: LGPL-2.0-or-later
//! One streaming encoder per WebAssembly instance. The host writes only to the
//! advertised input buffer and copies each result before calling another export.
#![cfg(target_arch = "wasm32")]

mod metadata;

use granule_mp3::{Channels, Config, Encoder, metadata::gapless_frame, wav};
use std::cell::RefCell;
use std::io::Cursor;
use wav::Format;

const CAPACITY: usize = 1024 * 1024;

#[derive(Clone, Copy)]
struct Audio {
    hz: u32,
    channels: Channels,
    format: Format,
    bytes: u64,
}

struct Stream {
    encoder: Encoder,
    channels: Channels,
    // A WAV fixes the format up front. Live PCM declares it per block.
    wav_format: Option<Format>,
    // Count sample times, independent of the width of each PCM block.
    remaining: Option<u64>,
}

struct Session {
    input: Vec<u8>,
    tag: Vec<u8>,
    output: Vec<u8>,
    pcm: Vec<f32>,
    audio: Option<Audio>,
    stream: Option<Stream>,
}

thread_local! {
    static SESSION: RefCell<Session> = RefCell::new(Session {
        input: vec![0; CAPACITY],
        tag: Vec::new(),
        output: Vec::new(),
        pcm: Vec::new(),
        audio: None,
        stream: None,
    });
}

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

// A nonnegative return is the number of output bytes. A negative return
// gives the negated UTF-8 error length. The host never supplies a pointer.
fn run(action: impl FnOnce(&mut Session) -> Result<()>) -> i32 {
    SESSION.with_borrow_mut(|s| {
        s.output.clear();
        match action(s) {
            Ok(()) => s.output.len() as i32,
            Err(error) => {
                s.stream = None;
                s.output = error.to_string().into_bytes();
                -(s.output.len() as i32)
            }
        }
    })
}

// SAFETY: this standalone module owns all exported granule_* symbol names.
// No native libraries or other host symbols are linked into this cdylib.
#[unsafe(no_mangle)]
pub extern "C" fn granule_capacity() -> usize {
    CAPACITY
}

#[unsafe(no_mangle)]
pub extern "C" fn granule_input() -> *mut u8 {
    SESSION.with_borrow_mut(|s| s.input.as_mut_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn granule_output() -> *const u8 {
    SESSION.with_borrow(|s| s.output.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn granule_probe(size: usize) -> i32 {
    run(|s| {
        s.audio = None;
        s.stream = None;
        let mut reader = Cursor::new(s.input.get(..size).ok_or("Header too large")?);
        let (hz, channels, format, bytes) = wav::header(&mut reader)?;
        let config = Config::for_input(hz, channels, 96)?;
        s.audio = Some(Audio {
            hz,
            channels,
            format,
            bytes,
        });
        let kind = match format {
            Format::S16 => "s16",
            Format::S24 => "s24",
            Format::S24In32 => "s24in32",
            Format::F32 => "f32",
        };
        s.output = format!(
            r#"{{"rate":{hz},"outputRate":{},"channels":{},"format":"{kind}","stride":{},"offset":{},"bytes":{bytes}}}"#,
            config.sample_rate(), channels.count(), channels.count() * format.bytes(), reader.position()
        ).into_bytes();
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn granule_start(kbps: u32, gapless: bool) -> i32 {
    run(|s| {
        let audio = s.audio.ok_or("Read a WAV header first")?;
        let config = Config::for_input(audio.hz, audio.channels, kbps.try_into()?)?;
        let stride = audio.channels.count() * audio.format.bytes();
        let frames = audio.bytes / stride as u64;
        s.start(config, Some(audio.format), Some(frames), gapless)
    })
}

fn pcm_config(hz: u32, channels: u32, kbps: u32) -> Result<Config> {
    let channels = match channels {
        1 => Channels::Mono,
        2 => Channels::Stereo,
        _ => return Err("Expected one or two PCM channels".into()),
    };
    Ok(Config::for_input(hz, channels, kbps.try_into()?)?)
}

// A zero count means the recording length is unknown. The native encoder
// maintains the lookahead, resampler and reservoir for the entire stream.
#[unsafe(no_mangle)]
pub extern "C" fn granule_start_pcm(
    hz: u32,
    channels: u32,
    kbps: u32,
    samples_per_channel: u64,
    gapless: bool,
) -> i32 {
    run(|s| {
        s.audio = None;
        let config = pcm_config(hz, channels, kbps)?;
        let frames = (samples_per_channel != 0).then_some(samples_per_channel);
        s.start(config, None, frames, gapless)
    })
}

impl Session {
    fn start(
        &mut self,
        config: Config,
        wav_format: Option<Format>,
        remaining: Option<u64>,
        gapless: bool,
    ) -> Result<()> {
        if gapless {
            self.output = gapless_frame(
                config,
                remaining.ok_or("Gapless encoding requires a sample count")?,
            )?;
        }
        self.stream = Some(Stream {
            encoder: Encoder::new(config),
            channels: config.channels(),
            wav_format,
            remaining,
        });
        Ok(())
    }

    fn push(&mut self, size: usize, pcm: Option<Format>) -> Result<()> {
        let stream = self.stream.as_mut().ok_or("Start the encoder first")?;
        let format = match (stream.wav_format, pcm) {
            (Some(format), None) | (None, Some(format)) => format,
            _ => return Err("Input does not match the active encoder".into()),
        };
        let stride = stream.channels.count() * format.bytes();
        if !size.is_multiple_of(stride) {
            return Err("Incomplete PCM sample or channel pair".into());
        }
        let block = self.input.get(..size).ok_or("Input block too large")?;
        if let Some(left) = &mut stream.remaining {
            *left = left
                .checked_sub((size / stride) as u64)
                .ok_or("Too many PCM samples")?;
        }
        self.pcm.clear();
        self.pcm.extend(format.decode(block)?);
        stream.encoder.push_f32(&self.pcm, &mut self.output)?;
        Ok(())
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn granule_push(size: usize) -> i32 {
    run(|s| s.push(size, None))
}

#[unsafe(no_mangle)]
pub extern "C" fn granule_push_pcm(size: usize, width: u32) -> i32 {
    run(|s| {
        let format = match width {
            2 => Format::S16,
            4 => Format::F32,
            _ => return Err("Expected signed 16-bit or float32 PCM".into()),
        };
        s.push(size, Some(format))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn granule_finish() -> i32 {
    run(|s| {
        let stream = s.stream.take().ok_or("Start the encoder first")?;
        if stream.remaining.is_some_and(|n| n != 0) {
            return Err(if stream.wav_format.is_some() {
                "Truncated WAV data"
            } else {
                "Incomplete PCM recording"
            }
            .into());
        }
        stream.encoder.finish(&mut s.output)?;
        Ok(())
    })
}

// Live capture knows its length only after the final worklet block.
// The recorder prepends this single frame to the compressed chunks.
#[unsafe(no_mangle)]
pub extern "C" fn granule_info_frame(hz: u32, channels: u32, kbps: u32, samples: u64) -> i32 {
    run(|s| {
        let config = pcm_config(hz, channels, kbps)?;
        s.output = gapless_frame(config, samples)?;
        Ok(())
    })
}
