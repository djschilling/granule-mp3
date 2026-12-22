// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-22. LGPL-2.0-or-later. See NOTICE.md.
//! Two workers build candidate tables and sample whichever costs are
//! already known. The ordered solver owns calibration and reservoir state.
use super::*;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::thread::{self, JoinHandle};

const WORKERS: usize = 2;
const AHEAD: usize = 4;
const MAX_PENDING: usize = DEFAULT_LOOKAHEAD + AHEAD;

struct Job {
    index: u64,
    prepared: stereo::Frame,
    buffers: quantize::Buffers,
}

// None is an explicit end marker. Disconnects instead cancel the stream.
type Ready = Option<(Job, Result<quantize::Precomputed, quantize::Error>)>;
type ResultFrame = Result<Done, EncodeError>;

struct Workers {
    inputs: Vec<SyncSender<Option<Job>>>,
    results: Receiver<ResultFrame>,
    threads: Vec<JoinHandle<()>>,
}

impl Drop for Workers {
    fn drop(&mut self) {
        self.inputs.clear();
        for worker in self.threads.drain(..) {
            let _ = worker.join();
        }
    }
}

fn prepare(
    config: Config,
    input: Receiver<Option<Job>>,
    done: SyncSender<Ready>,
    sampling: Receiver<quantize::Sampling>,
) {
    let mut builder = quantize::Builder::new(config, sampling);
    for msg in input {
        let Some(mut job) = msg else {
            let _ = done.send(None);
            return;
        };
        let tables = builder.prepare(
            job.index,
            &mut job.prepared.units,
            std::mem::take(&mut job.buffers),
        );
        let Some(tables) = tables.transpose() else {
            return;
        };
        if done.send(Some((job, tables))).is_err() {
            return;
        }
    }
}

fn solve(
    config: Config,
    ready: Vec<Receiver<Ready>>,
    send: SyncSender<ResultFrame>,
    steps: Vec<Sender<quantize::Sampling>>,
) {
    let mut pipeline = Pipeline::new(config);
    // Tell the next worker about the new sampling center before solving
    // the oldest frame. Flag any calibration change it must wait for.
    // The last notification can race with the explicit end marker.
    let advance = |pipeline: &Pipeline| {
        if quantize::Sampling::is_warming_up(pipeline.count) {
            return;
        }
        let calibration_pending = pipeline.queue.len() > DEFAULT_LOOKAHEAD
            && pipeline.queue[0].frame.may_update_calibration();
        let _ = steps[pipeline.count as usize % WORKERS].send(quantize::Sampling {
            budget: pipeline.preview.frame(),
            calibration: pipeline.calibration,
            calibration_pending,
        });
    };
    for rx in ready.iter().cycle() {
        let Ok(msg) = rx.recv() else {
            return;
        };
        let Some((job, tables)) = msg else {
            break;
        };
        debug_assert_eq!(job.index, pipeline.count);
        let result = tables
            .and_then(|t| {
                t.finish(
                    config,
                    job.index,
                    pipeline.preview.frame(),
                    pipeline.calibration,
                )
            })
            .map_err(EncodeError::Quantization)
            .and_then(|frame| {
                pipeline.enqueue(job.prepared, frame);
                advance(&pipeline);
                pipeline.emit_ready()
            });
        // The first 48 frames have no output. Each submitted frame is
        // acknowledged exactly once, when its quantization is complete.
        let Some(result) = result.transpose() else {
            continue;
        };
        let failed = result.is_err();
        if send.send(result).is_err() || failed {
            return;
        }
    }
    while !pipeline.queue.is_empty() {
        let result = pipeline.emit();
        let failed = result.is_err();
        if send.send(result).is_err() || failed {
            return;
        }
    }
}

impl Workers {
    fn new(config: Config) -> std::io::Result<Self> {
        // All outstanding results, including the final lookahead drain,
        // must fit even if the caller drops the encoder without reading.
        // Each earlier stage also has room for the end marker.
        let (send, results) = mpsc::sync_channel(MAX_PENDING);
        let mut workers = Self {
            inputs: Vec::new(),
            results,
            threads: Vec::new(),
        };
        let mut ready = Vec::new();
        let mut steps = Vec::new();
        for _ in 0..WORKERS {
            let (tx, rx) = mpsc::sync_channel(AHEAD + 1);
            let (prices, sampling) = mpsc::channel();
            steps.push(prices);
            let (done, receive) = mpsc::sync_channel(AHEAD + 1);
            workers.inputs.push(tx);
            ready.push(receive);
            workers.threads.push(
                thread::Builder::new()
                    .name("granule-bands".into())
                    .spawn(move || prepare(config, rx, done, sampling))?,
            );
        }
        workers.threads.push(
            thread::Builder::new()
                .name("granule-solver".into())
                .spawn(move || solve(config, ready, send, steps))?,
        );
        Ok(workers)
    }
}

