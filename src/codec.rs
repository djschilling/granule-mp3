// SPDX-License-Identifier: LGPL-2.0-or-later
// Group the codec stages for the optional C comparison harness.
#[path = "analysis/mod.rs"]
pub mod analysis;
#[path = "bitstream/mod.rs"]
pub mod bitstream;
#[path = "planner.rs"]
pub mod planner;
#[path = "psycho/mod.rs"]
pub mod psycho;
#[path = "quantize/mod.rs"]
pub mod quantize;
#[path = "reservoir.rs"]
pub mod reservoir;
#[path = "stereo/mod.rs"]
pub mod stereo;
