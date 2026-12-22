// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-22. LGPL-2.0-or-later. See NOTICE.md.
//! Streaming MPEG-1 psychoacoustic analysis for FLAME's CBR profiles.
//! Adapted from LAME/FLAME psymodel.c, LGPL-2.0-or-later.
//! Copyright Mark Taylor (1999-2000), Naoki Shibata (2001-2002),
//! Takehiro Tominaga (2000-2003), Robert Hegemann (2000-2012),
//! Gabriel Bouvigne and Alexander Leidinger (2000-2005).
mod attack;
mod fft;
mod hearing;
mod masking;
mod partition;
use crate::{
    Config, SAMPLES_PER_FRAME,
    analysis::{Analysis, Block, IncompletePair},
    quantize::{Band, Buffers, Unit},
};
use attack::Detector;
use fft::Transform;
pub(crate) use hearing::{Hearing, Profile};
pub(crate) use masking::{Tonality, bark};
use partition::Layout;

/// Energy and masking threshold of one frequency band.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mask {
    /// Energy in the FFT scalefactor band.
    pub energy: f32,
    /// Allowed noise in the same FFT energy units.
    pub threshold: f32,
}

/// Spectral data and masking estimates for one channel of a granule.
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    /// Window sequence selected by transient detection.
    pub block: Block,
    /// FFT bands in quantizer order. The first granule carries the
    /// reference model's initial energy and threshold of 1e20.
    pub masks: Vec<Mask>,
    /// Signed MDCT coefficients, grouped in quantizer order.
    pub bands: Vec<Vec<f32>>,
    /// Noise energy from calc_xmin, before FLAME's MDCT masking adjustment.
    pub base_xmin: Vec<f32>,
    /// Allowed noise energy after FLAME's tonal and high-frequency adjustment.
    pub xmin: Vec<f32>,
}

impl Channel {
    pub(crate) fn inactive(&self) -> bool {
        let mut energy = 0.;
        for lines in &self.bands {
            for x in lines {
                energy += x.abs();
            }
            if energy > 1e-20 {
                return false;
            }
        }
        energy <= 1e-20
    }

    /// For automatic stereo and band tuning use [crate::stereo::Processor].
    /// This lower-level method accepts manual quantizer tuning (weight, hole cost and
    /// envelope blend) for each band in scalefactor order. As in init_xrpow,
    /// silent spectra are inactive and need no tuning.
    #[cfg(any(test, feature = "unstable-internals"))]
    pub fn into_unit(self, tuning: impl FnMut(usize) -> (f32, f32, f32)) -> Unit {
        if self.inactive() {
            return Unit {
                block: self.block,
                bands: Vec::new(),
            };
        }
        self.active_unit(tuning)
    }

    pub(crate) fn active_unit(self, mut tuning: impl FnMut(usize) -> (f32, f32, f32)) -> Unit {
        Unit {
            block: self.block,
            bands: self
                .bands
                .into_iter()
                .zip(self.xmin)
                .enumerate()
                .map(|(i, (spectrum, mask))| {
                    let (weight, hole_cost, envelope) = tuning(i);
                    Band {
                        spectrum,
                        mask,
                        weight,
                        hole_cost,
                        envelope,
                    }
                })
                .collect(),
        }
    }
}

/// Half a frame of analysis, covering 576 samples per channel.
#[derive(Clone, Debug, PartialEq)]
pub struct Granule {
    /// Input channels in PCM order before the stereo decision.
    pub channels: Vec<Channel>,
    /// Joint stereo candidates before choosing the coding mode.
    pub stereo: Option<Stereo>,
}

/// Additional measurements for evaluating joint stereo.
#[derive(Clone, Debug, PartialEq)]
pub struct Stereo {
    /// Band masks for the mid channel followed by the side channel.
    pub mid_side: [Vec<Mask>; 2],
    /// Unsmoothed perceptual entropy in left, right, mid, side order.
    pub entropy: [f32; 4],
    /// Side energy divided by total mid/side energy above the first 11 bins.
    pub side_fraction: f32,
}

