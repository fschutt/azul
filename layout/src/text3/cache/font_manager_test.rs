//! Tests of the font manager (`font_manager.rs`): the registered fonts it draws with, the
//! faces it registers by itself and the memo of its chain keys. Each test builds the managers
//! and the registries it uses, so what one registers or counts is seen by no other.

use super::*;

type Manager = FontManager<azul_css::props::basic::FontRef>;

fn stack(family: &str, optical_size: u16) -> Vec<FontSelector> {
    vec![FontSelector {
        family: family.to_string(),
        request: FontRequest {
            optical_size,
            ..FontRequest::default()
        },
        ..FontSelector::default()
    }]
}

/// The fonts an app registers at startup (`AppInternal::create` sets
/// `AppConfig::bundled_fonts` in the app's registry) are in every font manager made on that
/// registry - each window's, the PDF writer's - with the coverage of their cmap, in the tier the
/// bundled faces have: they stand at their family's place in a stack, and an installed copy of
/// the same family wins. A manager of another registry does not have them.
#[test]
fn a_font_manager_built_on_the_apps_registry_has_the_apps_fonts() {
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fonts/azul-mock-prop.ttf"
    ))
    .expect("tests/fonts/azul-mock-prop.ttf");
    let registered = Arc::new(RegisteredFonts::default());
    registered.set_app_fonts(&[azul_core::resources::NamedFont::new(
        "Azul Startup Face".into(),
        bytes.into(),
    )]);
    let fonts = Manager::with_registered_fonts(FcFontCache::default(), registered)
        .expect("font manager");
    let norm = rust_fontconfig::utils::normalize_family_name("Azul Startup Face");
    let faces = fonts
        .memory_families
        .get(&norm)
        .expect("the app's family is registered");
    assert_eq!(faces.len(), 1, "one face");
    assert_eq!(faces[0].tier, MemoryFontTier::Fallback);
    assert!(
        faces[0]
            .font_match
            .unicode_ranges
            .iter()
            .any(|r| r.start <= u32::from('a') && u32::from('a') <= r.end),
        "with the coverage of its cmap: {:?}",
        faces[0].font_match.unicode_ranges
    );

    let alone = Manager::new(FcFontCache::default()).expect("font manager");
    assert!(
        !alone.memory_families.contains_key(&norm),
        "a manager of another registry has none of the app's faces"
    );
}

/// A manager has registered fonts of its own: what is registered through one is not seen by
/// another, a clone shares them, and two managers given one registry share it - the ones an app
/// shares between its windows - with the faces registered in it before and after.
#[test]
fn managers_share_registered_fonts_only_when_they_are_given_the_same_ones() {
    let bytes = &crate::text3::ui_fonts::bundled_ui_fonts()[0].bytes;
    let alone = Manager::new(FcFontCache::default()).expect("a manager");
    let other = Manager::new(FcFontCache::default()).expect("another manager");
    assert!(!Arc::ptr_eq(&alone.registered_fonts, &other.registered_fonts));
    assert!(alone.registered_fonts.register_font("Azul Manager Alone Face", bytes));
    assert_eq!(
        (alone.registered_fonts.generation(), other.registered_fonts.generation()),
        (1, 0),
        "a face registered through one manager is no registration of the other"
    );

    let clone = alone.clone_shared();
    assert!(Arc::ptr_eq(&alone.registered_fonts, &clone.registered_fonts), "a clone shares");
    assert_eq!(clone.registered_fonts.generation(), 1);

    let shared = Arc::new(RegisteredFonts::default());
    let first = Manager::with_registered_fonts(FcFontCache::default(), Arc::clone(&shared))
        .expect("a manager");
    let mut second = Manager::new(FcFontCache::default()).expect("a manager");
    second.set_registered_fonts(Arc::clone(&shared));
    assert!(first.registered_fonts.register_font("Azul Manager Shared Face", bytes));
    assert_eq!(second.registered_fonts.generation(), 1, "the registry of both is one");

    // A manager made on the registry afterwards, and one that takes it, index the face.
    let norm = rust_fontconfig::utils::normalize_family_name("Azul Manager Shared Face");
    let late = Manager::with_registered_fonts(FcFontCache::default(), Arc::clone(&shared))
        .expect("a manager");
    assert!(late.memory_families.contains_key(&norm), "made after the registration");
    let mut taker = Manager::new(FcFontCache::default()).expect("a manager");
    assert!(!taker.memory_families.contains_key(&norm));
    taker.set_registered_fonts(shared);
    assert!(taker.memory_families.contains_key(&norm), "given the registry afterwards");
}

