// SPDX-License-Identifier: LGPL-2.0-or-later
//! Select a code-generation target for complete DSP loops. The operation
//! itself is always safe and uses the same Rust arithmetic on both paths.

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
fn accelerated<T>(op: impl FnOnce() -> T) -> T {
    op()
}

#[inline(always)]
pub(crate) fn dispatch<T>(op: impl FnOnce() -> T) -> T {
    #[cfg(all(test, target_arch = "x86_64"))]
    if tests::PORTABLE.get() {
        return op();
    }
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") && std::is_x86_feature_detected!("fma") {
        // SAFETY: Rust's feature detection checks both CPU support and OS
        // support for AVX register state. These are all features requested
        // by accelerated. No target-specific function pointer escapes.
        #[allow(unsafe_code)]
        return unsafe { accelerated(op) };
    }
    op()
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use crate::{Channels, Config, Encoder, SAMPLES_PER_FRAME};

    // Only the serial encoder on this test thread can see the override.
    thread_local! {
        pub(super) static PORTABLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    fn encode(config: Config, pcm: &[i16]) -> Vec<u8> {
        let mut encoder = Encoder::new(config);
        let mut mp3 = Vec::new();
        for chunk in pcm.chunks(1018) {
            encoder.push(chunk, &mut mp3).unwrap();
        }
        encoder.finish(&mut mp3).unwrap();
        mp3
    }

    #[test]
    fn dispatch_preserves_portable_bitstream() {
        let mut seed = 41_u32;
        let mut pcm = Vec::new();
        for i in 0..(120 * SAMPLES_PER_FRAME + 17) {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let noise = (seed >> 16) as i16;
            let sample = match i % 8192 {
                0..512 => 0,
                512 => i16::MAX,
                _ => noise / 2,
            };
            pcm.extend([sample, sample / 2 + noise / 4]);
        }
        for (rate, bitrate) in [(44100, 96), (48000, 64), (96000, 192)] {
            let config = Config::for_input(rate, Channels::Stereo, bitrate).unwrap();
            PORTABLE.set(true);
            let portable = encode(config, &pcm);
            PORTABLE.set(false);
            let selected = encode(config, &pcm);
            assert!(!portable.is_empty() && portable == selected, "{config:?}");
        }
    }
}
