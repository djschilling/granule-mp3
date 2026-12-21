// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-21. LGPL-2.0-or-later. See NOTICE.md.
// Adapted from LAME/FLAME psymodel.c. See mod.rs for attribution.
use super::{Block, Mask, Profile};

// Keep the same single-precision rounding points as LAME. A tiny change in
// spreading weights can cross a discrete threshold in combine().
fn bark(hz: f32) -> f32 {
    let f = (f64::from(hz.max(0.)) * 0.001) as f32;
    (13. * (0.76 * f64::from(f)).atan() + 3.5 * (f64::from(f * f) / 56.25).atan()) as f32
}

fn spread(distance: f32) -> f32 {
    let d = distance * if distance >= 0. { 3. } else { 1.5 };
    let notch = if (0.5..=2.5).contains(&d) {
        let t = d - 0.5;
        8. * (t * t - 2. * t)
    } else {
        0.
    };
    let x = (f64::from(d) + 0.474) as f32;
    let level = (15.811389 + 7.5 * f64::from(x) - 17.5 * (1. + f64::from(x * x)).sqrt()) as f32;
    if level <= -60. {
        0.
    } else {
        10f64.powf(f64::from(level + notch) / 10.) as f32 / 0.6609193
    }
}

struct Partition {
    bins: std::ops::Range<usize>,
    inv_bins: f32,
    neighbors: f32,
    span: f32,
    min: f32,
    lower: f32,
    demask: f32,
    ath: f32,
    first: usize,
    weights: Vec<f32>,
    divide: u32,
}

pub(super) struct Layout {
    parts: Vec<Partition>,
    edges: Vec<(usize, f32)>,
    short_edges: Vec<(usize, f32)>,
}

const TONAL: [f32; 9] = [
    1., 0.79433, 0.63096, 0.63096, 0.63096, 0.63096, 0.63096, 0.25119, 0.11749,
];
const NEAR: [i32; 9] = [2, 2, 2, 1, 1, 1, 0, 0, -1];

// Sharing this loop avoids emitting a full reduction for every channel.
// FFT bin energies are nonnegative, so their unsigned bit patterns have
// the same ordering as their values. Keep the four sum lanes unchanged.
#[inline(never)]
fn energy_peak(values: &[f32]) -> (f32, f32) {
    match *values {
        [x] => return (x, x),
        [x, y] => return (x + y, x.max(y)),
        [x, y, z] => return ((x + y) + z, x.max(y).max(z)),
        _ => (),
    }
    let mut lanes = [0.; 4];
    let mut peaks = [0u32; 4];
    let mut accumulate = |q: &[f32; 4]| {
        for j in 0..4 {
            lanes[j] += q[j];
            peaks[j] = peaks[j].max(q[j].to_bits());
        }
    };
    // Four consecutive quads keep the additions vectorized.
    let (blocks, rem) = values.as_chunks::<16>();
    for block in blocks {
        for q in block.as_chunks::<4>().0 {
            accumulate(q);
        }
    }
    let (quads, tail) = rem.as_chunks::<4>();
    for q in quads {
        accumulate(q);
    }
    let mut sum = (lanes[0] + lanes[1]) + (lanes[2] + lanes[3]);
    let mut peak = peaks[0].max(peaks[1]).max(peaks[2].max(peaks[3]));
    for &v in tail {
        sum += v;
        peak = peak.max(v.to_bits());
    }
    (sum, f32::from_bits(peak))
}

// Distant maskers add only when their levels differ by less than 15 dB.
#[inline]
fn far(x: f32, y: f32) -> f32 {
    // Test both directions directly, without waiting for min and max.
    if (x < 31.622776 * y) & (y < 31.622776 * x) {
        x + y
    } else {
        x.max(y)
    }
}

#[inline]
fn add_far<const N: usize>(sum: &mut [f32; N], maskers: &[[f32; N]], weights: &[f32]) {
    for (m, &w) in maskers.iter().zip(weights) {
        *sum = std::array::from_fn(|ch| far(sum[ch], w * m[ch]));
    }
}

const EDGES: [f32; 8] = [
    1.154782, 1.3335215, 1.5399265, 1.7782794, 2.053525, 2.3713737, 2.7384195, 3.1622777,
];
const FACTORS: [f32; 9] = [
    1.33352, 1.35879, 1.38454, 1.39497, 1.40548, 1.3537, 1.30382, 1.22321, 1.14758,
];

