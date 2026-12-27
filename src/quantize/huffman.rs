// SPDX-License-Identifier: LGPL-2.0-or-later
// Rust port of FLAME/LAME, modified 2026-12-27. LGPL-2.0-or-later. See NOTICE.md.
//! Huffman costs and coding decisions. Based on FLAME fq_band_bits and fq_huff_bits_ex, and
//! LAME takehiro.c (Takehiro Tominaga). LGPL-2.0-or-later.
use super::{Block, lengths::*};

const LINBITS: [usize; 16] = [1, 2, 3, 4, 6, 8, 10, 13, 4, 5, 6, 7, 8, 9, 11, 13];

/// Code lengths include sign bits, but not escape extensions.
pub(crate) const fn book(table: usize) -> (&'static [u8], usize, usize) {
    let lengths = match table {
        1 => T1,
        2 => T2,
        3 => T3,
        5 => T5,
        6 => T6,
        7 => T7,
        8 => T8,
        9 => T9,
        10 => T10,
        11 => T11,
        12 => T12,
        13 => T13,
        15 => T15,
        16..=23 => T16,
        24..=31 => T24,
        32 => T32,
        33 => T33,
        _ => unreachable!(),
    };
    let linbits = if table >= 16 && table < 32 {
        LINBITS[table - 16]
    } else {
        0
    };
    (lengths, lengths.len().isqrt(), linbits)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Choice {
    bits: usize,
    table: usize,
}

// One lookup and one addition score up to three books per pair. Even a
// full granule has only 288 pairs, so each 16-bit sum stays independent.
// Escape books use the third lane for the number of linbits extensions.
const fn packed(width: usize, a: &[u8], b: &[u8], c: &[u8]) -> [u64; 256] {
    let mut out = [0; 256];
    let mut i = 0;
    while i < a.len() {
        let x = i / width;
        let y = i % width;
        let second = b[i];
        let third = if c.is_empty() {
            (x == 15) as u8 + (y == 15) as u8
        } else {
            c[i]
        };
        out[16 * x + y] = a[i] as u64 | (second as u64) << 16 | (third as u64) << 32;
        i += 1;
    }
    out
}

// Repeat the first book in unused lanes. A strict comparison always
// keeps its original index, even when all three costs are equal.
static ONE: [u64; 256] = packed(2, T1, T1, T1);
static TWO: [u64; 256] = packed(3, T2, T3, T2);
static THREE: [u64; 256] = packed(4, T5, T6, T5);
static FIVE: [u64; 256] = packed(6, T7, T8, T9);
static SEVEN: [u64; 256] = packed(8, T10, T11, T12);
// T14 is book 16 with a one-bit escape for 15.
static FIFTEEN: [u64; 256] = packed(16, T13, T14, T15);
static ESCAPE: [u64; 256] = packed(16, T16, T24, &[]);

// A granule contains at most 288 pairs, so a 12-bit lane holds
// any of books 1–6. Book 14 is book 16 plus one bit per escape.
// Pair sums for the two largest families therefore fit in a word
// with four 13-bit lengths and a 10-bit count of escaped values.
static LOW: [u64; 256] = {
    let mut row = [0; 256];
    let mut i = 0;
    while i < 256 {
        row[i] = (ONE[i] & 65535)
            | ((TWO[i] & 65535) << 12)
            | (((TWO[i] >> 16) & 65535) << 24)
            | ((THREE[i] & 65535) << 36)
            | (((THREE[i] >> 16) & 65535) << 48);
        i += 1;
    }
    row
};
static HIGH: [u64; 256] = {
    let mut row = [0; 256];
    let mut i = 0;
    while i < 256 {
        row[i] = (ESCAPE[i] & 65535)
            | (((ESCAPE[i] >> 16) & 65535) << 13)
            | ((ESCAPE[i] >> 32) << 26)
            | ((FIFTEEN[i] & 65535) << 36)
            | ((FIFTEEN[i] >> 32) << 49);
        i += 1;
    }
    row
};

impl Choice {
    fn or(self, table: usize, bits: usize) -> Self {
        if bits < self.bits {
            Self { bits, table }
        } else {
            self
        }
    }
}

fn select(x: &[u16]) -> Choice {
    let max = x.iter().copied().max().unwrap_or(0);
    select_max(x, max)
}

// Each family uses the same lookup table throughout its magnitude range.
// Escape lengths depend on the exact maximum and are added after summing.
const ZERO: [u64; 256] = [0; 256];
const BOOKS: [&[u64; 256]; 8] = [&ZERO, &ONE, &TWO, &THREE, &FIVE, &SEVEN, &FIFTEEN, &ESCAPE];

#[inline]
pub(super) fn family(max: u16) -> usize {
    const INDEX: [u8; 17] = [0, 1, 2, 3, 4, 4, 5, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7];
    INDEX[usize::from(max.min(16))] as usize
}

#[inline]
fn pair_sum(x: &[u16], class: usize) -> u64 {
    let mut sum = 0;
    if class == 7 {
        for &[a, b] in x.as_chunks::<2>().0 {
            sum += ESCAPE[usize::from((a.min(15) << 4) | b.min(15))];
        }
    } else {
        let book = BOOKS[class];
        for &[a, b] in x.as_chunks::<2>().0 {
            sum += book[usize::from(((a << 4) | b) as u8)];
        }
    }
    sum
}

// Pick the first sufficient escape width in each of the two book
// families. Size the lookup for u16::BITS + 1 possible bit widths.
// Valid MPEG escape extensions use at most 13 bits.
const ESCAPE_IDS: [[usize; 4]; 17] = {
    let mut ids = [[0; 4]; 17];
    let (mut i, mut j) = (0, 8);
    let mut need = 1;
    while need <= 13 {
        while LINBITS[i] < need {
            i += 1;
        }
        while LINBITS[j] < need {
            j += 1;
        }
        ids[need] = [16 + i, 16 + j, LINBITS[i], LINBITS[j]];
        need += 1;
    }
    ids
};

#[inline(always)]
fn choose(sum: u64, class: usize, max: u16) -> Choice {
    let need = if class == 7 {
        16 - (max - 15).leading_zeros() as usize
    } else {
        0
    };
    choose_width(sum, class, need)
}

#[inline(always)]
fn choose_width(sum: u64, class: usize, need: usize) -> Choice {
    let a = sum as u16 as usize;
    let b = (sum >> 16) as u16 as usize;
    let c = (sum >> 32) as usize;
    if class == 7 {
        let [i, j, la, lb] = ESCAPE_IDS[need];
        return Choice {
            bits: a + c * la,
            table: i,
        }
        .or(j, b + c * lb);
    }
    const IDS: [[usize; 3]; 7] = [
        [0, 0, 0],
        [1, 1, 1],
        [2, 3, 2],
        [5, 6, 5],
        [7, 8, 9],
        [10, 11, 12],
        [13, 16, 15],
    ];
    let [first, second, third] = IDS[class];
    Choice {
        bits: a,
        table: first,
    }
    .or(second, b)
    .or(third, c)
}

fn select_max(x: &[u16], max: u16) -> Choice {
    if max == 0 {
        return Choice::default();
    }
    let class = family(max);
    choose(pair_sum(x, class), class, max)
}

fn pairs(x: &[u16]) -> usize {
    select(x).bits
}

fn count1(x: &[u16]) -> Choice {
    let (quads, tail) = x.as_chunks::<4>();
    const QUAD_COSTS: [u32; 16] = {
        let mut both = [0; 16];
        let mut i = 0;
        while i < 16 {
            both[i] = T32[i] as u32 | ((T33[i] as u32) << 16);
            i += 1;
        }
        both
    };
    let mut bits = 0;
    for &[w, x, y, z] in quads {
        let p = (w << 3) | (x << 2) | (y << 1) | z;
        bits += QUAD_COSTS[usize::from(p & 15)];
    }
    let mut a = bits as u16 as usize;
    let mut b = (bits >> 16) as usize;
    if let &[x, y] = tail {
        // The isolated band proxy charges half a padded count1 group.
        let p = usize::from(x * 8 + y * 4);
        a += usize::from(T32[p]).div_ceil(2);
        b += usize::from(T33[p]).div_ceil(2);
    }
    Choice {
        bits: a.min(b),
        table: usize::from(b < a),
    }
}

// Four small magnitudes fit in one byte. For binary bands the lanes
// compare book 1 with the two count1 books. For maximum 2 they compare
// books 2 and 3. The last two lines of an odd number of pairs are
// charged half a padded count1 group, rounded up.
const fn small_costs(binary: bool, half: bool) -> [u64; 256] {
    let mut out = [0; 256];
    let mut i = 0;
    while i < 256 {
        let (a, b, c, d) = (i >> 6, i >> 4 & 3, i >> 2 & 3, i & 3);
        if binary {
            if (a | b | c | d) <= 1 {
                let pattern = 8 * a + 4 * b + 2 * c + d;
                let pairs = T1[2 * a + b] + if half { 0 } else { T1[2 * c + d] };
                let div = if half { 2 } else { 1 };
                out[i] = pairs as u64
                    | (T32[pattern].div_ceil(div) as u64) << 16
                    | (T33[pattern].div_ceil(div) as u64) << 32
                    | (pattern.count_ones() as u64) << 48;
            }
        } else {
            out[i] = TWO[16 * a + b] + if half { 0 } else { TWO[16 * c + d] };
        }
        i += 1;
    }
    out
}

static BINARY: [u64; 256] = small_costs(true, false);
static BINARY_HALF: [u64; 256] = small_costs(true, true);
static TERNARY: [u64; 256] = small_costs(false, false);
static TERNARY_HALF: [u64; 256] = small_costs(false, true);

pub(super) struct SmallCosts {
    book: &'static [u64; 256],
    sum: u64,
    nonzero_sum: u64,
    last: u8,
}

impl SmallCosts {
    #[inline]
    pub fn new(max: u16) -> Self {
        Self {
            book: if max == 2 { &TERNARY } else { &BINARY },
            sum: 0,
            nonzero_sum: 0,
            last: 0,
        }
    }

    #[inline]
    pub fn add(&mut self, index: u8, trim: bool) {
        self.sum += self.book[index as usize];
        if trim && index != 0 {
            self.last = index;
            self.nonzero_sum = self.sum;
        }
    }

    #[inline]
    // With binary magnitudes the fourth lane also counts reconstructed
    // ones. A half group has at most two nonzero bit fields.
    pub fn count(&self, tail: Option<u8>) -> usize {
        (self.sum >> 48) as usize + tail.unwrap_or(0).count_ones() as usize
    }
    #[inline]
    pub fn bits(self, max: u16, trim: bool, tail: Option<u8>) -> u16 {
        if max == 0 {
            return 0;
        }
        let mut sum = self.sum;
        if max == 2 {
            if let Some(i) = tail {
                sum += TERNARY_HALF[i as usize];
            }
        } else if trim && tail.unwrap_or(0) == 0 {
            sum = self.nonzero_sum;
            if tail.is_some() {
                // Trimming removes four lines at a time from the end. If
                // the last nonzero quad ends in a zero pair, its first
                // pair becomes the new half group.
                let i = self.last as usize;
                if i & 15 == 0 {
                    sum = sum - BINARY[i] + BINARY_HALF[i];
                } else {
                    sum += BINARY_HALF[0];
                }
            }
        } else if let Some(i) = tail {
            sum += BINARY_HALF[i as usize];
        }
        (sum as u16).min((sum >> 16) as u16).min((sum >> 32) as u16)
    }
}

// The band maximum is known before quantization, so each pair can
// contribute to all eligible books as soon as its indices are available.
pub(super) struct PairCosts<const ESCAPE_BOOK: bool> {
    book: &'static [u64; 256],
    sum: u64,
    max: u16,
}

impl<const ESCAPE_BOOK: bool> PairCosts<ESCAPE_BOOK> {
    #[inline]
    pub fn new(max: u16) -> Self {
        debug_assert_eq!(ESCAPE_BOOK, max > 15);
        Self {
            book: if ESCAPE_BOOK {
                &ESCAPE
            } else {
                BOOKS[family(max)]
            },
            sum: 0,
            max,
        }
    }

    #[inline]
    pub fn add(&mut self, a: u32, b: u32) {
        let index = if ESCAPE_BOOK {
            (a.min(15) << 4) | b.min(15)
        } else {
            (a << 4) | b
        };
        self.sum += self.book[index as u8 as usize];
    }

    #[inline]
    pub fn bits(self) -> u16 {
        if ESCAPE_BOOK {
            choose(self.sum, 7, self.max).bits as u16
        } else {
            // Unused lanes repeat the first book. Only the cost is needed.
            (self.sum as u16)
                .min((self.sum >> 16) as u16)
                .min((self.sum >> 32) as u16)
        }
    }
}

#[cfg(test)]
pub(super) fn band(mut x: &[u16], max: u16, trim: bool) -> usize {
    debug_assert_eq!(max, x.iter().copied().max().unwrap_or(0));
    if max != 1 {
        return select_max(x, max).bits;
    }
    if trim {
        while let Some(rest) = x.strip_suffix(&[0; 4]) {
            x = rest;
        }
    }
    select_max(x, max).bits.min(count1(x).bits)
}

// Default two split positions, in scalefactor bands, before region search.
const DIV: [(usize, usize); 23] = [
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 0),
    (0, 1),
    (1, 1),
    (1, 1),
    (1, 2),
    (2, 2),
    (2, 3),
    (2, 3),
    (3, 4),
    (3, 4),
    (3, 4),
    (4, 5),
    (4, 5),
    (4, 6),
    (5, 6),
    (5, 6),
    (5, 7),
    (6, 7),
    (6, 7),
];