/// Throughput-oriented encoder. In addition to the normal 48-frame
/// preview, up to 4 frames can be in flight. Call finish to drain them.
#[must_use = "call finish to drain the workers and bit reservoir"]
pub struct ParallelEncoder {
    model: Option<psycho::Model>,
    stereo: stereo::Processor,
    writer: bitstream::Writer,
    config: Config,
    workers: Workers,
    submitted: u64,
    outstanding: usize,
    buffers: quantize::Buffers,
}

impl ParallelEncoder {
    /// Start two table builders and one ordered quantizer for this stream.
    ///
    /// # Errors
    /// Returns the OS error if any worker thread cannot be started.
    pub fn new(config: Config) -> std::io::Result<Self> {
        Ok(Self {
            config,
            workers: Workers::new(config)?,
            model: Some(psycho::Model::for_encoder(config)),
            stereo: stereo::Processor::new(config),
            writer: bitstream::Writer::new(config),
            submitted: 0,
            outstanding: 0,
            buffers: quantize::Buffers::default(),
        })
    }

    fn receive(&mut self, out: &mut Vec<u8>) -> Result<(), EncodeError> {
        let result = self
            .workers
            .results
            .recv()
            .map_err(|_| EncodeError::WorkerStopped)?;
        self.outstanding -= 1;
        let mut done = result?;
        self.buffers = done.pending.frame.recycle();
        done.write(&mut self.writer, out)
    }

    fn send(&mut self, job: Option<Job>, out: &mut Vec<u8>) -> Result<(), EncodeError> {
        if self.workers.inputs[self.submitted as usize % WORKERS]
            .send(job)
            .is_err()
        {
            // Surface any earlier encoding error before reporting a disconnect.
            while self.outstanding != 0 {
                self.receive(out)?;
            }
            return Err(EncodeError::WorkerStopped);
        }
        Ok(())
    }

    fn submit(&mut self, frame: psycho::Frame, out: &mut Vec<u8>) -> Result<(), EncodeError> {
        // The current spectra used the previous set of spare buffers.
        // Keep the next completed set for the following analysis call.
        let buffers = std::mem::take(&mut self.buffers);
        if self.outstanding == MAX_PENDING {
            self.receive(out)?;
        }
        let index = self.submitted;
        let prepared = self
            .stereo
            .prepare_stream(frame)
            .map_err(EncodeError::Quantization)?;
        self.send(
            Some(Job {
                index,
                prepared,
                buffers,
            }),
            out,
        )?;
        self.submitted += 1;
        self.outstanding += 1;
        Ok(())
    }

    /// Stream MP3 bytes to a destination. Call [EncoderWriter::finish] to
    /// drain pending audio, flush the destination and get it back.
    pub fn into_writer<W: std::io::Write>(self, output: W) -> EncoderWriter<W> {
        EncoderWriter::parallel(self.config, self, output)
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
            .max_output_bytes(self.outstanding + self.model.as_ref().unwrap().finish_frame_bound())
    }

    /// Accept PCM and append complete frames to `out` as in [Encoder::push].
    /// May block when the worker queue fills.
    ///
    /// # Errors
    /// Retry an entire block rejected with [EncodeError::IncompletePair].
    /// Discard the stream on any other error, including a stopped worker.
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
        input::stereo(self.config, left, right, std::convert::identity, |pcm| {
            self.push_validated(pcm, out)
        })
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
        input::stereo(self.config, left, right, std::convert::identity, |pcm| {
            self.push_validated(pcm, out)
        })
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
        input::stereo(self.config, left, right, std::convert::identity, |pcm| {
            self.push_validated(pcm, out)
        })
    }

    fn push_pcm<T: crate::pcm::Sample>(
        &mut self,
        pcm: &[T],
        out: &mut Vec<u8>,
    ) -> Result<(), EncodeError> {
        input::validate(self.config, pcm)?;
        self.push_validated(pcm, out)
    }

    pub(super) fn push_validated<T: crate::pcm::Sample>(
        &mut self,
        pcm: &[T],
        out: &mut Vec<u8>,
    ) -> Result<(), EncodeError> {
        let n = self.config.channels().count();
        for chunk in pcm.chunks(SAMPLES_PER_FRAME * n) {
            for frame in self
                .model
                .as_mut()
                .unwrap()
                .push_reusing(chunk, &mut self.buffers)
                .map_err(|_| EncodeError::IncompletePair)?
            {
                self.submit(frame, out)?;
            }
        }
        Ok(())
    }

    /// Consume this encoder, append remaining frames to `out` and join the workers.
    ///
    /// # Errors
    /// Discard the stream if a worker stops early or encoding fails.
    pub fn finish(mut self, out: &mut Vec<u8>) -> Result<(), EncodeError> {
        for frame in self.model.take().unwrap().finish() {
            self.submit(frame, out)?;
        }
        self.send(None, out)?;
        while self.outstanding != 0 {
            self.receive(out)?;
        }
        out.extend(self.writer.finish());
        Ok(())
    }
}
