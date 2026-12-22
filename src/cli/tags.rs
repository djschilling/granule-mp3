// SPDX-License-Identifier: LGPL-2.0-or-later
use crate::Result;
use granule_mp3::metadata::{Chapter, MAX_COVER_BYTES, Metadata, Podcast, Tags};
use std::{ffi::OsString, fs::File, io::Read, path::PathBuf};

const TEXT: [&str; 6] = [
    "--title", "--artist", "--album", "--track", "--year", "--genre",
];
const PODCAST: [&str; 5] = [
    "--feed-url",
    "--episode-id",
    "--description",
    "--category",
    "--keywords",
];

#[derive(Default)]
pub struct TagOptions {
    text: [String; TEXT.len()],
    podcast: Option<[String; PODCAST.len()]>,
    cover: Option<Vec<u8>>,
    markers: Vec<(u32, String)>,
}

fn text(args: &mut impl Iterator<Item = OsString>, name: &str) -> Result<String> {
    args.next()
        .and_then(|a| a.into_string().ok())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("expected UTF-8 text after {name}").into())
}

// Parse the decimal fraction directly so timestamp boundaries never depend on
// floating-point rounding. Only the leading component may exceed 59.
fn timestamp(value: &str) -> Option<u32> {
    let (whole, millis) = match value.split_once('.') {
        None => (value, 0),
        Some((whole, fraction)) => {
            if !(1..=3).contains(&fraction.len()) || !fraction.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            (
                whole,
                fraction.parse::<u32>().ok()? * 10u32.pow(3 - fraction.len() as u32),
            )
        }
    };
    let mut seconds = 0u32;
    for (i, part) in whole.split(':').enumerate() {
        if i >= 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let n = part.parse::<u32>().ok()?;
        if i > 0 && n >= 60 {
            return None;
        }
        seconds = seconds.checked_mul(60)?.checked_add(n)?;
    }
    seconds.checked_mul(1000)?.checked_add(millis)
}

impl TagOptions {
    pub fn parse(&mut self, flag: &str, args: &mut impl Iterator<Item = OsString>) -> Result<()> {
        match flag {
            "--cover" => {
                if self.cover.is_some() {
                    return Err("only one front cover is supported".into());
                }
                let path = PathBuf::from(args.next().ok_or("expected a file after --cover")?);
                let file = File::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                let mut bytes = Vec::new();
                file.take(MAX_COVER_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)?;
                self.cover = Some(bytes);
            }
            "--chapter" => {
                let time = text(args, flag)?;
                let start =
                    timestamp(&time).ok_or_else(|| format!("invalid chapter time: {time}"))?;
                let title = text(args, "--chapter TIME")?;
                self.markers.push((start, title));
            }
            "--podcast" => {
                self.podcast.get_or_insert_default();
            }
            _ => {
                if let Some(i) = TEXT.iter().position(|&s| s == flag) {
                    self.text[i] = text(args, flag)?;
                } else if let Some(i) = PODCAST.iter().position(|&s| s == flag) {
                    self.podcast.get_or_insert_default()[i] = text(args, flag)?;
                } else {
                    return Err(format!("unknown option {flag}").into());
                }
            }
        }
        Ok(())
    }

    pub fn has_chapters(&self) -> bool {
        !self.markers.is_empty()
    }

    pub fn id3v2(&self, samples: Option<u64>, hz: u32) -> Result<Vec<u8>> {
        let [title, artist, album, track, year, genre] = &self.text;
        let podcast =
            self.podcast
                .as_ref()
                .map(
                    |[feed_url, episode_id, description, category, keywords]| Podcast {
                        feed_url,
                        episode_id,
                        description,
                        category,
                        keywords,
                    },
                );
        let mut chapters = Vec::new();
        if let Some((last, _)) = self.markers.last() {
            let end = match samples {
                Some(n) => u32::try_from((u128::from(n) * 1000).div_ceil(hz.into()))
                    .map_err(|_| "recording exceeds the 32-bit chapter time limit")?,
                None => u32::MAX, // Fixed-width placeholder for raw streams.
            };
            if *last >= end {
                return Err("last chapter must start before the end of the recording".into());
            }
            for (i, (start_ms, title)) in self.markers.iter().enumerate() {
                chapters.push(Chapter {
                    start_ms: *start_ms,
                    end_ms: self.markers.get(i + 1).map_or(end, |next| next.0),
                    title,
                });
            }
        }
        Ok(Metadata {
            tags: Tags {
                title,
                artist,
                album,
                track,
                year,
                genre,
            },
            cover: self.cover.as_deref(),
            podcast,
            chapters: &chapters,
        }
        .id3v2()?)
    }
}

#[test]
fn parses_chapter_times_without_rounding_or_wrapping() {
    for (value, ms) in [
        ("0", 0),
        ("63.5", 63500),
        ("10:02.03", 602030),
        ("1:02:03.004", 3723004),
        ("4294967.295", u32::MAX),
    ] {
        assert_eq!(timestamp(value), Some(ms));
    }
    for value in [
        "",
        "-1",
        "+0",
        "1.0001",
        "3.",
        "4:60",
        "1::1",
        "0:0:0:0",
        "4294967.296",
        "9999999999:00",
    ] {
        assert_eq!(timestamp(value), None);
    }
}
