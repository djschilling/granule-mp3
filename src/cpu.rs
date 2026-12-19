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
