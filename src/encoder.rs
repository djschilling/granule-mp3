// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-22. LGPL-2.0-or-later. See NOTICE.md.
// Streaming CBR lookahead adapted from FLAME flame_cbr_frame, LGPL-2.0-or-later.
use crate::{
    Config, SAMPLES_PER_FRAME, bitstream,
    planner::{Curve, DEFAULT_LOOKAHEAD, PlanError, Point},
    psycho,
    quantize::{self, Calibration, Solver},
    reservoir::Reservoir,
    stereo,
};
use std::{collections::VecDeque, fmt};

mod input;
mod parallel;
mod writer;
pub use input::{encode, encode_f32, encode_i24};
pub use parallel::ParallelEncoder;
pub use writer::EncoderWriter;

/// Streaming failure. Invalid input can be corrected and retried before continuing.
#[derive(Debug)]
pub enum EncodeError {
    /// Incomplete stereo pairs or separate channels supplied to a mono encoder. No input was consumed.
    IncompletePair,
    /// An out-of-range 24-bit integer or non-finite float. No samples were consumed.
    InvalidSample,
    /// A background worker stopped before returning its result.
    WorkerStopped,
    /// The encoder could not allocate bits across the lookahead window.
    Planning(PlanError),
    /// The encoder could not quantize a frame within the given constraints.
    Quantization(quantize::Error),
    /// The chosen frame could not be written to the MP3 stream.
    Bitstream(bitstream::Error),
}
impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSample => f.write_str("expected finite float or signed 24-bit PCM"),
            Self::WorkerStopped => f.write_str("encoding thread stopped unexpectedly"),
            Self::IncompletePair => f.write_str("expected complete pairs in a stereo stream"),
            Self::Planning(e) => e.fmt(f),
            Self::Quantization(e) => e.fmt(f),
            Self::Bitstream(e) => e.fmt(f),
        }
    }
}
impl std::error::Error for EncodeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Planning(e) => Some(e),
            Self::Quantization(e) => Some(e),
            Self::Bitstream(e) => Some(e),
            Self::WorkerStopped | Self::IncompletePair | Self::InvalidSample => None,
        }
    }
}

struct Pending {
    mode: stereo::Mode,
    steady: [u32; 4],
    frame: quantize::Frame,
}

/// Streaming, tag-free CBR encoder. Analysis runs ahead of output by
/// 48 frames plus the filter delay. The bit reservoir can delay physical
/// output further. Use a separate encoder per recording.
#[must_use = "call finish to flush the lookahead queue and reservoir"]
pub struct Encoder {
    model: psycho::Model,
    stereo: stereo::Processor,
    pipeline: Pipeline,
    writer: bitstream::Writer,
}

struct Pipeline {
    config: Config,
    // Preview only advances the padding clock. Output also charges
    // the actual bits selected by the solver, in the writer's order.
    preview: Reservoir,
    output: Reservoir,
    silence: Curve,
    queue: VecDeque<Pending>,
    count: u64,
    calibration: Calibration,
    solver: Solver,
    buffers: quantize::Buffers,
    last_price: f64,
    feedback: quantize::Feedback,
}

impl Encoder {
    /// Create a single-threaded encoder with empty input and output queues.
    pub fn new(config: Config) -> Self {
        Self {
            model: psycho::Model::for_encoder(config),
            stereo: stereo::Processor::new(config),
            pipeline: Pipeline::new(config),
            writer: bitstream::Writer::new(config),
        }
    }

    /// Use a bounded multithreaded pipeline for throughput-oriented encoding.
    ///
    /// # Errors
    /// Returns the OS error if a worker thread cannot be started.
    pub fn parallel(config: Config) -> std::io::Result<ParallelEncoder> {
        ParallelEncoder::new(config)
    }

    fn process(
        stereo: &mut stereo::Processor,
        pipeline: &mut Pipeline,
        writer: &mut bitstream::Writer,
        analysis: psycho::Frame,
        out: &mut Vec<u8>,
    ) -> Result<(), EncodeError> {
        let mut prepared = stereo
            .prepare_stream(analysis)
            .map_err(EncodeError::Quantization)?;
        let frame = quantize::Frame::analyze_stream(
            pipeline.config,
            pipeline.count,
            pipeline.preview.frame(),
            pipeline.calibration,
            &mut prepared.units,
            std::mem::take(&mut pipeline.buffers),
        )
        .map_err(EncodeError::Quantization)?;
        if let Some(mut done) = pipeline.process(prepared, frame)? {
            pipeline.buffers = done.pending.frame.recycle();
            done.write(writer, out)?;
        }
        Ok(())
    }

