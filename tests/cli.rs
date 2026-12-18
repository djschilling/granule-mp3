// SPDX-License-Identifier: LGPL-2.0-or-later
use granule_mp3::{Channels, Config, Encoder};
use std::io::Write;
use std::process::{Command, Output, Stdio};
use std::{env, fs};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_granule"))
}

fn pipe(args: &[&str], data: &[u8]) -> Output {
    let mut child = cli()
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    std::thread::scope(|scope| {
        let writer = scope.spawn(move || input.write_all(data));
        let result = child.wait_with_output().unwrap();
        if result.status.success() {
            writer.join().unwrap().unwrap();
        }
        result
    })
}

fn wav(raw: &[u8]) -> Vec<u8> {
    let mut data = b"RIFF....WAVEfmt ".to_vec();
    data.extend(16u32.to_le_bytes());
    data.extend(1u16.to_le_bytes());
    data.extend(2u16.to_le_bytes());
    data.extend(44100u32.to_le_bytes());
    data.extend(176400u32.to_le_bytes());
    data.extend(4u16.to_le_bytes());
    data.extend(16u16.to_le_bytes());
    data.extend(b"JUNK\x03\0\0\0abc\0data");
    data.extend((raw.len() as u32).to_le_bytes());
    data.extend(raw);
    data.extend(b"LIST\x04\0\0\0INFO");
    let len = data.len() as u32 - 8;
    data[4..8].copy_from_slice(&len.to_le_bytes());
    data
}

