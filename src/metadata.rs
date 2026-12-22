// SPDX-License-Identifier: LGPL-2.0-or-later
//! Optional metadata for a complete recording. Write [Metadata::id3v2] first,
//! then [gapless_frame], then all audio bytes from the encoder unchanged.
//! If the length is unknown, reserve the frame using one input sample and
//! replace it after encoding. The header length depends only on the profile.
use crate::{BITRATES, Channels, Config, SAMPLES_PER_FRAME};
use std::io::{self, ErrorKind::InvalidInput};

/// UTF-8 fields for an ID3v2.4 tag. Empty fields are omitted.
#[derive(Debug, Default, Clone, Copy)]
pub struct Tags<'a> {
    /// Track title.
    pub title: &'a str,
    /// Artist or performer.
    pub artist: &'a str,
    /// Album or collection.
    pub album: &'a str,
    /// Track number, optionally followed by a slash and the total.
    pub track: &'a str,
    /// Recording year.
    pub year: &'a str,
    /// Genre or content type.
    pub genre: &'a str,
}

/// Podcast-specific ID3 extensions. Presence of this struct sets the PCST
/// marker. Use [Tags] for the episode title, artist and show (album).
#[derive(Debug, Default, Clone, Copy)]
pub struct Podcast<'a> {
    /// ASCII HTTP(S) feed URL (WFED). Percent-encode non-ASCII characters.
    pub feed_url: &'a str,
    /// Stable episode identifier, usually the RSS item GUID (TGID).
    pub episode_id: &'a str,
    /// Episode description (TDES).
    pub description: &'a str,
    /// Show category (TCAT).
    pub category: &'a str,
    /// Keywords as a single string (TKWD).
    pub keywords: &'a str,
}

/// A named interval relative to the beginning of the recording.
#[derive(Debug, Clone, Copy)]
pub struct Chapter<'a> {
    /// Inclusive start in milliseconds.
    pub start_ms: u32,
    /// Exclusive end in milliseconds.
    pub end_ms: u32,
    /// Nonempty UTF-8 title.
    pub title: &'a str,
}

/// Maximum size of the original encoded cover image in bytes (16 MiB).
pub const MAX_COVER_BYTES: usize = 16 * 1024 * 1024;

/// Optional ID3v2.4 metadata. Write the returned bytes once, before the
/// optional [gapless_frame] and the unmodified encoder output.
///
/// ```
/// use granule_mp3::metadata::{Chapter, Metadata, Podcast, Tags};
/// let tag = Metadata {
///     tags: Tags { title: "Episode 1", ..Tags::default() },
///     podcast: Some(Podcast { episode_id: "ep-1", ..Podcast::default() }),
///     chapters: &[Chapter { start_ms: 0, end_ms: 3500, title: "Welcome" }],
///     ..Metadata::default()
/// }.id3v2()?;
/// assert!(tag.starts_with(b"ID3"));
/// # Ok::<(), std::io::Error>(())
/// ```
#[derive(Default, Clone, Copy)]
pub struct Metadata<'a> {
    /// Ordinary text fields.
    pub tags: Tags<'a>,
    /// Original JPEG or PNG front cover, up to [MAX_COVER_BYTES].
    pub cover: Option<&'a [u8]>,
    /// Optional podcast marker and fields.
    pub podcast: Option<Podcast<'a>>,
    /// Up to 255 ordered, non-overlapping chapters. The caller supplies
    /// the timeline and ensures the chapters fit the recording.
    pub chapters: &'a [Chapter<'a>],
}

fn synchsafe(n: usize) -> [u8; 4] {
    [21, 14, 7, 0].map(|shift| ((n >> shift) & 127) as u8)
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(InvalidInput, message)
}

impl Tags<'_> {
    /// Serialize an ID3v2.4 tag, or return an empty buffer for no tags.
    ///
    /// # Errors
    /// Rejects embedded nulls, invalid years and tags larger than 28 bits allow.
    pub fn id3v2(&self) -> io::Result<Vec<u8>> {
        Metadata {
            tags: *self,
            ..Metadata::default()
        }
        .id3v2()
    }
}

// Frame sizes exclude their ten-byte headers. Keep large payloads such as
// cover images in the final buffer and use separate buffers for subframes.
#[derive(Default)]
struct Frames(Vec<u8>);

