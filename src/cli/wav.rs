// SPDX-License-Identifier: LGPL-2.0-or-later
//! Streaming RIFF reader for 16-bit integer PCM. Skip metadata without seeking.
use granule_mp3::Channels;
use std::io::{self, Read};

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

pub fn header(input: &mut impl Read) -> io::Result<(u32, Channels, u64)> {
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
        let padded = len + len % 2;
        remaining = remaining
            .checked_sub(8 + padded)
            .ok_or_else(|| invalid("invalid WAV chunk size (use --raw for unbounded PCM pipes)"))?;
        match &id {
            b"fmt " => {
                if format.is_some() || len < 16 {
                    return Err(invalid("invalid WAV format chunk"));
                }
                let encoding = u16::from_le_bytes(read(input)?);
                let count = u16::from_le_bytes(read(input)?);
                let rate = u32::from_le_bytes(read(input)?);
                let bytes_per_second = u32::from_le_bytes(read(input)?);
                let alignment = u16::from_le_bytes(read(input)?);
                let bits = u16::from_le_bytes(read(input)?);
                if encoding != 1 || bits != 16 {
                    return Err(invalid("expected 16-bit integer PCM WAV (format 1)"));
                }
                let channels = match count {
                    1 => Channels::Mono,
                    2 => Channels::Stereo,
                    _ => return Err(invalid("expected mono or stereo WAV")),
                };
                if alignment != 2 * count
                    || rate.checked_mul(alignment.into()) != Some(bytes_per_second)
                {
                    return Err(invalid("inconsistent WAV sample layout"));
                }
                format = Some((rate, channels));
                skip(input, padded - 16)?;
            }
            b"data" => {
                let (rate, channels) =
                    format.ok_or_else(|| invalid("missing WAV format before audio data"))?;
                if len == 0 || !len.is_multiple_of(2 * channels.count() as u64) {
                    return Err(invalid("empty or incomplete WAV audio data"));
                }
                return Ok((rate, channels, len));
            }
            _ => skip(input, padded)?,
        }
    }
    Err(invalid("missing WAV audio data"))
}