/// The coverage a face is registered with is kept sorted and disjoint, whatever order the caller listed it in: the chains ask a
/// face's ranges with a binary search (`prune_chain_to_used_chars`, `faces_covering`), which an unsorted list would answer wrongly.
#[test]
fn the_coverage_of_a_registered_face_is_sorted_and_disjoint_however_it_was_given() {
    let bytes = &crate::text3::ui_fonts::bundled_ui_fonts()[0].bytes;
    let mut fonts = Manager::new(FcFontCache::default()).expect("a manager");
    let range = |start, end| UnicodeRange { start, end };
    // Out of order, overlapping and touching.
    let given = vec![range(0x4E00, 0x4E10), range(0x41, 0x5A), range(0x4E08, 0x4E20), range(0x5B, 0x5B), range(0x61, 0x7A)];
    fonts.register_named_font("Azul Unsorted Coverage", bytes, given);
    let norm = rust_fontconfig::utils::normalize_family_name("Azul Unsorted Coverage");
    let faces = fonts.memory_families.get(&norm).expect("the family is registered");
    assert_eq!(
        faces[0].font_match.unicode_ranges,
        vec![range(0x41, 0x5B), range(0x61, 0x7A), range(0x4E00, 0x4E20)],
        "sorted, the touching ones joined, the overlapping ones one"
    );
    for (cp, drawn) in [(0x41, true), (0x5B, true), (0x5C, false), (0x61, true), (0x7B, false), (0x4E15, true), (0x4E21, false)] {
        assert_eq!(rust_fontconfig::fallback::covers(&faces[0].font_match.unicode_ranges, cp), drawn, "U+{cp:04X}");
    }
}

/// A8-12: asking again for the stack asked last builds no chain key, a
/// change of stack builds the new one's, and the key handed out is always
/// `FontChainKey::from_selectors` of the selectors asked. The memo is the manager's own: a
/// clone asks for itself.
/// Mutation: drop the `known` check (build every time) and the count is
/// 102, not 3; compare only the families and the two sizes share a key.
#[test]
fn a_stack_asked_again_keeps_its_chain_key() {
    let fonts = Manager::new(FcFontCache::default()).expect("a manager");
    let built = |fonts: &Manager| fonts.chain_key_memo.lock().expect("the memo").built;
    let (a, b) = (stack("Azul Mock Mono", 12), stack("Azul Mock Mono", 13));
    let before = built(&fonts);
    for _ in 0..100 {
        fonts.with_chain_key(&a, |key| assert_eq!(*key, FontChainKey::from_selectors(&a)));
    }
    assert_eq!(built(&fonts) - before, 1, "one stack asked 100 times: one key");
    fonts.with_chain_key(&b, |key| assert_eq!(*key, FontChainKey::from_selectors(&b)));
    fonts.with_chain_key(&a, |key| assert_eq!(*key, FontChainKey::from_selectors(&a)));
    assert_eq!(built(&fonts) - before, 3, "each change of stack builds the new one's key");

    let clone = fonts.clone_shared();
    assert_eq!(built(&clone), 0, "a clone's memo is its own and starts empty");
    clone.with_chain_key(&a, |key| assert_eq!(*key, FontChainKey::from_selectors(&a)));
    assert_eq!(built(&clone), 1);
    assert_eq!(built(&fonts) - before, 3, "what a clone is asked is no business of the manager");
}

/// A8-14: the built-in faces' styles are declared, and the declaration is the style a parse of
/// the face gives - what the font manager registers them with in place of the parse each
/// manager would pay for every face (a window, a text image, an SVG painter).
/// Mutation: a flipped `bold` or `italic` in the bundle's table, or a mock face that is not a
/// regular upright cut, fails it.
#[test]
fn the_built_in_faces_declare_the_style_a_parse_gives() {
    for (family, bytes) in crate::text3::mock_fonts::BUILTIN_MOCK_FONTS {
        assert_eq!(
            format!("{:?}", FaceStyle::default()),
            format!("{:?}", parse_face_style(bytes, family)),
            "{family}"
        );
    }
    for face in crate::text3::ui_fonts::bundled_ui_fonts() {
        assert_eq!(
            format!("{:?}", bundled_face_style(face)),
            format!("{:?}", parse_face_style(&face.bytes, face.family)),
            "{} (bold: {}, italic: {})",
            face.family,
            face.bold,
            face.italic
        );
    }
}

