// SPDX-License-Identifier: LGPL-2.0-or-later
use crate::{BITRATES, Channels, Config};
use std::{error::Error, fmt};

/// Summary of a complete tag-free recording returned by [inspect].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamInfo {
    /// Total MP3 frame count, including delay and padding.
    pub frames: usize,
    /// Frames containing the extra byte used for fractional frame lengths.
    pub padded_frames: usize,
    /// Largest backward reference into the bit reservoir, in bytes.
    pub max_main_data_begin: usize,
}

/// First structural problem found while scanning a recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameError {
    /// Zero-based byte offset of the offending frame.
    pub offset: usize,
    /// Description of the failed check.
    pub reason: &'static str,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid MP3 at byte {}: {}", self.offset, self.reason)
    }
}

impl Error for FrameError {}

/// Check a complete, tag-free CBR stream against the requested profile.
/// Inspects frame boundaries, headers and reservoir offsets without decoding audio.
///
/// # Errors
/// Returns [FrameError] for an empty stream, invalid framing, a mismatched
/// profile or a reservoir offset pointing before the start of the stream.
pub fn inspect(config: Config, data: &[u8]) -> Result<StreamInfo, FrameError> {
    let mut info = StreamInfo {
        frames: 0,
        padded_frames: 0,
        max_main_data_begin: 0,
    };
    let mut offset = 0;
    let mut history = 0;
    if data.is_empty() {
        return Err(FrameError {
            offset,
            reason: "empty stream",
        });
    }
    while offset < data.len() {
        let error = |reason| FrameError { offset, reason };
        let rest = &data[offset..];
        let h = rest.get(..4).ok_or_else(|| error("incomplete header"))?;
        if h[0] != 0xff || h[1] & 0xfe != 0xfa {
            return Err(error("expected MPEG-1 Layer III sync"));
        }
        let index = usize::from(h[2] >> 4);
        if index == 0 || BITRATES.get(index - 1) != Some(&config.kbps()) {
            return Err(error("unexpected bitrate"));
        }
        let rate = [44100, 48000, 32000, 0][usize::from(h[2] >> 2 & 3)];
        if rate != config.sample_rate() {
            return Err(error("unexpected sample rate"));
        }
        let mono = h[3] >> 6 == 3;
        if mono != (config.channels() == Channels::Mono) {
            return Err(error("unexpected channel count"));
        }
        let pad = usize::from(h[2] >> 1 & 1);
        let len = config.frame_bytes() + pad;
        let frame = rest.get(..len).ok_or_else(|| error("incomplete frame"))?;
        let side = if h[1] & 1 == 0 { 6 } else { 4 }; // Optional 16-bit CRC.
        let back = usize::from(u16::from_be_bytes([frame[side], frame[side + 1]]) >> 7);
        if back > history {
            return Err(error("reservoir points before stream start"));
        }
        history = (back + len - side - if mono { 17 } else { 32 }).min(511);
        info.frames += 1;
        info.padded_frames += pad;
        info.max_main_data_begin = info.max_main_data_begin.max(back);
        offset += len;
    }
    Ok(info)
}
