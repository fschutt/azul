//! The number of a font: the painter and the stores of finished letters ask by it alone, so a font
//! that a letter or a page brings must not have the number of the app's own font.

use std::sync::Arc;

use rust_fontconfig::FontBytes;

use super::parsed::ParsedFont;
use crate::text3::mock_fonts::MOCK_MONO_TTF;

/// The app's font with one byte of its letter shapes changed: the same length, the same first and
/// last 4 KiB.
fn copied_with_another_shape() -> Vec<u8> {
    let mut font = MOCK_MONO_TTF.to_vec();
    let middle = font.len() / 2;
    assert!(middle > 4096 && middle + 4096 < font.len(), "in neither end");
    font[middle] ^= 1;
    font
}

fn held_in_memory(bytes: &[u8]) -> u64 {
    let bytes = Arc::new(FontBytes::Owned(Arc::from(bytes.to_vec())));
    ParsedFont::from_bytes_shared(bytes, 0, &mut Vec::new()).expect("the font parses").hash
}

#[test]
fn a_letters_font_with_other_shapes_in_the_middle_has_a_number_of_its_own() {
    let theirs = copied_with_another_shape();
    assert_ne!(held_in_memory(MOCK_MONO_TTF), held_in_memory(&theirs));
    let read = |bytes: &[u8]| ParsedFont::from_bytes(bytes, 0, &mut Vec::new()).expect("the font parses").hash;
    assert_ne!(read(MOCK_MONO_TTF), read(&theirs));
}

#[test]
fn the_same_font_has_the_same_number_however_it_was_read() {
    let read = ParsedFont::from_bytes(MOCK_MONO_TTF, 0, &mut Vec::new()).expect("the font parses").hash;
    assert_eq!(read, held_in_memory(MOCK_MONO_TTF));
}
