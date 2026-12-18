// SPDX-License-Identifier: LGPL-2.0-or-later
use crate::{
    Channels::{Mono, Stereo},
    Config,
    bitstream::{Error, Writer},
    inspect,
    quantize::{Block, QuantizedFrame, QuantizedUnit},
    reservoir::Constraint,
    stereo::Mode,
};

fn blank(block: Block) -> QuantizedUnit {
    QuantizedUnit {
        block,
        global_gain: 210,
        scalefac_scale: false,
        preflag: false,
        subblock_gain: [0; 3],
        scalefac_compress: 0,
        scalefactors: vec![0; if block == Block::Short { 36 } else { 21 }],
        lines: [0; 576],
        bits: 0,
        #[cfg(feature = "unstable-internals")]
        estimated_bits: 0,
        distortion: 0.,
    }
}

fn frame(units: Vec<QuantizedUnit>) -> QuantizedFrame {
    QuantizedFrame {
        bits: units.iter().map(|u| u.bits).sum(),
        units,
        distortion: 0.,
        log2_lambda: 0.,
    }
}

fn silence() -> QuantizedFrame {
    frame(vec![blank(Block::Long); 2])
}

fn dense() -> QuantizedFrame {
    let mut unit = blank(Block::Long);
    unit.lines = std::array::from_fn(|i| if i % 2 == 0 { 1 } else { -1 });
    unit.bits = 144 * 8;
    frame(vec![unit, blank(Block::Long)])
}

fn read(data: &[u8], start: usize, width: usize) -> usize {
    (start..start + width).fold(0, |v, i| {
        v * 2 + usize::from(data[i / 8] >> (7 - i % 8) & 1)
    })
}

#[test]
fn borrow_across_header_and_flush_exactly_once() {
    // At 32 kbps and 48 kHz mono each physical frame holds 75 main bytes.
    let config = Config::new(48000, Mono, 32).unwrap();
    let mut writer = Writer::new(config);
    assert!(
        writer
            .write_frame(Mode::Mono, &silence(), false)
            .unwrap()
            .is_empty()
    );
    assert_eq!(writer.reservoir().saved_bytes(), 75);
    let mut stream = writer.write_frame(Mode::Mono, &dense(), false).unwrap();
    assert_eq!(stream.len(), 96);
    assert_eq!(writer.reservoir().saved_bytes(), 6);
    stream.extend(writer.finish());
    assert_eq!(stream.len(), 192);
    assert_eq!(&stream[..4], &[0xff, 0xfb, 0x14, 0xc4]);
    assert_eq!(read(&stream[96..], 32, 9), 75);
    assert_eq!(read(&stream[96..], 50, 12), 1152);
    // Book 33 codes 1111 with four zero bits followed by signs 0101.
    assert_eq!(&stream[21..96], &[5; 75]);
    assert_eq!(&stream[117..186], &[5; 69]);
    assert_eq!(inspect(config, &stream).unwrap().max_main_data_begin, 75);
    assert!(Writer::new(config).finish().is_empty());
}

#[test]
fn reset_drains_multiple_headers_and_restarts_at_zero() {
    let config = Config::new(48000, Mono, 32).unwrap();
    let mut writer = Writer::new(config);
    let mut stream = Vec::new();
    for _ in 0..10 {
        stream.extend(writer.write_frame(Mode::Mono, &silence(), false).unwrap());
    }
    assert_eq!(writer.reservoir().saved_bytes(), 511);
    stream.extend(writer.write_frame(Mode::Mono, &silence(), true).unwrap());
    assert_eq!(stream.len(), 11 * 96);
    assert_eq!(writer.reservoir().saved_bytes(), 0);
    stream.extend(writer.write_frame(Mode::Mono, &silence(), false).unwrap());
    stream.extend(writer.finish());
    assert_eq!(read(&stream[11 * 96..], 32, 9), 0);
    assert_eq!(inspect(config, &stream).unwrap().frames, 12);
}

