//! Tests of the font chains (`font_chains.rs`): the faces the lookup for the characters a chain cannot draw hands back, by the
//! ranges of coverage they carry.

use super::*;

/// The family of the face the tests register.
const FAMILY: &str = "Azul Many Ranges";

/// The code point of the first range of the face, a CJK ideograph; every second code point from here on is covered.
const FIRST: u32 = 0x4E00;

/// A cache with ONE face in memory whose cmap is `ranges` single code points: `FIRST`, `FIRST + 2`, `FIRST + 4` and so on, so
/// that every code point between two of them is a gap. The face of a machine with the Noto CJK fonts has 10 000 to 20 000 ranges.
fn cache_with_many_ranges(ranges: u32) -> (FcFontCache, FontId) {
    let id = FontId::new();
    let pattern = FcPattern {
        name: Some(FAMILY.to_string()),
        family: Some(FAMILY.to_string()),
        unicode_ranges: (0..ranges)
            .map(|i| UnicodeRange { start: FIRST + 2 * i, end: FIRST + 2 * i })
            .collect(),
        ..FcPattern::default()
    };
    let cache = FcFontCache::default();
    cache.with_memory_font_with_id(
        id,
        pattern,
        rust_fontconfig::FcFont { bytes: Arc::from(&b"not a font"[..]), font_index: 0, id: FAMILY.to_string() },
    );
    (cache, id)
}

/// The faces `faces_covering` returns for a chain of the face's family that draws nothing yet and `uncovered`.
fn faces_for(cache: &FcFontCache, uncovered: &[u32]) -> Vec<FontId> {
    let key = FontChainKey { font_families: vec![FAMILY.to_string()], request: FontRequest::default() };
    let chain = rust_fontconfig::FontFallbackChain::empty(&key.font_families);
    let uncovered: BTreeSet<char> = uncovered.iter().map(|cp| char::from_u32(*cp).expect("a scalar value")).collect();
    faces_covering(&key, &chain, uncovered, cache, &|_, _| None).into_iter().map(|face| face.id).collect()
}

/// A face is asked for a character by the ranges it carries, at both ends of the first and the last range, in the middle of a
/// long list and in every gap: the answer of a binary search over thousands of ranges is the answer of a walk over them.
#[test]
fn a_face_with_thousands_of_ranges_is_returned_for_exactly_the_characters_it_covers() {
    const RANGES: u32 = 5_000;
    let (cache, id) = cache_with_many_ranges(RANGES);
    let last = FIRST + 2 * (RANGES - 1);
    let middle = FIRST + 2 * (RANGES / 2);

    for covered in [FIRST, middle, last] {
        assert_eq!(faces_for(&cache, &[covered]), vec![id], "U+{covered:04X} is the face's");
    }
    for uncovered in [FIRST - 1, FIRST + 1, middle + 1, last - 1, last + 1, 0x41] {
        assert_eq!(faces_for(&cache, &[uncovered]), Vec::<FontId>::new(), "U+{uncovered:04X} is not");
    }
    // One covered character among gaps is enough, and the face is returned once.
    assert_eq!(faces_for(&cache, &[FIRST + 1, middle, last + 1, last]), vec![id]);
}
