#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.0-or-later
"""Check ID3 fields, gapless decoding and wide WAV input with independent tools."""
import json
import sys
from pathlib import Path
from subprocess import check_output
from tempfile import TemporaryDirectory

cli = Path(__file__).resolve().parents[1] / "target/release/granule"
tags = {"title": "Bühne 🎧 " * 18 + "1", "artist": "Zoë", "album": "Live",
        "genre": "Speech", "track": "2/5", "date": "2026"}
flags = [part for key, value in tags.items()
         for part in ("--year" if key == "date" else "--" + key, value)]


def check(directory, hz, channels, kbps, count):
    # Encode the same recording as packed PCM and float WAV.
    audio = directory / "test.mp3"
    raw = b"".join(((i * 17017) % (1 << 24) - (1 << 23)).to_bytes(3, "little", signed=True)
                   for i in range(count * channels))
    args = ["-b", str(kbps), "--gapless", *flags]
    check_output([cli, "--raw", "--format", "s24le", "--rate", str(hz), "--channels",
                  str(channels), *args, "-", audio], input=raw)
    for codec in ("pcm_f32le", "pcm_s24le"):
        wav = directory / "test.wav"
        check_output(["ffmpeg", "-v", "error", "-y", "-f", "s24le", "-ar", str(hz),
                      "-ac", str(channels), "-i", "-", "-c:a", codec, wav], input=raw)
        if check_output([cli, "--serial", *args, wav, "-"]) != audio.read_bytes():
            raise ValueError(f"{codec} differs from packed PCM at {hz} Hz")
    fields = json.loads(check_output(["ffprobe", "-v", "error", "-show_entries", "format_tags",
                                     "-of", "json", audio]))["format"]["tags"]
    if not tags.items() <= fields.items():
        raise ValueError(f"Unexpected ID3 fields {fields}")
    output_rate = 44100 if hz < 48000 or hz % 44100 == 0 else 48000
    expected = (count * output_rate + hz - 1) // hz
    for cmd in (["ffmpeg", "-v", "error", "-xerror", "-i", audio, "-f", "s16le", "-"],
                ["mpg123", "-q", "-s", audio]):
        pcm = check_output(cmd)
        if len(pcm) != expected * 2 * channels or not any(pcm):
            raise ValueError(f"{cmd[0]} expected {expected} samples/channel at {hz} Hz")


def check_podcast(directory, ext, codec, mime, gapless):
    # Generate both cover formats locally and give them a neutral file extension.
    cover = directory / "cover.bin"
    image = check_output(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "color=red:s=64x64",
                          "-frames:v", "1", "-threads", "1", "-c:v", codec, "-f", "image2pipe", "-"])
    cover.write_bytes(image)
    raw = b"".join(((i * 193) % 65536 - 32768).to_bytes(2, "little", signed=True)
                   for i in range(96001))
    feed = "https://example.org/rss?show=1"
    description = "Podcast 🎧 " * 22 + "end"
    title = "Über den Ton – Teil 2"
    args = [cli, "--raw", "--rate", "96000", "--channels", "1", *flags]
    if gapless:
        args.append("--gapless")
    audio = directory / f"episode-{ext}.mp3"
    common = directory / f"original-{ext}.mp3"
    check_output([*args, "-", common], input=raw)
    check_output([*args, "--serial", "--cover", cover, "--podcast", "--feed-url", feed,
                  "--episode-id", "episode:42", "--description", description,
                  "--category", "Arts", "--keywords", "one,two", "--chapter", "0", "Intro",
                  "--chapter", "00:00:00.503", title, "-", audio], input=raw)

    def payload(path):
        data = path.read_bytes()
        assert data[:6] == b"ID3\x04\x00\x00" and max(data[6:10]) < 128
        return data[10 + sum(n << shift for n, shift in zip(data[6:10], (21, 14, 7, 0))):]

    assert payload(audio) == payload(common)
    details = json.loads(check_output(["ffprobe", "-v", "error", "-show_chapters", "-show_streams",
                                      "-of", "json", audio]))
    pictures = [s for s in details["streams"] if s["disposition"]["attached_pic"]]
    assert len(pictures) == 1 and pictures[0]["codec_name"] == codec
    expected = [(0, 503, "Intro"), (503, 1001, title)]
    assert [(round(float(c["start_time"]) * 1000), round(float(c["end_time"]) * 1000),
             c["tags"]["title"]) for c in details["chapters"]] == expected
    check_output(["ffmpeg", "-v", "error", "-xerror", "-i", audio, "-map", "0:v", "-f", "null", "-"])
    for decoder, output in [(["ffmpeg", "-v", "error", "-xerror", "-i"], ["-map", "0:a", "-f", "s16le", "-"]),
                            (["mpg123", "-q", "-s"], [])]:
        pcm = check_output([*decoder, audio, *output])
        assert pcm == check_output([*decoder, common, *output]) and any(pcm)
        if gapless:
            assert len(pcm) == 48001 * 2
    if "--mutagen" in sys.argv:
        from mutagen.id3 import ID3
        parsed = ID3(str(audio))
        assert parsed.version == (2, 4, 0) and "PCST" in parsed
        assert parsed["WFED"].url == feed
        for key, value in {"TGID": "episode:42", "TDES": description, "TCAT": "Arts",
                           "TKWD": "one,two"}.items():
            assert parsed[key].text == [value]
        pic, = parsed.getall("APIC")
        assert pic.type == 3 and pic.mime == mime and pic.data == image
        toc, = parsed.getall("CTOC")
        assert toc.flags == 3 and len(toc.child_element_ids) == 2
        chapters = [parsed["CHAP:" + key] for key in toc.child_element_ids]
        assert [(c.start_time, c.end_time, str(c.sub_frames["TIT2"])) for c in chapters] == expected
        assert all(c.start_offset == c.end_offset == 0xffffffff for c in chapters)

        # Exercise a nested TIT2 size spanning multiple synchsafe bytes.
        # FFprobe 9.0.1 skips this chapter, so check the full text with Mutagen.
        long_title = "Ü" * 64
        long_file = directory / f"long-{ext}.mp3"
        check_output([*args, "--chapter", "0", long_title, "-", long_file], input=raw)
        chapter, = ID3(str(long_file)).getall("CHAP")
        assert chapter.sub_frames["TIT2"].text == [long_title]
        assert payload(long_file) == payload(common)


with TemporaryDirectory() as tmp:
    check_podcast(Path(tmp), "jpg", "mjpeg", "image/jpeg", True)
    check_podcast(Path(tmp), "png", "png", "image/png", False)
    print("Verified podcast chapters, JPEG and PNG covers and unchanged MP3 payloads.")
    for case in [(48000, 1, 32, 1152), (44100, 2, 96, 1153), (48000, 2, 64, 17051),
                 (88200, 1, 160, 35001), (96000, 2, 320, 48001), (46000, 2, 80, 46017)]:
        with TemporaryDirectory(dir=tmp) as path:
            check(Path(path), *case)
print("Six tagged recordings matched across input formats and decoded to the exact sample count.")
