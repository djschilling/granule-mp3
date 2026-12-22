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

#[test]
fn chapter_ranges_and_podcast_fields_are_validated() {
    use granule_mp3::metadata::{Chapter, Metadata, Podcast};
    let chapter = |start_ms, end_ms, title| Chapter {
        start_ms,
        end_ms,
        title,
    };
    let serialize = |chapters: &[Chapter<'_>]| {
        Metadata {
            chapters,
            ..Metadata::default()
        }
        .id3v2()
    };
    for invalid in [
        vec![chapter(5, 5, "Empty")],
        vec![chapter(5, 4, "Backwards")],
        vec![chapter(0, 10, "A"), chapter(9, 15, "B")],
        vec![chapter(4, 9, "A"), chapter(0, 3, "B")],
        vec![chapter(0, 1, " \n")],
        vec![chapter(0, 1, "A\0B")],
    ] {
        assert!(serialize(&invalid).is_err());
    }
    let many: Vec<_> = (0..256).map(|i| chapter(i, i + 1, "音")).collect();
    assert!(serialize(&many).is_err());
    let tag = serialize(&many[..255]).unwrap();
    assert!(tag.windows(6).any(|s| s == b"toc\0\x03\xff"));
    assert!(tag.windows(6).any(|s| s == b"ch254\0"));
    for url in [
        "not-a-url",
        "https://",
        "https:///feed",
        "ftp://example.org",
        "http://a b",
        "https://a\0b",
        "https://a/é",
    ] {
        let metadata = Metadata {
            podcast: Some(Podcast {
                feed_url: url,
                ..Podcast::default()
            }),
            ..Metadata::default()
        };
        assert!(metadata.id3v2().is_err());
    }
    let tags = Metadata {
        podcast: Some(Podcast::default()),
        ..Metadata::default()
    }
    .id3v2()
    .unwrap();
    assert_eq!(&tags[10..], b"PCST\0\0\0\x04\0\0\0\0\0\0");
    assert!(
        Metadata {
            podcast: Some(Podcast {
                description: "bad\0text",
                ..Podcast::default()
            }),
            ..Metadata::default()
        }
        .id3v2()
        .is_err()
    );
}

#[test]
fn covers_reject_unknown_truncated_and_oversized_input() {
    use granule_mp3::metadata::{MAX_COVER_BYTES, Metadata};
    let oversized = vec![0; MAX_COVER_BYTES + 1];
    for data in [
        b"GIF89a".as_slice(),
        b"\x89PNG\r\n\x1a\n",
        b"\xff\xd8\xff",
        &[],
        &oversized,
    ] {
        let result = Metadata {
            cover: Some(data),
            ..Metadata::default()
        }
        .id3v2();
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::InvalidInput);
    }
}
