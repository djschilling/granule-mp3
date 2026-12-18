// SPDX-License-Identifier: LGPL-2.0-or-later
//! Analysis uses floating point in signed 16-bit units. Power-of-two
//! scaling preserves the low bits of 24-bit PCM through the input stage.
pub(crate) trait Sample: Copy {
    fn valid(self) -> bool;
    fn scaled(self) -> f32;
}

impl Sample for i16 {
    fn valid(self) -> bool {
        true
    }
    fn scaled(self) -> f32 {
        f32::from(self)
    }
}

impl Sample for i32 {
    fn valid(self) -> bool {
        (-8_388_608..8_388_608).contains(&self)
    }
    fn scaled(self) -> f32 {
        self as f32 / 256.0
    }
}

impl Sample for f32 {
    fn valid(self) -> bool {
        self.is_finite()
    }
    fn scaled(self) -> f32 {
        self.clamp(-1., 1.) * 32768.
    }
}