// Nearby maskers reinforce each other. Only look up factors when
// at least one channel falls within the ratio cutoff.
#[inline]
fn combine<const N: usize>(x: [f32; N], y: [f32; N], radius: [i32; N], distance: i32) -> [f32; N] {
    if radius.iter().copied().max().is_some_and(|r| distance > r) {
        return std::array::from_fn(|ch| far(x[ch], y[ch]));
    }
    // For mono a binary search is cheaper than testing all eight edges.
    if N == 1 {
        let a = x[0].max(y[0]);
        let b = x[0].min(y[0]);
        let result = if a < 3.6517413 * b {
            let f = FACTORS[EDGES.partition_point(|&e| a >= b * e)];
            (x[0] + y[0]) * (f * f)
        } else {
            x[0] + y[0]
        };
        return [result; N];
    }
    let a: [f32; N] = std::array::from_fn(|ch| x[ch].max(y[ch]));
    let b: [f32; N] = std::array::from_fn(|ch| x[ch].min(y[ch]));
    let close: [u32; N] = std::array::from_fn(|ch| {
        u32::from(distance <= radius[ch]) & u32::from(a[ch] < 3.6517413 * b[ch])
    });
    let idx = if close.iter().fold(0, |a, b| a | b) != 0 {
        let mut scores = [0u32; N];
        for e in EDGES {
            for ch in 0..N {
                scores[ch] += u32::from(a[ch] >= b[ch] * e);
            }
        }
        // Narrow together after the vector comparisons. At most eight
        // thresholds can match, so all indices fit in a byte.
        scores.map(|i| i as u8)
    } else {
        [0; N]
    };
    std::array::from_fn(|ch| {
        let f = FACTORS[idx[ch] as usize];
        let sum = x[ch] + y[ch];
        let plain = if (distance <= radius[ch]) | (a[ch] < 31.622776 * b[ch]) {
            sum
        } else {
            a[ch]
        };
        if close[ch] != 0 { sum * (f * f) } else { plain }
    })
}

#[cfg(test)]
fn near(x: f32, y: f32) -> f32 {
    combine([x], [y], [1], 1)[0]
}

