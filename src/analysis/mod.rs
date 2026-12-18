// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-18. LGPL-2.0-or-later. See NOTICE.md.
//! Native MPEG-1 hybrid analysis, from signed 16-bit PCM to MDCT spectra.
//! Adapted from the FLAME/LAME analysis and short-block layout, LGPL-2.0-or-later.
//! Block decisions are inputs from the psychoacoustic model.
mod filterbank;
mod mdct;
mod tables;

pub use crate::quantize::Block;
pub use filterbank::{Filterbank, Subbands};
pub use mdct::Mdct;

use crate::Config;
#[cfg(any(test, feature = "unstable-internals"))]
use crate::SAMPLES_PER_FRAME;
use std::fmt;

/// One granule of one channel, before joint stereo and psychoacoustic masking.
#[derive(Clone, Debug, PartialEq)]
pub struct Spectrum {
    /// Window sequence used for the transform.
    pub block: Block,
    /// Raw output of [Mdct::transform], with interleaved short windows.
    pub lines: [f32; 576],
}

impl Spectrum {
    /// Split the spectrum into the layout expected by [crate::quantize::Unit].
    /// The last, unscaled band is included. For short blocks the order is
    /// scalefactor band, then window, then increasing frequency.
    #[cfg(any(test, feature = "unstable-internals"))]
    pub fn bands(&self, config: Config) -> impl Iterator<Item = Vec<f32>> + '_ {
        self.bands_reusing(config, std::iter::empty())
    }

    pub(crate) fn bands_reusing<'a>(
        &'a self,
        config: Config,
        mut spare: impl Iterator<Item = Vec<f32>> + 'a,
    ) -> impl Iterator<Item = Vec<f32>> + 'a {
        let edges = config.band_edges(self.block);
        let short = self.block == Block::Short;
        let width = if short { 3 } else { 1 };
        (0..(edges.len() - 1) * width).map(move |i| {
            let b = i / width;
            let mut lines = spare.next().unwrap_or_default();
            lines.clear();
            if short {
                let w = i % 3;
                lines.extend((edges[b]..edges[b + 1]).map(|j| self.lines[3 * j + w]));
            } else {
                lines.extend_from_slice(&self.lines[edges[b]..edges[b + 1]]);
            }
            lines
        })
    }
}

/// A stereo chunk must contain complete interleaved sample pairs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IncompletePair;
impl fmt::Display for IncompletePair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("incomplete stereo PCM pair")
    }
}
impl std::error::Error for IncompletePair {}

/// Streaming analysis with separate filter and overlap state per channel.
/// The selector receives the absolute granule number and the channel, both
/// zero-based. Each frame yields two granules in granule-major order.
pub struct Analysis {
    channels: Vec<(Filterbank, Mdct)>,
    #[cfg(any(test, feature = "unstable-internals"))]
    pending: Vec<i16>,
    granule: usize,
}

impl Analysis {
    /// Create a streaming analyzer with independent state for each channel.
    pub fn new(config: Config) -> Self {
        let n = config.channels().count();
        Self {
            channels: vec![(Filterbank::new(config), Mdct::new(config)); n],
            #[cfg(any(test, feature = "unstable-internals"))]
            pending: Vec::with_capacity(n * SAMPLES_PER_FRAME),
            granule: 0,
        }
    }

    /// Analyze complete frames, keeping a partial frame for the next call.
    /// Invalid input leaves all delay lines and pending samples unchanged.
    #[cfg(any(test, feature = "unstable-internals"))]
    pub fn push(
        &mut self,
        mut pcm: &[i16],
        mut select: impl FnMut(usize, usize) -> Block,
    ) -> Result<Vec<Spectrum>, IncompletePair> {
        let n = self.channels.len();
        if !pcm.len().is_multiple_of(n) {
            return Err(IncompletePair);
        }
        let size = SAMPLES_PER_FRAME * n;
        let mut output = Vec::with_capacity((self.pending.len() + pcm.len()) / size * 2 * n);
        while !pcm.is_empty() {
            let count = pcm.len().min(size - self.pending.len());
            self.pending.extend_from_slice(&pcm[..count]);
            pcm = &pcm[count..];
            if self.pending.len() == size {
                self.emit(&mut select, &mut output);
            }
        }
        Ok(output)
    }

    /// Pad any partial frame and emit one more frame for the filter and
    /// transform delay. Consuming self prevents a second flush.
    #[cfg(any(test, feature = "unstable-internals"))]
    pub fn finish(mut self, mut select: impl FnMut(usize, usize) -> Block) -> Vec<Spectrum> {
        let size = SAMPLES_PER_FRAME * self.channels.len();
        let mut output = Vec::new();
        if !self.pending.is_empty() {
            self.pending.resize(size, 0);
            self.emit(&mut select, &mut output);
        }
        self.pending.resize(size, 0);
        self.emit(&mut select, &mut output);
        output
    }

    #[cfg(any(test, feature = "unstable-internals"))]
    fn emit(&mut self, select: &mut impl FnMut(usize, usize) -> Block, output: &mut Vec<Spectrum>) {
        let mut input = std::mem::take(&mut self.pending);
        self.frame(&input, select, output);
        input.clear();
        self.pending = input;
    }

    pub(crate) fn frame<T: Copy + Into<f32>>(
        &mut self,
        pcm: &[T],
        mut select: impl FnMut(usize, usize) -> Block,
        output: &mut Vec<Spectrum>,
    ) {
        let n = self.channels.len();
        for input in pcm.chunks_exact(576 * n) {
            for (ch, (filter, mdct)) in self.channels.iter_mut().enumerate() {
                let samples = std::array::from_fn(|i| input[i * n + ch]);
                let block = select(self.granule, ch);
                let lines = mdct.transform(filter.analyze_pcm(&samples), block);
                output.push(Spectrum { block, lines });
            }
            self.granule += 1;
        }
    }
}
