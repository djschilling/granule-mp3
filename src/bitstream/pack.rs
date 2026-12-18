// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-18. LGPL-2.0-or-later. See NOTICE.md.
// MPEG-1 main data and side information, adapted from LAME bitstream.c.
// Copyright (c) 1999-2000 Mark Taylor
// Copyright (c) 1999-2002 Takehiro Tominaga
// LGPL-2.0-or-later.
use super::{Error, codes::codes};
use crate::{
    BITRATES, Config,
    quantize::{
        Block, QuantizedFrame, QuantizedUnit, SLEN,
        huffman::{self, Layout},
    },
    stereo::Mode,
};

#[derive(Default)]
pub(super) struct Bits {
    bytes: Vec<u8>,
    pending: u64,
    pub len: usize,
}

impl Bits {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(capacity),
            ..Self::default()
        }
    }

    /// Keep up to 31 pending bits at the bottom of the word. Each
    /// codeword or suffix fits in at most 32 more bits.
    #[inline(always)]
    pub fn put(&mut self, value: usize, width: usize) {
        debug_assert!(width <= 32 && (value as u64) < (1u64 << width));
        let n = self.len % 32 + width;
        self.pending = (self.pending << width) | value as u64;
        self.len += width;
        if n >= 32 {
            let word = (self.pending >> (n - 32)) as u32;
            self.bytes.extend_from_slice(&word.to_be_bytes());
        }
    }

    pub fn finish(mut self) -> Vec<u8> {
        let n = self.len % 32;
        if n != 0 {
            let last = (self.pending as u32) << (32 - n);
            self.bytes
                .extend_from_slice(&last.to_be_bytes()[..n.div_ceil(8)]);
        }
        self.bytes
    }
}

fn pairs(bits: &mut Bits, table: usize, lines: &[i16]) {
    if table == 0 {
        return;
    }
    let (lengths, width, lin) = huffman::book(table);
    let code = codes(table);
    for pair in lines.as_chunks::<2>().0 {
        let [a, b] = pair.map(|x| usize::from(x.unsigned_abs()));
        let index = a.min(15) * width + b.min(15);
        let nz_a = usize::from(a != 0);
        let nz_b = usize::from(b != 0);
        let length = usize::from(lengths[index]);
        let word = usize::from(code[index]);
        let sign_a = usize::from(pair[0] < 0);
        let sign_b = usize::from(pair[1] < 0);
        if lin == 0 || a.max(b) < 15 {
            let first = (word << nz_a) | sign_a;
            bits.put((first << nz_b) | sign_b, length);
        } else {
            // Escapes precede each sign. Both extensions together
            // can exceed the remaining space after a long codeword.
            bits.put(word, length - nz_a - nz_b);
            let first = (a.saturating_sub(15) << 1) | sign_a;
            let second = (b.saturating_sub(15) << 1) | sign_b;
            let x = nz_a + if a >= 15 { lin } else { 0 };
            let y = nz_b + if b >= 15 { lin } else { 0 };
            bits.put((first << y) | second, x + y);
        }
    }
}

fn quads(bits: &mut Bits, table: usize, lines: &[i16]) {
    let (lengths, _, _) = huffman::book(table);
    let code = codes(table);
    for quad in lines.as_chunks::<4>().0 {
        let index = quad
            .iter()
            .fold(0usize, |v, &x| v * 2 + usize::from(x != 0));
        let word = quad.iter().fold(usize::from(code[index]), |v, &x| {
            (v << usize::from(x != 0)) | usize::from(x < 0)
        });
        bits.put(word, usize::from(lengths[index]));
    }
}

pub(super) fn unit(
    dst: &mut Bits,
    u: &QuantizedUnit,
    edges: &[usize],
    known: Option<Layout>,
) -> Result<Layout, Error> {
    let start = dst.len;
    let (count, split) = if u.block == Block::Short {
        (36, 18)
    } else {
        (21, 11)
    };
    if u.scalefactors.len() != count
        || u.subblock_gain.iter().any(|&v| v > 7)
        || (u.block != Block::Short && u.subblock_gain != [0; 3])
    {
        return Err(Error::Scalefactor);
    }
    let &(a, b) = SLEN
        .get(usize::from(u.scalefac_compress))
        .ok_or(Error::Scalefactor)?;
    for (i, &sf) in u.scalefactors.iter().enumerate() {
        let width = if i < split { a } else { b };
        if usize::from(sf) >= 1 << width {
            return Err(Error::Scalefactor);
        }
        dst.put(usize::from(sf), width);
    }
    let layout = if let Some(layout) = known {
        debug_assert_eq!(
            layout,
            huffman::layout(&u.lines.map(i16::unsigned_abs), u.block, edges)
        );
        layout
    } else {
        let magnitudes = u.lines.map(i16::unsigned_abs);
        if magnitudes.iter().any(|&x| x > 8206) {
            return Err(Error::Coefficient);
        }
        huffman::layout(&magnitudes, u.block, edges)
    };
    if u.bits > 4095 || dst.len - start + layout.bits != u.bits {
        return Err(Error::Length);
    }
    let mut pos = 0;
    for (end, table) in layout.ends.into_iter().zip(layout.tables) {
        pairs(dst, table, &u.lines[pos..end]);
        pos = end;
    }
    quads(
        dst,
        32 + layout.count1_table,
        &u.lines[pos..layout.count1_end],
    );
    if dst.len - start != u.bits {
        return Err(Error::Length);
    }
    Ok(layout)
}