/// A8-15 (rust-fontconfig 5.1): the style of a face is read from its patterns alone: the
/// patterns of a parse of the bytes are those of the parse of the face's record.
#[test]
fn the_style_of_a_face_is_read_from_its_patterns_alone() {
    for (family, bytes) in crate::text3::mock_fonts::BUILTIN_MOCK_FONTS {
        let patterns = rust_fontconfig::FcParseFontPatterns(bytes).expect("parses");
        let records = rust_fontconfig::FcParseFontBytes(bytes, family).expect("parses");
        assert_eq!(patterns.len(), records.len());
        assert_eq!(format!("{:?}", patterns[0]), format!("{:?}", records[0].0));
    }
}

/// A chain names its faces by id, and a variable face is drawn as a static instance that only the
/// cache which made it holds. After a swap to ANOTHER cache the chain names faces nothing can load
/// (the text would be shaped with a fallback's metrics): it is dropped, and resolved again at the
/// next layout. A clone of the same cache shares its state, instances included: its chains stay.
#[test]
fn a_replaced_font_cache_forgets_the_chains_that_name_faces_it_does_not_hold() {
    let file = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../doc/fonts/RedHatMono-VariableFont_wght.ttf"
    ))
    .expect("the face is checked in");
    let mut fonts = Manager::new(FcFontCache::default()).expect("font manager");
    let _ = fonts.register_named_font("Azul Swapped Variable", &file, cmap_coverage(&file));
    let selectors = vec![FontSelector {
        family: "Azul Swapped Variable".to_string(),
        request: FontRequest::default().with_weight(650.0),
        ..FontSelector::default()
    }];
    let key = FontChainKey::from_selectors(&selectors);
    let chain = resolve_chain_on_miss(&key, &fonts.fc_cache, &fonts.settings);
    let instance = chain
        .css_fallbacks
        .iter()
        .find_map(|group| group.fonts.first())
        .expect("the family matched")
        .id;
    assert!(
        fonts.fc_cache.get_metadata_by_id(&instance).is_some(),
        "premise: the chain names a face this cache holds"
    );
    assert!(
        rust_fontconfig::FcReadVariation(
            fonts.fc_cache.get_font_bytes(&instance).expect("bytes").as_slice(),
            0
        )
        .is_none(),
        "premise: that face is a static instance of the variable font"
    );
    fonts.font_chain_cache.insert(key.clone(), chain);
    fonts.last_resolved_font_stacks_sig = Some(7);

    let same = fonts.fc_cache.clone();
    fonts.replace_fc_cache(same);
    assert!(
        fonts.font_chain_cache.contains_key(&key),
        "a clone of the same cache holds the same faces: the chain stays"
    );
    assert_eq!(fonts.last_resolved_font_stacks_sig, Some(7), "and so does the signature");

    fonts.replace_fc_cache(FcFontCache::default());
    assert!(
        !fonts.font_chain_cache.contains_key(&key),
        "another cache does not hold the instance: the chain is dropped"
    );
    assert_eq!(
        fonts.last_resolved_font_stacks_sig, None,
        "and the stacks count as unresolved, so the next layout resolves them again"
    );
}

/// The copy of a manager that lays out PAGES keeps the exact optical size and holds none of the
/// chains the window resolved under the steps of its screen; the window's own manager is not
/// touched. A manager that quantizes nothing is copied as `clone_shared` copies it.
#[test]
fn the_copy_for_pages_keeps_the_exact_optical_size_and_leaves_the_window_alone() {
    let selectors = stack("Azul Page Face", 18);
    let key = FontChainKey::from_selectors(&selectors);
    let chain = rust_fontconfig::FontFallbackChain::empty(&key.font_families);

    let mut window = Manager::new(FcFontCache::default()).expect("font manager");
    window.settings.quantize_optical_size = true;
    window.font_chain_cache.insert(key.clone(), chain.clone());
    window.last_resolved_font_stacks_sig = Some(7);

    let pages = window.clone_shared_for_pages();
    assert!(!pages.settings.quantize_optical_size, "the pages are set at the exact size");
    assert!(pages.font_chain_cache.is_empty(), "the chains of the screen are instances at the steps");
    assert_eq!(pages.last_resolved_font_stacks_sig, None);
    assert!(
        window.settings.quantize_optical_size && window.font_chain_cache.contains_key(&key),
        "the window keeps its steps and its chains"
    );
    assert_eq!(window.last_resolved_font_stacks_sig, Some(7));
    // everything else of the settings is the window's
    assert_eq!(
        pages.settings,
        crate::settings::TextSettings { quantize_optical_size: false, ..window.settings }
    );

    // nothing quantized: the chains are copied, as `clone_shared` copies them
    window.settings.quantize_optical_size = false;
    let same = window.clone_shared_for_pages();
    assert!(same.font_chain_cache.contains_key(&key));
    assert_eq!(same.settings, window.settings);
}
