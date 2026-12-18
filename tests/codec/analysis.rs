// SPDX-License-Identifier: LGPL-2.0-or-later
use crate::{
    Channels::{Mono, Stereo},
    Config,
    analysis::{Analysis, Block, Filterbank, IncompletePair, Spectrum},
    quantize::{Band, Calibration, Frame, Unit},
    reservoir::Reservoir,
};

#[test]
fn silence_and_delayed_impulse() {
    let config = Config::new(48000, Mono, 64).unwrap();
    let mut bank = Filterbank::new(config);
    let mut samples = [0; 576];
    samples[575] = i16::MIN;
    assert_eq!(bank.analyze(&samples), [[0.0; 32]; 18]);
    let response = bank.analyze(&[0; 576]);
    assert!(response.as_flattened().iter().any(|&v| v != 0.0));
    assert_eq!(bank.analyze(&[0; 576]), [[0.0; 32]; 18]);
    let tail = Analysis::new(config).finish(|_, _| Block::Long);
    assert_eq!(tail.len(), 2);
    assert!(tail.iter().all(|s| s.lines == [0.0; 576]));
}

#[test]
fn stereo_state_is_independent_of_chunking_and_rejected_input() {
    let config = Config::new(44100, Stereo, 96).unwrap();
    let pcm: Vec<_> = (0..5701)
        .flat_map(|i| [((i * 31) % 65536 - 32768) as i16, 0])
        .collect();
    let select = |g: usize, _| [Block::Long, Block::Start, Block::Short, Block::Stop][g % 4];
    let mut whole = Analysis::new(config);
    let mut expected = whole.push(&pcm, select).unwrap();
    expected.extend(whole.finish(select));
    assert_eq!(expected.len(), 6 * 4);
    let mut stream = Analysis::new(config);
    let mut actual = vec![];
    for chunk in pcm.chunks(74) {
        actual.extend(stream.push(chunk, select).unwrap());
        assert_eq!(stream.push(&[1, 2, 3], select), Err(IncompletePair));
    }
    actual.extend(stream.finish(select));
    assert_eq!(actual, expected);
    assert!(actual.iter().step_by(2).any(|s| s.lines != [0.0; 576]));
    assert!(
        actual
            .iter()
            .skip(1)
            .step_by(2)
            .all(|s| s.lines == [0.0; 576])
    );
}

#[test]
fn short_bands_group_windows_and_cover_every_line() {
    for hz in [44100, 48000] {
        let config = Config::new(hz, Mono, 64).unwrap();
        let spectrum = Spectrum {
            block: Block::Short,
            lines: std::array::from_fn(|i| i as f32),
        };
        let bands: Vec<_> = spectrum.bands(config).collect();
        assert_eq!(bands.len(), 39);
        assert_eq!(bands[0], [0., 3., 6., 9.]);
        assert_eq!(bands[1], [1., 4., 7., 10.]);
        assert_eq!(bands[3], [12., 15., 18., 21.]);
        let mut lines: Vec<_> = bands.into_iter().flatten().collect();
        lines.sort_by(f32::total_cmp);
        assert_eq!(lines, spectrum.lines);
    }
}

#[test]
fn pcm_to_quantization_with_synthetic_masking() {
    let config = Config::new(44100, Mono, 64).unwrap();
    let pcm: Vec<_> = (0..1152).map(|i| ((i % 64) - 32) * 600).collect();
    let mut analysis = Analysis::new(config);
    let spectra = analysis
        .push(
            &pcm,
            |g, _| if g == 0 { Block::Start } else { Block::Short },
        )
        .unwrap();
    let units: Vec<_> = spectra
        .iter()
        .map(|s| Unit {
            block: s.block,
            bands: s
                .bands(config)
                .map(|spectrum| Band {
                    mask: 1e-8,
                    weight: 0.1,
                    hole_cost: 1.0,
                    envelope: 0.0,
                    spectrum,
                })
                .collect(),
        })
        .collect();
    let mut reservoir = Reservoir::new(config);
    let budget = reservoir.frame();
    let frame = Frame::analyze(config, 0, budget, Calibration::default(), &units).unwrap();
    let plan = reservoir
        .plan(std::slice::from_ref(frame.curve()), 0.0, None)
        .unwrap();
    let result = frame.quantize(&plan, budget.available_bits).unwrap();
    assert!(result.bits > 0);
    assert!(result.units.iter().any(|u| u.lines != [0; 576]));
    reservoir.commit(result.bits, false).unwrap();
}
