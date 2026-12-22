use super::{corrected_format, correct, is_masked, segments, syndromes, Version};
use crate::{field::{Gf, Gf256}, version_db::VERSION_DATA_BASE};

/// Numbers written one after the other, each as wide as it says, filled up to a byte with zeros.
fn stream(parts: &[(usize, usize)]) -> Vec<u8> {
    let bits: Vec<u8> = parts.iter().flat_map(|(value, wide)| (0..*wide).rev().map(move |i| (value >> i & 1) as u8)).collect();
    bits.chunks(8).map(|c| c.iter().enumerate().fold(0, |byte, (i, bit)| byte | bit << (7 - i))).collect()
}

fn says(parts: &[(usize, usize)]) -> Option<String> {
    segments(Version(1), &stream(parts)).map(|b| String::from_utf8(b).expect("text"))
}

#[test]
fn each_kind_of_segment_is_read() {
    assert_eq!(says(&[(1, 4), (8, 10), (12, 10), (345, 10), (67, 7), (0, 4)]).as_deref(), Some("01234567"));
    assert_eq!(says(&[(1, 4), (1, 10), (9, 4), (0, 4)]).as_deref(), Some("9"));
    assert_eq!(says(&[(2, 4), (5, 9), (10 * 45 + 12, 11), (41 * 45 + 4, 11), (2, 6), (0, 4)]).as_deref(), Some("AC-42"), "the standard's own example");
    assert_eq!(says(&[(4, 4), (2, 8), (0xC3, 8), (0xBC, 8), (0, 4)]).as_deref(), Some("ü"));
    assert_eq!(says(&[(7, 4), (26, 8), (4, 4), (1, 8), (65, 8), (0, 4)]).as_deref(), Some("A"), "a character set before it");
    assert_eq!(says(&[(4, 4), (1, 8), (65, 8), (2, 4), (1, 9), (11, 6), (0, 4)]).as_deref(), Some("AB"));
}

#[test]
fn a_segment_that_is_cut_short_or_unknown_is_no_text() {
    for parts in [&[(4, 4), (200, 8), (65, 8)][..], &[(1, 4), (900, 10)], &[(2, 4), (500, 9)], &[(7, 4), (0xC0, 8)], &[(8, 4), (1, 8), (0, 13)], &[(3, 4), (0, 8)], &[(4, 4), (3, 4)]] {
        assert_eq!(segments(Version(1), &stream(parts)), None, "{parts:?}");
    }
    assert_eq!(segments(Version(1), &[]), Some(Vec::new()));
}

#[test]
fn the_format_is_corrected_up_to_three_wrong_modules() {
    // Annex C of the standard: level M, mask 5, before its mask 0x5412
    let word = 0b100_0000_1100_1110_u16 ^ 0x5412;
    assert_eq!(corrected_format(word).map(|w| w >> 10), Some(0b00_101));
    for (a, b, c) in [(0, 0, 0), (1, 1, 14), (0, 7, 14), (3, 4, 5)] {
        let mut wrong = word;
        for bit in [a, b, c] {
            wrong ^= 1 << bit;
        }
        assert_eq!(corrected_format(wrong), Some(word), "bits {a}, {b}, {c}");
    }
}

/// The error correction bytes of `data`: what is left of it divided by the product of (x - 2^i).
fn with_parity(data: &[u8], parity: usize) -> Vec<u8> {
    let mut by = vec![Gf256::ONE];
    for i in 0..parity {
        let root = Gf256::GENERATOR.pow(i);
        let mut next = vec![Gf256::ZERO; by.len() + 1];
        for (j, c) in by.iter().enumerate() {
            next[j] = next[j] + *c;
            next[j + 1] = next[j + 1] + *c * root;
        }
        by = next;
    }
    let mut rest: Vec<Gf256> = data.iter().map(|b| Gf(*b)).chain(vec![Gf256::ZERO; parity]).collect();
    for i in 0..data.len() {
        let factor = rest[i];
        for (j, c) in by.iter().enumerate() {
            rest[i + j] = rest[i + j] + *c * factor;
        }
    }
    data.iter().copied().chain(rest[data.len()..].iter().map(|g| g.0)).collect()
}

#[test]
fn a_block_is_corrected_up_to_half_its_parity_and_no_further() {
    for (length, parity) in [(16, 10), (44, 26), (68, 18), (122, 30)] {
        let data: Vec<u8> = (0..length).map(|i| (i * 37 + 11) as u8).collect();
        let whole = with_parity(&data, parity);
        assert!(syndromes(&whole, parity).is_none(), "the test's own encoder");
        let mut block = whole.clone();
        for i in 0..parity / 2 {
            block[i * 5 % (length + parity)] ^= 0x5A ^ i as u8;
        }
        assert_eq!(correct(&mut block, parity), Some(()));
        assert_eq!(block, whole);
        let mut lost: Vec<u8> = whole.iter().map(|b| b ^ 0xFF).collect();
        assert_eq!(correct(&mut lost, parity), None);
    }
}

#[test]
fn the_masks_are_the_standards() {
    let row = |mask: u16, y: usize| (0..12).map(|x| if is_masked(mask, y, x) { '#' } else { '.' }).collect::<String>();
    for (mask, first, second) in [
        (0, "#.#.#.#.#.#.", ".#.#.#.#.#.#"),
        (1, "############", "............"),
        (2, "#..#..#..#..", "#..#..#..#.."),
        (3, "#..#..#..#..", "..#..#..#..#"),
        (4, "###...###...", "###...###..."),
        (5, "############", "#.....#....."),
        (6, "############", "###...###..."),
        (7, "#.#.#.#.#.#.", "...###...###"),
    ] {
        assert_eq!((row(mask, 0).as_str(), row(mask, 1).as_str()), (first, second), "mask {mask}");
    }
}

#[test]
fn the_blocks_of_every_version_fill_its_bytes() {
    for number in 1..VERSION_DATA_BASE.len() {
        let info = Version(number).info();
        for short in &info.ecc {
            let rest = info.data_bytes - short.bs * short.ns;
            assert_eq!(rest % (short.bs + 1), 0, "version {number}");
            assert!(short.bs > short.dw && short.bs - short.dw < 64);
        }
        let size = Version(number).modules();
        let free = (0..size * size).filter(|i| !super::is_reserved(Version(number), i / size, i % size)).count();
        assert_eq!(free / 8, info.data_bytes, "version {number}");
    }
}
