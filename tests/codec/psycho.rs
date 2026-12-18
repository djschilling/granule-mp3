// SPDX-License-Identifier: LGPL-2.0-or-later
use crate::{
    Channels::{Mono, Stereo},
    Config, SAMPLES_PER_FRAME,
    analysis::{Block, IncompletePair},
    psycho::{Frame, Model},
    quantize::{self, Calibration},
    reservoir::Reservoir,
};

fn analyze(config: Config, pcm: &[i16]) -> Vec<Frame> {
    let mut model = Model::new(config);
    let mut frames = model.push(pcm).unwrap();
    frames.extend(model.finish());
    frames
}

#[test]
fn lookahead_chunking_and_rejected_pair_preserve_state() {
    let config = Config::new(48000, Stereo, 192).unwrap();
    let mut pcm = vec![0; 2 * (SAMPLES_PER_FRAME * 5 + 223)];
    pcm[2 * 1151 + 1] = i16::MIN;
    pcm[2 * 3500] = i16::MAX;
    let mut model = Model::new(config);
    let (head, tail) = pcm.split_at(2 * (SAMPLES_PER_FRAME + 223));
    assert!(model.push(head).unwrap().is_empty());
    assert_eq!(model.push(&[1]), Err(IncompletePair));
    let mut output = model.push(&tail[..2]).unwrap();
    assert_eq!(output.len(), 1);
    for chunk in tail[2..].chunks(126) {
        output.extend(model.push(chunk).unwrap());
    }
    output.extend(model.finish());
    assert_eq!(output.len(), 7);
    assert_eq!(output, analyze(config, &pcm));
}

#[test]
fn silence_has_no_attacks_and_positive_noise_floor() {
    let config = Config::new(44100, Mono, 64).unwrap();
    for n in [0, 1, 1152, 1153, 1152 * 3] {
        let frames = analyze(config, &vec![0; n]);
        assert_eq!(frames.len(), n.div_ceil(1152) + 1);
        for (i, g) in frames.iter().flat_map(|f| &f.granules).enumerate() {
            assert!(g.stereo.is_none());
            let channel = &g.channels[0];
            assert_eq!(channel.block, Block::Long);
            assert_eq!(channel.xmin.len(), 22);
            assert!(channel.xmin.iter().all(|&x| x.is_finite() && x > 0.));
            assert!(
                channel
                    .clone()
                    .into_unit(|_| unreachable!())
                    .bands
                    .is_empty()
            );
            // FLAME primes the first granule's FFT history with a sentinel.
            if i > 0 {
                assert!(
                    channel
                        .masks
                        .iter()
                        .all(|m| m.energy == 0. && m.threshold == 0.)
                );
            }
        }
    }
}

#[test]
fn one_channel_impulse_switches_both_windows_and_returns_to_long() {
    let config = Config::new(44100, Stereo, 96).unwrap();
    let mut pcm = vec![0; 2 * 1152 * 7];
    pcm[2 * 2500 + 1] = 30000;
    let mut blocks = vec![];
    for g in analyze(config, &pcm).into_iter().flat_map(|f| f.granules) {
        let block = g.channels[0].block;
        let count = if block == Block::Short { 39 } else { 22 };
        for c in &g.channels {
            assert_eq!(block, c.block);
            assert_eq!(c.masks.len(), count);
            assert_eq!(c.xmin.len(), count);
            assert_eq!(c.bands.iter().map(Vec::len).sum::<usize>(), 576);
        }
        blocks.push(block);
    }
    blocks.dedup();
    use Block::*;
    assert_eq!(blocks, [Long, Start, Short, Stop, Long]);
}

#[test]
fn stereo_phase_separates_mid_and_side() {
    let config = Config::new(48000, Stereo, 128).unwrap();
    for sign in [1, -1] {
        let pcm: Vec<_> = (0..4096)
            .flat_map(|i| {
                let x = ((i % 47) - 23) * 800;
                [x, sign * x]
            })
            .collect();
        let frames = analyze(config, &pcm);
        let stereo = frames[1].granules[0].stereo.as_ref().unwrap();
        let silent = usize::from(sign == 1);
        assert!(stereo.mid_side[silent].iter().all(|m| m.energy == 0.));
        assert!(stereo.mid_side[1 - silent].iter().any(|m| m.energy > 0.));
        assert_eq!(stereo.side_fraction, if sign == 1 { 0. } else { 1. });
    }
}

#[test]
fn real_thresholds_feed_the_quantizer() {
    let config = Config::new(44100, Mono, 64).unwrap();
    let pcm: Vec<_> = (0..2304).map(|i| ((i % 64) - 32) * 600).collect();
    let frame = analyze(config, &pcm).remove(0);
    let units: Vec<_> = frame
        .granules
        .into_iter()
        .flat_map(|g| g.channels)
        .map(|c| {
            let thresholds = c.xmin.clone();
            let unit = c.into_unit(|_| (0.1, 1., 0.));
            assert_eq!(
                unit.bands.iter().map(|b| b.mask).collect::<Vec<_>>(),
                thresholds
            );
            unit
        })
        .collect();
    let mut reservoir = Reservoir::new(config);
    let budget = reservoir.frame();
    let frame =
        quantize::Frame::analyze(config, 0, budget, Calibration::default(), &units).unwrap();
    let plan = reservoir
        .plan(std::slice::from_ref(frame.curve()), 0., None)
        .unwrap();
    let result = frame.quantize(&plan, budget.available_bits).unwrap();
    assert!(result.units.iter().any(|u| u.lines != [0; 576]));
    reservoir.commit(result.bits, false).unwrap();
}
