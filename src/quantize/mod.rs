// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-27. LGPL-2.0-or-later. See NOTICE.md.
//! MPEG-1 spectral quantization and FLAME rate-distortion estimation.
//! Adapted from FLAME flame_quant.h and LAME quantize_pvt.c, LGPL-2.0-or-later.
//! Input is the psychoacoustic model's weighted, reordered MDCT spectrum.
//! Mixed blocks, SCFSI and neural tuning are outside the default CBR profile.
mod band;
pub(crate) mod huffman;
mod lengths;
mod parallel;
pub(crate) use parallel::{Builder, Precomputed, Sampling};
mod polish;
mod rate;
mod rdoq;
mod search;
mod solve;
pub use solve::Solver;

use crate::{Config, planner::Curve};
pub(crate) use search::SLEN;
pub use search::{QuantizedFrame, QuantizedUnit};
use std::fmt;

/// MDCT window sequence for one channel of a granule.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Block {
    /// A single long window.
    Long,
    /// Transition from a long window to short windows.
    Start,
    /// Three short windows to localize transients.
    Short,
    /// Transition from short windows back to a long window.
    Stop,
}

/// Psychoacoustic inputs for one scalefactor band. The weight includes
/// threshold scaling (wxa), and the hole cost includes effective line count.
#[derive(Clone, Debug)]
pub struct Band {
    /// Signed MDCT coefficients, in bitstream order within this band.
    pub spectrum: Vec<f32>,
    /// Positive noise energy threshold (xmin), summed over the band.
    pub mask: f32,
    /// Multiplier for the perceptual distortion in this band.
    pub weight: f32,
    /// Penalty for quantizing the entire active band to zero.
    pub hole_cost: f32,
    /// Blend from squared waveform error (0) to envelope error (1).
    pub envelope: f32,
}

/// One granule of one channel. Short bands are interleaved by window.
/// Supply 21 long bands or 36 short bands, optionally followed by the
/// final unscaled band in each window. An empty list denotes silence.
#[derive(Clone, Debug)]
pub struct Unit {
    /// Window sequence that determines the band layout.
    pub block: Block,
    /// Scalefactor bands in coding order.
    pub bands: Vec<Band>,
}

/// Calibration available before quantization. The initial values match FLAME.
#[derive(Debug, Clone, Copy)]
pub struct Calibration {
    /// Starting log2(lambda) for sampling the next frame, in [-64, 64].
    pub center: f64,
    /// Correction factor for estimated bit counts.
    pub bit_scale: f32,
    /// Correction factor for estimated perceptual distortion.
    pub distortion_scale: f32,
}

impl Default for Calibration {
    fn default() -> Self {
        Self {
            center: 0.0,
            bit_scale: 1.05,
            distortion_scale: 1.0,
        }
    }
}

/// Failure while selecting MP3 quantization parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Invalid granule or frequency band layout.
    Layout,
    /// Invalid spectral coefficients or masking data.
    Spectrum,
    /// Invalid frame size, bit price or calibration.
    Parameters,
    /// The rate and distortion estimates exceed the planner range.
    Curve,
    /// The requested budget is inconsistent with the available bits.
    Budget,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Layout => "invalid MPEG-1 granule or band layout",
            Self::Spectrum => "invalid MDCT or masking data",
            Self::Parameters => "invalid frame size, price or calibration",
            Self::Curve => "rate-distortion points exceed the planner range",
            Self::Budget => "invalid quantization budget",
        })
    }
}
impl std::error::Error for Error {}

/// A prepared frame can be queried at many prices without rebuilding its bands.
pub struct Frame {
    index: u64,
    units: Vec<UnitTable>,
    config: Config,
    curve: Curve,
    prices: Vec<f64>,
    next_center: f64,
    floor: f64,
    main_bits: usize,
    capacity_bits: usize,
}

#[derive(Default)]
pub(crate) struct Buffers(Vec<UnitTable>);

impl Buffers {
    // A previous output frame owns one allocation per scalefactor band.
    // Hand these back to the MDCT split before rebuilding the same tables.
    pub(crate) fn spectra(&mut self, unit: usize) -> impl Iterator<Item = Vec<f32>> + '_ {
        self.0
            .get_mut(unit)
            .into_iter()
            .flat_map(|u| &mut u.bands)
            .map(|band| std::mem::take(&mut band.source.spectrum))
    }
}

