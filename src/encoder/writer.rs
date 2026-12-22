// SPDX-License-Identifier: LGPL-2.0-or-later
use super::{Config, EncodeError, Encoder, ParallelEncoder, SAMPLES_PER_FRAME, input};
use crate::pcm::Sample;
use std::io::{self, Write};

enum Mode {
    Serial(Encoder),
    Parallel(ParallelEncoder),
}

/// Send tag-free MP3 frames to a [Write] destination in bounded batches.
/// Construct with [Self::auto], [Encoder::into_writer] or [ParallelEncoder::into_writer].
/// Dropping the adapter discards pending audio.
///
/// Invalid PCM is rejected before any part of that block is encoded.
/// After an encoding or destination failure discard the stream. Retrying
/// could duplicate bytes already written, so further writes and finalization fail.
///
/// ```
/// use granule_mp3::{Channels, Config, Encoder};
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let config = Config::new(48_000, Channels::Stereo, 96)?;
/// let mut writer = Encoder::parallel(config)?.into_writer(Vec::new());
/// writer.push_stereo(&[100; 960], &[-100; 960])?;
/// let mp3 = writer.finish()?;
/// assert!(!mp3.is_empty());
/// # Ok(())
/// # }
/// ```
#[must_use = "call finish to drain the encoder and flush the destination"]
pub struct EncoderWriter<W> {
    config: Config,
    encoder: Option<Mode>,
    output: W,
    bytes: Vec<u8>,
}

fn invalid(error: EncodeError) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, error)
}

fn failed() -> io::Error {
    io::Error::other("cannot resume a failed MP3 stream")
}

impl<W: Write> EncoderWriter<W> {
    /// Choose the encoder once using [Config::prefers_parallel]. The length
    /// is a scheduling hint in input samples per channel, not a limit.
    ///
    /// # Errors
    /// Returns an I/O error if a required worker thread cannot start.
    pub fn auto(config: Config, samples_per_channel: u64, output: W) -> io::Result<Self> {
        if config.prefers_parallel(samples_per_channel) {
            Ok(Encoder::parallel(config)?.into_writer(output))
        } else {
            Ok(Encoder::new(config).into_writer(output))
        }
    }

    pub(super) fn serial(config: Config, encoder: Encoder, output: W) -> Self {
        Self::new(config, Mode::Serial(encoder), output)
    }

    pub(super) fn parallel(config: Config, encoder: ParallelEncoder, output: W) -> Self {
        Self::new(config, Mode::Parallel(encoder), output)
    }

    fn new(config: Config, encoder: Mode, output: W) -> Self {
        Self {
            config,
            encoder: Some(encoder),
            output,
            bytes: Vec::new(),
        }
    }

    /// Submit interleaved signed 16-bit samples.
    ///
    /// # Errors
    /// Invalid input returns [io::ErrorKind::InvalidInput] and can be corrected.
    /// Encoding errors wrap [EncodeError]. Destination errors propagate directly.
    pub fn push(&mut self, pcm: &[i16]) -> io::Result<()> {
        self.push_pcm(pcm)
    }

    /// Submit interleaved right-aligned signed 24-bit samples.
    ///
    /// # Errors
    /// As for [Self::push]. Out-of-range samples are invalid input.
    pub fn push_i24(&mut self, pcm: &[i32]) -> io::Result<()> {
        self.push_pcm(pcm)
    }

    /// Submit interleaved normalized floating-point samples.
    ///
    /// # Errors
    /// As for [Self::push]. Non-finite samples are invalid input.
    pub fn push_f32(&mut self, pcm: &[f32]) -> io::Result<()> {
        self.push_pcm(pcm)
    }

    /// Submit equal-length left and right channels to a stereo encoder.
    ///
    /// # Errors
    /// As for [Self::push]. Mono configuration or mismatched lengths are invalid.
    pub fn push_stereo(&mut self, left: &[i16], right: &[i16]) -> io::Result<()> {
        self.stereo(left, right)
    }

    /// Submit separate signed 24-bit channels.
    ///
    /// # Errors
    /// See [Self::push_stereo] and [Self::push_i24].
    pub fn push_stereo_i24(&mut self, left: &[i32], right: &[i32]) -> io::Result<()> {
        self.stereo(left, right)
    }

    /// Submit separate normalized floating-point channels.
    ///
    /// # Errors
    /// See [Self::push_stereo] and [Self::push_f32].
    pub fn push_stereo_f32(&mut self, left: &[f32], right: &[f32]) -> io::Result<()> {
        self.stereo(left, right)
    }

    fn stereo<T: Sample + Default>(&mut self, left: &[T], right: &[T]) -> io::Result<()> {
        if self.encoder.is_none() {
            return Err(failed());
        }
        input::stereo(self.config, left, right, invalid, |pcm| self.submit(pcm))
    }

    fn push_pcm(&mut self, pcm: &[impl Sample]) -> io::Result<()> {
        if self.encoder.is_none() {
            return Err(failed());
        }
        input::validate(self.config, pcm).map_err(invalid)?;
        for chunk in pcm.chunks(8 * SAMPLES_PER_FRAME * self.config.channels().count()) {
            self.submit(chunk)?;
        }
        Ok(())
    }

    fn submit(&mut self, pcm: &[impl Sample]) -> io::Result<()> {
        let result = match self.encoder.as_mut().ok_or_else(failed)? {
            Mode::Serial(enc) => enc.push_validated(pcm, &mut self.bytes),
            Mode::Parallel(enc) => enc.push_validated(pcm, &mut self.bytes),
        }
        .map_err(io::Error::other)
        .and_then(|()| self.output.write_all(&self.bytes));
        if result.is_err() {
            // The destination may have accepted a prefix of this batch.
            self.encoder = None;
        }
        self.bytes.clear();
        result
    }

    /// Drain the preview, workers and reservoir, flush and return the destination.
    ///
    /// # Errors
    /// Propagates encoding, write and flush failures, including earlier stream failure.
    pub fn finish(mut self) -> io::Result<W> {
        match self.encoder.take().ok_or_else(failed)? {
            Mode::Serial(enc) => enc.finish(&mut self.bytes),
            Mode::Parallel(enc) => enc.finish(&mut self.bytes),
        }
        .map_err(io::Error::other)?;
        self.output.write_all(&self.bytes)?;
        self.output.flush()?;
        Ok(self.output)
    }
}
