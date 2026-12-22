// SPDX-License-Identifier: LGPL-2.0-or-later
//! Granule is a streaming MPEG-1 Layer III (MP3) encoder written in Rust.
//!
//! For a complete recording, use [encode], [encode_i24] or [encode_f32].
//! For WAV input, [wav::Reader] reads normalized PCM in blocks.
//! Use [Encoder::into_writer] to send output directly to a [std::io::Write] sink.
//! To manage output buffers yourself, check [Encoder::max_push_bytes] and
//! [Encoder::max_finish_bytes] before each operation.
//!
//! Use one [Encoder] per recording. Pass signed 16-bit samples to
//! [Encoder::push], interleaving left and right for stereo. The lookahead
//! and bit reservoir can delay output. For higher precision, use
//! [Encoder::push_i24] or [Encoder::push_f32] on the same stream.
//! Always call [Encoder::finish] or [EncoderWriter::finish] when streaming.
//!
//! ```
//! use granule_mp3::{Channels, Config, Encoder, inspect};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let config = Config::new(48_000, Channels::Mono, 64)?;
//! let mut encoder = Encoder::new(config);
//! let mut mp3 = Vec::new();
//! encoder.push(&[0; 4800], &mut mp3)?;
//! encoder.finish(&mut mp3)?;
//! assert_eq!(inspect(config, &mp3)?.frames, 6);
//! # Ok(())
//! # }
//! ```
//!
//! [Encoder::parallel] uses four threads for a single recording. The native
//! crate has no third-party dependencies. The optional C reference tests
//! live in a separate workspace package.
//!
//! The first calls to `push` may emit no bytes. Both encoders append complete
//! frames to the supplied buffer. Write those bytes to the destination and
//! clear the buffer before reusing it. Dropping an encoder discards pending
//! audio. Call `finish` once and write the final bytes as well.
//!
//! Granule is an independent Rust port of [FLAME](https://github.com/marcoarment/flame),
//! based on [LAME](https://lame.sourceforge.io/), built with extensive AI assistance.
//! The library and CLI are licensed under LGPL-2.0-or-later.

// Exercise the examples in the same feature configurations as their readers.
#![cfg_attr(doctest, doc = include_str!("../README.md"))]
#![cfg_attr(doctest, doc = include_str!("../docs/usage.md"))]
#![cfg_attr(
    all(doctest, feature = "unstable-internals"),
    doc = include_str!("../docs/encoder.md")
)]

use std::{error::Error, fmt};

mod codec;
mod cpu;
mod encoder;
mod frame;
mod math;
pub mod metadata;
mod pcm;
mod resample;
pub mod wav;

#[cfg(not(feature = "unstable-internals"))]
use codec::*;
#[cfg(feature = "unstable-internals")]
#[doc(hidden)]
pub use codec::*;

pub use bitstream::Error as BitstreamError;
pub use encoder::{
    EncodeError, Encoder, EncoderWriter, ParallelEncoder, encode, encode_f32, encode_i24,
};
pub use frame::{FrameError, StreamInfo, inspect};
pub use planner::{DEFAULT_LOOKAHEAD, PlanError};
pub use quantize::Error as QuantizationError;
pub use reservoir::Overspent;

#[cfg(test)]
#[path = "../tests/codec/mod.rs"]
mod codec_tests;

/// One MPEG-1 Layer III frame holds two granules per channel.
pub const SAMPLES_PER_FRAME: usize = 1152;
const BITRATES: [u16; 14] = [
    32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
];

/// PCM channel layout, also used for the encoded output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channels {
    /// One sample per sample time.
    Mono,
    /// Interleaved left and right samples, left first.
    Stereo,
}

impl Channels {
    /// Number of interleaved samples per sample time.
    pub const fn count(self) -> usize {
        match self {
            Self::Mono => 1,
            Self::Stereo => 2,
        }
    }
}

/// CBR settings for FLAME's MPEG-1 quantizer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    sample_rate: u32,
    input_sample_rate: u32,
    channels: Channels,
    kbps: u16,
}

/// Invalid input to [Config::new].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigError {
    /// Unsupported input or output sample rate.
    SampleRate,
    /// The requested total bitrate is unavailable for this channel count.
    Bitrate,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SampleRate => "expected 44100 or 48000 Hz output and at least 44100 Hz input",
            Self::Bitrate => "expected an MPEG-1 Layer III bitrate up to 160 kbps per channel",
        })
    }
}

