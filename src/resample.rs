// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of LAME util.c, modified 2026-12-21. See NOTICE.md.
//! Streaming downsampling with LAME's Blackman-windowed sinc filter.
use crate::Config;
use std::f64::consts::PI;

// Integer ratios use 33 taps centered on an input sample. Other ratios
// use 32 taps with a phase between the two middle samples.
pub(crate) const HALF: usize = 16;
const MAX_PHASES: u32 = 320;

pub(crate) struct Downsampler {
    filters: Vec<[f32; 33]>,
    channels: usize,
    input: u32,
    output: u32,
    // Source position in units of 1/output samples, relative to the
    // first sample after the retained left half of the filter.
    position: u64,
    history: Vec<f32>,
    pub pcm: Vec<f32>,
}

fn filter(length: usize, offset: f64, cutoff: f64) -> [f32; 33] {
    let mut taps = [0.; 33];
    for (i, tap) in taps[..=length].iter_mut().enumerate() {
        let x = ((i as f64 - offset) / length as f64).clamp(0., 1.);
        let window = 0.42 - 0.5 * (2. * PI * x).cos() + 0.08 * (4. * PI * x).cos();
        let angle = PI * length as f64 * (x - 0.5);
        *tap = if angle == 0. {
            cutoff
        } else {
            window * (angle * cutoff).sin() / angle
        } as f32;
    }
    let sum = taps.iter().sum::<f32>();
    for tap in &mut taps {
        *tap /= sum;
    }
    taps
}

impl Downsampler {
    pub fn new(config: Config) -> Option<Self> {
        let input = config.input_sample_rate();
        let output = config.sample_rate();
        if input == output {
            return None;
        }
        let channels = config.channels().count();
        let (mut a, mut b) = (input, output);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        let phases = (output / a).min(MAX_PHASES);
        let cutoff = f64::from(output) / f64::from(input);
        let filters = if phases == 1 {
            vec![filter(32, 0., cutoff)]
        } else {
            (0..=2 * phases)
                .map(|i| filter(31, f64::from(i) / f64::from(2 * phases) - 0.5, cutoff))
                .collect()
        };
        let left = if phases == 1 { HALF } else { HALF - 1 };
        Some(Self {
            filters,
            channels,
            input,
            output,
            position: 0,
            history: vec![0.; left * channels],
            pcm: Vec::new(),
        })
    }

    pub fn convert(&mut self, input: &[impl crate::pcm::Sample], finish: bool) {
        self.pcm.clear();
        let n = self.channels;
        self.history
            .extend(input.iter().copied().map(crate::pcm::Sample::scaled));
        if finish {
            // Complete the last centered windows without extending the signal.
            self.history.resize(self.history.len() + HALF * n, 0.);
        }
        crate::cpu::dispatch(|| self.filter_ready(n));
    }

    // A single phase means an integer rate ratio. Process four windows
    // together so LLVM can interleave independent FMA chains without
    // changing the accumulation order within any output sample.
    #[inline(always)]
    fn integer_windows<const N: usize>(&mut self, ready: usize) {
        let stride = (self.input / self.output) as usize;
        let rate = u64::from(self.output);
        let mut start = (self.position / rate) as usize;
        let samples = self.history.as_chunks::<N>().0;
        let taps = &self.filters[0];
        while start + 3 * stride < ready {
            let windows =
                [0, 1, 2, 3].map(|i| samples[start + i * stride..].first_chunk::<33>().unwrap());
            let mut sum = [[0.0; N]; 4];
            for (i, &weight) in taps.iter().enumerate() {
                for (out, window) in sum.iter_mut().zip(windows) {
                    for (dst, sample) in out.iter_mut().zip(window[i]) {
                        *dst = sample.mul_add(weight, *dst);
                    }
                }
            }
            self.pcm.extend_from_slice(sum.as_flattened());
            start += 4 * stride;
        }
        self.position = start as u64 * rate;
    }

    #[inline]
    fn phase(&self, position: u64, rate: u64) -> usize {
        (((position % rate) * (self.filters.len() - 1) as u64 + rate / 2) / rate) as usize
    }