    /// Analyzed frames awaiting more input, excluding completed frames
    /// held by the bit reservoir.
    pub fn pending_frames(&self) -> usize {
        self.pipeline.queue.len()
    }

    /// Stream MP3 bytes to a destination. Call [EncoderWriter::finish] to
    /// drain pending audio, flush the destination and get it back.
    pub fn into_writer<W: std::io::Write>(self, output: W) -> EncoderWriter<W> {
        EncoderWriter::serial(self.pipeline.config, self, output)
    }

    /// Maximum bytes appended by the next successful push of this many
    /// input samples **per channel**. Recompute before each call. Excludes
    /// bytes already in the output vector and any later call to finish.
    pub fn max_push_bytes(&self, samples_per_channel: usize) -> usize {
        // At most one frame leaves the queue per analysis frame. Input
        // rates never upsample, even at a fractional filter boundary.
        if samples_per_channel == 0 {
            return 0;
        }
        self.writer
            .max_output_bytes(samples_per_channel.div_ceil(SAMPLES_PER_FRAME))
    }

    /// Maximum bytes appended if [Self::finish] is called now. Includes
    /// analysis delay, queued frames and the bit reservoir.
    pub fn max_finish_bytes(&self) -> usize {
        self.writer
            .max_output_bytes(self.pending_frames() + self.model.finish_frame_bound())
    }

    /// Accept signed 16-bit PCM and append any complete MP3 frames to `out`.
    /// Block sizes can vary. Stereo samples must come in left/right pairs.
    /// The lookahead and bit reservoir can delay output across many calls.
    ///
    /// # Errors
    /// [EncodeError::IncompletePair] rejects the entire block before consuming
    /// input. Retry with complete pairs. Discard the stream after other errors.
    pub fn push(&mut self, pcm: &[i16], out: &mut Vec<u8>) -> Result<(), EncodeError> {
        self.push_pcm(pcm, out)
    }

    /// Encode signed 24-bit samples stored as sign-extended, right-aligned integers.
    /// Use the same channel order and output handling as [Self::push].
    ///
    /// # Errors
    /// Values outside -8388608..=8388607 return [EncodeError::InvalidSample]
    /// without consuming the block. Other errors are as for [Self::push].
    pub fn push_i24(&mut self, pcm: &[i32], out: &mut Vec<u8>) -> Result<(), EncodeError> {
        self.push_pcm(pcm, out)
    }

    /// Encode normalized float PCM, clipping finite values to -1.0..=1.0.
    /// Use the same channel order and output handling as [Self::push].
    ///
    /// # Errors
    /// Non-finite values return [EncodeError::InvalidSample] without consuming
    /// the block. Other errors are as for [Self::push].
    pub fn push_f32(&mut self, pcm: &[f32], out: &mut Vec<u8>) -> Result<(), EncodeError> {
        self.push_pcm(pcm, out)
    }

    /// Encode separate left and right signed 16-bit channels.
    ///
    /// # Errors
    /// Mono configuration or unequal lengths return [EncodeError::IncompletePair]
    /// before consuming input. Other errors are as for [Self::push].
    pub fn push_stereo(
        &mut self,
        left: &[i16],
        right: &[i16],
        out: &mut Vec<u8>,
    ) -> Result<(), EncodeError> {
        input::stereo(
            self.pipeline.config,
            left,
            right,
            std::convert::identity,
            |pcm| self.push_validated(pcm, out),
        )
    }

    /// Encode separate stereo channels of right-aligned signed 24-bit PCM.
    ///
    /// # Errors
    /// Mono configuration or unequal lengths return [EncodeError::IncompletePair]
    /// before consuming input. Other errors are as for [Self::push_i24].
    pub fn push_stereo_i24(
        &mut self,
        left: &[i32],
        right: &[i32],
        out: &mut Vec<u8>,
    ) -> Result<(), EncodeError> {
        input::stereo(
            self.pipeline.config,
            left,
            right,
            std::convert::identity,
            |pcm| self.push_validated(pcm, out),
        )
    }

