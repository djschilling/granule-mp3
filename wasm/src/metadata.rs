// SPDX-License-Identifier: LGPL-2.0-or-later
//! ID3 transport for the JS host. Audio and tag inputs have separate buffers.
use super::{CAPACITY, SESSION, run};
use granule_mp3::metadata::{Chapter, MAX_COVER_BYTES, Metadata, Podcast, Tags};

// The host requests one bounded allocation, then fills it before the next
// export. Keep the PCM input address stable even for a 16 MiB cover.
#[unsafe(no_mangle)]
pub extern "C" fn granule_tag_input(size: usize) -> *mut u8 {
    SESSION.with_borrow_mut(|s| {
        s.tag.clear();
        if size == 0 || size > CAPACITY + MAX_COVER_BYTES || s.tag.try_reserve_exact(size).is_err()
        {
            return std::ptr::null_mut();
        }
        s.tag.resize(size, 0);
        s.tag.as_mut_ptr()
    })
}

// UTF-8 fields separated by NUL, followed by the unmodified cover bytes.
// Six regular fields, optionally five podcast fields, then (start_ms, title)
// pairs. NUL is already forbidden in ID3 text. No terminating NUL is added.
#[unsafe(no_mangle)]
pub extern "C" fn granule_id3(text_size: usize, podcast: bool, hz: u32, samples: u64) -> i32 {
    run(|s| {
        let input = std::mem::take(&mut s.tag);
        if text_size > CAPACITY {
            return Err("Metadata text exceeds 1 MiB".into());
        }
        let (text, image) = input
            .split_at_checked(text_size)
            .ok_or("Truncated metadata")?;
        let mut fields = std::str::from_utf8(text)?.split('\0');
        let mut field = || fields.next().ok_or("Missing metadata field");
        let tags = Tags {
            title: field()?,
            artist: field()?,
            album: field()?,
            track: field()?,
            year: field()?,
            genre: field()?,
        };
        let podcast = if podcast {
            Some(Podcast {
                feed_url: field()?,
                episode_id: field()?,
                description: field()?,
                category: field()?,
                keywords: field()?,
            })
        } else {
            None
        };
        let mut chapters = Vec::new();
        if let Some(first) = fields.next() {
            if hz == 0 || samples == 0 {
                return Err("Chapters require samplesPerChannel".into());
            }
            // Round up once, using the original input rate as the CLI does.
            let end = u32::try_from((u128::from(samples) * 1000).div_ceil(hz.into()))
                .map_err(|_| "Recording exceeds the 32-bit chapter time limit")?;
            let mut start_ms = first.parse()?;
            loop {
                let title = fields.next().ok_or("Missing chapter title")?;
                let next = fields.next().map(str::parse).transpose()?;
                if chapters.len() == 255 || start_ms >= end {
                    return Err("Too many chapters or chapter outside the recording".into());
                }
                chapters.push(Chapter {
                    start_ms,
                    end_ms: next.unwrap_or(end),
                    title,
                });
                let Some(start) = next else { break };
                start_ms = start;
            }
        }
        s.output = Metadata {
            tags,
            podcast,
            chapters: &chapters,
            cover: (!image.is_empty()).then_some(image),
        }
        .id3v2()?;
        Ok(())
    })
}
