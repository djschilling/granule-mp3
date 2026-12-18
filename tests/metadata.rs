// SPDX-License-Identifier: LGPL-2.0-or-later
use granule_mp3::{
    Channels, Config, Encoder, SAMPLES_PER_FRAME, inspect,
    metadata::{Tags, gapless_frame},
};

#[test]
fn gapless_counts_match_real_audio_frames_and_fractional_slot_padding() {
    for (rate, channels, kbps, samples) in [
        (48000, Channels::Mono, 32, 1),
        (44100, Channels::Stereo, 320, 1152),
        (44100, Channels::Mono, 40, 1153),
        (48000, Channels::Stereo, 64, 2303),
        (44100, Channels::Stereo, 96, 1152 * 71 + 13),
        (96000, Channels::Mono, 128, 53121),
        (46000, Channels::Stereo, 48, 65535),
    ] {
        let config = Config::for_input(rate, channels, kbps).unwrap();
        let info = gapless_frame(config, samples).unwrap();
        let mut audio = Vec::new();
        let mut encoder = Encoder::new(config);
        encoder
            .push(&vec![0; samples as usize * channels.count()], &mut audio)
            .unwrap();
        encoder.finish(&mut audio).unwrap();
        let frames = inspect(config, &audio).unwrap().frames;
        let payload = &info[if channels == Channels::Mono { 21 } else { 36 }..];
        assert_eq!(&payload[..4], b"Info");
        let read =
            |offset| u32::from_be_bytes(payload[offset..offset + 4].try_into().unwrap()) as usize;
        assert_eq!(read(8), frames);
        assert_eq!(read(12), info.len() + audio.len());
        let trim = read(140);
        let delay = (trim >> 12) & 4095;
        let padding = trim & 4095;
        assert_eq!(delay, 576);
        assert_eq!(
            (frames * SAMPLES_PER_FRAME - delay - padding) as u64,
            (samples * u64::from(config.sample_rate())).div_ceil(rate.into())
        );
    }
}

#[test]
fn empty_or_unrepresentable_metadata_is_never_silently_truncated() {
    let c = Config::new(44100, Channels::Stereo, 320).unwrap();
    assert!(gapless_frame(c, 0).is_err());
    assert!(gapless_frame(c, u64::MAX).is_err());
    assert!(Tags::default().id3v2().unwrap().is_empty());
    assert!(
        Tags {
            title: "one\0two",
            ..Tags::default()
        }
        .id3v2()
        .is_err()
    );
    let title = "é".repeat(75);
    let id3 = Tags {
        title: &title,
        ..Tags::default()
    }
    .id3v2()
    .unwrap();
    assert_eq!(&id3[..10], b"ID3\x04\0\0\0\0\x01\x21");
    assert_eq!(&id3[10..21], b"TIT2\0\0\x01\x17\0\0\x03");
    assert_eq!(&id3[21..], title.as_bytes());
}