#[test]
fn raw_and_wav_pipes_match_the_library() {
    let pcm: Vec<_> = (0..2 * (1152 * 56 + 29))
        .map(|i| (i * 997) as i16)
        .collect();
    let raw: Vec<_> = pcm.iter().flat_map(|x| x.to_le_bytes()).collect();
    let mut expected = Vec::new();
    let mut encoder = Encoder::new(Config::new(44100, Channels::Stereo, 96).unwrap());
    encoder.push(&pcm, &mut expected).unwrap();
    encoder.finish(&mut expected).unwrap();
    for output in [
        pipe(&["-", "-"], &wav(&raw)),
        pipe(
            &[
                "--serial",
                "--raw",
                "--channels",
                "2",
                "--rate",
                "44100",
                "-b",
                "96",
                "-",
                "-",
            ],
            &raw,
        ),
    ] {
        assert!(
            output.status.success(),
            "{:?}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stderr.is_empty());
        assert!(output.stdout == expected);
    }
}

#[test]
fn rejects_bad_formats_and_partial_samples() {
    for (offset, byte) in [
        (0, 0),
        (20, 3),
        (22, 6),
        (24, 0),
        (32, 2),
        (34, 24),
        (48, 0),
        (52, 255),
    ] {
        let mut malformed = wav(&[0; 16]);
        malformed[offset] = byte;
        let result = pipe(&["-", "-"], &malformed);
        assert!(!result.status.success(), "offset {offset}");
        assert!(!result.stderr.is_empty());
    }
    for raw in [&[][..], &[0], &[0, 0], &[0, 0, 0]] {
        assert!(
            !pipe(
                &["--raw", "--rate", "48000", "--channels", "2", "-", "-"],
                raw
            )
            .status
            .success()
        );
    }
    for args in [
        vec!["--raw"],
        vec!["--rate", "48000"],
        vec!["--unknown"],
        vec!["-b", "33"],
    ] {
        assert!(
            !pipe(&[args.as_slice(), &["-", "-"]].concat(), &wav(&[0; 16]))
                .status
                .success()
        );
    }
}

#[test]
fn files_preserve_existing_output_and_clean_up_failed_encodes() {
    let dir = env::temp_dir().join(format!("granule-test-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let source = dir.join("input file.wav");
    let dest = dir.join("output file.mp3");
    let encode = || {
        cli()
            .args(["--bitrate", "128"])
            .arg(&source)
            .arg(&dest)
            .output()
            .unwrap()
    };
    let data = wav(&[0; 64]);
    fs::write(&source, &data[..data.len() - 20]).unwrap();
    assert!(!encode().status.success());
    assert!(!dest.exists());
    fs::write(&source, &data).unwrap();
    assert!(encode().status.success());
    let original = fs::read(&dest).unwrap();
    granule_mp3::inspect(
        Config::new(44100, Channels::Stereo, 128).unwrap(),
        &original,
    )
    .unwrap();
    assert!(!encode().status.success());
    assert_eq!(fs::read(&dest).unwrap(), original);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn help_version_and_license_need_no_input() {
    for arg in ["--help", "--version", "--license"] {
        let result = cli().arg(arg).output().unwrap();
        assert!(result.status.success());
        assert!(
            String::from_utf8(result.stdout)
                .unwrap()
                .to_ascii_lowercase()
                .contains("granule")
        );
    }
}

#[test]
fn license_includes_the_original_transform_notices() {
    let output = cli().arg("--license").output().unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains(include_str!("../COPYING")));
    assert!(text.contains(include_str!("../NOTICE.md")));
    let fft = include_str!("../src/psycho/fft.rs");
    for title in [
        "FFT and FHT routines",
        "Fast Hartley transform, the part shared",
    ] {
        let start = fft[..fft.find(title).unwrap()].rfind("/*").unwrap();
        let end = start + fft[start..].find("*/").unwrap() + 2;
        assert!(text.contains(&fft[start..end]));
    }
}

#[test]
fn high_rate_wav_and_raw_pipes_match_streaming_library() {
    for rate in [46000u32, 88200, 96000, 192000] {
        let config = Config::for_input(rate, Channels::Stereo, 96).unwrap();
        let pcm: Vec<_> = (0..rate / 2).map(|i| (i * 997) as i16).collect();
        let bytes: Vec<_> = pcm.iter().flat_map(|x| x.to_le_bytes()).collect();
        let mut file = wav(&bytes);
        file[24..28].copy_from_slice(&rate.to_le_bytes());
        file[28..32].copy_from_slice(&(rate * 4).to_le_bytes());
        let mut encoder = Encoder::new(config);
        let mut expected = Vec::new();
        for chunk in pcm.chunks(74) {
            encoder.push(chunk, &mut expected).unwrap();
        }
        encoder.finish(&mut expected).unwrap();
        let frames = granule_mp3::inspect(config, &expected).unwrap().frames;
        assert_eq!(
            frames,
            (config.sample_rate() as usize / 4).div_ceil(1152) + 1
        );
        for output in [
            pipe(&["-", "-"], &file),
            pipe(
                &[
                    "--serial",
                    "--raw",
                    "--rate",
                    &rate.to_string(),
                    "--channels",
                    "2",
                    "-",
                    "-",
                ],
                &bytes,
            ),
        ] {
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(output.stdout == expected, "{rate} Hz");
        }
    }
}

#[path = "../src/cli/wav.rs"]
mod wav_reader;

#[test]
fn wav_header_handles_short_reads_truncation_and_mutated_chunk_sizes() {
    use std::io::{BufReader, Read};

    let valid = wav(&[0; 8]);
    let header_len = valid.windows(4).position(|s| s == b"data").unwrap() + 8;
    for end in 0..header_len {
        assert!(wav_reader::header(&mut &valid[..end]).is_err());
    }
    // Deliver one byte at a time, even when read_exact requests more.
    struct Bytes<'a>(&'a [u8]);
    impl Read for Bytes<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = buf.len().min(1);
            self.0.read(&mut buf[..n])
        }
    }
    for i in 0..header_len {
        for mask in [0, 1, 0x80, 0xff] {
            let mut input = valid.clone();
            input[i] ^= mask;
            let mut contiguous = input.as_slice();
            let mut fragmented = BufReader::new(Bytes(&input));
            let result = wav_reader::header(&mut contiguous).map_err(|e| e.kind());
            let other = wav_reader::header(&mut fragmented).map_err(|e| e.kind());
            assert_eq!(result, other, "byte {i}, mask {mask}");
            if mask == 0 {
                assert_eq!(result, Ok((44100, Channels::Stereo, 8)));
            }
            if let Ok((_, channels, size)) = result {
                assert!(size > 0 && size.is_multiple_of(2 * channels.count() as u64));
                let mut tail = Vec::new();
                fragmented.read_to_end(&mut tail).unwrap();
                assert_eq!(tail, contiguous);
            }
        }
    }
}
