// SPDX-License-Identifier: LGPL-2.0-or-later
//! Streaming RIFF and RF64 reader for integer and floating-point PCM. Skip metadata without seeking.
use crate::Channels;
use std::io::{self, Read};

/// Little-endian PCM storage in the WAV data chunk.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    /// Signed 16-bit integers.
    S16,
    /// Packed signed 24-bit integers.
    S24,
    /// Signed 24-bit integers left-aligned in 32 bits.
    S24In32,
    /// IEEE 754 single-precision floats.
    F32,
}

impl Format {
    /// Container width of one sample in bytes.
    pub fn bytes(self) -> usize {
        match self {
            Self::S16 => 2,
            Self::S24 => 3,
            Self::S24In32 | Self::F32 => 4,
        }
    }

    /// Decode whole little-endian samples from a PCM block. Integer samples
    /// normalize exactly to floats. Floating-point samples pass through unchanged.
    ///
    /// # Errors
    /// Returns [io::ErrorKind::InvalidData] for a partial sample.
    pub fn decode(self, bytes: &[u8]) -> io::Result<impl ExactSizeIterator<Item = f32> + '_> {
        let width = self.bytes();
        if !bytes.len().is_multiple_of(width) {
            return Err(invalid("incomplete PCM sample"));
        }
        Ok(bytes.chunks_exact(width).map(move |b| match self {
            Format::S16 => f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.,
            Format::S24 | Format::S24In32 => {
                let v = &b[width - 3..];
                (i32::from_le_bytes([0, v[0], v[1], v[2]]) >> 8) as f32 / 8388608.
            }
            Format::F32 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        }))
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

// RF64 stores sizes for 0xffffffff placeholders in the leading ds64 chunk.
// Repeated chunk IDs consume their table entries in file order.
#[derive(Default)]
struct Sizes {
    data: u64,
    samples: u64,
    extra: std::collections::BTreeMap<[u8; 4], std::collections::VecDeque<u64>>,
}

impl Sizes {
    fn read(input: &mut impl Read) -> io::Result<(Self, u64)> {
        if read::<4>(input)? != *b"ds64" {
            return Err(invalid("RF64 requires a leading ds64 chunk"));
        }
        let len = u64::from(u32::from_le_bytes(read(input)?));
        if len < 28 || len == u64::from(u32::MAX) {
            return Err(invalid("invalid RF64 ds64 size"));
        }
        let riff = u64::from_le_bytes(read(input)?);
        let mut sizes = Self {
            data: u64::from_le_bytes(read(input)?),
            samples: u64::from_le_bytes(read(input)?),
            ..Self::default()
        };
        let count = u32::from_le_bytes(read(input)?);
        let used = 28 + 12 * u64::from(count);
        // Bound memory independently of the size of an untrusted recording.
        if used > len || count > 4096 {
            return Err(invalid("invalid or oversized RF64 size table"));
        }
        let padded = len + len % 2;
        let remaining = riff
            .checked_sub(4 + 8 + padded)
            .ok_or_else(|| invalid("invalid RF64 container size"))?;
        for _ in 0..count {
            let id = read(input)?;
            let bytes = u64::from_le_bytes(read(input)?);
            sizes.extra.entry(id).or_default().push_back(bytes);
        }
        skip(input, padded - used)?;
        Ok((sizes, remaining))
    }