// Two granules of at most two channels. Kept private to the
// native pipeline because a public QuantizedFrame can be edited.
pub(crate) type Layouts = [Layout; 4];

/// Region endpoints are line indices. Only big_values is stored as a
/// pair count on the wire. The count1 endpoint is implicit in the bit length.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Layout {
    pub bits: usize,
    pub ends: [usize; 3],
    pub tables: [usize; 3],
    pub regions: [usize; 2],
    region_bits: [usize; 3],
    pub count1_end: usize,
    pub count1_table: usize,
}

#[derive(Clone, Copy, Default)]
struct Suffix {
    last: Choice,
    tail: Choice,
    big: usize,
    end: usize,
}

impl Suffix {
    fn bits(self) -> usize {
        self.last.bits + self.tail.bits
    }

    fn layout(
        self,
        first: Choice,
        second: Choice,
        splits: [usize; 2],
        regions: [usize; 2],
    ) -> Layout {
        Layout {
            bits: first.bits + second.bits + self.bits(),
            ends: [splits[0], splits[1], self.big],
            tables: [first.table, second.table, self.last.table],
            region_bits: [first.bits, second.bits, self.last.bits],
            regions,
            count1_end: self.end,
            count1_table: self.tail.table,
        }
    }
}

// A region uses the largest rule of any band it covers. Order rules
// by family and then by the required escape width. The low three bits
// select the family within each prefix row. All higher bits are zero for ordinary books.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
struct RegionRule(u64);

