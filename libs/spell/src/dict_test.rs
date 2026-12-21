use super::*;
use crate::testkit::{english, expect, german, tiny, within, DE_AFF, DE_DIC};
use std::time::Duration;

#[test]
fn a_suffix_strips_adds_and_has_a_condition() {
    let d = english();
    expect(
        &d,
        &["tries", "days", "foxes", "try", "tried", "trying", "houses", "liking", "quickly"],
        &["trys", "daies", "foxs", "tryed", "likeing", "houseing", "cates", "quicklys"],
    );
}

#[test]
fn a_prefix_strips_adds_and_has_a_condition() {
    let d = tiny("PFX I Y 2\nPFX I 0 im [mp]\nPFX I 0 in [^mp]\nPFX D Y 1\nPFX D ab de ab\n", "2\npure/I\nact/I\nabcd/D\n");
    expect(&d, &["impure", "inact", "decd"], &["inpure", "imact", "deabcd"]);
}

#[test]
fn both_sides_together_only_when_both_say_so() {
    let dic = "1\ndo/US\n";
    let aff = |p: &str, s: &str| format!("PFX U {p} 1\nPFX U 0 un .\nSFX S {s} 1\nSFX S 0 es .\n");
    expect(&tiny(&aff("Y", "Y"), dic), &["undo", "does", "undoes"], &[]);
    expect(&tiny(&aff("N", "Y"), dic), &["undo", "does"], &["undoes"]);
    expect(&tiny(&aff("Y", "N"), dic), &["undo", "does"], &["undoes"]);
}

#[test]
fn an_affix_needs_its_flag_on_the_word() {
    let d = tiny("PFX U Y 1\nPFX U 0 un .\nSFX S Y 1\nSFX S 0 s .\n", "3\ndo/U\ncat/S\ndog\n");
    expect(&d, &["undo", "cats"], &["uncat", "dos", "dogs", "undos", "undog"]);
}

#[test]
fn a_suffix_can_stand_behind_a_suffix_but_no_third() {
    let aff = "SFX A Y 1\nSFX A 0 a/B .\nSFX B Y 1\nSFX B 0 b/C .\nSFX C Y 1\nSFX C 0 c .\nPFX P Y 1\nPFX P 0 p .\n";
    let d = tiny(aff, "1\nx/AP\n");
    expect(&d, &["xa", "xab", "pxab"], &["xb", "xabc", "xc", "xba"]);
}

#[test]
fn a_prefix_and_a_suffix_can_allow_each_other() {
    let aff = "SFX S Y 1\nSFX S 0 s/P .\nPFX P Y 1\nPFX P 0 p .\nPFX Q Y 1\nPFX Q 0 q/T .\nSFX T Y 1\nSFX T 0 t .\n";
    let d = tiny(aff, "2\nx/S\ny/Q\n");
    expect(&d, &["xs", "pxs", "qy", "qyt"], &["px", "yt"]);
}

#[test]
fn a_root_can_need_an_affix() {
    let aff = "NEEDAFFIX N\nSFX S Y 1\nSFX S 0 s .\nSFX T Y 1\nSFX T 0 t/NS .\n";
    let d = tiny(aff, "1\nfoo/NST\n");
    expect(&d, &["foos", "foots"], &["foo", "foot"]);
}

#[test]
fn a_circumfix_has_both_halves() {
    let d = german();
    expect(&d, &["spielen", "spielt", "gespielt", "gesucht", "gesagt"], &["gespielen", "gespielte", "gegespielt"]);
    let d = tiny("CIRCUMFIX X\nPFX A Y 2\nPFX A 0 leg/X .\nPFX A 0 el .\nSFX B Y 2\nSFX B 0 obb/A .\nSFX B 0 ebb/AX .\n", "1\nnagy/B\n");
    expect(&d, &["nagyobb", "elnagyobb", "legnagyebb"], &["legnagyobb", "elnagyebb", "nagyebb"]);
}

#[test]
fn a_word_that_keeps_its_case() {
    let d = tiny("KEEPCASE K\n", "3\nmm/K\nfoo\nBar/K\n");
    expect(&d, &["mm", "foo", "Foo", "FOO", "Bar"], &["Mm", "MM", "BAR", "bar"]);
}