#[test]
fn long_and_short_scalefactors_share_an_unaligned_byte() {
    let config = Config::new(44100, Mono, 64).unwrap();
    let mut writer = Writer::with_constraint(config, Constraint::Disabled);
    let mut start = blank(Block::Start);
    start.scalefac_compress = 15;
    start.scalefactors[..11].fill(15);
    start.scalefactors[11..].fill(5);
    start.bits = 74;
    let mut short = blank(Block::Short);
    short.scalefac_compress = 15;
    short.scalefactors[..18].fill(9);
    short.scalefactors[18..].fill(3);
    short.scalefac_scale = true;
    short.subblock_gain = [1, 4, 7];
    short.bits = 126;
    let bytes = writer
        .write_frame(Mode::Mono, &frame(vec![start, short]), false)
        .unwrap();
    assert_eq!(bytes.len(), config.frame_bytes());
    assert_eq!(read(&bytes, 50, 12), 74);
    assert_eq!(read(&bytes, 50 + 33, 4), 0b1010);
    let second = 50 + 59;
    assert_eq!(read(&bytes, second, 12), 126);
    assert_eq!(read(&bytes, second + 33, 4), 0b1100);
    assert_eq!(read(&bytes, second + 47, 9), 0b001100111);
    assert_eq!(read(&bytes, second + 57, 1), 1);
    let data = &bytes[21..];
    for i in 0..11 {
        assert_eq!(read(data, 4 * i, 4), 15);
    }
    for i in 0..10 {
        assert_eq!(read(data, 44 + 3 * i, 3), 5);
    }
    for i in 0..18 {
        assert_eq!(read(data, 74 + 4 * i, 4), 9);
        assert_eq!(read(data, 146 + 3 * i, 3), 3);
    }
    assert!(data[25..].iter().all(|&x| x == 0));
    assert!(writer.finish().is_empty());
}

#[test]
fn invalid_inputs_leave_reservoir_and_pending_output_intact() {
    let config = Config::new(44100, Mono, 32).unwrap();
    let mut writer = Writer::new(config);
    assert!(matches!(
        writer.write_frame(Mode::Mono, &dense(), false),
        Err(Error::Budget(_))
    ));
    assert_eq!(
        writer.write_frame(Mode::MidSide, &silence(), false),
        Err(Error::Layout)
    );
    let mut control = Writer::new(config);
    for w in [&mut writer, &mut control] {
        assert!(
            w.write_frame(Mode::Mono, &silence(), false)
                .unwrap()
                .is_empty()
        );
    }
    let mut invalid = silence();
    invalid.units[1].scalefactors[7] = 1;
    assert_eq!(
        writer.write_frame(Mode::Mono, &invalid, true),
        Err(Error::Scalefactor)
    );
    invalid.units[1].scalefactors[7] = 0;
    invalid.units[1].lines[0] = i16::MIN;
    assert_eq!(
        writer.write_frame(Mode::Mono, &invalid, true),
        Err(Error::Coefficient)
    );
    invalid.units[1].lines[0] = 1;
    assert_eq!(
        writer.write_frame(Mode::Mono, &invalid, true),
        Err(Error::Length)
    );
    assert_eq!(
        writer.write_frame(Mode::Mono, &dense(), false).unwrap(),
        control.write_frame(Mode::Mono, &dense(), false).unwrap()
    );
    assert_eq!(writer.finish(), control.finish());
}

#[test]
fn stereo_mode_and_padding_survive_delayed_output() {
    let config = Config::new(44100, Stereo, 96).unwrap();
    let mut writer = Writer::new(config);
    let quiet = frame(vec![blank(Block::Long); 4]);
    let mut mismatch = quiet.clone();
    mismatch.units[3].block = Block::Start;
    assert_eq!(
        writer.write_frame(Mode::MidSide, &mismatch, false),
        Err(Error::Layout)
    );
    let mut stream = writer.write_frame(Mode::LeftRight, &quiet, false).unwrap();
    stream.extend(writer.write_frame(Mode::MidSide, &quiet, false).unwrap());
    stream.extend(writer.finish());
    assert_eq!(stream[3], 0x44);
    assert_eq!(stream[config.frame_bytes() + 3], 0x64);
    assert_eq!(inspect(config, &stream).unwrap().padded_frames, 1);
    assert!(!stream.windows(4).any(|s| s == b"LAME"));
}