impl Error for ConfigError {}

impl Config {
    /// Select 44,100 or 48,000 Hz and a total constant bitrate in kbit/s.
    /// Mono accepts 32, 40, 48, 56, 64, 80, 96, 112, 128 and 160.
    /// Stereo also accepts 192, 224, 256 and 320.
    ///
    /// # Errors
    /// Returns [ConfigError::SampleRate] for an unsupported rate or
    /// [ConfigError::Bitrate] for an unsupported channel and bitrate combination.
    pub fn new(sample_rate: u32, channels: Channels, kbps: u16) -> Result<Self, ConfigError> {
        if !matches!(sample_rate, 44100 | 48000) {
            return Err(ConfigError::SampleRate);
        }
        if !BITRATES.contains(&kbps) || (channels == Channels::Mono && kbps > 160) {
            return Err(ConfigError::Bitrate);
        }
        Ok(Self {
            sample_rate,
            input_sample_rate: sample_rate,
            channels,
            kbps,
        })
    }

    /// Select FLAME's output rate for PCM input at 44,100 Hz or above.
    /// Multiples of 44,100 Hz and rates below 48,000 Hz use 44,100 Hz.
    /// Other rates use 48,000 Hz. Both encoders downsample automatically.
    ///
    /// # Errors
    /// Returns [ConfigError::SampleRate] for input below 44,100 Hz or
    /// [ConfigError::Bitrate] for an unsupported bitrate.
    pub fn for_input(hz: u32, channels: Channels, kbps: u16) -> Result<Self, ConfigError> {
        if hz < 44_100 {
            return Err(ConfigError::SampleRate);
        }
        let output = if hz < 48_000 || hz.is_multiple_of(44_100) {
            44_100
        } else {
            48_000
        };
        let mut config = Self::new(output, channels, kbps)?;
        config.input_sample_rate = hz;
        Ok(config)
    }

    /// Input PCM sample rate in Hz per channel.
    pub const fn input_sample_rate(self) -> u32 {
        self.input_sample_rate
    }

    /// Encoded MP3 sample rate in Hz per channel.
    pub const fn sample_rate(self) -> u32 {
        self.sample_rate
    }
    /// PCM layout required by [Encoder::push] and [ParallelEncoder::push].
    pub const fn channels(self) -> Channels {
        self.channels
    }
    /// Total constant bitrate in kilobits per second across all channels.
    pub const fn kbps(self) -> u16 {
        self.kbps
    }

    /// Recommend whether to start workers for a recording of known length.
    /// Pass the total number of input samples per channel before resampling.
    /// This is a timing heuristic, independent of the size of each input block.
    /// [EncoderWriter::auto] makes this choice once when creating a writer.
    pub fn prefers_parallel(self, samples_per_channel: u64) -> bool {
        // Starting three threads costs more than it saves on very short clips.
        // Use input time so a higher source rate does not move the cutoff.
        let milliseconds = match self.channels {
            Channels::Mono => 50,
            Channels::Stereo => 25,
        };
        let cutoff = u64::from(self.input_sample_rate) * milliseconds / 1000;
        !cfg!(target_family = "wasm") && samples_per_channel > cutoff
    }

    pub(crate) fn high_profile(self) -> bool {
        self.channels == Channels::Stereo && matches!(self.kbps, 64 | 80)
    }

    /// Size in bytes, excluding the optional single padding slot.
    pub const fn frame_bytes(self) -> usize {
        (144_000 * self.kbps as u32 / self.sample_rate) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supported_profiles() {
        assert_eq!(
            Config::new(32000, Channels::Stereo, 96),
            Err(ConfigError::SampleRate)
        );
        for rate in [0, 65, 192, 320] {
            assert_eq!(
                Config::new(44100, Channels::Mono, rate),
                Err(ConfigError::Bitrate)
            );
        }
        assert_eq!(
            Config::new(44100, Channels::Stereo, 96)
                .unwrap()
                .frame_bytes(),
            313
        );
        assert_eq!(
            Config::new(48000, Channels::Stereo, 320)
                .unwrap()
                .frame_bytes(),
            960
        );
    }
}
