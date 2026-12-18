// SPDX-License-Identifier: LGPL-2.0-or-later
//! Optional metadata for a complete recording. Write [Tags::id3v2] first,
//! then [gapless_frame], then all audio bytes from the encoder unchanged.
//! If the length is unknown, reserve the frame using one input sample and
//! replace it after encoding. The header length depends only on the profile.
use crate::{BITRATES, Channels, Config, SAMPLES_PER_FRAME};
use std::io::{self, ErrorKind::InvalidInput};

/// UTF-8 fields for an ID3v2.4 tag. Empty fields are omitted.
#[derive(Debug, Default, Clone, Copy)]
pub struct Tags<'a> {
    /// Track title.
    pub title: &'a str,
    /// Artist or performer.
    pub artist: &'a str,
    /// Album or collection.
    pub album: &'a str,
    /// Track number, optionally followed by a slash and the total.
    pub track: &'a str,
    /// Recording year.
    pub year: &'a str,
    /// Genre or content type.
    pub genre: &'a str,
}

fn synchsafe(n: usize) -> [u8; 4] {
    [21, 14, 7, 0].map(|shift| ((n >> shift) & 127) as u8)
}

impl Tags<'_> {
    /// Serialize an ID3v2.4 tag, or return an empty buffer for no tags.
    ///
    /// # Errors
    /// Rejects embedded nulls, invalid years and tags larger than 28 bits allow.
    pub fn id3v2(&self) -> io::Result<Vec<u8>> {
        if !self.year.is_empty()
            && (self.year.len() != 4 || !self.year.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(io::Error::new(InvalidInput, "expected a four-digit year"));
        }
        let mut body = Vec::new();
        for (frame, value) in [
            (b"TIT2", self.title),
            (b"TPE1", self.artist),
            (b"TALB", self.album),
            (b"TRCK", self.track),
            (b"TDRC", self.year),
            (b"TCON", self.genre),
        ] {
            if value.is_empty() {
                continue;
            }
            if value.contains('\0')
                || body.len().saturating_add(11).saturating_add(value.len()) > 0x0fff_ffff
            {
                return Err(io::Error::new(
                    InvalidInput,
                    "invalid or oversized ID3 text",
                ));
            }
            body.extend(frame);
            body.extend(synchsafe(1 + value.len()));
            body.extend([0, 0, 3]); // No flags, UTF-8.
            body.extend(value.as_bytes());
        }
        if body.is_empty() {
            return Ok(body);
        }
        let mut tag = b"ID3\x04\x00\x00".to_vec();
        tag.extend(synchsafe(body.len()));
        tag.extend(body);
        Ok(tag)
    }
}

/// Build a CBR Info frame with a LAME-compatible gapless extension.
/// `input_samples` counts PCM sample times per channel before resampling.
/// Write this frame once before the first audio frame, after any ID3 tag.
/// Exclude both metadata blocks from [crate::inspect].
///
/// # Errors
/// Returns an error for empty input or streams too large for 32-bit Info counts.
pub fn gapless_frame(config: Config, input_samples: u64) -> io::Result<Vec<u8>> {
    if input_samples == 0 {
        return Err(io::Error::new(
            InvalidInput,
            "gapless metadata requires audio",
        ));
    }
    let hz = u128::from(config.sample_rate());
    let samples = (u128::from(input_samples) * hz).div_ceil(config.input_sample_rate().into());
    let frames = samples.div_ceil(SAMPLES_PER_FRAME as u128) + 1;
    let padding = frames * SAMPLES_PER_FRAME as u128 - samples - 576;

    // At low rates the Info fields would not fit in one audio-sized frame.
    // The metadata frame has its own legal bitrate and no reservoir references.
    // Avoid a 192-byte header that can make very short 48 kHz streams
    // look like MPEG transport packets to format probes.
    let rate = config.kbps().max(80);
    let len = (144_000 * u128::from(rate) / hz) as usize;
    let fraction = 144_000 * u128::from(config.kbps()) % hz;
    // The first audio frame is never padded. Match the encoder's slot clock.
    let extra = ((frames - 1) * fraction).div_ceil(hz);
    let bytes = frames * config.frame_bytes() as u128 + extra + len as u128;
    let bytes = u32::try_from(bytes)
        .map_err(|_| io::Error::new(InvalidInput, "MP3 exceeds the 4 GiB Info limit"))?;
    let mut tag = vec![0; len];
    let index = BITRATES.iter().position(|&b| b == rate).unwrap() as u8 + 1;
    let mono = config.channels() == Channels::Mono;
    tag[..4].copy_from_slice(&[
        0xff,
        0xfb,
        index << 4 | if hz == 48000 { 4 } else { 0 },
        if mono { 0xc0 } else { 0 },
    ]);
    let offset = if mono { 21 } else { 36 };
    let info = &mut tag[offset..];
    info[..4].copy_from_slice(b"Info");
    info[7] = 15; // frame count, stream bytes, seek table and quality
    info[8..12].copy_from_slice(&(frames as u32).to_be_bytes());
    info[12..16].copy_from_slice(&bytes.to_be_bytes());
    for (i, slot) in info[16..116].iter_mut().enumerate() {
        *slot = (256 * i / 100) as u8;
    }
    let ext = &mut info[120..156];
    // Readers recognize delay and padding by the LAME prefix.
    ext[..9].copy_from_slice(b"LAMEGran.");
    ext[9] = 1; // CBR
    ext[20] = config.kbps().min(255) as u8;
    ext[21..24].copy_from_slice(&((576u32 << 12) | padding as u32).to_be_bytes()[1..]);
    ext[28..32].copy_from_slice(&bytes.to_be_bytes());
    let mut crc = 0u16;
    for &byte in &tag[..offset + 154] {
        crc ^= u16::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 1 { 0xa001 } else { 0 };
        }
    }
    tag[offset + 154..offset + 156].copy_from_slice(&crc.to_be_bytes());
    Ok(tag)
}
