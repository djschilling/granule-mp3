// SPDX-License-Identifier: LGPL-2.0-or-later
//! Pinned FLAME C reference for differential testing. Produces raw CBR
//! frames without ID3 or Info tags. Finalization is mandatory.
mod ffi;

use granule_mp3::{Channels, Config};
use std::{ffi::c_void, fmt, ptr::NonNull, sync::Mutex};

// The fork initializes process-wide lookup tables lazily without synchronization.
// Lock individual calls so that multiple encoders can coexist on one thread.
static LIBRARY: Mutex<()> = Mutex::new(());
const CHUNK: usize = 4096; // PCM samples per channel
// LAME_FLAME_FLUSH_BUFFER_SIZE includes the normal flush buffer plus one
// maximum-size frame per lookahead slot (320 kbit/s at 32 kHz).
const CAPACITY: usize = 7200 + granule_mp3::DEFAULT_LOOKAHEAD * 1441;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Allocation,
    IncompleteStereoPair,
    Library { operation: &'static str, code: i32 },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Allocation => f.write_str("lame_init returned null"),
            Self::IncompleteStereoPair => f.write_str("expected interleaved left/right pairs"),
            Self::Library { operation, code } => write!(f, "FLAME {operation} failed ({code})"),
        }
    }
}

impl std::error::Error for Error {}

fn check(operation: &'static str, code: i32) -> Result<usize, Error> {
    usize::try_from(code).map_err(|_| Error::Library { operation, code })
}

/// A single reference stream. Dropping it releases C state without flushing.
#[must_use = "call finish to retrieve the lookahead queue"]
pub struct Encoder {
    handle: NonNull<c_void>,
    channels: Channels,
    scratch: Vec<u8>,
}

impl Encoder {
    pub fn new(config: Config) -> Result<Self, Error> {
        let handle = {
            let _guard = LIBRARY.lock().unwrap();
            // SAFETY: no preconditions. A successful allocation is owned by Self.
            NonNull::new(unsafe { ffi::lame_init() }).ok_or(Error::Allocation)?
        };
        let encoder = Self {
            handle,
            channels: config.channels(),
            scratch: vec![0; CAPACITY],
        };
        let g = handle.as_ptr();
        let hz = i32::try_from(config.input_sample_rate()).map_err(|_| Error::Library {
            operation: "input rate",
            code: -1,
        })?;
        let mode = match config.channels() {
            Channels::Mono => 3,
            Channels::Stereo => 1, // JOINT_STEREO
        };
        let _guard = LIBRARY.lock().unwrap();
        // SAFETY: g is a live, exclusively owned handle. The option name is
        // NUL-terminated. On any failure the guard drops before the encoder.
        unsafe {
            check("input rate", ffi::lame_set_in_samplerate(g, hz))?;
            // Let the upstream preset choose the target for high-rate PCM.
            if config.sample_rate() == config.input_sample_rate() {
                check("output rate", ffi::lame_set_out_samplerate(g, hz))?;
            }
            check(
                "channels",
                ffi::lame_set_num_channels(g, config.channels().count() as i32),
            )?;
            check("mode", ffi::lame_set_mode(g, mode))?;
            check("CBR", ffi::lame_set_VBR(g, 0))?;
            check("bitrate", ffi::lame_set_brate(g, config.kbps().into()))?;
            check("quality", ffi::lame_set_quality(g, 2))?;
            check("Info tag", ffi::lame_set_bWriteVbrTag(g, 0))?;
            ffi::lame_set_write_id3tag_automatic(g, 0);
            check(
                "enabled",
                ffi::lame_set_flame_option(g, c"enabled".as_ptr(), 1.0),
            )?;
            check("init", ffi::lame_init_params(g))?;
        }
        Ok(encoder)
    }

    /// Append encoded bytes to out. Accepts mono or LR-interleaved signed
    /// 16-bit PCM. Initial calls can produce zero bytes due to lookahead.
    /// Discard the stream after a library error.
    pub fn push(&mut self, pcm: &[i16], out: &mut Vec<u8>) -> Result<(), Error> {
        let channels = self.channels.count();
        if !pcm.len().is_multiple_of(channels) {
            return Err(Error::IncompleteStereoPair);
        }
        let g = self.handle.as_ptr();
        for input in pcm.chunks(CHUNK * channels) {
            let n = (input.len() / channels) as i32;
            let buf = self.scratch.as_mut_ptr();
            let written = {
                let _guard = LIBRARY.lock().unwrap();
                // SAFETY: n is bounded by CHUNK. Both buffers live through
                // the call and are disjoint. The interleaved C API takes a
                // mutable pointer but the pinned implementation only reads
                // PCM via lame_encode_buffer_template (const void pointers).
                unsafe {
                    match self.channels {
                        Channels::Mono => ffi::lame_encode_buffer(
                            g,
                            input.as_ptr(),
                            input.as_ptr(),
                            n,
                            buf,
                            CAPACITY as i32,
                        ),
                        Channels::Stereo => ffi::lame_encode_buffer_interleaved(
                            g,
                            input.as_ptr().cast_mut(),
                            n,
                            buf,
                            CAPACITY as i32,
                        ),
                    }
                }
            };
            out.extend_from_slice(&self.scratch[..check("encode", written)?]);
        }
        Ok(())
    }

    /// Emit all remaining frames and consume the handle, preventing double flush.
    pub fn finish(mut self, out: &mut Vec<u8>) -> Result<(), Error> {
        let written = {
            let _guard = LIBRARY.lock().unwrap();
            // SAFETY: handle still live, exclusive scratch buffer of CAPACITY bytes.
            unsafe {
                ffi::lame_encode_flush(
                    self.handle.as_ptr(),
                    self.scratch.as_mut_ptr(),
                    CAPACITY as i32,
                )
            }
        };
        out.extend_from_slice(&self.scratch[..check("flush", written)?]);
        Ok(())
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        let _guard = LIBRARY.lock().unwrap();
        // SAFETY: the unique owner closes this handle exactly once.
        unsafe { ffi::lame_close(self.handle.as_ptr()) };
    }
}

/// Encode a complete signed 16-bit PCM recording into tag-free MP3 frames.
pub fn encode(config: Config, pcm: &[i16]) -> Result<Vec<u8>, Error> {
    let mut encoder = Encoder::new(config)?;
    let mut out = Vec::new();
    encoder.push(pcm, &mut out)?;
    encoder.finish(&mut out)?;
    Ok(out)
}