pub(super) fn header(
    config: Config,
    mode: Mode,
    padded: bool,
    back: usize,
    frame: &QuantizedFrame,
    layouts: &[Layout],
) -> Vec<u8> {
    let mut bits = Bits::with_capacity(config.frame_bytes() + 1);
    let rate = BITRATES.iter().position(|&b| b == config.kbps()).unwrap() + 1;
    bits.put(0xfffb, 16); // MPEG-1, Layer III, no CRC
    bits.put(rate, 4);
    bits.put(usize::from(config.sample_rate() == 48000), 2);
    bits.put(usize::from(padded), 1);
    bits.put(0, 1);
    bits.put(
        match mode {
            Mode::Mono => 12,
            Mode::LeftRight => 4,
            Mode::MidSide => 6,
        },
        4,
    );
    bits.put(4, 4); // original, no copyright, no emphasis
    bits.put(back, 9);
    bits.put(0, if mode == Mode::Mono { 5 } else { 3 });
    bits.put(0, 4 * config.channels().count()); // SCFSI off in FLAME's CBR presets
    for (u, l) in frame.units.iter().zip(layouts) {
        bits.put(u.bits, 12);
        bits.put(l.ends[2] / 2, 9);
        bits.put(usize::from(u.global_gain), 8);
        bits.put(usize::from(u.scalefac_compress), 4);
        bits.put(usize::from(u.block != Block::Long), 1);
        if u.block == Block::Long {
            for table in l.tables {
                bits.put(table, 5);
            }
            bits.put(l.regions[0], 4);
            bits.put(l.regions[1], 3);
        } else {
            bits.put(
                match u.block {
                    Block::Start => 1,
                    Block::Short => 2,
                    Block::Stop => 3,
                    Block::Long => unreachable!(),
                },
                2,
            );
            bits.put(0, 1); // no mixed blocks
            bits.put(l.tables[0], 5);
            bits.put(l.tables[1], 5);
            for gain in u.subblock_gain {
                bits.put(usize::from(gain), 3);
            }
        }
        bits.put(usize::from(u.preflag), 1);
        bits.put(usize::from(u.scalefac_scale), 1);
        bits.put(l.count1_table, 1);
    }
    debug_assert_eq!(bits.len, if mode == Mode::Mono { 168 } else { 288 });
    bits.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffered_words_match_bit_by_bit_at_every_alignment() {
        for offset in 0..32 {
            let mut bits = Bits::default();
            let mut expected = Vec::new();
            let mut pos = 0;
            let mut seed = 0x79124719u32;
            for width in std::iter::once(offset).chain(0..=32) {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let value = (u64::from(seed) & ((1u64 << width) - 1)) as usize;
                bits.put(value, width);
                for i in (0..width).rev() {
                    if pos % 8 == 0 {
                        expected.push(0u8);
                    }
                    expected[pos / 8] |= (((value >> i) & 1) as u8) << (7 - pos % 8);
                    pos += 1;
                }
            }
            assert_eq!(bits.len, pos);
            assert_eq!(bits.finish(), expected);
        }
    }

    #[test]
    fn escape_words_include_zero_extensions_and_signs_in_order() {
        let mut b = Bits::default();
        pairs(&mut b, 24, &[-15, 30]);
        // 0011 | 0000 1 | 1111 0
        assert_eq!(b.len, 14);
        assert_eq!(b.finish(), [0x30, 0xf8]);
        let mut b = Bits::default();
        pairs(&mut b, 31, &[-8206, 15]);
        assert_eq!(b.len, 32);
        assert_eq!(b.finish(), [0x3f, 0xff, 0xc0, 0x00]);
    }

    #[test]
    fn count1_skips_signs_for_zero_lines() {
        let mut b = Bits::default();
        quads(&mut b, 32, &[0, -1, 0, 1]);
        quads(&mut b, 33, &[-1, 0, 1, 1]);
        assert_eq!(b.len, 15);
        assert_eq!(b.finish(), [0x16, 0x48]);
    }

    #[test]
    fn every_huffman_book_is_prefix_free() {
        for table in (1..=33).filter(|&t| t != 4 && t != 14) {
            let (lengths, width, _) = huffman::book(table);
            let words = codes(table);
            assert_eq!(words.len(), lengths.len());
            let mut prefixes = Vec::new();
            for (i, &word) in words.iter().enumerate() {
                let signs = if table >= 32 {
                    i.count_ones()
                } else {
                    u32::from(i / width != 0) + u32::from(i % width != 0)
                };
                let n = u32::from(lengths[i]) - signs;
                let code = u32::from(word);
                assert!(code < 1 << n);
                // All 32-bit extensions of a prefix form one interval.
                prefixes.push((code << (32 - n), ((code + 1) as u64) << (32 - n)));
            }
            prefixes.sort_unstable();
            for pair in prefixes.windows(2) {
                assert!(pair[0].1 <= u64::from(pair[1].0), "overlap in book {table}");
            }
        }
    }
}