    /// Encode separate left and right normalized floating-point channels.
    ///
    /// # Errors
    /// Mono configuration or unequal lengths return [EncodeError::IncompletePair]
    /// before consuming input. Other errors are as for [Self::push_f32].
    pub fn push_stereo_f32(
        &mut self,
        left: &[f32],
        right: &[f32],
        out: &mut Vec<u8>,
    ) -> Result<(), EncodeError> {
        input::stereo(
            self.pipeline.config,
            left,
            right,
            std::convert::identity,
            |pcm| self.push_validated(pcm, out),
        )
    }

    fn push_pcm<T: crate::pcm::Sample>(
        &mut self,
        pcm: &[T],
        out: &mut Vec<u8>,
    ) -> Result<(), EncodeError> {
        input::validate(self.pipeline.config, pcm)?;
        self.push_validated(pcm, out)
    }

    fn push_validated<T: crate::pcm::Sample>(
        &mut self,
        pcm: &[T],
        out: &mut Vec<u8>,
    ) -> Result<(), EncodeError> {
        let n = self.pipeline.config.channels().count();
        for chunk in pcm.chunks(SAMPLES_PER_FRAME * n) {
            for analysis in self
                .model
                .push_reusing(chunk, &mut self.pipeline.buffers)
                .map_err(|_| EncodeError::IncompletePair)?
            {
                Self::process(
                    &mut self.stereo,
                    &mut self.pipeline,
                    &mut self.writer,
                    analysis,
                    out,
                )?;
            }
        }
        Ok(())
    }

    /// Consume this encoder and append the remaining frames to `out`.
    /// Pads partial input and drains the filter delay and bit reservoir.
    ///
    /// # Errors
    /// Discard the stream if encoding any remaining frame fails.
    pub fn finish(mut self, out: &mut Vec<u8>) -> Result<(), EncodeError> {
        for analysis in self.model.finish() {
            Self::process(
                &mut self.stereo,
                &mut self.pipeline,
                &mut self.writer,
                analysis,
                out,
            )?;
        }
        while !self.pipeline.queue.is_empty() {
            self.pipeline.emit()?.write(&mut self.writer, out)?;
        }
        out.extend(self.writer.finish());
        Ok(())
    }
}

struct Done {
    pending: Pending,
    q: quantize::QuantizedFrame,
    layouts: quantize::huffman::Layouts,
}

impl Done {
    fn write(self, writer: &mut bitstream::Writer, out: &mut Vec<u8>) -> Result<(), EncodeError> {
        out.extend(
            writer
                .write_with_layouts(self.pending.mode, &self.q, false, Some(&self.layouts))
                .map_err(EncodeError::Bitstream)?,
        );
        Ok(())
    }
}

impl Pipeline {
    fn new(config: Config) -> Self {
        Self {
            config,
            preview: Reservoir::new(config),
            output: Reservoir::new(config),
            silence: Curve::new(&[Point {
                bits: 0,
                distortion: 0.,
            }])
            .unwrap(),
            queue: VecDeque::with_capacity(DEFAULT_LOOKAHEAD + 1),
            count: 0,
            calibration: Calibration::default(),
            solver: Solver::default(),
            buffers: quantize::Buffers::default(),
            last_price: 0.,
            feedback: quantize::Feedback::default(),
        }
    }
    fn process(
        &mut self,
        prepared: stereo::Frame,
        frame: quantize::Frame,
    ) -> Result<Option<Done>, EncodeError> {
        self.enqueue(prepared, frame);
        self.emit_ready()
    }

    fn enqueue(&mut self, prepared: stereo::Frame, frame: quantize::Frame) {
        let budget = self.preview.frame();
        self.calibration.center = frame.next_center();
        self.preview
            .commit(budget.main_bits, false)
            .expect("a frame always fits its own slots");
        self.count += 1;
        self.queue.push_back(Pending {
            mode: prepared.mode,
            steady: prepared.steady,
            frame,
        });
    }

    fn emit_ready(&mut self) -> Result<Option<Done>, EncodeError> {
        if self.queue.len() <= DEFAULT_LOOKAHEAD {
            return Ok(None);
        }
        self.emit().map(Some)
    }