/// Analysis results for the two granules of an MPEG-1 frame.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// Stream settings used to analyze these samples.
    pub config: Config,
    /// First and second granule in time order.
    pub granules: [Granule; 2],
    /// Adaptive scale for the absolute threshold of hearing.
    pub ath_adjust: f32,
}

struct Pending {
    long: Vec<Vec<Mask>>,
    short: Vec<Vec<Mask>>,
    loudness: f32,
    side_fraction: f32,
}

struct Decision {
    silent_input: bool,
    entropy: [f32; 4],
    side_fraction: f32,
    block: Block,
    masks: Vec<Vec<Mask>>,
    loudness: f32,
}

// The first FFT begins 224 samples before PCM sample zero. Each call
// computes the next granule's masks and finalizes the previous block.
const LEAD: usize = 224;
const NEEDED: usize = 1024 + 576;

/// PCM to masking thresholds and synchronized LR spectra. Use one
/// instance per stream to preserve window and pre-echo history.
pub struct Model {
    defer_thresholds: bool,
    profile: Profile,
    long: Layout,
    short: Layout,
    fft: Transform,
    fft_short: Transform,
    hearing: Hearing,
    detectors: Vec<Detector>,
    // Reuse temporary Bark partition storage across both window types.
    partitions: Vec<[Mask; 64]>,
    history: Vec<[[f32; 2]; 64]>,
    previous: Block,
    mask_scale: f32,
    pending: Pending,
    analysis: Analysis,
    overlap_silent: bool,
    pcm: Vec<f32>,
    resampler: Option<crate::resample::Downsampler>,
}

impl Model {
    // The encoder determines LR versus MS before computing xmin.
    // The public analysis API always returns complete LR thresholds.
    pub(crate) fn for_encoder(config: Config) -> Self {
        Self {
            defer_thresholds: true,
            ..Self::new(config)
        }
    }

    /// Create the analysis model with per-band thresholds enabled.
    pub fn new(config: Config) -> Self {
        let profile = Profile::new(config);
        let channels = config.channels().count();
        let count = if channels == 2 { 4 } else { 1 };
        let initial = Mask {
            energy: 1e20,
            threshold: 1e20,
        };
        Self {
            defer_thresholds: false,
            long: Layout::new(&profile, 1024),
            short: Layout::new(&profile, 256),
            fft: Transform::new(1024),
            fft_short: Transform::new(256),
            hearing: Hearing::new(&profile),
            profile,
            detectors: vec![Detector::default(); count],
            partitions: vec![[Mask::default(); 64]; count],
            history: vec![[[1e20; 2]; 64]; count],
            previous: Block::Long,
            mask_scale: 1.,
            pending: Pending {
                long: vec![vec![initial; 22]; count],
                short: vec![vec![initial; 39]; count],
                loudness: 0.,
                side_fraction: 0.,
            },
            analysis: Analysis::new(config),
            overlap_silent: true,
            pcm: vec![0.; LEAD * channels],
            resampler: crate::resample::Downsampler::new(config),
        }
    }

    fn decide(&mut self, offset: usize) -> Decision {
        let config = self.profile.config;
        let n = config.channels().count();
        let gain = config.pcm_gain();
        let mut pcm = [[0f32; 1024]; 2];
        let source = &self.pcm[offset * n..(offset + 1024) * n];
        if n == 1 {
            for (dst, &x) in pcm[0].iter_mut().zip(source) {
                *dst = x * gain;
            }
        } else {
            for (i, &[l, r]) in source.as_chunks::<2>().0.iter().enumerate() {
                pcm[0][i] = l * gain;
                pcm[1][i] = r * gain;
            }
        }
        let pcm = &pcm[..n];
        let attacks = attack::analyze(
            &mut self.detectors,
            pcm,
            self.profile.attack,
            self.profile.side_attack,
        );
        let short = attacks.iter().any(|a| a.short);
        let (block, next) = attack::transition(self.previous, short);
        let silent_input = source.iter().all(|&x| x == 0.);
        let mut pending = if silent_input {
            self.silent_masks()
        } else {
            self.masks(pcm, short)
        };
        for (i, a) in attacks.iter().enumerate() {
            a.preecho(&mut pending.short[i], &self.pending.short[i]);
        }
        self.previous = next;
        let old = std::mem::replace(&mut self.pending, pending);
        let masks = if block == Block::Short {
            old.short
        } else {
            old.long
        };
        let mut entropy = [0.; 4];
        if n == 2 {
            for (dst, m) in entropy.iter_mut().zip(&masks) {
                *dst = hearing::entropy(m, block, self.mask_scale);
            }
        }
        Decision {
            silent_input,
            block,
            masks,
            side_fraction: old.side_fraction,
            entropy,
            loudness: old.loudness,
        }
    }