#[test]
fn a_forbidden_word_is_wrong_however_it_could_be_made() {
    let aff = "FORBIDDENWORD F\nCOMPOUNDFLAG C\nSFX S Y 1\nSFX S 0 s .\n";
    let d = tiny(aff, "3\nfoo/CS\nbar/CS\nfoobar/FS\n");
    expect(&d, &["foo", "bars", "barfoo"], &["foobar", "foobars", "Foobar"]);
    // the first entry of a word decides
    let d = tiny("FORBIDDENWORD F\nSFX S Y 1\nSFX S 0 s .\n", "2\nfoo/S\nfoo/F\n");
    expect(&d, &["foo", "foos"], &[]);
}

#[test]
fn an_affix_may_take_the_whole_word_when_the_file_allows_it() {
    let aff = "SFX S Y 1\nSFX S foo bar foo\n";
    expect(&tiny(aff, "1\nfoo/S\n"), &["foo"], &["bar"]);
    expect(&tiny(&format!("FULLSTRIP\n{aff}"), "1\nfoo/S\n"), &["foo", "bar"], &[]);
}

#[test]
fn flags_in_every_way_they_are_written() {
    let long = "FLAG long\nSFX Aa Y 1\nSFX Aa 0 s/Bb .\nSFX Bb Y 1\nSFX Bb 0 t .\n";
    expect(&tiny(long, "2\nfoo/AaCc\nbar/Bb\n"), &["foos", "foost", "bart"], &["foot", "bars"]);
    let number = "FLAG num\nSFX 101 Y 1\nSFX 101 0 s/7 .\nSFX 7 Y 1\nSFX 7 0 t .\n";
    expect(&tiny(number, "2\nfoo/101,9\nbar/7\n"), &["foos", "foost", "bart"], &["foot", "bars"]);
    let wide = "FLAG UTF-8\nSFX é Y 1\nSFX é 0 s .\n";
    expect(&tiny(wide, "2\nfoo/é\nbar\n"), &["foos"], &["bars"]);
    let aliases = "AF 2\nAF ST\nAF T\nSFX S Y 1\nSFX S 0 s/2 .\nSFX T Y 1\nSFX T 0 t .\n";
    expect(&tiny(aliases, "2\nfoo/1\nbar/2\n"), &["foos", "foot", "foost", "bart"], &["bars"]);
}

#[test]
fn latin_1_and_utf_8_files_give_the_same_answers() {
    let to_latin = |bytes: &[u8]| -> Vec<u8> {
        std::str::from_utf8(bytes)
            .expect("UTF-8")
            .replace("SET UTF-8", "SET ISO8859-1")
            .chars()
            .map(|c| u8::try_from(u32::from(c)).expect("a letter of Latin-1"))
            .collect()
    };
    let (aff, dic) = (to_latin(DE_AFF), to_latin(DE_DIC));
    let latin = Dictionary::build(&Source { lang: "de_DE", version: "test", aff: &aff, dic: &dic }).expect("a dictionary").0;
    expect(&latin, &["Haustürschlüssel", "Straßenbahn", "Öltank", "schön"], &["Haustur", "schon", "Strassenbahn"]);
}

#[test]
fn capital_letters_at_the_start_and_everywhere() {
    let d = english();
    expect(
        &d,
        &["hello", "Hello", "HELLO", "iPhone", "iPhones", "IPHONE", "IPHONES", "McDonald", "MCDONALD", "I", "NATO", "pH", "NATO's", "NATO'S"],
        &["hEllo", "HEllo", "Iphone", "iphone", "Mcdonald", "mcdonald", "nato", "PH", "Ph"],
    );
    let d = german();
    expect(&d, &["Haus", "HAUS", "aber", "Aber", "ABER", "GMBH", "Äpfel", "ÄPFEL"], &["haus", "HAus", "äpfel", "Gmbh"]);
    // a name behind an apostrophe
    expect(&tiny("", "2\nO'Connor\nfoo\n"), &["O'Connor", "O'CONNOR"], &["o'connor"]);
}

#[test]
fn a_sharp_s_in_capitals() {
    let d = german();
    // Maß keeps its case, but not in capitals with SS
    expect(
        &d,
        &["Straße", "STRASSE", "STRAßE", "STRAẞE", "GROSS", "Groß", "Maß", "MASS", "WEISS"],
        &["Strasse", "strasse", "straße", "MAßE", "MAß", "Mass"],
    );
    // without the CHECKSHARPS line nothing is guessed
    expect(&tiny("", "1\nstraße\n"), &["straße"], &["STRASSE"]);
}