impl RegionRule {
    #[inline]
    fn new(max: u16) -> Self {
        if max <= 15 {
            return Self(family(max) as u64);
        }
        let need = 16 - (max - 15).leading_zeros() as usize;
        let [_, _, la, lb] = ESCAPE_IDS[need];
        // Removing the family bits leaves two 16-bit linbits
        // multipliers followed by a sentinel containing the width.
        let extra = la as u64 | (lb as u64) << 16 | (16384 + need as u64) << 32;
        Self((extra << 3) | 7)
    }

    #[inline]
    fn family(self) -> usize {
        (self.0 & 7) as usize
    }

    #[inline(always)]
    fn minimum(self, sum: u64) -> usize {
        // Escape entries carry the number of escaped coefficients in lane
        // three. A single multiply adds both extension costs. At least
        // one escape is present, so the sentinel pushes the third lane
        // above any legal two-book cost (288 pairs of at most 45 bits).
        // Keep all high bits of that lane when comparing the sums.
        let v = sum + (sum >> 32) * (self.0 >> 3);
        (v as u16 as usize)
            .min((v >> 16) as u16 as usize)
            .min((v >> 32) as usize)
    }

    #[inline]
    fn choose(self, sum: u64) -> Choice {
        let need = ((self.0 >> 35) & 15) as usize;
        choose_width(sum, self.family(), need)
    }
}

