//! Calmet UI has no precomposed accented letters. It draws them as a letter and a combining mark,
//! which the shaper puts together (GSUB `ccmp`, GPOS `mark` and `mkmk`). This pins what the
//! translations of the site rely on: every letter of the six languages is a glyph of its own or a
//! base and a mark that are both in the font, and the font keeps the tables that position them.
//! `scripts/l10n_fonts.py` runs the real shaper over the same letters (HarfBuzz, on a runner).

use std::path::Path;

/// A letter, its base and its combining mark: the decomposition of the letters the site needs.
static DECOMPOSED: &[(char, char, u32)] = &[
    ('ä', 'a', 0x0308), ('ö', 'o', 0x0308), ('ü', 'u', 0x0308), ('Ä', 'A', 0x0308), ('Ö', 'O', 0x0308),
    ('Ü', 'U', 0x0308), ('é', 'e', 0x0301), ('è', 'e', 0x0300), ('ê', 'e', 0x0302), ('ë', 'e', 0x0308),
    ('à', 'a', 0x0300), ('â', 'a', 0x0302), ('ç', 'c', 0x0327), ('î', 'i', 0x0302), ('ï', 'i', 0x0308),
    ('ô', 'o', 0x0302), ('û', 'u', 0x0302), ('ù', 'u', 0x0300), ('ÿ', 'y', 0x0308), ('É', 'E', 0x0301),
    ('È', 'E', 0x0300), ('Ê', 'E', 0x0302), ('Ë', 'E', 0x0308), ('À', 'A', 0x0300), ('Â', 'A', 0x0302),
    ('Ç', 'C', 0x0327), ('Î', 'I', 0x0302), ('Ï', 'I', 0x0308), ('Ô', 'O', 0x0302), ('Û', 'U', 0x0302),
    ('Ù', 'U', 0x0300), ('Ÿ', 'Y', 0x0308), ('á', 'a', 0x0301), ('í', 'i', 0x0301), ('ó', 'o', 0x0301),
    ('ú', 'u', 0x0301), ('ñ', 'n', 0x0303), ('Á', 'A', 0x0301), ('Í', 'I', 0x0301), ('Ó', 'O', 0x0301),
    ('Ú', 'U', 0x0301), ('Ñ', 'N', 0x0303), ('ã', 'a', 0x0303), ('õ', 'o', 0x0303), ('Ã', 'A', 0x0303),
    ('Õ', 'O', 0x0303), ('ì', 'i', 0x0300), ('ò', 'o', 0x0300), ('Ì', 'I', 0x0300), ('Ò', 'O', 0x0300),
    ('ą', 'a', 0x0328), ('ć', 'c', 0x0301), ('ę', 'e', 0x0328), ('ń', 'n', 0x0301), ('ś', 's', 0x0301),
    ('ź', 'z', 0x0301), ('ż', 'z', 0x0307), ('Ą', 'A', 0x0328), ('Ć', 'C', 0x0301), ('Ę', 'E', 0x0328),
    ('Ń', 'N', 0x0301), ('Ś', 'S', 0x0301), ('Ź', 'Z', 0x0301), ('Ż', 'Z', 0x0307),
];

/// Letters and signs with no decomposition: each is a glyph of its own.
static OWN: &str = "ßœæŒÆ¿¡łŁ«»„“”‘’‚–—…·•©€\u{a0}\u{202f}";

fn u16_at(b: &[u8], at: usize) -> usize {
    u16::from_be_bytes([b[at], b[at + 1]]) as usize
}

fn u32_at(b: &[u8], at: usize) -> usize {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]) as usize
}

/// The offset of a table of the font file.
fn table(font: &[u8], tag: &[u8; 4]) -> Option<usize> {
    (0..u16_at(font, 4)).map(|i| 12 + 16 * i).find(|&r| &font[r..r + 4] == tag).map(|r| u32_at(font, r + 8))
}

