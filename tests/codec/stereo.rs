// SPDX-License-Identifier: LGPL-2.0-or-later
use crate::{
    Channels::{Mono, Stereo},
    Config,
    bitstream::Writer,
    inspect,
    psycho::{self, Model},
    quantize::{self, Block, Calibration, Error},
    stereo::{Mode, Processor},
};

fn signal(config: Config) -> Vec<psycho::Frame> {
    let mut seed = 125u32;
    let pcm: Vec<_> = (0..config.channels().count() * 1152 * 5)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            ((seed as i32) >> 17) as i16
        })
        .collect();
    Model::new(config).push(&pcm).unwrap()
}

fn force_lr(frame: &mut psycho::Frame) {
    for g in &mut frame.granules {
        let s = g.stereo.as_mut().unwrap();
        s.entropy = [100., 100., 110., 110.];
        s.side_fraction = 0.25;
    }
}

#[test]
fn entropy_and_near_mono_use_both_granules() {
    let config = Config::new(44100, Stereo, 128).unwrap();
    let mut input = signal(config).remove(2);
    force_lr(&mut input);
    let mut proc = Processor::new(config);
    let lr = proc.prepare(input.clone()).unwrap();
    assert_eq!(lr.mode, Mode::LeftRight);
    for (g, units) in input.granules.iter().zip(lr.units.as_chunks::<2>().0) {
        for (c, u) in g.channels.iter().zip(units) {
            for (i, b) in u.bands.iter().enumerate() {
                assert_eq!(c.bands[i], b.spectrum);
                assert_eq!(c.xmin[i], b.mask);
            }
        }
    }
    input.granules[0].stereo.as_mut().unwrap().side_fraction = 0.049;
    input.granules[1].stereo.as_mut().unwrap().side_fraction = 0.05;
    assert_eq!(proc.prepare(input.clone()).unwrap().mode, Mode::LeftRight);
    input.granules[1].stereo.as_mut().unwrap().side_fraction = 0.049;
    let ms = proc.prepare(input.clone()).unwrap();
    assert_eq!(ms.entropy_mode, Mode::LeftRight);
    assert_eq!(ms.mode, Mode::MidSide);
    input.granules[1].channels[1].block = Block::Stop;
    assert_eq!(proc.prepare(input).unwrap().mode, Mode::LeftRight);
}

#[test]
fn mid_side_is_orthonormal_and_uses_the_side_mask_floor() {
    let config = Config::new(48000, Stereo, 96).unwrap();
    let mut input = signal(config).remove(2);
    force_lr(&mut input);
    input.granules[1].stereo.as_mut().unwrap().entropy = [110., 110., 100., 100.];
    let frame = Processor::new(config).prepare(input.clone()).unwrap();
    assert_eq!(frame.entropy_mode, Mode::MidSide);
    for (g, units) in input.granules.iter().zip(frame.units.as_chunks::<2>().0) {
        for (b, (mid, side)) in units[0].bands.iter().zip(&units[1].bands).enumerate() {
            let energy: f32 = mid.spectrum.iter().map(|x| x * x).sum();
            let floor = 0.001 * if b < 8 { 0.316 } else { 1. };
            assert!(side.mask >= energy * floor);
            for (i, (&m, &s)) in mid.spectrum.iter().zip(&side.spectrum).enumerate() {
                let (l, r) = (g.channels[0].bands[b][i], g.channels[1].bands[b][i]);
                let scale = std::f32::consts::FRAC_1_SQRT_2;
                assert_eq!((m, s), ((l + r) * scale, (l - r) * scale));
                assert!(((m * m + s * s) - (l * l + r * r)).abs() <= 5e-7 * (l * l + r * r));
            }
        }
    }
}

