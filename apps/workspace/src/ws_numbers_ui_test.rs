use super::*;

#[test]
fn numbers_are_written_in_groups_of_three() {
    assert_eq!([0, 7, 999, 1_000, 1_234_567].map(number_text), ["0", "7", "999", "1\u{202f}000", "1\u{202f}234\u{202f}567"]);
    assert_eq!([size_text(0), size_text(3 << 20), size_text(3 << 29), size_text(5 << 40)], ["< 1 MB", "3.0 MB", "1.5 GB", "5.0 TB"]);
}

#[test]
fn a_line_for_each_server_has_the_name_of_the_server() {
    let _words = crate::l10n::in_english();
    let view = azworkspace_core::site_numbers::sample(30, 1_797_944_700);
    let apart = lines(&view, Number::Requests, "azworkspace-numbers-today", true);
    assert_eq!(apart.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["pages-1", "pages-2"]);
    let gaps = |points: &[(u64, Option<f64>)]| points.iter().filter(|(_, value)| value.is_none()).count();
    assert_eq!((gaps(&apart[0].1), gaps(&apart[1].1)), (1, 3));
    let together = lines(&view, Number::Requests, "azworkspace-numbers-today", false);
    assert_eq!((together.len(), gaps(&together[0].1)), (1, 1));
}
