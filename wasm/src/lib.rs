// SPDX-License-Identifier: LGPL-2.0-or-later
//! One streaming encoder per WebAssembly instance. The host writes only to the
//! advertised input buffer and copies each result before calling another export.
#![cfg(target_arch = "wasm32")]

#[path = "../../src/cli/wav.rs"]
mod wav;

use granule_mp3::{Channels, Config, Encoder, metadata::gapless_frame};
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

struct Session {
    input: Vec<u8>,
    output: Vec<u8>,
    pcm: Vec<f32>,
    audio: Option<Audio>,
    encoder: Option<Encoder>,
    remaining: u64,
}

thread_local! {
    static SESSION: RefCell<Session> = RefCell::new(Session {
        input: vec![0; CAPACITY],
        output: Vec::new(),
        pcm: Vec::new(),
        audio: None,
        encoder: None,
        remaining: 0,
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
                s.encoder = None;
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
        s.encoder = None;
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
        if gapless {
            s.output = gapless_frame(config, audio.bytes / stride as u64)?;
        }
        s.remaining = audio.bytes;
        s.encoder = Some(Encoder::new(config));
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn granule_push(size: usize) -> i32 {
    run(|s| {
        let audio = s.audio.ok_or("Read a WAV header first")?;
        let encoder = s.encoder.as_mut().ok_or("Start the encoder first")?;
        let width = audio.format.bytes();
        if size as u64 > s.remaining || !size.is_multiple_of(audio.channels.count() * width) {
            return Err("Invalid WAV block length".into());
        }
        let block = s.input.get(..size).ok_or("Input block too large")?;
        // Normalization by powers of two preserves every 16- and 24-bit value.
        s.pcm.clear();
        s.pcm
            .extend(block.chunks_exact(width).map(|b| match audio.format {
                Format::S16 => f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.,
                Format::S24 | Format::S24In32 => {
                    let v = &b[width - 3..];
                    (i32::from_le_bytes([0, v[0], v[1], v[2]]) >> 8) as f32 / 8388608.
                }
                Format::F32 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            }));
        encoder.push_f32(&s.pcm, &mut s.output)?;
        s.remaining -= size as u64;
        Ok(())
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn granule_finish() -> i32 {
    run(|s| {
        let encoder = s.encoder.take().ok_or("Start the encoder first")?;
        if s.remaining != 0 {
            return Err("Truncated WAV data".into());
        }
        encoder.finish(&mut s.output)?;
        Ok(())
    })
}
