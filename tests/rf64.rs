// SPDX-License-Identifier: LGPL-2.0-or-later
use granule_mp3::{Channels, wav};
use std::io::{Cursor, ErrorKind};

fn header(bytes: u64, table: &[u64]) -> Vec<u8> {
    let mut h = b"RF64\xff\xff\xff\xffWAVEds64".to_vec();
    h.extend((28 + 12 * table.len() as u32).to_le_bytes());
    h.extend(0u64.to_le_bytes());
    h.extend(bytes.to_le_bytes());
    h.extend((bytes / 4).to_le_bytes());
    h.extend((table.len() as u32).to_le_bytes());
    for size in table {
        h.extend(b"JUNK");
        h.extend(size.to_le_bytes());
    }
    for &size in table {
        h.extend(b"JUNK\xff\xff\xff\xff");
        h.resize(h.len() + (size + size % 2) as usize, 0);
    }
    h.extend(b"fmt ");
    h.extend(16u32.to_le_bytes());
    h.extend(1u16.to_le_bytes());
    h.extend(2u16.to_le_bytes());
    h.extend(48000u32.to_le_bytes());
    h.extend(192000u32.to_le_bytes());
    h.extend(4u16.to_le_bytes());
    h.extend(16u16.to_le_bytes());
    h.extend(b"data\xff\xff\xff\xff");
    let size = h.len() as u64 - 8 + bytes;
    h[20..28].copy_from_slice(&size.to_le_bytes());
    h
}

#[test]
fn lengths_and_sample_counts_survive_the_32_bit_boundary() {
    for size in [4, 1 << 32, (1 << 34) + 4] {
        let mut input = header(size, &[3, 8]);
        input.extend([0, 64, 0, 192]);
        let mut cursor = Cursor::new(&input);
        assert_eq!(
            wav::header(&mut cursor).unwrap(),
            (48000, Channels::Stereo, wav::Format::S16, size)
        );
        assert_eq!(cursor.position(), input.len() as u64 - 4);
        let mut reader = wav::Reader::new(input.as_slice()).unwrap();
        assert_eq!(reader.samples_per_channel(), size / 4);
        let mut samples = [0.; 2];
        assert_eq!(reader.read_samples(&mut samples).unwrap(), 2);
        assert_eq!(samples, [0.5, -0.5]);
        if size == 4 {
            assert_eq!(reader.read_samples(&mut samples).unwrap(), 0);
        } else {
            assert_eq!(
                reader.read_samples(&mut samples).unwrap_err().kind(),
                ErrorKind::UnexpectedEof
            );
        }
    }
}

#[test]
fn malformed_ds64_and_truncated_headers_fail_without_wrapping() {
    let h = header(8, &[]);
    for end in 0..h.len() {
        assert!(wav::header(&mut &h[..end]).is_err());
    }
    for (offset, value) in [
        (4, 0u32.to_le_bytes().as_slice()),
        (12, b"JUNK"),
        (16, &27u32.to_le_bytes()),
        (16, &u32::MAX.to_le_bytes()),
        (20, &7u64.to_le_bytes()),
        (20, &79u64.to_le_bytes()),
        (28, &0u64.to_le_bytes()),
        (28, &7u64.to_le_bytes()),
        (28, &u64::MAX.to_le_bytes()),
        (36, &1u64.to_le_bytes()),
        (44, &u32::MAX.to_le_bytes()),
        (48, b"ds64"),
        (52, &u32::MAX.to_le_bytes()),
        (76, &4u32.to_le_bytes()),
    ] {
        let mut bad = h.clone();
        bad[offset..offset + value.len()].copy_from_slice(value);
        assert!(wav::header(&mut bad.as_slice()).is_err(), "offset {offset}");
    }
    let mut bad = header(8, &[4]);
    bad[52..60].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(wav::header(&mut bad.as_slice()).is_err());
    let mut unknown_count = h;
    unknown_count[36..44].fill(0);
    assert_eq!(wav::header(&mut unknown_count.as_slice()).unwrap().3, 8);
}