struct UnitTable {
    block: Block,
    bands: Vec<band::Table>,
}

impl Config {
    /// MPEG-1 band boundaries in one long window or one of three short windows.
    pub(crate) fn band_edges(self, block: Block) -> &'static [usize] {
        match (self.sample_rate(), block == Block::Short) {
            (44100, false) => &[
                0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 52, 62, 74, 90, 110, 134, 162, 196, 238, 288,
                342, 418, 576,
            ],
            (44100, true) => &[0, 4, 8, 12, 16, 22, 30, 40, 52, 66, 84, 106, 136, 192],
            (_, false) => &[
                0, 4, 8, 12, 16, 20, 24, 30, 36, 42, 50, 60, 72, 88, 106, 128, 156, 190, 230, 276,
                330, 384, 576,
            ],
            (_, true) => &[0, 4, 8, 12, 16, 22, 28, 38, 50, 64, 80, 100, 126, 192],
        }
    }
}

/// Previous output granule for FLAME's high-band hysteresis.
/// Keep a separate history for each stream.
#[derive(Default)]
pub struct Feedback {
    coded: Option<[[bool; 22]; 2]>,
}

impl Feedback {
    /// Apply once after sampling the preview, immediately before solving.
    pub fn apply(&self, frame: &mut Frame, steady: [u32; 4]) {
        let Some(coded) = &self.coded else { return };
        let channels = frame.config.channels().count();
        for (i, (unit, mut mask)) in frame.units.iter_mut().zip(steady).enumerate() {
            while mask != 0 {
                let b = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                if b >= 22 {
                    continue;
                }
                let scale = if coded[i % channels][b] {
                    1.35
                } else {
                    1. / 1.175
                };
                if b < unit.bands.len() {
                    unit.bands[b].scale_hole_cost(scale);
                }
            }
        }
    }

    /// Commit the last granule, retaining history for short or silent units.
    pub fn observe(&mut self, frame: &Frame, output: &QuantizedFrame) {
        let n = frame.config.channels().count();
        let edges = frame.config.band_edges(Block::Long);
        let coded = self.coded.get_or_insert([[false; 22]; 2]);
        for (ch, dst) in coded[..n].iter_mut().enumerate() {
            let unit = &frame.units[n + ch];
            if unit.block != Block::Short
                && let Some(q) = output.units.get(n + ch)
            {
                for (b, flag) in dst.iter_mut().take(unit.bands.len()).enumerate() {
                    *flag = q.lines[edges[b]..edges[b + 1]].iter().any(|&v| v != 0);
                }
            }
        }
    }
}

impl Frame {
    /// Supply two granules in granule-major order, with left/right or mid/side
    /// adjacent. The frame index seeds deterministic high-frequency dithering.
    #[cfg(any(test, feature = "unstable-internals"))]
    pub fn analyze(
        config: Config,
        index: u64,
        budget: crate::reservoir::FrameBudget,
        calibration: Calibration,
        units: &[Unit],
    ) -> Result<Self, Error> {
        let channels = config.channels().count();
        if units.len() != 2 * channels {
            return Err(Error::Layout);
        }
        // Bound the copy of caller-owned data before cloning it. Streaming
        // spectra already have validated MPEG dimensions and are moved.
        if units.iter().any(|u| {
            u.bands.len() > 39 || u.bands.iter().any(|b| b.spectrum.len() > band::MAX_LINES)
        }) {
            Self::limits(config, budget, calibration)?;
            return Err(Error::Layout);
        }
        Self::analyze_stream(
            config,
            index,
            budget,
            calibration,
            &mut units.to_vec(),
            Buffers::default(),
        )
    }

    // Only the layout of the prepared units is needed for feedback.
    // Move the spectra into the lookahead queue and reuse the storage
    // released by the previous output frame.
    pub(crate) fn analyze_stream(
        config: Config,
        index: u64,
        budget: crate::reservoir::FrameBudget,
        calibration: Calibration,
        units: &mut [Unit],
        buffers: Buffers,
    ) -> Result<Self, Error> {
        let (main, capacity_bits) = Self::limits(config, budget, calibration)?;
        let profile = band::Profile::new(config);
        let mut tables = Self::tables(config, index, units, &profile, buffers)?;
        rate::extend(&mut tables, calibration.center - 3., &profile);
        Self::sample(
            config,
            index,
            (main, capacity_bits),
            calibration,
            tables,
            &profile,
            None,
        )
    }