/// Does the cmap map this code point to a glyph other than `.notdef`? The format 4 and 12 sub-tables.
fn in_cmap(font: &[u8], code: u32) -> bool {
    let cmap = table(font, b"cmap").expect("the font has a cmap");
    for i in 0..u16_at(font, cmap + 2) {
        let record = cmap + 4 + 8 * i;
        let (platform, encoding) = (u16_at(font, record), u16_at(font, record + 2));
        if !matches!((platform, encoding), (3, 1) | (3, 10) | (0, _)) {
            continue;
        }
        let sub = cmap + u32_at(font, record + 4);
        match u16_at(font, sub) {
            4 => {
                let segments = u16_at(font, sub + 6) / 2;
                let (ends, starts) = (sub + 14, sub + 16 + 2 * segments);
                let (deltas, ranges) = (starts + 2 * segments, starts + 4 * segments);
                for s in 0..segments {
                    let (end, start) = (u16_at(font, ends + 2 * s) as u32, u16_at(font, starts + 2 * s) as u32);
                    if code < start || code > end {
                        continue;
                    }
                    let range = u16_at(font, ranges + 2 * s);
                    let glyph = if range == 0 {
                        (code as usize + u16_at(font, deltas + 2 * s)) & 0xffff
                    } else {
                        u16_at(font, ranges + 2 * s + range + 2 * (code - start) as usize)
                    };
                    if glyph != 0 {
                        return true;
                    }
                }
            }
            12 => {
                for g in 0..u32_at(font, sub + 12) {
                    let at = sub + 16 + 12 * g;
                    let (start, end) = (u32_at(font, at) as u32, u32_at(font, at + 4) as u32);
                    if code >= start && code <= end && u32_at(font, at + 8) + (code - start) as usize != 0 {
                        return true;
                    }
                }
            }
            _ => {}
        }
    }
    false
}

fn fonts() -> Vec<(&'static str, Vec<u8>)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    ["CalmetUI-Regular.ttf", "CalmetUI-Italic.ttf"]
        .into_iter()
        .map(|name| (name, std::fs::read(root.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))))
        .collect()
}

#[test]
fn every_letter_of_the_six_languages_is_a_glyph_or_a_base_and_a_mark() {
    for (name, font) in fonts() {
        let mut missing = Vec::new();
        for &(letter, base, mark) in DECOMPOSED {
            if !in_cmap(&font, letter as u32) && !(in_cmap(&font, base as u32) && in_cmap(&font, mark)) {
                missing.push(letter);
            }
        }
        for letter in OWN.chars() {
            if !in_cmap(&font, letter as u32) {
                missing.push(letter);
            }
        }
        assert!(missing.is_empty(), "{name}: no glyph for {missing:?}; the shaper would take the next font of the stack");
    }
}

#[test]
fn the_font_keeps_the_tables_that_put_a_mark_on_its_letter() {
    for (name, font) in fonts() {
        for tag in [b"GSUB", b"GPOS", b"GDEF"] {
            assert!(table(&font, tag).is_some(), "{name}: no {} table; a mark would sit beside its letter", String::from_utf8_lossy(tag));
        }
    }
}

#[test]
fn the_licence_text_of_the_accents_travels_with_the_font() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for path in ["fonts/CalmetUI-SourceSerif4-OFL.txt", "../libs/fonts-calmet/fonts/CalmetUI-SourceSerif4-OFL.txt"] {
        let text = std::fs::read_to_string(root.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
        assert!(text.contains("SIL OPEN FONT LICENSE Version 1.1") && text.contains("Source Serif 4"), "{path}");
    }
    let note = std::fs::read_to_string(root.join("../libs/fonts-calmet/fonts/LICENSE.txt")).unwrap();
    let note = note.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(note.contains("SIL Open Font License") && note.contains("Source Serif 4"), "LICENSE.txt names the licence of the accents");
}
