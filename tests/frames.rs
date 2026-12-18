// SPDX-License-Identifier: LGPL-2.0-or-later
use granule_mp3::{Channels, Config, StreamInfo, inspect};

const STEREO: &[u8] = include_bytes!("fixtures/stereo-44100-96.mp3");
const MONO: &[u8] = include_bytes!("fixtures/mono-48000-64.mp3");

#[test]
fn reads_reference_streams_without_linking_c() {
    let stereo = Config::new(44100, Channels::Stereo, 96).unwrap();
    let mono = Config::new(48000, Channels::Mono, 64).unwrap();
    assert_eq!(
        inspect(stereo, STEREO).unwrap(),
        StreamInfo {
            frames: 78,
            padded_frames: 37,
            max_main_data_begin: 511,
        }
    );
    let info = inspect(mono, MONO).unwrap();
    assert_eq!(info.frames, 85);
    assert_eq!(info.padded_frames, 0);
    assert!(info.max_main_data_begin > 0);
}

#[test]
fn rejects_broken_boundaries_and_impossible_reservoir() {
    let config = Config::new(48000, Channels::Mono, 64).unwrap();
    let len = config.frame_bytes();
    for cut in 0..len {
        assert_eq!(inspect(config, &MONO[..cut]).unwrap_err().offset, 0);
    }
    assert_eq!(
        inspect(config, &MONO[..2 * len - 1]).unwrap_err().offset,
        len
    );
    let mut broken = MONO.to_vec();
    broken[len] = 0;
    assert_eq!(inspect(config, &broken).unwrap_err().offset, len);
    broken[4] = 0xff;
    assert_eq!(inspect(config, &broken).unwrap_err().offset, 0);
}

#[test]
fn rejects_wrong_profile_and_reserved_bitrates() {
    for profile in [
        Config::new(44100, Channels::Mono, 64),
        Config::new(48000, Channels::Stereo, 64),
        Config::new(48000, Channels::Mono, 96),
    ] {
        assert!(inspect(profile.unwrap(), MONO).is_err());
    }
    let mono = Config::new(48000, Channels::Mono, 64).unwrap();
    for idx in [0, 15] {
        let mut bad = MONO.to_vec();
        bad[2] = (idx << 4) | (bad[2] & 15);
        assert!(inspect(mono, &bad).is_err());
    }
}

#[test]
fn mutated_streams_report_consistent_frame_boundaries() {
    for (cfg, stream) in [
        (Config::new(44100, Channels::Stereo, 96).unwrap(), STEREO),
        (Config::new(48000, Channels::Mono, 64).unwrap(), MONO),
    ] {
        let mut bytes = stream.to_vec();
        for index in 0..stream.len() {
            bytes[index] ^= 1 << (index % 8);
            match inspect(cfg, &bytes) {
                Ok(info) => {
                    assert_eq!(
                        info.frames * cfg.frame_bytes() + info.padded_frames,
                        bytes.len()
                    );
                    assert!(info.max_main_data_begin <= 511);
                }
                Err(error) => {
                    assert!(error.offset < bytes.len());
                    if error.offset > 0 {
                        inspect(cfg, &bytes[..error.offset]).unwrap();
                    }
                }
            }
            bytes[index] = stream[index];
        }
    }
}