// Accumulate every family in one pass over the spectrum.
static REGION_BOOKS: [[u64; 4]; 256] = {
    let mut row = [[0; 4]; 256];
    let mut i = 0;
    while i < 256 {
        row[i] = [LOW[i], FIVE[i], SEVEN[i], HIGH[i]];
        i += 1;
    }
    row
};

struct RegionCosts {
    rules: [RegionRule; 22],
    sums: [[u64; 8]; 23],
}

impl RegionCosts {
    fn new(x: &[u16], bands: &[usize]) -> Self {
        let mut rules = [RegionRule::default(); 22];
        let mut sums = [[0; 8]; 23];
        let mut total = [0; 4];
        for (i, edge) in bands.windows(2).enumerate() {
            let band = &x[edge[0]..edge[1].min(x.len())];
            let mut max = 0;
            let (quads, tail) = band.as_chunks::<4>();
            let book = |a: u16, b: u16| REGION_BOOKS[((a.min(15) << 4) | b.min(15)) as usize];
            for &[a, b, c, d] in quads {
                max = max.max(a.max(b).max(c.max(d)));
                let x = book(a, b);
                let y = book(c, d);
                for j in 0..4 {
                    total[j] += x[j] + y[j];
                }
            }
            if let &[a, b] = tail {
                max = max.max(a.max(b));
                let x = book(a, b);
                for j in 0..4 {
                    total[j] += x[j];
                }
            }
            rules[i] = RegionRule::new(max);
            // At band boundaries unpack the running totals once.
            // Out-of-domain pairs cancel in prefix subtraction, since
            // only regions whose maximum fits the family are queried.
            let sum = total[0];
            let a = sum & 4095;
            let b = (sum >> 12) & 4095;
            let c = (sum >> 24) & 4095;
            let d = (sum >> 36) & 4095;
            let e = sum >> 48;
            sums[i + 1][1] = a * 0x0001_0001_0001;
            sums[i + 1][2] = b | c << 16 | b << 32;
            sums[i + 1][3] = d | e << 16 | d << 32;
            sums[i + 1][4] = total[1];
            sums[i + 1][5] = total[2];
            let sum = total[3];
            let a = sum & 8191;
            let b = (sum >> 13) & 8191;
            let ext = (sum >> 26) & 1023;
            let c = (sum >> 36) & 8191;
            let d = sum >> 49;
            sums[i + 1][6] = c | ((a + ext) << 16) | d << 32;
            sums[i + 1][7] = a | b << 16 | ext << 32;
        }
        Self { rules, sums }
    }