impl Frames {
    fn frame(&mut self, id: &[u8; 4], parts: &[&[u8]]) -> io::Result<()> {
        let size = parts
            .iter()
            .fold(0usize, |n, part| n.saturating_add(part.len()));
        // The first ten bytes in the outer buffer are the tag header.
        if self.0.len().saturating_add(size) > 0x0fff_ffff {
            return Err(invalid("ID3 tag exceeds the 28-bit size limit"));
        }
        self.0.extend(id);
        self.0.extend(synchsafe(size));
        self.0.extend([0, 0]);
        for part in parts {
            self.0.extend_from_slice(part);
        }
        Ok(())
    }

    fn text(&mut self, id: &[u8; 4], value: &str) -> io::Result<()> {
        if value.contains('\0') {
            return Err(invalid("ID3 text contains a null character"));
        }
        if !value.is_empty() {
            self.frame(id, &[&[3], value.as_bytes()])?;
        }
        Ok(())
    }

    fn podcast(&mut self, podcast: Podcast<'_>) -> io::Result<()> {
        self.frame(b"PCST", &[&[0; 4]])?;
        let url = podcast.feed_url;
        if !url.is_empty() {
            let valid = url.split_once("://").is_some_and(|(scheme, rest)| {
                (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
                    && !rest.is_empty()
                    && !rest.starts_with(['/', '?', '#'])
            });
            if !valid || !url.bytes().all(|b| b.is_ascii_graphic()) {
                return Err(invalid("expected an ASCII HTTP(S) podcast feed URL"));
            }
            self.frame(b"WFED", &[url.as_bytes()])?;
        }
        self.text(b"TGID", podcast.episode_id)?;
        self.text(b"TDES", podcast.description)?;
        self.text(b"TCAT", podcast.category)?;
        self.text(b"TKWD", podcast.keywords)
    }

    fn cover(&mut self, image: &[u8]) -> io::Result<()> {
        if image.len() > MAX_COVER_BYTES {
            return Err(invalid("cover exceeds 16 MiB"));
        }
        // Check the container boundaries without decoding or modifying pixels.
        let mime = if image.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
            && image.len() >= 57
            && image.ends_with(b"\0\0\0\0IEND\xae\x42\x60\x82")
        {
            "image/png"
        } else if image.starts_with(b"\xff\xd8\xff")
            && image.len() >= 12
            && image.ends_with(b"\xff\xd9")
        {
            "image/jpeg"
        } else {
            return Err(invalid("expected a complete JPEG or PNG cover"));
        };
        // UTF-8, MIME + NUL, front cover (3), empty description + NUL.
        self.frame(b"APIC", &[&[3], mime.as_bytes(), &[0, 3, 0], image])
    }

    fn chapters(&mut self, chapters: &[Chapter<'_>]) -> io::Result<()> {
        if chapters.is_empty() {
            return Ok(());
        }
        let count = u8::try_from(chapters.len())
            .map_err(|_| invalid("at most 255 chapters are supported"))?;
        let mut toc = b"toc\0".to_vec();
        toc.extend([3, count]); // Top-level, ordered.
        let mut previous_end = 0;
        for (i, chapter) in chapters.iter().enumerate() {
            if chapter.start_ms < previous_end || chapter.start_ms >= chapter.end_ms {
                return Err(invalid(
                    "chapters must be ordered, non-overlapping and have positive duration",
                ));
            }
            if chapter.title.trim().is_empty() {
                return Err(invalid("expected a chapter title"));
            }
            previous_end = chapter.end_ms;
            let id = format!("ch{i}\0");
            toc.extend(id.as_bytes());
            let mut title = Frames::default();
            title.text(b"TIT2", chapter.title)?;
            self.frame(
                b"CHAP",
                &[
                    id.as_bytes(),
                    &chapter.start_ms.to_be_bytes(),
                    &chapter.end_ms.to_be_bytes(),
                    &[0xff; 8], // No byte offsets. Use the timestamps.
                    &title.0,
                ],
            )?;
        }
        let mut title = Frames::default();
        title.text(b"TIT2", "Chapters")?;
        self.frame(b"CTOC", &[&toc, &title.0])
    }
}

impl Metadata<'_> {
    /// Return a complete ID3v2.4 tag, or no bytes for empty metadata.
    /// Cover checks inspect file signatures and end markers only.
    ///
    /// # Errors
    /// Rejects invalid text, years, feed URLs, cover containers, chapter
    /// intervals and sizes beyond the ID3 limits.
    pub fn id3v2(&self) -> io::Result<Vec<u8>> {
        let tags = self.tags;
        if !tags.year.is_empty()
            && (tags.year.len() != 4 || !tags.year.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(invalid("expected a four-digit year"));
        }
        let mut frames = Frames(b"ID3\x04\x00\x00\0\0\0\0".to_vec());
        for (frame, value) in [
            (b"TIT2", tags.title),
            (b"TPE1", tags.artist),
            (b"TALB", tags.album),
            (b"TRCK", tags.track),
            (b"TDRC", tags.year),
            (b"TCON", tags.genre),
        ] {
            frames.text(frame, value)?;
        }
        if let Some(podcast) = self.podcast {
            frames.podcast(podcast)?;
        }
        frames.chapters(self.chapters)?;
        if let Some(cover) = self.cover {
            frames.cover(cover)?;
        }
        let size = frames.0.len() - 10;
        if size == 0 {
            return Ok(Vec::new());
        }
        frames.0[6..10].copy_from_slice(&synchsafe(size));
        Ok(frames.0)
    }
}

/// Build a CBR Info frame with a LAME-compatible gapless extension.
/// `input_samples` counts PCM sample times per channel before resampling.
/// Write this frame once before the first audio frame, after any ID3 tag.
/// Exclude both metadata blocks from [crate::inspect].
///
/// # Errors
/// Returns an error for empty input or streams too large for 32-bit Info counts.
pub fn gapless_frame(config: Config, input_samples: u64) -> io::Result<Vec<u8>> {
    if input_samples == 0 {
        return Err(io::Error::new(
            InvalidInput,
            "gapless metadata requires audio",
        ));
    }
    let hz = u128::from(config.sample_rate());
    let samples = (u128::from(input_samples) * hz).div_ceil(config.input_sample_rate().into());
    let frames = samples.div_ceil(SAMPLES_PER_FRAME as u128) + 1;
    let padding = frames * SAMPLES_PER_FRAME as u128 - samples - 576;

    // At low rates the Info fields would not fit in one audio-sized frame.
    // The metadata frame has its own legal bitrate and no reservoir references.
    // Avoid a 192-byte header that can make very short 48 kHz streams
    // look like MPEG transport packets to format probes.
    let rate = config.kbps().max(80);
    let len = (144_000 * u128::from(rate) / hz) as usize;
    let fraction = 144_000 * u128::from(config.kbps()) % hz;
    // The first audio frame is never padded. Match the encoder's slot clock.
    let extra = ((frames - 1) * fraction).div_ceil(hz);
    let bytes = frames * config.frame_bytes() as u128 + extra + len as u128;
    let bytes = u32::try_from(bytes)
        .map_err(|_| io::Error::new(InvalidInput, "MP3 exceeds the 4 GiB Info limit"))?;
    let mut tag = vec![0; len];
    let index = BITRATES.iter().position(|&b| b == rate).unwrap() as u8 + 1;
    let mono = config.channels() == Channels::Mono;
    tag[..4].copy_from_slice(&[
        0xff,
        0xfb,
        index << 4 | if hz == 48000 { 4 } else { 0 },
        if mono { 0xc0 } else { 0 },
    ]);
    let offset = if mono { 21 } else { 36 };
    let info = &mut tag[offset..];
    info[..4].copy_from_slice(b"Info");
    info[7] = 15; // frame count, stream bytes, seek table and quality
    info[8..12].copy_from_slice(&(frames as u32).to_be_bytes());
    info[12..16].copy_from_slice(&bytes.to_be_bytes());
    for (i, slot) in info[16..116].iter_mut().enumerate() {
        *slot = (256 * i / 100) as u8;
    }
    let ext = &mut info[120..156];
    // Readers recognize delay and padding by the LAME prefix.
    ext[..9].copy_from_slice(b"LAMEGran.");
    ext[9] = 1; // CBR
    ext[20] = config.kbps().min(255) as u8;
    ext[21..24].copy_from_slice(&((576u32 << 12) | padding as u32).to_be_bytes()[1..]);
    ext[28..32].copy_from_slice(&bytes.to_be_bytes());
    let mut crc = 0u16;
    for &byte in &tag[..offset + 154] {
        crc ^= u16::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ if crc & 1 == 1 { 0xa001 } else { 0 };
        }
    }
    tag[offset + 154..offset + 156].copy_from_slice(&crc.to_be_bytes());
    Ok(tag)
}