#[test]
fn identical_and_antiphase_channels_leave_one_component_inactive() {
    let config = Config::new(44100, Stereo, 64).unwrap();
    for sign in [1, -1] {
        let pcm: Vec<_> = (0..4608)
            .flat_map(|i| {
                let x = (i % 63 - 31) * 512;
                [x, sign * x]
            })
            .collect();
        let mut processor = Processor::new(config);
        for f in Model::new(config).push(&pcm).unwrap() {
            let frame = processor.prepare(f).unwrap();
            assert_eq!(frame.mode, Mode::MidSide);
            for pair in frame.units.as_chunks::<2>().0 {
                assert!(pair[usize::from(sign == 1)].bands.is_empty());
            }
        }
    }
}

#[test]
fn rejected_layout_preserves_smoothing_and_history() {
    let cfg = Config::new(48000, Stereo, 96).unwrap();
    let input = signal(cfg).remove(2);
    let mut proc = Processor::new(cfg);
    let mut invalid = input.clone();
    invalid.granules[1].channels[0].bands.pop();
    invalid.granules[0].stereo.as_mut().unwrap().side_fraction = 0.;
    assert!(matches!(proc.prepare(invalid), Err(Error::Layout)));
    assert_eq!(proc.observe_bands(&[None]), Err(Error::Layout));
    let expected = Processor::new(cfg).prepare(input.clone()).unwrap();
    assert_eq!(
        proc.prepare(input).unwrap().side_fraction,
        expected.side_fraction
    );
}

#[test]
fn feedback_changes_only_stable_audible_high_bands() {
    let config = Config::new(44100, Mono, 64).unwrap();
    let mut input = signal(config).remove(2);
    let mut g = input.granules[0].clone();
    assert_eq!(g.channels[0].block, Block::Long);
    g.channels[0].xmin.fill(1e-12);
    input.granules = [g.clone(), g];
    let mut proc = Processor::new(config);
    let baseline = proc.prepare(input.clone()).unwrap();
    proc.observe_bands(&[Some([true; 22])]).unwrap();
    let coded = proc.prepare(input.clone()).unwrap();
    proc.observe_bands(&[Some([false; 22])]).unwrap();
    let empty = proc.prepare(input).unwrap();
    let cost = |frame: &crate::stereo::Frame, b: usize| frame.units[0].bands[b].hole_cost;
    assert_eq!(cost(&coded, 0), cost(&empty, 0));
    assert!(cost(&coded, 14) > cost(&baseline, 14));
    assert!(cost(&empty, 14) < cost(&baseline, 14));
    assert_eq!(cost(&coded, 21), 0.);
}

#[test]
fn native_pcm_to_mp3_with_committed_feedback() {
    for (ch, bitrate) in [(Mono, 64), (Stereo, 80), (Stereo, 128), (Stereo, 320)] {
        let cfg = Config::new(44100, ch, bitrate).unwrap();
        let mut processor = Processor::new(cfg);
        let mut writer = Writer::new(cfg);
        let mut mp3 = Vec::new();
        let mut calibration = Calibration::default();
        let mut last_price = 0.;
        let input = signal(cfg);
        let count = input.len();
        for (index, analysis) in input.into_iter().enumerate() {
            let reservoir = writer.reservoir();
            let frame = processor.prepare(analysis).unwrap();
            let budget = reservoir.frame();
            let rd = quantize::Frame::analyze(cfg, index as u64, budget, calibration, &frame.units)
                .unwrap();
            let plan = reservoir
                .plan(std::slice::from_ref(rd.curve()), last_price, None)
                .unwrap();
            let result = rd.quantize(&plan, budget.available_bits).unwrap();
            assert!(result.bits > 0 && result.bits <= budget.available_bits);
            mp3.extend(writer.write_frame(frame.mode, &result, false).unwrap());
            processor.observe(&frame, &result).unwrap();
            calibration.center = rd.next_center();
            calibration.observe(&rd, &result);
            last_price = result.log2_lambda;
        }
        mp3.extend(writer.finish());
        assert_eq!(inspect(cfg, &mp3).unwrap().frames, count);
    }
}