    #[inline(always)]
    fn sum(&self, start: usize, end: usize, class: usize) -> u64 {
        // No borrow between packed lanes: each is a nondecreasing sum.
        self.sums[end][class] - self.sums[start][class]
    }

    #[inline(always)]
    fn bits(&self, start: usize, end: usize, rule: RegionRule) -> usize {
        rule.minimum(self.sum(start, end, rule.family()))
    }

    #[inline]
    fn region(&self, start: usize, end: usize, rule: RegionRule) -> Choice {
        rule.choose(self.sum(start, end, rule.family()))
    }
}

/// Search the regions once using the same tie order for the estimator
/// and writer. The caller has checked that all values fit the escape tables.
pub(crate) fn layout(x: &[u16; 576], block: Block, bands: &[usize]) -> Layout {
    let Some(block_idx) = x
        .as_chunks::<16>()
        .0
        .iter()
        .rposition(|chunk| chunk != &[0; 16])
    else {
        return Layout::default();
    };
    let mut end = 16 * (block_idx + 1);
    while x[end - 2] | x[end - 1] == 0 {
        end -= 2;
    }
    let (tail, quads) = x[..end].as_rchunks::<4>();
    let big = tail.len()
        + quads
            .iter()
            .rposition(|&[a, b, c, d]| a | b | c | d > 1)
            .map_or(0, |i| 4 * (i + 1));
    let mut best = layout_at(x, block, bands, big, end);
    if block != Block::Long || end - big < 24 {
        return best;
    }
    // A region using table zero can skip a silent gap for free. Try
    // ending big_values just before sparse high-frequency pairs.
    let mut start = None;
    let mut tried = 0;
    for pair in bands[bands.partition_point(|&b| b < big)..].windows(2) {
        let lo = pair[0];
        if lo >= end {
            break;
        }
        let band = &x[lo..pair[1]];
        let (chunks, rest) = band.as_chunks::<8>();
        if chunks.iter().all(|q| *q == [0; 8]) && rest.iter().all(|&q| q == 0) {
            start.get_or_insert(lo);
        } else if let Some(first) = start.take() {
            let split = (lo + band.iter().position(|&q| q != 0).unwrap()) & !1;
            let aligned = end + ((end - split) & 2);
            if split - first >= 16 && aligned <= x.len() {
                let other = layout_at(x, block, bands, split, aligned);
                if other.bits < best.bits {
                    best = other;
                }
                tried += 1;
                if tried == 3 {
                    break;
                }
            }
        }
    }
    best
}

