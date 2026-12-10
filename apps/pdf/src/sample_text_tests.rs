//! The text of the sample document: the program of a small festival, whole and in plain words.

use crate::jobs::SAMPLE_PARTS;

#[test]
fn the_sample_has_six_parts_of_four_paragraphs_each() {
    assert_eq!(SAMPLE_PARTS.len(), 6);
    for (heading, paragraphs) in &SAMPLE_PARTS {
        assert!(!heading.trim().is_empty(), "a part without a heading");
        assert_eq!(paragraphs.len(), 4, "{heading}");
        for paragraph in paragraphs {
            assert!(paragraph.ends_with('.'), "a paragraph that does not end: {paragraph}");
            assert!(paragraph.split_whitespace().count() >= 8, "a paragraph too short to read: {paragraph}");
        }
    }
}

#[test]
fn the_sample_is_no_filler_and_names_no_real_person() {
    for (heading, paragraphs) in &SAMPLE_PARTS {
        for text in std::iter::once(heading).chain(paragraphs.iter()) {
            let lower = text.to_lowercase();
            assert!(!lower.contains("lorem") && !lower.contains("ipsum"), "{text}");
            assert!(!lower.contains("needle") && !lower.contains("paragraph"), "test filler: {text}");
            assert!(!text.contains('@') && !text.contains("http"), "an address in the sample: {text}");
        }
    }
}

#[test]
fn the_parts_are_all_different() {
    let mut headings: Vec<&str> = SAMPLE_PARTS.iter().map(|(heading, _)| *heading).collect();
    headings.sort_unstable();
    headings.dedup();
    assert_eq!(headings.len(), SAMPLE_PARTS.len());
}
