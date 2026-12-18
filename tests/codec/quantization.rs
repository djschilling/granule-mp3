// SPDX-License-Identifier: LGPL-2.0-or-later
use crate::{
    Channels::{Mono, Stereo},
    Config,
    quantize::{Band, Block, Calibration, Error, Frame, Unit},
    reservoir::{Constraint, Reservoir},
};

fn spectrum(config: Config, block: Block, sign: f32) -> Unit {
    let mut bands = vec![];
    let mut line = 0;
    for pair in config.band_edges(block).windows(2) {
        for _ in 0..if block == Block::Short { 3 } else { 1 } {
            let width = pair[1] - pair[0];
            bands.push(Band {
                mask: width as f32 * 0.0000005,
                weight: 0.1,
                hole_cost: width as f32 * 0.25,
                envelope: if pair[0] > 100 { 0.35 } else { 0.0 },
                spectrum: (0..width)
                    .map(|_| {
                        line += 1;
                        sign * ((line * 73 % 127) as f32 - 63.0) * 0.00015
                    })
                    .collect(),
            });
        }
    }
    assert_eq!(line, 576);
    Unit { block, bands }
}

#[test]
fn signs_and_window_layout_are_preserved() {
    for block in [Block::Long, Block::Start, Block::Short, Block::Stop] {
        let config = Config::new(44100, Mono, 64).unwrap();
        let units = [spectrum(config, block, 1.0), spectrum(config, block, -1.0)];
        let f = Frame::analyze(
            config,
            0,
            Reservoir::new(config).frame(),
            Calibration::default(),
            &units,
        )
        .unwrap();
        let p = f.prices();
        assert!(p.len() > 1 && p.windows(2).all(|a| a[0] < a[1]));
        let result = f.quantize_at(p[0]).unwrap();
        let a = &result.units[0];
        let b = &result.units[1];
        assert!(a.bits > 0);
        assert_eq!(
            a.scalefactors.len(),
            if block == Block::Short { 36 } else { 21 }
        );
        for (x, q) in units[0].bands.iter().flat_map(|b| &b.spectrum).zip(a.lines) {
            assert!(q == 0 || (*x < 0.0) == (q < 0));
        }
        // At this bitrate the dithered high-frequency variant is disabled.
        assert_eq!(a.lines, b.lines.map(|x| -x));
        assert!(result.bits > f.quantize_at(*p.last().unwrap()).unwrap().bits);
    }
}

#[test]
fn silent_frames_save_capacity_without_spending_bits() {
    let config = Config::new(48000, Mono, 64).unwrap();
    let mut reservoir = Reservoir::new(config);
    let inactive = Unit {
        block: Block::Long,
        bands: vec![],
    };
    let zeros = spectrum(config, Block::Short, 0.0);
    let f = Frame::analyze(
        config,
        0,
        reservoir.frame(),
        Calibration::default(),
        &[inactive, zeros],
    )
    .unwrap();
    assert_eq!(f.curve().points().len(), 1);
    let plan = reservoir
        .plan(std::slice::from_ref(f.curve()), 0.0, None)
        .unwrap();
    let budget = reservoir.frame();
    let result = f.quantize(&plan, budget.available_bits).unwrap();
    assert_eq!(result.bits, 0);
    assert_eq!(result.distortion, 0.0);
    assert!(result.units.iter().all(|u| u.lines == [0; 576]));
    assert_eq!(
        reservoir
            .commit(result.bits, false)
            .unwrap()
            .remaining_bytes,
        budget.main_bits / 8
    );
}