    fn length(&mut self, id: [u8; 4], size: u32) -> io::Result<u64> {
        if id == *b"ds64" {
            return Err(invalid("duplicate RF64 ds64 chunk"));
        }
        if size != u32::MAX {
            if id == *b"data" && self.data != 0 && self.data != u64::from(size) {
                return Err(invalid("inconsistent RF64 data sizes"));
            }
            return Ok(size.into());
        }
        if id == *b"data" {
            return Ok(self.data);
        }
        self.extra
            .get_mut(&id)
            .and_then(|queue| queue.pop_front())
            .ok_or_else(|| invalid("missing RF64 chunk size"))
    }
}

/// Accept RIFF/WAVE or RF64 with a leading ds64 chunk and up to 4096
/// extra size entries. All lengths are in bytes and use 64-bit arithmetic.
/// Read through the first data chunk header and return the input rate,
/// channel layout, format and payload length in bytes. The next byte is PCM.
/// Use [Reader] to decode the samples and enforce the data boundary.
///
/// # Errors
/// Returns an I/O error for truncated, malformed or unsupported headers.
pub fn header(input: &mut impl Read) -> io::Result<(u32, Channels, Format, u64)> {
    let riff = read::<12>(input)?;
    if &riff[8..] != b"WAVE" {
        return Err(invalid("expected a WAVE file"));
    }
    let size = u32::from_le_bytes(riff[4..8].try_into().unwrap());
    let (mut sizes, mut remaining) = match &riff[..4] {
        b"RIFF" => (None, u64::from(size).saturating_sub(4)),
        b"RF64" if size == u32::MAX => {
            let (sizes, remaining) = Sizes::read(input)?;
            (Some(sizes), remaining)
        }
        _ => return Err(invalid("expected a RIFF or RF64 WAVE header")),
    };
    let mut format = None;
    while remaining >= 8 {
        let id = read::<4>(input)?;
        let size = u32::from_le_bytes(read(input)?);
        let len = match &mut sizes {
            Some(table) => table.length(id, size)?,
            None => u64::from(size),
        };
        remaining -= 8;
        // Some writers omit the last pad byte for odd-sized mono 24-bit data.
        let pad = if id == *b"data" && remaining == len {
            0
        } else {
            len % 2
        };
        let padded = len
            .checked_add(pad)
            .ok_or_else(|| invalid("WAV chunk size overflow"))?;
        remaining = remaining
            .checked_sub(padded)
            .ok_or_else(|| invalid("invalid WAV chunk size"))?;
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
                let stride = (layout.bytes() * channels.count()) as u64;
                if len == 0 || !len.is_multiple_of(stride) {
                    return Err(invalid("empty or incomplete WAV audio data"));
                }
                if sizes.is_some_and(|s| s.samples != 0 && s.samples != len / stride) {
                    return Err(invalid("inconsistent RF64 sample count"));
                }
                return Ok((rate, channels, layout, len));
            }
            _ => skip(input, padded)?,
        }
    }
    Err(invalid("missing WAV audio data"))
}

/// A forward-only WAV reader. Reads the first PCM data chunk and skips
/// unknown chunks before it. No seeking or whole-file buffering is required.
///
/// ```no_run
/// use granule_mp3::{Config, Encoder, wav};
/// use std::{fs::File, io::BufReader};
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let mut wav = wav::Reader::new(BufReader::new(File::open("input.wav")?))?;
/// let config = Config::for_input(wav.sample_rate(), wav.channels(), 96)?;
/// let mut writer = Encoder::new(config).into_writer(File::create_new("out.mp3")?);
/// let mut samples = [0.; 4096];
/// loop {
///     let n = wav.read_samples(&mut samples)?;
///     if n == 0 { break; }
///     writer.push_f32(&samples[..n])?;
/// }
/// writer.finish()?;
/// # Ok(())
/// # }
/// ```
pub struct Reader<R> {
    input: R,
    rate: u32,
    channels: Channels,
    format: Format,
    samples: u64,
    remaining: u64,
}

impl<R: Read> Reader<R> {
    /// Parse the RIFF or RF64 header. Pass a buffered reader for files or sockets.
    ///
    /// # Errors
    /// See [header]. The data payload is checked as it is read.
    pub fn new(mut input: R) -> io::Result<Self> {
        let (rate, channels, format, remaining) = header(&mut input)?;
        let samples = remaining / (format.bytes() * channels.count()) as u64;
        Ok(Self {
            input,
            rate,
            channels,
            format,
            samples,
            remaining,
        })
    }

    /// Input samples per second per channel.
    pub fn sample_rate(&self) -> u32 {
        self.rate
    }
    /// Input channel layout.
    pub fn channels(&self) -> Channels {
        self.channels
    }
    /// Original PCM storage format.
    pub fn format(&self) -> Format {
        self.format
    }
    /// Total sample count per channel declared by the WAV header.
    pub fn samples_per_channel(&self) -> u64 {
        self.samples
    }

    /// Read up to one block of interleaved samples. Returns the number of
    /// values written across all channels, or zero at the end of the data.
    /// Integers are normalized exactly. Floating-point samples are passed
    /// through for the encoder to validate and clip. Stereo pairs stay together.
    ///
    /// # Errors
    /// Returns [io::ErrorKind::InvalidInput] if the buffer cannot hold one
    /// sample per channel. Discard the reader after a read error, including
    /// [io::ErrorKind::UnexpectedEof] for a truncated data chunk.
    pub fn read_samples(&mut self, out: &mut [f32]) -> io::Result<usize> {
        let channels = self.channels.count();
        if out.len() < channels {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "sample buffer too small",
            ));
        }
        if self.remaining == 0 {
            return Ok(0);
        }
        let mut bytes = [0; 8192];
        let width = self.format.bytes();
        let stride = channels * width;
        let frames = (out.len() / channels)
            .min(bytes.len() / stride)
            .min(usize::try_from(self.remaining / stride as u64).unwrap_or(usize::MAX));
        let block = &mut bytes[..frames * stride];
        self.input.read_exact(block)?;
        self.remaining -= block.len() as u64;
        for (sample, value) in out.iter_mut().zip(self.format.decode(block)?) {
            *sample = value;
        }
        Ok(frames * channels)
    }
}