    // A completely silent FFT window has zero energy and thresholds in
    // every partition, even during a block transition. Advance the long
    // masking history exactly once. Attack detection, delayed decisions
    // and the overlapping filterbank must still account for earlier input.
    fn silent_masks(&mut self) -> Pending {
        self.long.advance_silence(&mut self.history);
        let count = self.partitions.len();
        Pending {
            long: vec![vec![Mask::default(); 22]; count],
            short: vec![vec![Mask::default(); 39]; count],
            loudness: 0.,
            side_fraction: 0.,
        }
    }

    fn masks(&mut self, pcm: &[[f32; 1024]], short: bool) -> Pending {
        let n = pcm.len();
        let bins = self.fft.energy(pcm, 0);
        let loudness = self.hearing.loudness(&bins, n);
        let side_fraction = if n == 2 {
            let mid: f32 = bins[2][11..].iter().sum();
            let side: f32 = bins[3][11..].iter().sum();
            if mid + side > 0. {
                side / (mid + side)
            } else {
                0.
            }
        } else {
            0.
        };
        self.long.mask(
            &bins,
            self.mask_scale,
            Some((&mut self.history, self.previous)),
            &mut self.partitions,
        );
        let scale = self.hearing.adjust * 10f32.powf(0.1 * self.profile.offset);
        if !short && n == 2 {
            self.long
                .stereo(&mut self.partitions, self.profile.msfix, scale);
        }
        let long = self
            .partitions
            .iter()
            .map(|x| self.long.convert(x, false).collect())
            .collect();
        // Long blocks still need a short-window history for pre-echo
        // control if an attack follows. Derive it from the long FFT.
        let mut small: Vec<_> = if short {
            vec![vec![Mask::default(); 39]; self.partitions.len()]
        } else {
            self.partitions
                .iter()
                .map(|x| {
                    self.long
                        .convert(x, true)
                        .flat_map(|mut v| {
                            v.threshold /= 64.;
                            [v; 3]
                        })
                        .collect::<Vec<_>>()
                })
                .collect()
        };
        if short {
            for w in 0..3 {
                let bins = self.fft_short.energy(pcm, 192 * (w + 1));
                self.short
                    .mask(&bins, self.mask_scale, None, &mut self.partitions);
                if n == 2 {
                    self.short
                        .stereo(&mut self.partitions, self.profile.msfix, scale);
                }
                for (out, x) in small.iter_mut().zip(&self.partitions) {
                    for (dst, m) in out[w..]
                        .iter_mut()
                        .step_by(3)
                        .zip(self.short.convert(x, true))
                    {
                        *dst = m;
                    }
                }
            }
        }
        Pending {
            long,
            short: small,
            loudness,
            side_fraction,
        }
    }