    fn limits(
        config: Config,
        budget: crate::reservoir::FrameBudget,
        calibration: Calibration,
    ) -> Result<(usize, usize), Error> {
        let channels = config.channels().count();
        let main = budget.main_bits;
        let expected = 8
            * (config.frame_bytes() + usize::from(budget.padded)
                - if channels == 1 { 21 } else { 36 });
        if main != expected
            || budget.capacity_bytes > crate::reservoir::MAX_BYTES
            || !(main..=main + 8 * budget.capacity_bytes).contains(&budget.available_bits)
            || !budget.available_bits.is_multiple_of(8)
            || !(Calibration::MIN_CENTER..=Calibration::MAX_CENTER).contains(&calibration.center)
            || !(0.01..=10.0).contains(&calibration.bit_scale)
            || !(0.01..=10.0).contains(&calibration.distortion_scale)
        {
            return Err(Error::Parameters);
        }
        let capacity_bits = main + 8 * budget.capacity_bytes;
        Ok((main, capacity_bits))
    }

    fn tables(
        config: Config,
        index: u64,
        units: &mut [Unit],
        profile: &band::Profile,
        buffers: Buffers,
    ) -> Result<Vec<UnitTable>, Error> {
        let channels = config.channels().count();
        let mut tables = buffers.0;
        tables.resize_with(units.len(), || UnitTable {
            block: Block::Long,
            bands: Vec::new(),
        });
        for (i, u) in units.iter_mut().enumerate() {
            let short = u.block == Block::Short;
            let windows = if short { 3 } else { 1 };
            let edges = config.band_edges(u.block);
            if !u.bands.is_empty()
                && ![edges.len() - 2, edges.len() - 1]
                    .map(|n| n * windows)
                    .contains(&u.bands.len())
            {
                return Err(Error::Layout);
            }
            let seed = (index as u32)
                .wrapping_mul(1664525)
                .wrapping_add(1013904223)
                .wrapping_add(((i / channels * 2 + i % channels) * 37) as u32);
            let len = u.bands.len();
            let bands = &mut tables[i].bands;
            bands.truncate(len);
            bands.reserve(len - bands.len());
            let mut start = 0;
            for (b, source) in u.bands.iter_mut().enumerate() {
                let sb = b / windows;
                if source.spectrum.len() != edges[sb + 1] - edges[sb] {
                    return Err(Error::Layout);
                }
                let position = band::Position {
                    start,
                    short,
                    band: b,
                    last: b + 1 == len,
                    seed: seed.wrapping_add(b as u32 * 131),
                };
                start += source.spectrum.len();
                if let Some(old) = bands.get_mut(b) {
                    *old = band::Table::prepare(source, position, profile, Some(old))?;
                } else {
                    bands.push(band::Table::prepare(source, position, profile, None)?);
                }
            }
            tables[i].block = u.block;
        }
        Ok(tables)
    }

    fn sample(
        config: Config,
        index: u64,
        (main, capacity_bits): (usize, usize),
        calibration: Calibration,
        mut tables: Vec<UnitTable>,
        profile: &band::Profile,
        preview: Option<&rate::Totals>,
    ) -> Result<Self, Error> {
        let (curve, prices, next_center, floor) = rate::sample(
            &mut tables,
            main,
            capacity_bits,
            calibration,
            profile,
            preview,
        )?;
        Ok(Self {
            index,
            units: tables,
            config,
            curve,
            prices,
            next_center,
            floor,
            main_bits: main,
            capacity_bits,
        })
    }

    pub(crate) fn may_update_calibration(&self) -> bool {
        self.index < 8 || self.index.is_multiple_of(4)
    }

    pub(crate) fn recycle(&mut self) -> Buffers {
        Buffers(std::mem::take(&mut self.units))
    }

    /// Borrow the rate and distortion estimates used by the reservoir planner.
    pub fn curve(&self) -> &Curve {
        &self.curve
    }
    /// Suggested log-base-two price of a bit for sampling the next frame.
    pub fn next_center(&self) -> f64 {
        self.next_center
    }
    /// Sampled log2(lambda) in the same order as Curve::points().
    #[cfg(any(test, feature = "unstable-internals"))]
    pub fn prices(&self) -> &[f64] {
        &self.prices
    }
}