fn layout_at(x: &[u16; 576], block: Block, bands: &[usize], big: usize, end: usize) -> Layout {
    let normal = Suffix {
        big,
        end,
        tail: count1(&x[big..end]),
        ..Suffix::default()
    };
    if big == 0 {
        return Layout {
            bits: normal.tail.bits,
            count1_end: end,
            count1_table: normal.tail.table,
            ..Layout::default()
        };
    }
    // Move one additional pair into the quad region with two zero lines.
    let alternate =
        (end < 576 && x[end - 2] | x[end - 1] != 0 && x[big - 2..big].iter().all(|&q| q <= 1))
            .then(|| Suffix {
                big: big - 2,
                end: end + 2,
                tail: count1(&x[big - 2..end + 2]),
                ..Suffix::default()
            });
    if block != Block::Long {
        let switched = |s: Suffix| {
            let split = s.big.min(36);
            s.layout(
                select(&x[..split]),
                select(&x[split..s.big]),
                [split, s.big],
                [0, 0],
            )
        };
        let mut best = switched(normal);
        if let Some(alt) = alternate {
            let mut other = switched(alt);
            if other.bits < best.bits {
                // LAME retains the original table in unused switched regions.
                if alt.big == 0 {
                    other.tables[0] = best.tables[0];
                }
                if alt.big <= 36 {
                    other.tables[1] = best.tables[1];
                }
                best = other;
            }
        }
        return best;
    }
    // Initial split from LAME's bv_scf, reducing counts to stay in big_values.
    let n = bands.partition_point(|&v| v < big);
    let (a, b) = DIV[n];
    let full = n - usize::from(bands[n] != big);
    let i = if full >= 1 { (a + 1).min(full) } else { a + 1 };
    let j = if full > i {
        (i + b + 1).min(full)
    } else {
        i + b + 1
    };
    let first = bands[i].min(big);
    let second = bands[j].min(big);
    if n <= 2 {
        return normal.layout(
            select(&x[..first]),
            select(&x[first..second]),
            [first, second],
            [i - 1, j - i - 1],
        );
    }
    let costs = RegionCosts::new(&x[..big], &bands[..=n]);
    let mut best = normal.tail.bits;
    let mut tail_bits = [0; 23];
    let mut shifted = [false; 23];
    let mut max = RegionRule::default();
    for k in (2..n).rev() {
        max = max.max(costs.rules[k]);
        let class = max.family();
        let sum = costs.sum(k, n, class);
        let mut bits = max.minimum(sum) + normal.tail.bits;
        // Ties retain the initial split with the unshifted tail.
        if k == j {
            best = bits;
        }
        if let Some(alt) = alternate
            && bands[k] < alt.big
        {
            // Moving one binary pair into count1 leaves the maximum
            // unchanged after a non-binary pair or inside a zero run.
            let removed = BOOKS[class][usize::from(x[big - 2] * 16 + x[big - 1])];
            let other = max.minimum(sum - removed) + alt.tail.bits;
            if other < bits {
                shifted[k] = true;
                bits = other;
            }
        }
        tail_bits[k] = bits;
    }
    let first_max = costs.rules[..i].iter().copied().max().unwrap();
    let second_max = costs.rules[i..j].iter().copied().max().unwrap();
    best += costs.bits(0, i, first_max) + costs.bits(i, j, second_max);
    let mut winner = (i, j, first_max, second_max, false);
    // A longer region can switch to a cheaper family. Moving a pair into
    // count1 can also change the final region cost non-monotonically.
    // Check every legal split in FLAME's tie order (at most 16 x 8).
    // Bound the entire search once. The middle region spans one to
    // eight bands and must leave at least one band for the suffix.
    assert!(n <= costs.rules.len());
    let mut prefix_max = RegionRule::default();
    for i in 1..(n - 1).min(17) {
        prefix_max = prefix_max.max(costs.rules[i - 1]);
        let prefix = costs.bits(0, i, prefix_max);
        let end = (i + 9).min(n);
        let mut middle_max = RegionRule::default();
        for j in i + 1..end {
            middle_max = middle_max.max(costs.rules[j - 1]);
            let middle = costs.bits(i, j, middle_max);
            let bits = prefix + middle + tail_bits[j];
            if bits < best {
                best = bits;
                winner = (i, j, prefix_max, middle_max, shifted[j]);
            }
        }
    }
    // Only now resolve the winning table numbers, using strict
    // comparisons in the original order within each family.
    let (a, b, am, bm, alt) = winner;
    let mut suffix = if alt { alternate.unwrap() } else { normal };
    if b < n {
        let max = costs.rules[b..n].iter().copied().max().unwrap();
        let class = max.family();
        let mut sum = costs.sum(b, n, class);
        if alt {
            sum -= BOOKS[class][usize::from(x[big - 2] * 16 + x[big - 1])];
        }
        suffix.last = max.choose(sum);
    }
    let result = suffix.layout(
        costs.region(0, a, am),
        costs.region(a, b, bm),
        [bands[a].min(big), bands[b].min(big)],
        [a - 1, b - a - 1],
    );
    debug_assert_eq!(result.bits, best);
    result
}

