// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-18. LGPL-2.0-or-later. See NOTICE.md.
//! Streaming MPEG-1 Layer III writer for the native CBR quantizer.
//! Based on LAME bitstream.c and FLAME, LGPL-2.0-or-later.
//! No tags, CRC, mixed blocks or scalefactor sharing in this profile.
mod codes;
mod pack;

use crate::{
    Channels, Config,
    quantize::{Block, QuantizedFrame, huffman::Layouts},
    reservoir::{Constraint, Overspent, Reservoir},
    stereo::Mode,
};
use pack::Bits;
use std::{collections::VecDeque, fmt};

/// Failure while packing a quantized MP3 frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Channel mode, granule count or window layout is inconsistent.
    Layout,
    /// A scalefactor, compression index or subblock gain is out of range.
    Scalefactor,
    /// A spectral coefficient exceeds the largest Huffman magnitude.
    Coefficient,
    /// The bit count disagrees with the payload or exceeds a granule limit.
    Length,
    /// The payload exceeds the available bits.
    Budget(Overspent),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Layout => "invalid channel mode, granule count or window layout",
            Self::Scalefactor => "invalid scalefactor, compression index or subblock gain",
            Self::Coefficient => "Huffman magnitude exceeds 8206",
            Self::Length => "incorrect bit count or MPEG-1 granule limit exceeded",
            Self::Budget(e) => return e.fmt(f),
        })
    }
}
impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Budget(e) => Some(e),
            _ => None,
        }
    }
}

// A header is fixed when the corresponding frame is submitted. The
// bytes following it can still be filled by data from later frames.
struct Slot {
    bytes: Vec<u8>,
    remaining: usize,
}

/// Owns the reservoir and its unfilled physical frame slots. Query
/// [Self::reservoir] for planning. Only [Self::write_frame] commits bits.
pub struct Writer {
    config: Config,
    reservoir: Reservoir,
    slots: VecDeque<Slot>,
    ancillary_flag: bool,
    disabled: bool,
    reference_padding: bool,
}

impl Writer {
    /// Start a tag-free stream with the default reservoir limit.
    pub fn new(config: Config) -> Self {
        Self::with_constraint(config, Constraint::Maximum)
    }

    /// Start a stream with the specified decoder buffer limit.
    pub fn with_constraint(config: Config, constraint: Constraint) -> Self {
        Self {
            config,
            reservoir: Reservoir::with_constraint(config, constraint),
            slots: VecDeque::new(),
            ancillary_flag: false,
            disabled: constraint == Constraint::Disabled,
            reference_padding: false,
        }
    }

    /// Reproduce the pinned C build's LAME version marker in ancillary
    /// data for byte comparisons. Native streams omit that attribution.
    #[cfg(feature = "unstable-internals")]
    pub fn with_reference_padding(mut self) -> Self {
        self.reference_padding = true;
        self
    }

    // A later payload can complete every open slot, including its header.
    // Charge a full padded frame for each slot and each new frame.
    pub(crate) fn max_output_bytes(&self, frames: usize) -> usize {
        (self.slots.len() + frames) * (self.config.frame_bytes() + 1)
    }

    /// Inspect the reservoir before planning the next frame.
    #[cfg(any(test, feature = "unstable-internals"))]
    pub fn reservoir(&self) -> &Reservoir {
        &self.reservoir
    }

    /// Return all newly completed physical frames, possibly none. With
    /// reset=true the next frame starts with an empty reservoir. A rejected
    /// frame leaves the padding phase, pending data and reservoir untouched.
    #[cfg(any(test, feature = "unstable-internals"))]
    pub fn write_frame(
        &mut self,
        mode: Mode,
        frame: &QuantizedFrame,
        reset: bool,
    ) -> Result<Vec<u8>, Error> {
        self.write_with_layouts(mode, frame, reset, None)
    }