    fn frame(&mut self, buffers: &mut Buffers) -> Frame {
        let config = self.profile.config;
        let n = config.channels().count();
        let decisions = [self.decide(0), self.decide(576)];
        // The last granule sets the CBR masking adjustment for the next frame.
        let db = match config.kbps() {
            160 => -2.,
            192 => -4.,
            224 => -6.,
            256 => -8.,
            320 => -10.,
            _ => 0.,
        };
        self.mask_scale = 10f32.powf(
            db * if decisions[1].block == Block::Short {
                0.11
            } else {
                0.1
            },
        );
        self.hearing
            .update(decisions[0].loudness.max(decisions[1].loudness));
        // The two FFT windows cover every PCM sample in this frame.
        // One full zero frame flushes the 528-sample polyphase delay in
        // its first granule and the MDCT overlap in its second. Only then
        // can the encoder omit both transforms and send empty bands.
        // The public analysis API always returns the complete layout.
        let silent = decisions[0].silent_input && decisions[1].silent_input;
        let skip = self.defer_thresholds && self.overlap_silent && silent;
        self.overlap_silent = silent;
        let mut spectra = Vec::new();
        if !skip {
            spectra.reserve_exact(2 * n);
            self.analysis.frame(
                &self.pcm[LEAD * n..(LEAD + SAMPLES_PER_FRAME) * n],
                |g, _| decisions[g % 2].block,
                &mut spectra,
            );
        }
        let mut spectra = spectra.into_iter();
        let mut unit = 0;
        let granules = decisions.map(|mut d| {
            let stereo = if n == 2 {
                Some(Stereo {
                    mid_side: d.masks.split_off(2).try_into().unwrap(),
                    entropy: d.entropy,
                    side_fraction: d.side_fraction,
                })
            } else {
                None
            };
            let channels = d
                .masks
                .into_iter()
                .map(|masks| {
                    let bands: Vec<_> = if skip {
                        Vec::new()
                    } else {
                        spectra
                            .next()
                            .unwrap()
                            .bands_reusing(config, buffers.spectra(unit))
                            .collect()
                    };
                    unit += 1;
                    let (base_xmin, xmin) = if self.defer_thresholds {
                        (Vec::new(), Vec::new())
                    } else {
                        self.hearing
                            .thresholds(&self.profile, d.block, &bands, &masks, false)
                    };
                    Channel {
                        block: d.block,
                        masks,
                        bands,
                        base_xmin,
                        xmin,
                    }
                })
                .collect();
            Granule { channels, stereo }
        });
        self.pcm.drain(..SAMPLES_PER_FRAME * n);
        Frame {
            config,
            granules,
            ath_adjust: self.hearing.adjust,
        }
    }

    /// Interleaved PCM at the configured sample rate. The FFT needs
    /// 224 samples per channel beyond each complete frame.
    #[cfg(any(test, feature = "unstable-internals"))]
    pub fn push(&mut self, input: &[i16]) -> Result<Vec<Frame>, IncompletePair> {
        self.push_reusing(input, &mut Buffers::default())
    }

    pub(crate) fn push_reusing(
        &mut self,
        input: &[impl crate::pcm::Sample],
        buffers: &mut Buffers,
    ) -> Result<Vec<Frame>, IncompletePair> {
        let n = self.profile.config.channels().count();
        if !input.len().is_multiple_of(n) {
            return Err(IncompletePair);
        }
        if let Some(mut filter) = self.resampler.take() {
            filter.convert(input, false);
            let frames = self.append(filter.pcm.iter().copied(), buffers);
            self.resampler = Some(filter);
            Ok(frames)
        } else {
            Ok(self.append(
                input.iter().copied().map(crate::pcm::Sample::scaled),
                buffers,
            ))
        }
    }

    fn append(
        &mut self,
        mut input: impl ExactSizeIterator<Item = f32>,
        buffers: &mut Buffers,
    ) -> Vec<Frame> {
        let n = self.profile.config.channels().count();
        let mut frames = vec![];
        while input.len() > 0 {
            let take = (NEEDED * n - self.pcm.len()).min(input.len());
            self.pcm.extend(input.by_ref().take(take));
            if self.pcm.len() == NEEDED * n {
                frames.push(self.frame(buffers));
            }
        }
        frames
    }