#[test]
fn apostrophes_hyphens_and_letters_nobody_sees() {
    let d = english();
    expect(&d, &["don't", "don’t", "Don’t", "cat's", "cat’s", "ca\u{ad}t"], &["dont", "cat''s"]);
    expect(&d, &["over-friendly", "cat-and-dog", "un\u{ad}known"], &["over-frendly", "xx-friendly", "cat--dogg"]);
    let d = german();
    // u and two dots
    expect(&d, &["Haustu\u{308}r", "US-Wirtschaft", "Arbeits-Computer", "Computer\u{2011}Arbeit"], &["US-wirtschaft", "Haustu\u{308}re"]);
}

#[test]
fn tables_for_what_is_typed_and_what_is_shown() {
    let d = tiny("ICONV 2\nICONV a x\nICONV aa y\nOCONV 1\nOCONV x a\n", "2\nx\ny\n");
    // the longest line wins
    expect(&d, &["a", "aa", "y"], &["aaa"]);
    assert_eq!(d.spoken("xy"), "ay");
}

#[test]
fn a_word_with_slash_and_morphology_is_read() {
    let d = tiny("SFX S Y 1\nSFX S 0 s .\n", "4\nkm\\/h\nfoo/S po:noun\nbar\tst:bar\nnew york\n");
    expect(&d, &["km/h", "foos", "bar", "new york"], &["km", "po:noun"]);
}

#[test]
fn a_million_affixes_with_the_same_letters_cost_a_word_little() {
    // hostile: 60,000 rules that all add an s, for flags no word has
    let mut aff = String::from("FLAG num\n");
    for i in 0..60_000 {
        aff.push_str(&format!("SFX {i} Y 1\nSFX {i} 0 s .\n"));
    }
    let d = within(Duration::from_secs(20), || tiny(&aff, "1\nfoo\n"));
    let verdict = within(Duration::from_secs(5), || d.check("foos"));
    assert_eq!(verdict, Verdict::Unsure);
    assert_eq!(d.check("foo"), Verdict::Right);
}

#[test]
fn affixes_that_name_each_other_come_to_an_end() {
    let aff = "SFX A Y 1\nSFX A 0 a/AB .\nSFX B Y 1\nSFX B 0 0/AB .\nPFX P Y 1\nPFX P 0 0/PAB .\n";
    let d = tiny(aff, "1\nx/ABP\n");
    let long = format!("x{}", "a".repeat(99));
    let verdict = within(Duration::from_secs(5), || d.check(&long));
    assert_ne!(verdict, Verdict::Right);
    expect(&d, &["xa", "xaa"], &["xaaa"]);
}

#[test]
fn words_that_are_no_words_do_no_harm() {
    let d = german();
    for word in ["", "-", "--", "'", "’", "\u{ad}", "\u{0}", "ß", "ẞ", "🙂", "a\u{308}\u{308}", "-Haus-", "İ"] {
        let _ = d.check(word);
        let _ = d.check_joined(word, true, true);
    }
}

#[test]
fn break_lines_that_repeat_cost_a_word_little() {
    let aff = format!("BREAK 200\n{}{}", "BREAK a\n".repeat(100), "BREAK b\n".repeat(100));
    let dic: String = std::iter::once("50\n".to_string()).chain((1..=50).map(|n| format!("{}\n", "a".repeat(n)))).collect();
    let d = tiny(&aff, &dic);
    let word = format!("{}{}c", "a".repeat(50), "b".repeat(49));
    assert_ne!(within(Duration::from_secs(2), || d.check(&word)), Verdict::Right);
    // different lines, so that nothing is left out as equal
    let lines: String = (1..=100).map(|n| format!("BREAK {}\nBREAK {}\n", "a".repeat(n), "b".repeat(n))).collect();
    let d = tiny(&format!("BREAK 200\n{lines}"), &dic);
    assert_ne!(within(Duration::from_secs(2), || d.check(&word)), Verdict::Right);
}

#[test]
fn the_inner_suffix_is_the_affix_the_outer_one_needs() {
    let d = tiny("NEEDAFFIX N\nSFX A Y 1\nSFX A 0 a/B .\nSFX B Y 1\nSFX B 0 b/N .\n", "1\nfoo/A\n");
    expect(&d, &["fooa", "fooab"], &["foob"]);
}
