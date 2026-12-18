// SPDX-License-Identifier: LGPL-2.0-or-later
//! Streaming RIFF reader for integer and floating-point PCM. Skip metadata without seeking.
use granule_mp3::Channels;
use std::io::{self, Read};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    S16,
    S24,
    S24In32,
    F32,
}

impl Format {
    pub fn bytes(self) -> usize {
        match self {
            Self::S16 => 2,
            Self::S24 => 3,
            Self::S24In32 | Self::F32 => 4,
        }
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn read<const N: usize>(input: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    input.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn skip(input: &mut impl Read, len: u64) -> io::Result<()> {
    if io::copy(&mut input.take(len), &mut io::sink())? != len {
        return Err(invalid("truncated WAV chunk"));
    }
    Ok(())
}

pub fn header(input: &mut impl Read) -> io::Result<(u32, Channels, Format, u64)> {
    let riff = read::<12>(input)?;
    if &riff[..4] != b"RIFF" || &riff[8..] != b"WAVE" {
        return Err(invalid("expected a RIFF/WAVE file (use --raw for PCM)"));
    }
    let size = u32::from_le_bytes(riff[4..8].try_into().unwrap());
    let mut remaining = u64::from(size).saturating_sub(4);
    let mut format = None;
    while remaining >= 8 {
        let id = read::<4>(input)?;
        let len = u64::from(u32::from_le_bytes(read(input)?));
        // Some writers omit the last pad byte for odd-sized mono 24-bit data.
        let padded = if id == *b"data" && remaining == len + 8 {
            len
        } else {
            len + len % 2
        };
        remaining = remaining
            .checked_sub(8 + padded)
            .ok_or_else(|| invalid("invalid WAV chunk size (use --raw for unbounded PCM pipes)"))?;
        match &id {
            b"fmt " => {
                if format.is_some() || len < 16 {
                    return Err(invalid("invalid WAV format chunk"));
                }
                let mut encoding = u16::from_le_bytes(read(input)?);
                let count = u16::from_le_bytes(read(input)?);
                let rate = u32::from_le_bytes(read(input)?);
                let bytes_per_second = u32::from_le_bytes(read(input)?);
                let alignment = u16::from_le_bytes(read(input)?);
                let bits = u16::from_le_bytes(read(input)?);
                let (valid, consumed) = if encoding == 0xfffe {
                    if len < 40 {
                        return Err(invalid("truncated extensible WAV format"));
                    }
                    let ext = read::<24>(input)?;
                    let size = u16::from_le_bytes([ext[0], ext[1]]);
                    if size < 22
                        || 18 + u64::from(size) > len
                        || ext[10..] != [0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71]
                    {
                        return Err(invalid("invalid extensible WAV subtype"));
                    }
                    encoding = u16::from_le_bytes([ext[8], ext[9]]);
                    (u16::from_le_bytes([ext[2], ext[3]]), 40)
                } else {
                    (bits, 16)
                };
                let layout = match (encoding, bits, valid) {
                    (1, 16, 16) => Format::S16,
                    (1, 24, 24) => Format::S24,
                    (1, 32, 24) => Format::S24In32,
                    (3, 32, 32) => Format::F32,
                    _ => return Err(invalid("expected 16/24-bit PCM or 32-bit float WAV")),
                };
                let channels = match count {
                    1 => Channels::Mono,
                    2 => Channels::Stereo,
                    _ => return Err(invalid("expected mono or stereo WAV")),
                };
                if alignment != layout.bytes() as u16 * count
                    || rate.checked_mul(alignment.into()) != Some(bytes_per_second)
                {
                    return Err(invalid("inconsistent WAV sample layout"));
                }
                format = Some((rate, channels, layout));
                skip(input, padded - consumed)?;
            }
            b"data" => {
                let (rate, channels, layout) =
                    format.ok_or_else(|| invalid("missing WAV format before audio data"))?;
                if len == 0 || !len.is_multiple_of((layout.bytes() * channels.count()) as u64) {
                    return Err(invalid("empty or incomplete WAV audio data"));
                }
                return Ok((rate, channels, layout, len));
            }
            _ => skip(input, padded)?,
        }
    }
    Err(invalid("missing WAV audio data"))
}