    // Downsampling can release at most one sample per padded input
    // position. Each frame drained by append removes exactly one frame
    // from this count. The final delay frame is unconditional.
    pub(crate) fn finish_frame_bound(&self) -> usize {
        let buffered = self.pcm.len() / self.profile.config.channels().count() - LEAD;
        let tail = if self.resampler.is_some() {
            crate::resample::HALF
        } else {
            0
        };
        (buffered + tail).div_ceil(SAMPLES_PER_FRAME) + 1
    }

    /// Zero-pad the remaining input and drain the analysis delay once.
    pub fn finish(self) -> Vec<Frame> {
        self.finish_with_lookahead(0)
    }

    pub(crate) fn finish_with_lookahead(mut self, extra: usize) -> Vec<Frame> {
        let n = self.profile.config.channels().count();
        let mut frames = vec![];
        if let Some(mut filter) = self.resampler.take() {
            filter.convert(&[] as &[i16], true);
            frames = self.append(filter.pcm.iter().copied(), &mut Buffers::default());
        }
        let remaining = self.pcm.len() / n - LEAD;
        for _ in 0..=remaining.div_ceil(SAMPLES_PER_FRAME) + extra {
            self.pcm.resize(NEEDED * n, 0.);
            frames.push(self.frame(&mut Buffers::default()));
        }
        frames
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Channels;

    #[test]
    fn only_omit_bands_after_both_transform_histories_are_clear() {
        let config = Config::new(48000, Channels::Stereo, 96).unwrap();
        let mut pcm = vec![0i16; (5 * SAMPLES_PER_FRAME + LEAD) * 2];
        // Last sample of frame zero also lies in the next FFT window.
        pcm[2 * SAMPLES_PER_FRAME - 1] = i16::MAX;
        let fast = Model::for_encoder(config).push(&pcm).unwrap();
        let full = Model::new(config).push(&pcm).unwrap();
        assert_eq!(fast.len(), 5);
        for (i, (a, b)) in fast.iter().zip(&full).enumerate() {
            for (g, reference) in a.granules.iter().zip(&b.granules) {
                for (ch, original) in g.channels.iter().zip(&reference.channels) {
                    assert_eq!(ch.bands.is_empty(), i >= 3);
                    assert!(!original.bands.is_empty());
                    assert_eq!(ch.block, original.block);
                    if ch.bands.is_empty() {
                        assert!(original.bands.iter().flatten().all(|&x| x == 0.));
                    } else {
                        assert_eq!(ch.bands, original.bands);
                    }
                }
            }
        }
    }

    #[test]
    fn silent_window_matches_full_analysis_across_block_transitions() {
        for channels in [Channels::Mono, Channels::Stereo] {
            for hz in [44100, 48000] {
                let config = Config::new(hz, channels, 96).unwrap();
                let mut fast = Model::new(config);
                let mut full = Model::new(config);
                let signal: [[f32; 1024]; 2] = std::array::from_fn(|ch| {
                    std::array::from_fn(|i| ((i * (59 + ch) % 211) as f32 - 105.) * 10.)
                });
                let zero = [[0.; 1024]; 2];
                let n = channels.count();
                for block in [Block::Long, Block::Start, Block::Short, Block::Stop] {
                    fast.previous = block;
                    full.previous = block;
                    for short in [false, true] {
                        for model in [&mut fast, &mut full] {
                            model.masks(&signal[..n], short);
                        }
                        let a = fast.silent_masks();
                        let b = full.masks(&zero[..n], short);
                        assert_eq!(fast.history, full.history);
                        assert_eq!(a.long, b.long);
                        assert_eq!(a.short, b.short);
                        assert_eq!(a.loudness, b.loudness);
                        assert_eq!(a.side_fraction, b.side_fraction);
                        // Stale scratch partitions must not leak into the next window.
                        let a = fast.masks(&signal[..n], !short);
                        let b = full.masks(&signal[..n], !short);
                        assert_eq!(a.long, b.long);
                        assert_eq!(a.short, b.short);
                    }
                }
            }
        }
    }
}
