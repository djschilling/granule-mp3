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
fn no_arguments_shows_help_but_incomplete_commands_fail() {
    let empty = cli().output().unwrap();
    let help = cli().arg("--help").output().unwrap();
    assert!(empty.status.success());
    assert!(empty.stderr.is_empty());
    assert_eq!(empty.stdout, help.stdout);
    assert!(
        String::from_utf8(empty.stdout)
            .unwrap()
            .contains("Usage: granule")
    );

    for arg in ["input.wav", "--raw", "--", "--unknown"] {
        let result = cli().arg(arg).output().unwrap();
        assert!(!result.status.success(), "{arg}");
        assert!(result.stdout.is_empty(), "{arg}");
        assert!(!result.stderr.is_empty(), "{arg}");
    }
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

use granule_mp3::wav as wav_reader;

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
                assert_eq!(
                    result,
                    Ok((44100, Channels::Stereo, wav_reader::Format::S16, 8))
                );
            }
            if let Ok((_, channels, format, size)) = result {
                assert!(
                    size > 0 && size.is_multiple_of((format.bytes() * channels.count()) as u64)
                );
                let mut tail = Vec::new();
                fragmented.read_to_end(&mut tail).unwrap();
                assert_eq!(tail, contiguous);
            }
        }
    }
}

