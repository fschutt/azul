use allsorts::binary::read::ReadScope;

use super::*;
use crate::{font::parsed::ParsedFont, text3::mock_fonts::MOCK_MONO_TTF};

/// The mock font with other drawings: `drawings` for the glyphs from `first` on, none for the rest.
fn font_with(first: u16, drawings: &[Vec<u8>]) -> ParsedFont {
    let number = |bytes: &[u8]| bytes.iter().fold(0_usize, |sum, byte| sum * 256 + usize::from(*byte));
    let long = |value: usize| u32::try_from(value).expect("a small font").to_be_bytes();
    let mut font = MOCK_MONO_TTF.to_vec();
    let glyphs = usize::from(parse(MOCK_MONO_TTF).num_glyphs());

    let (mut glyf, mut loca) = (Vec::new(), Vec::new());
    for gid in 0..glyphs {
        loca.extend(long(glyf.len()));
        if let Some(drawing) = gid.checked_sub(usize::from(first)).and_then(|at| drawings.get(at)) {
            glyf.extend(drawing);
        }
    }
    loca.extend(long(glyf.len()));

    for table in 0..number(&MOCK_MONO_TTF[4..6]) {
        let entry = 12 + 16 * table;
        let tables: &[u8] = match &MOCK_MONO_TTF[entry..entry + 4] {
            b"glyf" => &glyf,
            b"loca" => &loca,
            b"head" => {
                // the places of the glyphs are numbers of four bytes
                let head = number(&MOCK_MONO_TTF[entry + 8..entry + 12]);
                font[head + 50..head + 52].copy_from_slice(&[0, 1]);
                continue;
            }
            _ => continue,
        };
        let at = font.len();
        font.extend(tables);
        font[entry + 8..entry + 12].copy_from_slice(&long(at));
        font[entry + 12..entry + 16].copy_from_slice(&long(tables.len()));
    }
    parse(&font)
}

fn parse(font: &[u8]) -> ParsedFont {
    ParsedFont::from_bytes(font, 0, &mut Vec::new()).expect("a font")
}

/// A triangle.
fn triangle() -> Vec<u8> {
    let mut glyph = vec![0, 1, 0, 0, 0, 0, 0, 100, 0, 100];
    // the last point, no program, three points on the line, each a step to the right and up
    glyph.extend([0, 2, 0, 0, 0x37, 0x37, 0x37, 10, 80, 0, 10, 0, 80]);
    glyph
}

/// A glyph put together from `times` times the glyph `part`.
fn made_of(part: u16, times: usize) -> Vec<u8> {
    let mut glyph = vec![0xff, 0xff, 0, 0, 0, 0, 0, 100, 0, 100];
    for one in 1..=times {
        let more = if one < times { 0x20 } else { 0 };
        glyph.extend([0, 0x02 | more]);
        glyph.extend(part.to_be_bytes());
        glyph.extend([1, 1]);
    }
    glyph
}

/// Six glyphs that each name the next one a hundred times: 1,000,000,000,000 triangles.
#[test]
fn a_glyph_of_a_million_million_parts_stays_empty_and_keeps_its_width() {
    let first = parse(MOCK_MONO_TTF).lookup_glyph_index('A' as u32).expect("an A");
    let mut drawings: Vec<Vec<u8>> = (1..=6).map(|next| made_of(first + next, 100)).collect();
    drawings.push(triangle());
    drawings.push(made_of(first + 6, 2));
    drawings.push(made_of(first + 8, 3)); // a part of itself
    let font = font_with(first, &drawings);
    let lines = |glyph: u16| font.get_or_decode_glyph(first + glyph).expect("a glyph").outline.len();
    assert_eq!(lines(6), 1, "the triangle");
    assert_eq!(lines(7), 2, "an accented letter");
    assert_eq!(lines(4), 10_000, "many parts, but they can be drawn");
    assert_eq!(lines(0), 0);
    assert_eq!(font.get_or_decode_glyph(first).expect("a glyph").horz_advance, font.get_horizontal_advance(first));
    let _ = lines(8); // it ends
}

