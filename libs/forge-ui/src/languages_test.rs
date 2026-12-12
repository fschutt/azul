use super::*;

fn bytes(list: &[(&str, u64)]) -> Vec<(String, u64)> {
    list.iter().map(|(n, b)| ((*n).to_string(), *b)).collect()
}

#[test]
fn the_shares_of_the_picture() {
    let s = shares(&bytes(&[("Go", 82_000), ("Dockerfile", 11_000), ("Makefile", 7_000)]));
    let text: Vec<String> = s.iter().map(|s| format!("{} {}", s.name, percent_text(s.percent))).collect();
    assert_eq!(text, vec!["Go 82", "Dockerfile 11", "Makefile 7"]);
    assert_eq!(s[0].color, "#00a7c7");
    let sum: f32 = s.iter().map(|s| s.percent).sum();
    assert!((sum - 100.0).abs() < 0.01);
}

#[test]
fn nothing_gives_no_bar_and_tiny_shares_are_dropped() {
    assert!(shares(&[]).is_empty());
    assert!(shares(&bytes(&[("Go", 0)])).is_empty());
    let s = shares(&bytes(&[("Go", 1_000_000), ("Perl", 5)]));
    assert_eq!(s.len(), 1);
}

#[test]
fn small_shares_get_a_decimal_and_unknown_languages_a_grey() {
    assert_eq!(percent_text(0.4), "0.4");
    assert_eq!(percent_text(0.96), "1.0");
    assert_eq!(percent_text(1.0), "1");
    assert_eq!(percent_text(99.6), "100");
    assert_eq!(color_of("Brainfuck"), "#8a8780");
}