    fn emit(&mut self) -> Result<Done, EncodeError> {
        // After the final delay frame, both the filterbank's 528 samples
        // and the MDCT's single granule are drained. Padding only enters
        // the planner, so it needs no FFT, stereo decision or band tables.
        let reservoir = &self.output;
        let plan = reservoir
            .plan_window(
                DEFAULT_LOOKAHEAD + 1,
                |i| self.queue.get(i).map_or(&self.silence, |p| p.frame.curve()),
                self.last_price,
                None,
            )
            .map_err(EncodeError::Planning)?;
        let oldest = &mut self.queue[0];
        // Preview curves are sampled without feedback. Both granules use
        // the last written granule, including when draining the lookahead.
        self.feedback.apply(&mut oldest.frame, oldest.steady);
        let (q, layouts) = self
            .solver
            .quantize_with_layouts(
                &mut oldest.frame,
                oldest.mode,
                &plan,
                reservoir.frame().available_bits,
            )
            .map_err(EncodeError::Quantization)?;
        // Planning may run ahead of bit packing. The writer validates
        // the exact bit count before committing its own matching clock.
        self.output
            .commit(q.bits, false)
            .map_err(|e| EncodeError::Bitstream(bitstream::Error::Budget(e)))?;
        self.calibration.observe(&oldest.frame, &q);
        self.feedback.observe(&oldest.frame, &q);
        self.last_price = q.log2_lambda;
        Ok(Done {
            layouts,
            pending: self.queue.pop_front().unwrap(),
            q,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Channels;

    #[test]
    fn skipping_silent_transforms_preserves_mp3_at_pause_boundaries() {
        for channels in [Channels::Mono, Channels::Stereo] {
            for hz in [44100, 48000] {
                let config = Config::new(hz, channels, 80).unwrap();
                let n = channels.count();
                let mut pcm = vec![0i16; 64 * SAMPLES_PER_FRAME * n];
                // Exercise both ends of a granule, a pause spanning the
                // lookahead and a single nonzero sample in just one channel.
                for (i, sample) in [
                    (2 * SAMPLES_PER_FRAME - 1, i16::MAX),
                    (3 * SAMPLES_PER_FRAME + 576, i16::MIN),
                    (55 * SAMPLES_PER_FRAME, 1),
                    (59 * SAMPLES_PER_FRAME + 575, -24000),
                ] {
                    pcm[i * n + n - 1] = sample;
                }
                let encode = |mut encoder: Encoder| {
                    let mut out = Vec::new();
                    for chunk in pcm.chunks(317 * n) {
                        encoder.push(chunk, &mut out).unwrap();
                    }
                    encoder.finish(&mut out).unwrap();
                    out
                };
                // The public analysis model always runs both transforms.
                let mut full = Encoder::new(config);
                full.model = psycho::Model::new(config);
                let reference = encode(full);
                assert!(!reference.is_empty());
                assert!(reference == encode(Encoder::new(config)), "{config:?}");
            }
        }
    }

    #[test]
    fn implicit_tail_matches_explicit_silent_analysis_after_last_sample_impulse() {
        for len in [
            SAMPLES_PER_FRAME - 1,
            SAMPLES_PER_FRAME,
            SAMPLES_PER_FRAME + 1,
        ] {
            let config = Config::new(44100, Channels::Stereo, 80).unwrap();
            let mut pcm = vec![0; len * 2];
            pcm[len * 2 - 2..].copy_from_slice(&[i16::MIN, i16::MAX]);
            let mut regular = Encoder::new(config);
            let mut expected = Vec::new();
            regular.push(&pcm, &mut expected).unwrap();
            for frame in regular.model.finish_with_lookahead(DEFAULT_LOOKAHEAD) {
                Encoder::process(
                    &mut regular.stereo,
                    &mut regular.pipeline,
                    &mut regular.writer,
                    frame,
                    &mut expected,
                )
                .unwrap();
            }
            expected.extend(regular.writer.finish());

            let mut actual = Vec::new();
            let mut optimized = Encoder::new(config);
            optimized.push(&pcm, &mut actual).unwrap();
            optimized.finish(&mut actual).unwrap();
            assert!(actual == expected, "{len} samples");
        }
    }
}