/// Every glyph is within its limit, and all of them together are 800,000 triangles from 50 KB.
#[test]
fn a_font_of_many_large_glyphs_stops_filling_the_memory() {
    let first = parse(MOCK_MONO_TTF).lookup_glyph_index('A' as u32).expect("an A");
    // a triangle, a hundred of them, and then forty times 20,000 (each of them 80,201 parts and points)
    let mut drawings = vec![triangle(), made_of(first, 100)];
    drawings.extend((0..40).map(|_| made_of(first + 1, 200)));
    let font = font_with(first, &drawings);
    let lines = |glyph: u16| font.get_or_decode_glyph(first + glyph).expect("a glyph").outline.len();
    let all: Vec<usize> = (2..42).map(lines).collect();
    let drawn = all.iter().filter(|lines| **lines == 20_000).count();
    assert!((20..30).contains(&drawn), "2,000,000 and the bytes of the font are 25 of them: {all:?}");
    assert!(all[drawn..].iter().all(|lines| *lines == 0), "nothing after that: {all:?}");
    assert_eq!(lines(2), 20_000, "what was drawn stays");
}

/// An INDEX of a `CFF ` table.
fn index(entries: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = u16::try_from(entries.len()).expect("few").to_be_bytes().to_vec();
    if entries.is_empty() {
        return bytes;
    }
    bytes.push(4);
    let mut at = 1_u32;
    bytes.extend(at.to_be_bytes());
    for entry in entries {
        at += u32::try_from(entry.len()).expect("short");
        bytes.extend(at.to_be_bytes());
    }
    bytes.extend(entries.iter().flatten());
    bytes
}

/// A `CFF ` table with these glyphs and these pieces that they can call.
fn cff(glyphs: &[Vec<u8>], pieces: &[Vec<u8>]) -> Vec<u8> {
    let top = |glyphs_at: u32| {
        let mut top = vec![29];
        top.extend(glyphs_at.to_be_bytes());
        top.push(17); // where the glyphs are
        top.extend([139, 29]);
        top.extend(glyphs_at.to_be_bytes());
        top.push(18); // the private part: 0 bytes
        top
    };
    let before = |glyphs_at: u32| {
        let mut bytes = vec![1, 0, 4, 4];
        bytes.extend(index(&[b"a".to_vec()]));
        bytes.extend(index(&[top(glyphs_at)]));
        bytes.extend(index(&[]));
        bytes.extend(index(pieces));
        bytes
    };
    let mut bytes = before(u32::try_from(before(0).len()).expect("short"));
    bytes.extend(index(glyphs));
    bytes
}

fn size_in(table: &[u8], gid: u16) -> Size {
    size_of_cff(&ReadScope::new(table).read::<CFF<'_>>().expect("a CFF table"), gid)
}

/// The number `n` in a glyph of a `CFF ` table.
fn small(n: u8) -> u8 {
    n + 139
}

/// Nine pieces that each call the next one thirty times.
#[test]
fn a_cff_glyph_of_a_million_million_lines_is_too_large() {
    // with few pieces, piece 0 is called as -107
    let call = |piece: u8| [piece + 32, 29];
    let line = vec![small(1), small(1), 5, 11];
    let mut pieces: Vec<Vec<u8>> = (1..=9).map(|next| [call(next).repeat(30), vec![11]].concat()).collect();
    pieces.push(line);
    let glyph = |piece: u8| [vec![small(0), small(0), 21], call(piece).to_vec(), vec![14]].concat();
    let table = cff(&[glyph(0), glyph(8), glyph(9)], &pieces);
    assert_eq!(size_in(&table, 0), Size::TooLarge);
    assert_eq!(size_in(&table, 1), Size::Fits, "thirty lines");
    assert_eq!(size_in(&table, 2), Size::Fits, "one line");
}

/// An accented letter names its letter and its accent by the code of a sign. This one names itself: `allsorts` followed that until the
/// stack was full, which ended the app.
#[test]
fn a_cff_letter_that_is_its_own_letter_is_too_large() {
    let accented = |letter: u8| vec![small(0), small(0), small(letter), small(letter), 14];
    // "A" is glyph 34 and "B" glyph 35 in a font without a list of its own
    let mut glyphs = vec![vec![14]; 36];
    glyphs[34] = accented(b'A');
    glyphs[1] = accented(b'B');
    let table = cff(&glyphs, &[]);
    assert_eq!(size_in(&table, 34), Size::TooLarge);
    assert_eq!(size_in(&table, 1), Size::Fits);
}
