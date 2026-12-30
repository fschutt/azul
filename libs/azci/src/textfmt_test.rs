use super::*;

#[test]
fn an_id_shows_its_first_twelve_characters_and_a_short_one_whole() {
    assert_eq!(id12("0123456789abcdef"), "0123456789ab");
    assert_eq!(id12("0123456789ab"), "0123456789ab");
    assert_eq!(id12("abc"), "abc");
    assert_eq!(id12(""), "");
}

#[test]
fn an_id_with_a_wide_character_at_the_cut_is_shown_whole_instead_of_split() {
    let id = format!("{}\u{e9}{}", "a".repeat(11), "b".repeat(8));
    assert_eq!(id12(&id), id);
    assert_eq!(head("\u{e9}\u{e9}", 1), "\u{e9}\u{e9}");
    assert_eq!(head("abcdef", 4), "abcd");
}

#[test]
fn a_control_character_becomes_a_space_and_the_ends_are_trimmed() {
    assert_eq!(one_line("a\tb\nc", 99), "a b c");
    assert_eq!(one_line("\n a \r\n", 99), "a");
    assert_eq!(one_line("\u{7}bell", 99), "bell");
}

#[test]
fn one_line_keeps_the_first_characters_only() {
    assert_eq!(one_line(&"x".repeat(500), 300).len(), 300);
    assert_eq!(one_line("\u{e9}\u{e9}\u{e9}", 2), "\u{e9}\u{e9}");
    assert_eq!(one_line("abc", 0), "");
}

#[test]
fn a_text_within_the_limit_is_returned_whole() {
    assert_eq!(cut("abcde", 5), "abcde");
    assert_eq!(cut("", 5), "");
}

#[test]
fn a_longer_text_is_the_limit_in_all_with_three_dots_at_the_end() {
    assert_eq!(cut("abcdefgh", 6), "abc...");
    let cut_text = cut(&"\u{e9}".repeat(100), 20);
    assert_eq!(cut_text.chars().count(), 20);
    assert!(cut_text.ends_with("..."));
    assert_eq!(cut("abcdef", 2), "ab");
    assert_eq!(cut_bytes("abcdef", 2), "ab");
}

#[test]
fn a_text_cut_by_bytes_ends_at_a_character_within_the_limit() {
    let long = "\u{e9}".repeat(3000);
    let cut = cut_bytes(&long, 2048);
    assert!(cut.len() <= 2048 && cut.ends_with("..."), "{}", cut.len());
    assert!(cut.starts_with("\u{e9}\u{e9}"));
    assert_eq!(cut_bytes("short", 2048), "short");
    assert_eq!(cut_bytes("abcdefgh", 6), "abc...");
}

#[test]
fn the_first_line_of_a_command_marks_the_rest_of_the_command() {
    assert_eq!(first_line("make all", 60), "make all");
    assert_eq!(first_line("make all\nmake test", 60), "make all ...");
    assert_eq!(first_line(&"x".repeat(70), 60), format!("{} ...", "x".repeat(60)));
    assert_eq!(first_line("", 60), "");
}

#[test]
fn a_sign_that_a_person_does_not_see_is_a_space_like_a_control_character() {
    assert_eq!(one_line("Ann\u{202e}moc.elpmaxe\u{2069} \u{7}", 60), "Ann moc.elpmaxe");
    for sign in ['\u{2028}', '\u{2029}', '\u{85}', '\u{b}', '\u{c}', '\u{200b}', '\u{feff}', '\u{2066}', '\u{a0}'] {
        assert_eq!(one_line(&format!("shop{}evil", sign.to_string().repeat(200)), 60), "shop evil", "{sign:?}");
    }
    assert!(is_no_part_of_a_line('\u{61c}') && is_no_part_of_a_line('\u{2028}') && !is_no_part_of_a_line('\u{5d0}') && !is_no_part_of_a_line(' '));
}

#[test]
fn a_line_of_a_record_keeps_the_name_of_a_folder() {
    let folder = "/home/ada/Bilder\u{a0}2026/\u{1f469}\u{200d}\u{1f4bb}";
    assert_eq!(record_line(folder), folder);
    assert_eq!(record_line("dist\nlate=1"), "dist late=1");
}

#[test]
fn a_command_that_ends_with_a_line_break_is_shown_whole() {
    assert_eq!(first_line("ls\n", 60), "ls");
    assert_eq!(first_line("ls\n\n  \n", 60), "ls");
}

#[test]
fn a_size_names_the_unit_that_fits_with_one_decimal() {
    assert_eq!(size(0), "0 B");
    assert_eq!(size(1023), "1023 B");
    assert_eq!(size(1024), "1.0 KiB");
    assert_eq!(size(900 * 1000), "878.9 KiB");
    assert_eq!(size(1 << 20), "1.0 MiB");
    assert_eq!(size(300 << 20), "300.0 MiB");
    assert_eq!(size(1_181_116_006), "1.1 GiB");
    assert_eq!(size(3 << 29), "1.5 GiB");
    assert_eq!(size(5 << 40), "5.0 TiB");
}

#[test]
fn a_size_just_under_a_unit_moves_up_to_the_next_unit() {
    assert_eq!(size((1 << 20) - 1), "1.0 MiB");
    assert_eq!(size((1 << 30) - 1), "1.0 GiB");
    assert!(size(u64::MAX).ends_with(" TiB"));
}
