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

/// A cache with the multi-axis fixture of the variable-font tests (`wght`, `wdth`, `slnt`, `ital`
/// and `opsz` 8 to 144, default 14), registered the way a system scan registers a file, and the
/// family of its face.
fn cache_with_variable_face() -> (FcFontCache, String) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fonts/azul-mock-variable.ttf");
    let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let (pattern, _) = rust_fontconfig::FcParseFontBytes(&file, "face")
        .and_then(|faces| faces.into_iter().next())
        .expect("the file parses");
    let family = pattern.family.clone().expect("the face names its family");
    let cache = FcFontCache::default();
    cache.insert_fast_pattern(
        pattern,
        rust_fontconfig::FcFontPath { path: path.to_string_lossy().into_owned(), font_index: 0, bytes_hash: 0 },
    );
    (cache, family)
}

/// The face the chain a miss resolves for text of `size` px in `family` draws first.
fn face_of_a_miss(cache: &FcFontCache, family: &str, size: f32, settings: &crate::settings::TextSettings) -> FontId {
    let key = FontChainKey {
        font_families: vec![family.to_string()],
        request: FontRequest::default().at_font_size(size),
    };
    let chain = resolve_chain_on_miss(&key, cache, settings);
    chain
        .css_fallbacks
        .iter()
        .find_map(|group| group.fonts.first())
        .map(|face| face.id)
        .expect("the family matched a face")
}

/// A chain resolved at the miss of the pre-pass draws what a hit would: on a screen the sizes of
/// one step share one instance, and without the switch each size has its own.
#[test]
fn a_chain_resolved_on_a_miss_follows_the_steps_of_the_screen_it_is_for() {
    let (cache, family) = cache_with_variable_face();
    let screen = crate::settings::TextSettings { quantize_optical_size: true, ..Default::default() };
    let exact = crate::settings::TextSettings::default();

    let at_17 = face_of_a_miss(&cache, &family, 17.0, &screen);
    assert_eq!(face_of_a_miss(&cache, &family, 18.0, &screen), at_17, "18 px is the step 17");
    let at_20 = face_of_a_miss(&cache, &family, 20.0, &screen);
    assert_ne!(at_17, at_20, "17 and 20 are two steps");
    assert_eq!(face_of_a_miss(&cache, &family, 19.0, &screen), at_20, "19 px is the step 20");
    assert_eq!(face_of_a_miss(&cache, &family, 22.0, &screen), at_20, "22 px is halfway: the smaller step");

    // Without the switch every size is its own instance: the exact one, the one the PDF is set in.
    let exact_17 = face_of_a_miss(&cache, &family, 17.0, &exact);
    let exact_18 = face_of_a_miss(&cache, &family, 18.0, &exact);
    assert_eq!(exact_17, at_17, "a size that is a step is the same instance either way");
    assert_ne!(exact_18, at_17, "18 px is its own instance when nothing is quantized");
    assert_ne!(face_of_a_miss(&cache, &family, 19.0, &exact), exact_18);
}