    pub(crate) fn write_with_layouts(
        &mut self,
        mode: Mode,
        frame: &QuantizedFrame,
        reset: bool,
        known: Option<&Layouts>,
    ) -> Result<Vec<u8>, Error> {
        let n = self.config.channels().count();
        if (mode == Mode::Mono) != (self.config.channels() == Channels::Mono)
            || frame.units.len() != 2 * n
        {
            return Err(Error::Layout);
        }
        let mut payload =
            Bits::with_capacity(self.config.frame_bytes() + 1 + self.reservoir.saved_bytes());
        let mut layouts = Layouts::default();
        let mut i = 0;
        for granule in frame.units.chunks_exact(n) {
            if mode == Mode::MidSide && granule[0].block != granule[1].block {
                return Err(Error::Layout);
            }
            let start = payload.len;
            for unit in granule {
                let layout = pack::unit(
                    &mut payload,
                    unit,
                    self.config.band_edges(Block::Long),
                    known.map(|x| x[i]),
                )?;
                layouts[i] = layout;
                i += 1;
            }
            if payload.len - start > 7680 {
                return Err(Error::Length);
            }
        }
        if payload.len != frame.bits {
            return Err(Error::Length);
        }

        let budget = self.reservoir.frame();
        let settlement = self
            .reservoir
            .commit(payload.len, reset)
            .map_err(Error::Budget)?;
        let header = pack::header(
            self.config,
            mode,
            budget.padded,
            settlement.main_data_begin,
            frame,
            &layouts,
        );
        self.slots.push_back(Slot {
            bytes: header,
            remaining: budget.main_bits / 8,
        });

        let mut output = Vec::new();
        // Pre-drain consumes whole bytes in previous slots. Post-drain
        // finishes the last partial byte and any surplus in the current slot.
        let mut pre = Bits::default();
        self.stuff(&mut pre, settlement.drain_pre_bits);
        self.fill(&pre.finish(), &mut output);
        self.stuff(&mut payload, settlement.drain_post_bits);
        debug_assert_eq!(payload.len % 8, 0);
        self.fill(&payload.finish(), &mut output);
        debug_assert_eq!(
            self.slots.iter().map(|s| s.remaining).sum::<usize>(),
            settlement.remaining_bytes
        );
        Ok(output)
    }

    /// Drain all unfilled slots without adding a frame.
    pub fn finish(mut self) -> Vec<u8> {
        let mut tail = Bits::default();
        self.stuff(&mut tail, self.reservoir.saved_bytes() * 8);
        let mut output = Vec::new();
        self.fill(&tail.finish(), &mut output);
        debug_assert!(self.slots.is_empty());
        output
    }

    fn fill(&mut self, mut data: &[u8], output: &mut Vec<u8>) {
        while !data.is_empty() {
            let slot = self
                .slots
                .front_mut()
                .expect("reservoir exceeds frame slots");
            let take = slot.remaining.min(data.len());
            slot.bytes.extend_from_slice(&data[..take]);
            data = &data[take..];
            slot.remaining -= take;
            if slot.remaining == 0 {
                output.extend(self.slots.pop_front().unwrap().bytes);
            }
        }
    }

    fn stuff(&mut self, dst: &mut Bits, mut count: usize) {
        if self.reference_padding {
            let marker: &[u8] = if count >= 64 {
                b"LAME4.1 (beta 1)"
            } else {
                b"LAME"
            };
            for &byte in marker.iter().take(count / 8) {
                dst.put(usize::from(byte), 8);
                count -= 8;
            }
        }
        let byte = if self.disabled {
            0
        } else if self.ancillary_flag {
            0xaa
        } else {
            0x55
        };
        for _ in 0..count / 8 {
            dst.put(byte, 8);
        }
        for _ in 0..count % 8 {
            dst.put(usize::from(self.ancillary_flag), 1);
            self.ancillary_flag ^= !self.disabled;
        }
    }
}
