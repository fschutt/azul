//! The math face draws what it lists, the keys hold only what Garamond or the face draws, and the
//! looks name the face: under flora no key makes the layout wait for the system's fonts.

use super::*;
use crate::keypad::{memory_keys, programmer_keys, scientific_keys, standard_keys, KeyDef};

/// The characters of a TrueType face's cmap (format 4, the Windows Unicode BMP table), without 0.
fn characters_of(face: &[u8]) -> Vec<u32> {
    let u16_at = |at: usize| u32::from(u16::from_be_bytes([face[at], face[at + 1]]));
    let u32_at = |at: usize| u32::from_be_bytes([face[at], face[at + 1], face[at + 2], face[at + 3]]);
    let tables = u16_at(4) as usize;
    let cmap = (0..tables)
        .map(|i| 12 + i * 16)
        .find(|&entry| &face[entry..entry + 4] == b"cmap")
        .map(|entry| u32_at(entry + 8) as usize)
        .expect("a cmap table");
    let subtables = u16_at(cmap + 2) as usize;
    let windows_bmp = (0..subtables)
        .map(|i| cmap + 4 + i * 8)
        .find(|&entry| u16_at(entry) == 3 && u16_at(entry + 2) == 1)
        .map(|entry| cmap + u32_at(entry + 4) as usize)
        .expect("a (3, 1) cmap subtable");
    assert_eq!(u16_at(windows_bmp), 4, "format 4");
    let segments = u16_at(windows_bmp + 6) as usize / 2;
    let ends = windows_bmp + 14;
    let starts = ends + segments * 2 + 2;
    let mut out = Vec::new();
    for i in 0..segments {
        let (end, start) = (u16_at(ends + i * 2), u16_at(starts + i * 2));
        out.extend((start..=end).filter(|&c| c != 0 && c != 0xFFFF));
    }
    out.sort_unstable();
    out
}

#[test]
fn the_face_draws_exactly_the_characters_it_lists() {
    let mut listed: Vec<u32> = CHARACTERS.iter().map(|&c| u32::from(c)).collect();
    listed.sort_unstable();
    assert_eq!(characters_of(FACE), listed);
    assert_eq!(FACE.get(..4), Some(&[0, 1, 0, 0][..]), "a TrueType (glyf) face");
}

/// What EB Garamond's bundled slice draws of the characters the keys use (measured with fc-query
/// of the bundled face; the engine's own test pins its ranges).
static GARAMOND_DRAWS: [char; 6] =
    ['\u{00B2}', '\u{00B3}', '\u{00B9}', '\u{00D7}', '\u{00F7}', '\u{2212}'];

fn all_keys() -> Vec<KeyDef> {
    let mut keys = Vec::new();
    for programmer in [false, true] {
        keys.extend(standard_keys(programmer));
    }
    keys.extend(memory_keys());
    keys.extend(programmer_keys());
    for second in [false, true] {
        keys.extend(scientific_keys(second));
    }
    keys
}

#[test]
fn every_character_of_a_key_is_drawn_by_garamond_or_by_the_face() {
    let mut seen = Vec::new();
    for key in all_keys() {
        for c in key.label.chars().filter(|c| !c.is_ascii()) {
            assert!(
                GARAMOND_DRAWS.contains(&c) || CHARACTERS.contains(&c),
                "key {:?}: U+{:04X} is drawn by no bundled face, and the layout waits for the system's fonts",
                key.id,
                u32::from(c)
            );
            seen.push(c);
        }
    }
    // The keys do use the face's characters (the radical sign, the cube root, pi, the erase key).
    for c in ['\u{221A}', '\u{221B}', '\u{03C0}', '\u{232B}', '\u{207B}', '\u{2082}'] {
        assert!(seen.contains(&c), "U+{:04X} is on no key any more: drop it from the face", u32::from(c));
    }
}

#[test]
fn the_looks_name_the_face_after_garamond_in_every_stack() {
    const LOOK: &str = include_str!("look.rs");
    let bare = ["EB Garamond, Georgia", "EB Garamond, Cambria"];
    for stack in bare {
        assert!(!LOOK.contains(stack), "a stack names Garamond and then the system's serifs: {stack:?}");
    }
    assert!(LOOK.contains(&format!("EB Garamond, {FAMILY}, Georgia, Times New Roman, serif")));
}