#[test]
fn plan_quantize_and_settle_using_the_actual_bit_count() {
    for (kbps, limit) in [
        (32, Constraint::Disabled),
        (96, Constraint::Maximum),
        (320, Constraint::Strict),
    ] {
        let config = Config::new(44100, Stereo, kbps).unwrap();
        let mut reservoir = Reservoir::with_constraint(config, limit);
        let mut calibration = Calibration::default();
        let mut last = 0.0;
        for (index, block) in [Block::Long, Block::Short].into_iter().enumerate() {
            let budget = reservoir.frame();
            let units = vec![spectrum(config, block, 1.0); 4];
            let f = Frame::analyze(config, index as u64, budget, calibration, &units).unwrap();
            calibration.center = f.next_center();
            let reset = index == 1;
            let plan = reservoir
                .plan(
                    &[f.curve().clone(), f.curve().clone()],
                    last,
                    reset.then_some(0),
                )
                .unwrap();
            let result = f.quantize(&plan, budget.available_bits).unwrap();
            assert!(
                result.bits > 0 && result.bits <= budget.available_bits,
                "{kbps} {block:?} {}",
                result.bits
            );
            assert_eq!(
                result.bits,
                result.units.iter().map(|u| u.bits).sum::<usize>()
            );
            assert!(result.units.iter().all(|u| u.bits <= 4095));
            assert!(
                result
                    .units
                    .chunks(2)
                    .all(|g| g[0].bits + g[1].bits <= 7680)
            );
            let settlement = reservoir.commit(result.bits, reset).unwrap();
            if reset {
                assert_eq!(settlement.remaining_bytes, 0);
            }
            calibration.observe(&f, &result);
            assert!(calibration.bit_scale.is_finite() && calibration.distortion_scale.is_finite());
            last = result.log2_lambda;
        }
    }
}

#[test]
fn invalid_spectrum_layout_and_budget_are_rejected() {
    let config = Config::new(48000, Mono, 96).unwrap();
    let reservoir = Reservoir::new(config);
    let budget = reservoir.frame();
    let analyze = |u: &[Unit]| Frame::analyze(config, 0, budget, Calibration::default(), u);
    let mut units = vec![spectrum(config, Block::Long, 1.0); 2];
    let f = analyze(&units).unwrap();
    let plan = reservoir
        .plan(std::slice::from_ref(f.curve()), 0.0, None)
        .unwrap();
    assert!(matches!(
        f.quantize(&plan, budget.available_bits - 1),
        Err(Error::Budget)
    ));
    assert!(matches!(f.quantize_at(f64::NAN), Err(Error::Parameters)));
    assert!(matches!(analyze(&units[..1]), Err(Error::Layout)));
    units[0].bands[0].mask = 0.0;
    assert!(matches!(analyze(&units), Err(Error::Spectrum)));
    units[0].bands[0].mask = 1.0;
    units[0].bands[0].spectrum[1] = f32::NAN;
    assert!(matches!(analyze(&units), Err(Error::Spectrum)));
    units[0].bands[0].spectrum.pop();
    assert!(matches!(analyze(&units), Err(Error::Layout)));
}

#[test]
fn rdoq_improves_waveform_cost_and_respects_the_writer_budget() {
    use crate::{bitstream::Writer, quantize::Solver, stereo::Mode};
    let config = Config::new(48000, Mono, 96).unwrap();
    let mut writer = Writer::new(config);
    let mut solver = Solver::default();
    let mut improved = 0;
    for (index, block) in [Block::Long, Block::Start, Block::Short, Block::Stop]
        .into_iter()
        .enumerate()
    {
        let mut units = [spectrum(config, block, 1.), spectrum(config, block, -1.)];
        for b in units.iter_mut().flat_map(|u| &mut u.bands) {
            b.hole_cost = 0.;
            b.envelope = 0.;
        }
        let budget = writer.reservoir().frame();
        let mut frame =
            Frame::analyze(config, index as u64, budget, Calibration::default(), &units).unwrap();
        let price = frame.prices()[frame.prices().len() / 2];
        let raw = frame.quantize_at(price).unwrap();
        let refined = frame.rdoq_at(price, Mode::Mono).unwrap();
        for (old, new) in raw.units.iter().zip(&refined.units) {
            let cost = |q: &crate::quantize::QuantizedUnit| {
                q.distortion + price.exp2() as f32 * q.bits as f32
            };
            assert!(cost(new) <= cost(old) * 1.0001);
            improved += usize::from(cost(new) < cost(old) * 0.9999);
        }
        let plan = writer
            .reservoir()
            .plan(std::slice::from_ref(frame.curve()), 0., None)
            .unwrap();
        assert!(matches!(
            solver.quantize(&mut frame, Mode::MidSide, &plan, budget.available_bits),
            Err(Error::Layout)
        ));
        let q = solver
            .quantize(&mut frame, Mode::Mono, &plan, budget.available_bits)
            .unwrap();
        assert!(q.bits <= budget.available_bits);
        writer.write_frame(Mode::Mono, &q, false).unwrap();
    }
    assert!(improved > 0);
}
