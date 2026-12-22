// SPDX-License-Identifier: LGPL-2.0-or-later
use super::{Config, EncodeError, Encoder, SAMPLES_PER_FRAME};
use crate::{Channels, pcm::Sample};

/// Encode a complete signed 16-bit recording on one thread, without tags.
/// Stereo samples alternate left and right. Use [Encoder] for incremental input.
///
/// # Errors
/// Returns the same errors as [Encoder::push] and [Encoder::finish].
pub fn encode(pcm: &[i16], config: Config) -> Result<Vec<u8>, EncodeError> {
    complete(pcm, config)
}

/// Encode a complete recording of right-aligned signed 24-bit samples.
///
/// # Errors
/// Returns the same errors as [Encoder::push_i24] and [Encoder::finish].
pub fn encode_i24(pcm: &[i32], config: Config) -> Result<Vec<u8>, EncodeError> {
    complete(pcm, config)
}

/// Encode a complete recording of normalized floating-point samples.
///
/// # Errors
/// Returns the same errors as [Encoder::push_f32] and [Encoder::finish].
pub fn encode_f32(pcm: &[f32], config: Config) -> Result<Vec<u8>, EncodeError> {
    complete(pcm, config)
}

fn complete(pcm: &[impl Sample], config: Config) -> Result<Vec<u8>, EncodeError> {
    let mut encoder = Encoder::new(config);
    let mut out = Vec::new();
    encoder.push_pcm(pcm, &mut out)?;
    encoder.finish(&mut out)?;
    Ok(out)
}

pub(super) fn validate(config: Config, pcm: &[impl Sample]) -> Result<(), EncodeError> {
    if !pcm.len().is_multiple_of(config.channels().count()) {
        return Err(EncodeError::IncompletePair);
    }
    if !pcm.iter().all(|s| s.valid()) {
        return Err(EncodeError::InvalidSample);
    }
    Ok(())
}

// Validate both channels before submitting even the first frame. Limit
// temporary storage to a single frame regardless of the input duration.
pub(super) fn stereo<T: Sample + Default, E>(
    config: Config,
    left: &[T],
    right: &[T],
    invalid: impl FnOnce(EncodeError) -> E,
    mut submit: impl FnMut(&[T]) -> Result<(), E>,
) -> Result<(), E> {
    if config.channels() != Channels::Stereo || left.len() != right.len() {
        return Err(invalid(EncodeError::IncompletePair));
    }
    if !left.iter().chain(right).all(|s| s.valid()) {
        return Err(invalid(EncodeError::InvalidSample));
    }
    let mut pairs = [[T::default(); 2]; SAMPLES_PER_FRAME];
    for (l, r) in left
        .chunks(SAMPLES_PER_FRAME)
        .zip(right.chunks(SAMPLES_PER_FRAME))
    {
        for (pair, (&a, &b)) in pairs.iter_mut().zip(l.iter().zip(r)) {
            *pair = [a, b];
        }
        submit(pairs[..l.len()].as_flattened())?;
    }
    Ok(())
}