impl Layout {
    pub fn new(profile: &Profile, n: usize) -> Self {
        let config = profile.config;
        let rate = config.sample_rate() as f32;
        let hz = rate / n as f32;
        // Form partitions spanning at least 0.34 Bark between starts.
        let mut ranges = vec![];
        let mut start = 0;
        while start <= n / 2 {
            let mut end = start + 1;
            let base = bark(hz * start as f32);
            while end <= n / 2 && bark(hz * end as f32) - base < 0.34 {
                end += 1;
            }
            ranges.push(start..end);
            start = end;
        }
        let centers: Vec<_> = ranges
            .iter()
            .map(|r| 0.5 * (bark(hz * r.start as f32) + bark(hz * (r.end - 1) as f32)))
            .collect();
        let widths: Vec<_> = ranges
            .iter()
            .map(|r| bark(hz * (r.end as f32 - 0.5)) - bark(hz * (r.start as f32 - 0.5)))
            .collect();
        let parts = ranges
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let z = centers[i];
                let snr = if n == 1024 {
                    0.
                } else {
                    -8.25 + 3.75 * (z - 13.).max(0.) / 11.
                };
                let norm = 10f32.powf(snr * 0.1);
                let weights: Vec<_> = centers
                    .iter()
                    .zip(&widths)
                    .map(|(&c, &w)| spread(z - c) * w * norm)
                    .collect();
                let first = weights.iter().position(|&x| x > 0.).unwrap();
                let last = weights.iter().rposition(|&x| x > 0.).unwrap();
                let mut db = if n == 1024 {
                    20. * (z / 10. - 1.)
                } else {
                    let x = 7. * (z / 12. - 1.);
                    x * (1. + x.abs().ln_1p() * if x > 0. { 3.1 } else { 2.3 })
                };
                if db > 6. {
                    db = 30.;
                }
                db = db.max(-(config.kbps() as f32) / 64.);
                let center = hz * (r.start + r.len() / 2) as f32;
                let angle = std::f32::consts::PI * bark(center).min(15.5) / 15.5;
                let ath = r
                    .clone()
                    .map(|j| profile.hearing(hz * j as f32))
                    .fold(f32::INFINITY, f32::min);
                let (lo, hi) = (i.saturating_sub(1), (i + 2).min(ranges.len()));
                Partition {
                    bins: r.clone(),
                    inv_bins: (r.len() as f32).recip(),
                    neighbors: (hi - lo) as f32,
                    span: (ranges[hi - 1].end - ranges[lo].start - 1) as f32,
                    first,
                    weights: weights[first..=last].to_vec(),
                    // For a sum <= 8n and n <= 64 the excess from rounding
                    // this reciprocal up is below 1/n. Integer division
                    // by n can thus be replaced with a multiply and shift.
                    divide: 65536u32.div_ceil((last + 1 - first) as u32),
                    lower: 10f32.powf(-0.74 * (ranges.len() - i) as f32 / ranges.len() as f32),
                    min: 10f32.powf((db - 8.) * 0.1) * r.len() as f32,
                    demask: 10f32.powf(1.25 * (1. - angle.cos()) - 2.5),
                    ath: 10f32.powf((ath - 20.) * 0.1) * r.len() as f32,
                }
            })
            .collect();
        let edges = |block| {
            let bands = config.band_edges(block);
            let size = 2 * bands.last().unwrap();
            bands[1..]
                .iter()
                .map(|&end| {
                    let bin = ((n as f32 / size as f32) * (end as f32 - 0.5)).round() as usize;
                    let b = ranges.partition_point(|r| r.end <= bin.min(n / 2));
                    let lo = hz * ranges[b].start as f32;
                    let hi = hz * ranges[b].end.min(n / 2) as f32;
                    let portion =
                        ((rate / size as f32 * end as f32 - lo) / (hi - lo)).clamp(0., 1.);
                    (b, portion)
                })
                .collect()
        };
        Self {
            parts,
            edges: edges(Block::Long),
            short_edges: edges(Block::Short),
        }
    }

    pub fn advance_silence(&self, history: &mut [[[f32; 2]; 64]]) {
        for channel in history {
            for pair in &mut channel[..self.parts.len()] {
                *pair = [0., pair[0]];
            }
        }
    }

    // All four stereo spectra use the same Bark partitions and spreading
    // weights. Keep the running sum in channel order (L, R, M, S) so each
    // lane still sees every masker in its original frequency order.
    pub fn mask(
        &self,
        bins: &[Vec<f32>],
        scale: f32,
        history: Option<(&mut [[[f32; 2]; 64]], Block)>,
        data: &mut [[Mask; 64]],
    ) {
        match bins.len() {
            1 => self.mask_channels::<1>(bins, scale, history, data),
            4 => self.mask_channels::<4>(bins, scale, history, data),
            _ => unreachable!("expected mono or LR and MS spectra"),
        }
    }

    fn mask_channels<const N: usize>(
        &self,
        bins: &[Vec<f32>],
        scale: f32,
        mut history: Option<(&mut [[[f32; 2]; 64]], Block)>,
        data: &mut [[Mask; 64]],
    ) {
        let data = &mut data[..N];
        let mut peaks = [[0.; N]; 66];
        let mut means = [[0.; N]; 66];
        let mut energies = [[0.; N]; 64];
        let mut radius = [[0; N]; 64];
        let mut weighted = [[0.; N]; 64];
        let mut prefix = [[0u16; N]; 65];
        for (i, p) in self.parts.iter().enumerate() {
            for ch in 0..N {
                let (energy, peak) = energy_peak(&bins[ch][p.bins.clone()]);
                energies[i][ch] = energy;
                peaks[i + 1][ch] = peak;
                means[i + 1][ch] = energy * p.inv_bins;
            }
        }
        // Three neighboring partitions determine tonality. Process
        // all channels together and preserve each lane's addition order.
        for (i, p) in self.parts.iter().enumerate() {
            let indices: [usize; N] = std::array::from_fn(|ch| {
                let max = f32::from_bits(
                    peaks[i][ch]
                        .to_bits()
                        .max(peaks[i + 1][ch].to_bits())
                        .max(peaks[i + 2][ch].to_bits()),
                );
                let avg = means[i][ch] + means[i + 1][ch] + means[i + 2][ch];
                let ratio = 20. * (max * p.neighbors - avg) / (avg * p.span);
                // Mask silent lanes after converting the whole vector.
                ((ratio as u32).min(8) * u32::from(avg > 0.)) as usize
            });
            for ch in 0..N {
                let idx = indices[ch];
                radius[i][ch] = NEAR[idx];
                weighted[i][ch] = energies[i][ch] * TONAL[idx];
                prefix[i + 1][ch] = prefix[i][ch] + idx as u16;
            }
        }
        for (i, p) in self.parts.iter().enumerate() {
            let end = p.first + p.weights.len();
            // The first nonnegative masker always replaces zero.
            let mut sum = weighted[p.first].map(|v| v * p.weights[0]);
            let start = p.first + 1;
            let middle = i.saturating_sub(2).max(start);
            let right = (i + 3).min(end);
            add_far(
                &mut sum,
                &weighted[start..middle],
                &p.weights[1..middle - p.first],
            );
            for k in middle..right {
                let weight = p.weights[k - p.first];
                let distance = i.abs_diff(k) as i32;
                sum = combine(sum, weighted[k].map(|v| weight * v), radius[i], distance);
            }
            add_far(
                &mut sum,
                &weighted[right..end],
                &p.weights[right - p.first..],
            );
            for ch in 0..N {
                let total = prefix[end][ch] - prefix[p.first][ch];
                let avg = 0.5 * TONAL[((u32::from(total) * p.divide) >> 16) as usize];
                let mut t = sum[ch] * avg;
                let mask = &mut data[ch][i];
                mask.energy = energies[i][ch];
                if let Some((past, block)) = &mut history {
                    let [prev, older] = past[ch][i];
                    past[ch][i] = [t, prev];
                    if prev > 0. {
                        t = t.min(2. * prev);
                    } else if *block == Block::Short {
                        t = t.min(mask.energy * 0.3);
                    }
                    if *block == Block::Long && older > 0. {
                        t = t.min(16. * older);
                    }
                }
                mask.threshold =
                    t.min(peaks[i + 1][ch] * p.min * avg).min(mask.energy) * (p.lower * scale);
            }
        }
    }

    pub fn stereo(&self, channels: &mut [[Mask; 64]], msfix: f32, ath_scale: f32) {
        for (i, p) in self.parts.iter().enumerate() {
            let l = channels[0][i].threshold;
            let r = channels[1][i].threshold;
            let (m, s) = (channels[2][i], channels[3][i]);
            let (mut mid, mut side) = (m.threshold, s.threshold);
            if l <= 1.58 * r && r <= 1.58 * l {
                mid = mid.max(s.threshold.min(p.demask * s.energy));
                side = side.max(m.threshold.min(p.demask * m.energy));
            }
            let floor = p.ath * ath_scale;
            let budget = l.min(r).max(floor) * 2. * msfix;
            let sum = mid.max(floor) + side.max(floor);
            if sum > budget {
                mid = mid.min(mid.max(floor) * (budget / sum));
                side = side.min(side.max(floor) * (budget / sum));
            }
            channels[2][i].threshold = mid.min(m.energy);
            channels[3][i].threshold = side.min(s.energy);
        }
    }

    pub fn convert<'a>(
        &'a self,
        data: &'a [Mask; 64],
        short: bool,
    ) -> impl Iterator<Item = Mask> + 'a {
        let data = &data[..self.parts.len()];
        let edges = if short {
            &self.short_edges
        } else {
            &self.edges
        };
        let mut i = 0;
        // At a scalefactor boundary split a partition proportionally.
        let mut carry = Mask::default();
        edges.iter().map(move |&(end, part)| {
            let mut v = std::mem::take(&mut carry);
            while i < end {
                v.energy += data[i].energy;
                v.threshold += data[i].threshold;
                i += 1;
            }
            if let Some(b) = data.get(i) {
                v.energy += part * b.energy;
                v.threshold += part * b.threshold;
                carry = Mask {
                    energy: (1. - part) * b.energy,
                    threshold: (1. - part) * b.threshold,
                };
                i += 1;
            }
            v
        })
    }
}

#[cfg(test)]
mod tests;