impl Layout {
    /// Screen a binary edit in the count1 tail with fixed big_values.
    /// A shifted quad alignment still requires the full region search.
    pub(super) fn tail_bits(&self, x: &[u16; 576], changed_end: usize) -> Option<usize> {
        let big = self.ends[2];
        if big != 0 && x[big - 2] | x[big - 1] <= 1 {
            return None;
        }
        let mut end = changed_end.max(self.count1_end);
        while end > big && x[end - 2] | x[end - 1] == 0 {
            end -= 2;
        }
        ((end - big).is_multiple_of(4))
            .then(|| self.region_bits.iter().sum::<usize>() + count1(&x[big..end]).bits)
    }

    /// One complete long band was edited inside big_values. Its original
    /// region boundaries stay fixed during screening, so only that region
    /// needs a new table choice. The count1 portion is unchanged.
    pub(super) fn fixed_bits(&self, x: &[u16; 576], band: std::ops::Range<usize>) -> usize {
        let i = self.ends.partition_point(|&end| end < band.end);
        let start = if i == 0 { 0 } else { self.ends[i - 1] };
        debug_assert!(start <= band.start && band.end <= self.ends[2]);
        self.bits - self.region_bits[i] + pairs(&x[start..self.ends[i]])
    }
}

#[cfg(test)]
mod tests;
