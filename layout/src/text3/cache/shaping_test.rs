//! Tests of the shaping of a one-line prompt (`shape_placeholder_text`, the text of the engine's `placeholder` attribute): every
//! character is drawn by the face of its font stack that has it.

use azul_css::props::basic::FontRef;

use super::*;

/// A font manager with the faces of `families` loaded, the chain of their stack, and the style of a prompt set in that stack.
#[allow(clippy::type_complexity)] // a test fixture: the pieces a shaping call takes
fn prompt_in(
    families: &[&str],
    load: bool,
) -> (
    FontManager<FontRef>,
    HashMap<FontChainKey, rust_fontconfig::FontFallbackChain>,
    Arc<StyleProperties>,
) {
    let fm: FontManager<FontRef> = FontManager::new(FcFontCache::default()).expect("a font manager");
    let selectors: Vec<FontSelector> = families
        .iter()
        .map(|family| FontSelector { family: (*family).to_string(), ..FontSelector::default() })
        .collect();
    let key = FontChainKey::from_selectors(&selectors);
    let chain = resolve_chain_on_miss(&key, &fm.fc_cache, &fm.settings);
    if load {
        let mut resolved = crate::solver3::getters::ResolvedFontChains::default();
        resolved.chains.insert(FontChainKeyOrRef::Chain(key.clone()), chain.clone());
        let loader = crate::text3::default::PathLoader::new();
        let failed = fm.load_missing_for_chains(&resolved, |bytes, index| loader.load_font_shared(bytes, index));
        assert!(failed.is_empty(), "premise: the faces load: {failed:?}");
    }
    let mut chains = HashMap::new();
    chains.insert(key, chain);
    let style = Arc::new(StyleProperties {
        font_stack: FontStack::Stack(selectors),
        font_size_px: 20.0,
        ..StyleProperties::default()
    });
    (fm, chains, style)
}

/// The prompt "type / for commands" in Calmet UI drew a black box for the slash: the face has no slash and the first face of the
/// chain shaped the whole prompt. The mock face has the letters of ASCII only, so an e with an acute stands for the slash here.
#[test]
fn a_character_the_first_face_lacks_is_drawn_by_the_next_face_of_the_stack() {
    let (fm, chains, style) = prompt_in(&["Azul Mock Mono", crate::text3::ui_fonts::EB_GARAMOND], true);
    let glyphs = shape_placeholder_text("a\u{e9}", &style, &chains, &fm.fc_cache, &fm.get_loaded_fonts(), fm.settings);
    assert_eq!(glyphs.len(), 2, "one glyph for each character");
    assert_ne!(glyphs[0].glyph_id, 0, "the a is the mock face's");
    assert_ne!(glyphs[1].glyph_id, 0, "the e with an acute is a glyph of the next face, not the .notdef box of the first");
    assert_ne!(glyphs[0].font_hash, glyphs[1].font_hash, "two faces draw the two characters");
}

/// A prompt the first face has in full is drawn by that face alone.
#[test]
fn a_prompt_the_first_face_has_in_full_is_drawn_by_it() {
    let (fm, chains, style) = prompt_in(&["Azul Mock Mono", crate::text3::ui_fonts::EB_GARAMOND], true);
    let glyphs = shape_placeholder_text("abc", &style, &chains, &fm.fc_cache, &fm.get_loaded_fonts(), fm.settings);
    assert_eq!(glyphs.len(), 3);
    assert!(glyphs.iter().all(|g| g.font_hash == glyphs[0].font_hash), "one face draws the three letters");
    assert!(glyphs.iter().all(|g| g.glyph_id != 0));
}

/// No face loaded yet: no prompt (the frame paints no glyph, it does not panic and does not draw boxes).
#[test]
fn a_prompt_with_no_face_loaded_is_empty() {
    let (fm, chains, style) = prompt_in(&["Azul Mock Mono"], false);
    let glyphs = shape_placeholder_text("abc", &style, &chains, &fm.fc_cache, &fm.get_loaded_fonts(), fm.settings);
    assert!(glyphs.is_empty());
}

/// A prompt shaped in more than one face: the byte offset of each glyph counts from the start of the whole text, as it does in a run of
/// real text, not from the start of the segment its face shaped.
#[test]
fn the_glyphs_of_a_prompt_in_two_faces_know_their_place_in_the_whole_text() {
    let (fm, chains, style) = prompt_in(&["Azul Mock Mono", crate::text3::ui_fonts::EB_GARAMOND], true);
    let glyphs = shape_placeholder_text("ab\u{e9}c", &style, &chains, &fm.fc_cache, &fm.get_loaded_fonts(), fm.settings);
    assert_eq!(glyphs.len(), 4);
    assert_ne!(glyphs[1].font_hash, glyphs[2].font_hash, "premise: the e with an acute is another face's");
    let places: Vec<usize> = glyphs.iter().map(|g| g.logical_byte_index).collect();
    assert_eq!(places, vec![0, 1, 2, 4], "the c stands after the two bytes of the e with an acute");
    let clusters: Vec<u32> = glyphs.iter().map(|g| g.cluster).collect();
    assert!(clusters.windows(2).all(|w| w[0] < w[1]), "the clusters grow along the text: {clusters:?}");
}
