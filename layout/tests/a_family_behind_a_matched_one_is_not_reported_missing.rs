//! A font family that is missing behind one that matched is not a warning.
//!
//! Flora's text hand is `'EB Garamond', Georgia, 'Times New Roman', serif`. On a phone EB Garamond is
//! bundled, and Georgia and Times New Roman are not installed: the QA of the Android emulator logged
//! `UNRESOLVED font-family "Georgia"` and `"Times New Roman"`, and the lines said the text renders in a
//! FALLBACK font, which it does not: it is set in EB Garamond. A later family of a stack draws only the
//! characters the earlier ones lack, so the author never meets its absence.
//!
//! The warning stays where it helps: a family that no family before it in its stack matched (the
//! `Arial` of `Arial, sans-serif` with no Arial installed). And it names the stack that asked, so the
//! author sees which rule to look at.

use azul_core::diagnostics;

use crate::variable_fonts::{cache_with_file, page, resolve, static_face_path};

/// Resolves a page set in `stack` (the text of a `font-family` value) against a cache that holds the
/// one face `face` and nothing else, and returns what the resolver recorded.
fn resolve_stack(stack: &str) -> (azul_layout::solver3::getters::ResolvedFontChains, Vec<String>) {
    let (cache, family, _id, _bytes) = cache_with_file(&static_face_path());
    let stack = stack.replace("FACE", &format!("'{family}'"));
    let styled = page(&family, "", &format!("font-family: {stack};"), "W");
    diagnostics::clear();
    let resolved = resolve(&styled, &cache);
    (resolved, diagnostics::recorded())
}

#[test]
fn a_family_behind_a_matched_one_is_recorded_but_not_reported() {
    let _lock = diagnostics::test_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (resolved, said) = resolve_stack("FACE, Georgia, 'Times New Roman', serif");
    for family in ["Georgia", "Times New Roman"] {
        assert!(
            resolved.unresolved_families.contains(family),
            "{family} is still recorded as not matched: {:?}",
            resolved.unresolved_families
        );
        assert!(
            resolved.spare_families.contains(family),
            "{family} only came after a family that matched: {:?}",
            resolved.spare_families
        );
        assert!(
            !said.iter().any(|line| line.contains(family)),
            "{family} is no warning when the text is set in the family before it: {said:?}"
        );
    }
}

#[test]
fn a_family_no_family_before_it_matched_is_reported_with_its_stack() {
    let _lock = diagnostics::test_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (resolved, said) = resolve_stack("'Missing First Family', 'Missing Second Family', serif");
    for family in ["Missing First Family", "Missing Second Family"] {
        assert!(
            resolved.unresolved_stacks.contains_key(family),
            "{family} comes with the stack that asked: {:?}",
            resolved.unresolved_stacks
        );
        assert!(
            said.iter().any(|line| line.contains("UNRESOLVED font-family")
                && line.contains(family)
                && line.contains("font-family: 'Missing First Family', 'Missing Second Family'")),
            "{family} is reported with the whole stack: {said:?}"
        );
    }
}

#[test]
fn a_first_family_that_is_missing_is_reported_although_a_later_one_matches() {
    let _lock = diagnostics::test_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (resolved, said) = resolve_stack("'Missing Leading Family', FACE, serif");
    assert!(
        resolved.unresolved_stacks.contains_key("Missing Leading Family"),
        "the family the author wanted first has the stack it was asked in: {:?}",
        resolved.unresolved_stacks
    );
    assert!(
        said.iter().any(|line| line.contains("Missing Leading Family")),
        "the family the author wanted first is reported: {said:?}"
    );
}