fn wide_wav(tag: u16, bits: u16, valid: Option<u16>, raw: &[u8]) -> Vec<u8> {
    let mut bytes = b"RIFF....WAVEfmt ".to_vec();
    let stride = bits / 4;
    bytes.extend(if valid.is_some() { 40u32 } else { 16u32 }.to_le_bytes());
    bytes.extend(if valid.is_some() { 0xfffe } else { tag }.to_le_bytes());
    bytes.extend(2u16.to_le_bytes());
    bytes.extend(44100u32.to_le_bytes());
    bytes.extend((44100 * u32::from(stride)).to_le_bytes());
    bytes.extend(stride.to_le_bytes());
    bytes.extend(bits.to_le_bytes());
    if let Some(valid) = valid {
        bytes.extend(22u16.to_le_bytes());
        bytes.extend(valid.to_le_bytes());
        bytes.extend(3u32.to_le_bytes());
        bytes.extend(u32::from(tag).to_le_bytes());
        bytes.extend([0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
    }
    bytes.extend(b"data");
    bytes.extend((raw.len() as u32).to_le_bytes());
    bytes.extend(raw);
    let len = bytes.len() as u32 - 8;
    bytes[4..8].copy_from_slice(&len.to_le_bytes());
    bytes
}

#[test]
fn packed_and_extensible_wav_and_raw_keep_the_same_amplitude() {
    let samples: Vec<_> = (0..2 * 38401).map(|i| (i * 997) as i16).collect();
    let narrow: Vec<_> = samples.iter().flat_map(|x| x.to_le_bytes()).collect();
    let packed: Vec<_> = samples
        .iter()
        .flat_map(|&x| {
            let [lo, hi] = x.to_le_bytes();
            [0, lo, hi]
        })
        .collect();
    let aligned: Vec<_> = samples
        .iter()
        .flat_map(|&x| (i32::from(x) << 16).to_le_bytes())
        .collect();
    let floats: Vec<_> = samples
        .iter()
        .flat_map(|&x| (f32::from(x) / 32768.).to_le_bytes())
        .collect();
    let expected = pipe(&["-", "-"], &wav(&narrow));
    assert!(expected.status.success());
    for input in [
        wide_wav(1, 24, None, &packed),
        wide_wav(1, 24, Some(24), &packed),
        wide_wav(1, 32, Some(24), &aligned),
        wide_wav(3, 32, None, &floats),
        wide_wav(3, 32, Some(32), &floats),
    ] {
        let result = pipe(&["-", "-"], &input);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(result.stdout == expected.stdout);
    }
    for (name, data) in [("s24le", packed), ("f32le", floats)] {
        let args = [
            "--serial",
            "--raw",
            "--format",
            name,
            "--channels",
            "2",
            "--rate",
            "44100",
            "-",
            "-",
        ];
        let result = pipe(&args, &data);
        assert!(result.status.success() && result.stdout == expected.stdout);
        assert!(!pipe(&args, &data[1..]).status.success());
    }
}

#[test]
fn invalid_extensions_and_nonfinite_samples_are_errors() {
    let mut bad = wide_wav(1, 24, Some(24), &[0; 6]);
    bad[59] ^= 1;
    for input in [
        bad,
        wide_wav(1, 24, Some(18), &[0; 6]),
        wide_wav(3, 32, None, &[f32::NAN.to_le_bytes(), [0; 4]].concat()),
    ] {
        assert!(!pipe(&["-", "-"], &input).status.success());
    }
    for args in [
        &["--format", "s24le", "-", "-"][..],
        &["--year", "2xxx", "-", "-"],
        &[
            "--gapless",
            "--raw",
            "--rate",
            "48000",
            "--channels",
            "1",
            "-",
            "-",
        ],
    ] {
        let result = pipe(args, &[0; 6]);
        assert!(!result.status.success() && result.stdout.is_empty());
    }
}

#[test]
fn reporting_and_tags_preserve_the_audio_frames_and_stdout() {
    use granule_mp3::metadata::{Tags, gapless_frame};
    let raw = [0; 4 * 1153];
    let input = wav(&raw);
    let plain = pipe(&["-", "-"], &input);
    let tagged = pipe(
        &[
            "--progress",
            "--stats",
            "--title",
            "Hörspiel",
            "--gapless",
            "-",
            "-",
        ],
        &input,
    );
    let log = String::from_utf8(tagged.stderr).unwrap();
    assert!(tagged.status.success(), "{log}");
    for text in [
        "100%",
        "1153 samples/channel",
        "96 kbit/s",
        "realtime",
        &format!("{} bytes", tagged.stdout.len()),
    ] {
        assert!(log.contains(text), "{log}");
    }
    let id3 = Tags {
        title: "Hörspiel",
        ..Tags::default()
    }
    .id3v2()
    .unwrap();
    let info = gapless_frame(Config::new(44100, Channels::Stereo, 96).unwrap(), 1153).unwrap();
    assert!(tagged.stdout == [id3, info, plain.stdout].concat());
    let path = env::temp_dir().join(format!("granule-gapless-{}.mp3", std::process::id()));
    let file = pipe(
        &[
            "--raw",
            "--rate",
            "44100",
            "--channels",
            "2",
            "--title",
            "Hörspiel",
            "--gapless",
            "-",
            path.to_str().unwrap(),
        ],
        &raw,
    );
    assert!(file.status.success() && file.stdout.is_empty());
    let filled = fs::read(&path).unwrap();
    fs::remove_file(path).unwrap();
    assert!(filled == tagged.stdout);
}

#[test]
fn public_reader_respects_pairs_data_boundary_and_truncation() {
    use std::io::ErrorKind;
    let bytes = wav(&[0, 128, 0, 64, 0, 0, 0, 32]);
    let mut input = bytes.as_slice();
    let mut reader = wav_reader::Reader::new(&mut input).unwrap();
    assert_eq!(reader.channels(), Channels::Stereo);
    assert_eq!(reader.format(), wav_reader::Format::S16);
    assert_eq!(reader.sample_rate(), 44100);
    assert_eq!(reader.samples_per_channel(), 2);
    let mut out = [42.; 3];
    assert_eq!(
        reader.read_samples(&mut out[..1]).unwrap_err().kind(),
        ErrorKind::InvalidInput
    );
    assert_eq!(reader.read_samples(&mut out).unwrap(), 2);
    assert_eq!(out, [-1., 0.5, 42.]);
    assert_eq!(reader.read_samples(&mut out).unwrap(), 2);
    assert_eq!(out, [0., 0.25, 42.]);
    assert_eq!(reader.read_samples(&mut out).unwrap(), 0);
    assert!(input.starts_with(b"LIST"));
    let mut truncated = wav_reader::Reader::new(&bytes[..bytes.len() - 13]).unwrap();
    assert_eq!(
        truncated.read_samples(&mut [0.; 4]).unwrap_err().kind(),
        ErrorKind::UnexpectedEof
    );
}

#[test]
fn episode_chapters_match_the_api_and_preserve_every_audio_byte() {
    use granule_mp3::metadata::{Chapter, Metadata, Podcast, Tags};
    let pcm: Vec<u8> = (0..4411 * 2)
        .flat_map(|i| ((i * 911) as i16).to_le_bytes())
        .collect();
    let input = wav(&pcm);
    let args = [
        "--title",
        "Bühne",
        "--feed-url",
        "https://example.org/feed",
        "--episode-id",
        "id:1",
        "--keywords",
        "a,b",
        "--category",
        "Arts",
        "--description",
        "An episode",
        "--chapter",
        "0",
        "Intro",
        "--chapter",
        "0:00.052",
        "Teil 2",
    ];
    let tag = Metadata {
        tags: Tags {
            title: "Bühne",
            ..Tags::default()
        },
        podcast: Some(Podcast {
            feed_url: "https://example.org/feed",
            episode_id: "id:1",
            description: "An episode",
            category: "Arts",
            keywords: "a,b",
        }),
        chapters: &[
            Chapter {
                start_ms: 0,
                end_ms: 52,
                title: "Intro",
            },
            Chapter {
                start_ms: 52,
                end_ms: 101,
                title: "Teil 2",
            },
        ],
        ..Metadata::default()
    }
    .id3v2()
    .unwrap();
    let path = env::temp_dir().join(format!("granule-chapters-{}.mp3", std::process::id()));
    for gapless in [&[][..], &["--gapless"][..]] {
        let plain = pipe(&[gapless, &["-", "-"]].concat(), &input);
        let tagged = pipe(
            &[&args[..], gapless, &["--serial", "-", "-"]].concat(),
            &input,
        );
        assert!(plain.status.success() && tagged.status.success());
        assert_eq!(
            tagged.stdout.strip_prefix(tag.as_slice()).unwrap(),
            plain.stdout
        );
        let file = pipe(
            &[
                &args[..],
                gapless,
                &[
                    "--raw",
                    "--rate",
                    "44100",
                    "--channels",
                    "2",
                    "-",
                    path.to_str().unwrap(),
                ],
            ]
            .concat(),
            &pcm,
        );
        assert!(file.status.success() && file.stdout.is_empty());
        assert_eq!(fs::read(&path).unwrap(), tagged.stdout);
        fs::remove_file(&path).unwrap();
    }
}

#[test]
fn bad_podcast_input_does_not_leave_an_output_file() {
    let path = env::temp_dir().join(format!("granule-bad-chapter-{}.mp3", std::process::id()));
    let pcm = [0; 441 * 4];
    let input = wav(&pcm);
    for args in [
        vec!["--chapter", "10", "Past the end"],
        vec!["--chapter", "0.010", "At the end"],
        vec!["--chapter", "0", "One", "--chapter", "0", "Two"],
        vec!["--chapter", "0:61", "Invalid"],
        vec!["--chapter", "0", " "],
        vec!["--feed-url", "bad url"],
        vec!["--cover", path.to_str().unwrap()],
    ] {
        let bad = pipe(&[args.as_slice(), &["-", "-"]].concat(), &input);
        assert!(!bad.status.success() && bad.stdout.is_empty());
    }
    for dest in ["-", path.to_str().unwrap()] {
        let bad = pipe(
            &[
                "--raw",
                "--rate",
                "44100",
                "--channels",
                "2",
                "--chapter",
                "1",
                "Past the end",
                "-",
                dest,
            ],
            &pcm,
        );
        assert!(!bad.status.success() && bad.stdout.is_empty());
        assert!(!path.exists());
    }
}

#[test]
fn batch_keeps_existing_files_and_continues_after_bad_input() {
    let dir = env::temp_dir().join(format!("granule-batch-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let raw = (0..12000)
        .flat_map(|i| ((i * 457) as i16).to_le_bytes())
        .collect::<Vec<_>>();
    let good = wav(&raw);
    fs::write(dir.join("a.wav"), &good).unwrap();
    fs::write(dir.join("b.wav"), &good[..good.len() - 30]).unwrap();
    fs::write(dir.join("c.raw"), &raw).unwrap();
    let args = [
        "--stats-json",
        "--title",
        "Test",
        "--gapless",
        "--chapter",
        "0",
        "Start",
    ];
    let result = cli()
        .current_dir(&dir)
        .args(args)
        .args(["--batch", "out", "b.wav", "a.wav"])
        .output()
        .unwrap();
    assert!(!result.status.success() && result.stdout.is_empty());
    assert!(!dir.join("out/b.mp3").exists());
    let stderr = String::from_utf8(result.stderr).unwrap();
    let lines: Vec<_> = stderr.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].contains(r#""ok":false"#));
    assert!(lines[1].contains(r#""ok":true"#));
    let expected = pipe(&[&args[..], &["-", "-"]].concat(), &good);
    assert!(expected.status.success());
    assert_eq!(fs::read(dir.join("out/a.mp3")).unwrap(), expected.stdout);
    let raw_result = cli()
        .current_dir(&dir)
        .args(args)
        .args([
            "--raw",
            "--rate",
            "44100",
            "--channels",
            "2",
            "--serial",
            "--batch",
            "out",
            "c.raw",
        ])
        .output()
        .unwrap();
    assert!(raw_result.status.success() && raw_result.stdout.is_empty());
    assert_eq!(fs::read(dir.join("out/c.mp3")).unwrap(), expected.stdout);
    fs::write(dir.join("out/a.mp3"), b"keep").unwrap();
    for invalid in [
        &["--batch", "out", "a.wav"][..],
        &["--jobs", "2", "a.wav", "single.mp3"],
        &["--jobs", "0", "--batch", "other", "a.wav"],
        &["--jobs", "-1", "--batch", "other", "a.wav"],
        &["--batch", "other", "a.wav", "--jobs"],
        &["--batch", "other", "a.wav", "--jobs", "1.5"],
        &["--jobs", "auto", "--jobs", "1", "--batch", "other", "a.wav"],
        &["--jobs", "2", "--batch", "other", "a.wav", "a.wave"],
        &["--batch", "out", "-"],
        &["--batch", "out"],
        &["--batch", "other", "a.wav", "a.wave"],
        &["--stats-json", "--stats", "a.wav", "-"],
        &["--progress", "--stats-json", "a.wav", "-"],
    ] {
        let bad = cli().current_dir(&dir).args(invalid).output().unwrap();
        assert!(!bad.status.success() && bad.stdout.is_empty());
    }
    assert_eq!(fs::read(dir.join("out/a.mp3")).unwrap(), b"keep");
    assert!(!dir.join("other").exists());
    assert!(!dir.join("single.mp3").exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn concurrent_batch_preserves_files_tags_and_error_order() {
    let dir = env::temp_dir().join(format!("granule-jobs-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let pcm: Vec<_> = (0..1152 * 2 * 56)
        .flat_map(|i| ((i * 193) as i16).to_le_bytes())
        .collect();
    let good = wav(&pcm);
    fs::write(dir.join("long.wav"), &good).unwrap();
    fs::write(dir.join("bad.wav"), &good[..good.len() - 150]).unwrap();
    fs::write(dir.join("keep.wav"), &good).unwrap();
    fs::write(dir.join("last.wav"), wav(&pcm[..4096])).unwrap();
    let args = ["--gapless", "--chapter", "0", "Start", "--title", "Test"];
    let expected = pipe(&[&args[..], &["--serial", "-", "-"]].concat(), &good);
    assert!(expected.status.success());
    for (out, jobs, flag) in [
        ("many", "4", "--serial"),
        ("two", "2", "--parallel"),
        ("auto", "auto", "--serial"),
    ] {
        let output = dir.join(out);
        fs::create_dir(&output).unwrap();
        fs::write(output.join("keep.mp3"), b"keep").unwrap();
        let files = ["long.wav", "missing.wav", "bad.wav", "keep.wav", "last.wav"];
        let result = cli()
            .current_dir(&dir)
            .args(args)
            .args(["--jobs", jobs, flag, "--stats-json", "--batch", out])
            .args(files)
            .output()
            .unwrap();
        assert!(!result.status.success() && result.stdout.is_empty());
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert_eq!(stderr.lines().count(), files.len(), "{stderr}");
        for (i, line) in stderr.lines().enumerate() {
            assert!(line.contains(&format!(r#""input":"{}""#, files[i])));
            if i == 0 || i == 4 {
                assert!(line.contains(r#""ok":true"#));
                assert!(line.contains(&format!(r#""mode":"{}""#, &flag[2..])));
            } else {
                assert!(line.contains(r#""ok":false"#));
            }
        }
        assert!(fs::read(output.join("long.mp3")).unwrap() == expected.stdout);
        assert_eq!(fs::read(output.join("keep.mp3")).unwrap(), b"keep");
        assert!(!output.join("missing.mp3").exists());
        assert!(!output.join("bad.mp3").exists());
        assert!(output.join("last.mp3").is_file());
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn automatic_mode_respects_length_overrides_and_raw_pipes() {
    let raw = [0; 1102 * 4]; // 25 ms at 44.1 kHz falls between 1102 and 1103 samples.
    let short = wav(&raw);
    let long = wav(&[0; 1103 * 4]);
    for (input, mode) in [(&short, "serial"), (&long, "parallel")] {
        let auto = pipe(&["--stats", "--gapless", "-", "-"], input);
        assert!(auto.status.success());
        assert!(String::from_utf8_lossy(&auto.stderr).starts_with(&format!("{mode},")));
        for (flag, forced) in [("--serial", "serial"), ("--parallel", "parallel")] {
            let output = pipe(&["--stats-json", flag, "--gapless", "-", "-"], input);
            assert!(output.status.success());
            assert!(
                String::from_utf8_lossy(&output.stderr).contains(&format!(r#""mode":"{forced}""#))
            );
            assert_eq!(output.stdout, auto.stdout);
        }
    }
    let raw_output = pipe(
        &[
            "--raw",
            "--rate",
            "44100",
            "--channels",
            "2",
            "--stats-json",
            "-",
            "-",
        ],
        &raw,
    );
    assert!(raw_output.status.success());
    assert!(String::from_utf8_lossy(&raw_output.stderr).contains(r#""mode":"parallel""#));
    assert_eq!(raw_output.stdout, pipe(&["-", "-"], &short).stdout);
    for args in [["--serial", "--parallel"], ["--parallel", "--serial"]] {
        let bad = cli().args(args).args(["-", "-"]).output().unwrap();
        assert!(!bad.status.success() && bad.stdout.is_empty());
    }
}