    // The fractional clock picks a separate filter for each window.
    // Interleave eight independent accumulators, keeping the tap order
    // and phase rounding of the single-window tail below.
    #[inline(always)]
    fn fractional_windows<const N: usize>(&mut self, ready: usize) {
        let step = u64::from(self.input);
        let rate = u64::from(self.output);
        let samples = self.history.as_chunks::<N>().0;
        while (self.position + 7 * step) / rate < ready as u64 {
            let windows = [0, 1, 2, 3, 4, 5, 6, 7].map(|i| {
                let pos = self.position + i * step;
                let start = (pos / rate) as usize;
                (
                    samples[start..].first_chunk::<32>().unwrap(),
                    &self.filters[self.phase(pos, rate)],
                )
            });
            let mut sum = [[0.0; N]; 8];
            for i in 0..32 {
                for (out, (window, taps)) in sum.iter_mut().zip(windows) {
                    for (dst, sample) in out.iter_mut().zip(window[i]) {
                        *dst = sample.mul_add(taps[i], *dst);
                    }
                }
            }
            self.pcm.extend_from_slice(sum.as_flattened());
            self.position += 8 * step;
        }
    }

    #[cfg_attr(target_arch = "x86_64", inline(always))]
    fn filter_ready(&mut self, n: usize) {
        let length = if self.filters.len() == 1 { 33 } else { 32 };
        let rate = u64::from(self.output);
        let ready = (self.history.len() / n).saturating_sub(length - 1);
        if length == 33 {
            if n == 1 {
                self.integer_windows::<1>(ready);
            } else {
                self.integer_windows::<2>(ready);
            }
        } else if n == 1 {
            self.fractional_windows::<1>(ready);
        } else {
            self.fractional_windows::<2>(ready);
        }
        // At most three integer or seven fractional windows remain.
        while self.position / rate < ready as u64 {
            let start = (self.position / rate) as usize * n;
            let taps = &self.filters[self.phase(self.position, rate)][..length];
            let samples = &self.history[start..start + length * n];
            if n == 1 {
                self.pcm.push(
                    samples
                        .iter()
                        .zip(taps)
                        .fold(0., |s, (x, w)| x.mul_add(*w, s)),
                );
            } else {
                let (mut l, mut r) = (0., 0.);
                for (&[a, b], &w) in samples.as_chunks::<2>().0.iter().zip(taps) {
                    l = a.mul_add(w, l);
                    r = b.mul_add(w, r);
                }
                self.pcm.extend([l, r]);
            }
            self.position += u64::from(self.input);
        }
        self.history.drain(..ready * n);
        self.position -= ready as u64 * rate;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Channels::{Mono, Stereo};

    #[test]
    fn integer_windows_match_scalar_fma_including_partial_batches() {
        for channels in [Mono, Stereo] {
            let n = channels.count();
            for rate in [88200, 96000, 144000, 176400, 192000] {
                let cfg = Config::for_input(rate, channels, 80).unwrap();
                let stride = (rate / cfg.sample_rate()) as usize;
                for frames in 37..41 {
                    let mut filter = Downsampler::new(cfg).unwrap();
                    let len = (frames - 1) * stride + 1;
                    let samples: Vec<_> = (0..len * n).map(|i| (i * 19337 + 83) as i16).collect();
                    let mut padded = vec![0; HALF * n];
                    padded.extend_from_slice(&samples);
                    padded.resize((len + 2 * HALF) * n, 0);
                    let mut expected = Vec::new();
                    for start in (0..len).step_by(stride) {
                        for ch in 0..n {
                            let mut value = 0.0;
                            for (i, &weight) in filter.filters[0].iter().enumerate() {
                                let x = padded[(start + i) * n + ch];
                                value = f32::from(x).mul_add(weight, value);
                            }
                            expected.push(value);
                        }
                    }
                    filter.convert(&samples, true);
                    assert_eq!(filter.pcm, expected);
                }
            }
        }
    }

    #[test]
    fn fractional_windows_match_scalar_phase_and_fma_order() {
        for channels in [Mono, Stereo] {
            let n = channels.count();
            for rate in [44101, 46000, 48001, 50000, 100000, 191999] {
                let cfg = Config::for_input(rate, channels, 96).unwrap();
                let mut filter = Downsampler::new(cfg).unwrap();
                let output = u64::from(cfg.sample_rate());
                let phases = (filter.filters.len() - 1) as u64;
                let input: Vec<_> = (0..997 * n).map(|i| (i * 19337 + 83) as i16).collect();
                let mut padded = vec![0; (HALF - 1) * n];
                padded.extend_from_slice(&input);
                padded.extend(vec![0; HALF * n]);
                let mut expected = Vec::new();
                let mut pos = 0;
                while pos / output < 997 {
                    let start = (pos / output) as usize;
                    let phase = ((pos % output) * phases + output / 2) / output;
                    for ch in 0..n {
                        let mut value = 0.;
                        for (i, &w) in filter.filters[phase as usize][..32].iter().enumerate() {
                            value = f32::from(padded[(start + i) * n + ch]).mul_add(w, value);
                        }
                        expected.push(value);
                    }
                    pos += u64::from(rate);
                }
                // Vary the number of scalar windows after the last group of eight.
                for size in 41..49 {
                    let mut actual = Vec::new();
                    for chunk in input.chunks(size * n) {
                        filter.convert(chunk, false);
                        actual.extend_from_slice(&filter.pcm);
                    }
                    filter.convert(&[] as &[i16], true);
                    actual.extend_from_slice(&filter.pcm);
                    assert!(actual == expected, "{rate} Hz, {n} channels, chunk {size}");
                    filter = Downsampler::new(cfg).unwrap();
                }
            }
        }
    }

    #[test]
    fn exact_clock_and_chunk_independence() {
        for (rate, expected) in [
            (44101, 44100),
            (46000, 44100),
            (48001, 48000),
            (88200, 44100),
            (96000, 48000),
            (100000, 48000),
            (176400, 44100),
            (192000, 48000),
        ] {
            let config = Config::for_input(rate, Stereo, 80).unwrap();
            assert_eq!(config.sample_rate(), expected);
            let input: Vec<_> = (0..9317).flat_map(|i| [(i * 377) as i16, 0]).collect();
            let mut reference = Downsampler::new(config).unwrap();
            reference.convert(&input, true);
            assert_eq!(
                reference.pcm.len(),
                2 * (9317 * expected as usize).div_ceil(rate as usize)
            );
            assert!(reference.pcm.iter().skip(1).step_by(2).all(|&x| x == 0.));
            for size in [2, 34, 2222] {
                let mut filter = Downsampler::new(config).unwrap();
                let mut result = Vec::new();
                for chunk in input.chunks(size) {
                    filter.convert(chunk, false);
                    result.extend_from_slice(&filter.pcm);
                    assert!(filter.history.len() <= 64);
                }
                filter.convert(&[] as &[i16], true);
                result.extend_from_slice(&filter.pcm);
                assert!(result == reference.pcm, "{rate} Hz, chunk {size}");
            }
        }
        for hz in [44100, 48000] {
            assert_eq!(Config::new(hz, Mono, 64), Config::for_input(hz, Mono, 64));
        }
        assert!(Config::for_input(32000, Mono, 64).is_err());
    }

    #[test]
    fn downsampling_preserves_passband_and_rejects_aliases() {
        let config = Config::for_input(96000, Mono, 64).unwrap();
        let amplitude = |hz: f64| {
            let pcm: Vec<_> = (0..9600)
                .map(|i| (20000. * (2. * PI * hz * i as f64 / 96000.).sin()) as i16)
                .collect();
            let mut filter = Downsampler::new(config).unwrap();
            filter.convert(&pcm, true);
            let center = &filter.pcm[48..4752];
            (center.iter().map(|x| x * x).sum::<f32>() * 2. / center.len() as f32).sqrt()
        };
        assert!((amplitude(1000.) - 20000.).abs() < 20.);
        assert!(amplitude(36000.) < 20.);
    }
}
