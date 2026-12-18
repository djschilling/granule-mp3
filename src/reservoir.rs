// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-18. LGPL-2.0-or-later. See NOTICE.md.
//! MPEG-1 CBR frame accounting without CRC or tags.
//! Based on LAME's encoder.c and reservoir.c (Mark Taylor, 1999–2000),
//! distributed under LGPL-2.0-or-later. See COPYING and README.md.

use crate::{Channels, Config};
use std::fmt;

/// The MPEG-1 main_data_begin field is nine bits long.
pub const MAX_BYTES: usize = 511;

/// Decoder buffer rules corresponding to FLAME's --buffer-constraint and --nores.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Constraint {
    /// FLAME default, 7680 bits per granule.
    #[default]
    Maximum,
    /// LAME's "default" setting, a 320 kbps frame at 32 kHz.
    #[cfg(feature = "unstable-internals")]
    Default1440,
    /// An unpadded 320 kbps frame at the actual sample rate.
    #[cfg(any(test, feature = "unstable-internals"))]
    Strict,
    /// Prevent borrowing from and saving to the reservoir.
    Disabled,
}

/// Space available to encode the next frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameBudget {
    /// Whether the physical frame includes an extra padding byte.
    pub padded: bool,
    /// Space after the four-byte header and the side information.
    pub main_bits: usize,
    /// Limit on borrowing and saving, before a possible segment reset.
    pub capacity_bytes: usize,
    /// Main data plus the usable part of the reservoir.
    pub available_bits: usize,
}

/// Information needed by the bitstream writer after quantization.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settlement {
    /// Byte offset to put in the side information after pre-draining.
    pub main_data_begin: usize,
    /// Bits to discard before the current main data.
    pub drain_pre_bits: usize,
    /// Bits to discard after the current main data.
    pub drain_post_bits: usize,
    /// Reservoir size after charging the frame and draining excess bits.
    pub remaining_bytes: usize,
}

/// The encoded frame would exceed its slots and available reservoir.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Overspent {
    /// Bits required by the encoded data.
    pub used_bits: usize,
    /// Maximum bits available to this frame, including the reservoir.
    pub available_bits: usize,
}

impl fmt::Display for Overspent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "frame needs {} bits, only {} available",
            self.used_bits, self.available_bits
        )
    }
}

impl std::error::Error for Overspent {}

/// The integer phase accumulator avoids drift and leaves frame zero unpadded.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Slots {
    config: Config,
    fraction: u32,
    lag: u32,
}

impl Slots {
    pub(crate) fn advance(&mut self) -> (bool, usize) {
        let padded = self.lag < self.fraction;
        if padded {
            self.lag += self.config.sample_rate;
        }
        self.lag -= self.fraction;
        let bytes = self.config.frame_bytes() + usize::from(padded);
        (padded, bytes)
    }

    pub(crate) fn main_bits(&self, bytes: usize) -> usize {
        let side = match self.config.channels {
            Channels::Mono => 17,
            Channels::Stereo => 32,
        };
        (bytes - 4 - side) * 8
    }
}

/// Tracks frame padding and unused bytes available to subsequent frames.
#[derive(Clone, Debug)]
pub struct Reservoir {
    pub(crate) slots: Slots,
    limit_bytes: usize,
    saved: usize,
}

impl Reservoir {
    /// Start with an empty reservoir and the default decoder buffer limit.
    pub fn new(config: Config) -> Self {
        Self::with_constraint(config, Constraint::Maximum)
    }

    /// Start with an empty reservoir under the chosen buffer constraint.
    pub fn with_constraint(config: Config, constraint: Constraint) -> Self {
        let fraction = 144_000 * u32::from(config.kbps) % config.sample_rate;
        let limit_bytes = match constraint {
            Constraint::Maximum => 1920,
            #[cfg(feature = "unstable-internals")]
            Constraint::Default1440 => 1440,
            #[cfg(any(test, feature = "unstable-internals"))]
            Constraint::Strict => 144_000 * 320 / config.sample_rate as usize,
            Constraint::Disabled => 0,
        };
        Self {
            slots: Slots {
                config,
                fraction,
                lag: fraction,
            },
            limit_bytes,
            saved: 0,
        }
    }

    /// Return the number of unspent bytes carried over from prior frames.
    pub fn saved_bytes(&self) -> usize {
        self.saved
    }

    /// Inspect the next frame without advancing the padding sequence.
    pub fn frame(&self) -> FrameBudget {
        let mut slots = self.slots;
        let (padded, bytes) = slots.advance();
        let main_bits = self.slots.main_bits(bytes);
        let capacity_bytes = self.limit_bytes.saturating_sub(bytes).min(MAX_BYTES);
        FrameBudget {
            padded,
            main_bits,
            capacity_bytes,
            available_bits: main_bits + 8 * self.saved.min(capacity_bytes),
        }
    }

    /// Charge the sum of scalefactor and Huffman bits across all granules.
    /// On failure no state changes. A reset drains all savings after this frame.
    pub fn commit(&mut self, used_bits: usize, reset: bool) -> Result<Settlement, Overspent> {
        let frame = self.frame();
        if used_bits > frame.available_bits {
            return Err(Overspent {
                used_bits,
                available_bits: frame.available_bits,
            });
        }
        let left = self.saved * 8 + frame.main_bits - used_bits;
        let remaining_bytes = if reset {
            0
        } else {
            (left / 8).min(frame.capacity_bytes)
        };
        let stuffing = left - remaining_bytes * 8;
        // Put as many whole stuffing bytes as possible in earlier frames.
        let pre = (stuffing / 8).min(self.saved);
        let result = Settlement {
            main_data_begin: self.saved - pre,
            drain_pre_bits: pre * 8,
            drain_post_bits: stuffing - pre * 8,
            remaining_bytes,
        };
        self.saved = remaining_bytes;
        self.slots.advance();
        Ok(result)
    }
}
