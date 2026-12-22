use azul::{
    option::{OptionColorU, OptionString},
    vec::RichRunVec,
    widgets::{RichAlign, RichFont, RichFormats, RichRun},
};

use super::*;

const EN: &str = include_str!("../resources/en.ftl");
const DE: &str = include_str!("../resources/de.ftl");

fn run(text: &str, code: bool, link: bool) -> RichRun {
    RichRun {
        text: AzString::from(text),
        link: if link { OptionString::Some(AzString::from("https://example.org")) } else { OptionString::None },
        formats: RichFormats { bold: false, italic: false, underline: false, strike: false, code },
        font: RichFont { color: OptionColorU::None, ..RichFont::default() },
    }
}

fn block(kind: RichBlockKind, quote_depth: u8, runs: Vec<RichRun>) -> RichBlock {
    RichBlock { kind, runs: RichRunVec::from_vec(runs), align: RichAlign::Left, quote_depth }
}

#[test]
fn code_and_links_in_a_line_are_left_out_by_their_place() {
    let b = block(RichBlockKind::Paragraph, 0, vec![run("Für ", false, false), run("tset()", true, false), run(" und ", false, false), run("hir", false, true)]);
    let (text, skip) = text_of(&b).expect("a text");
    assert_eq!(text, "Für tset() und hir");
    assert_eq!(skip.iter().map(|r| &text[r.clone()]).collect::<Vec<_>>(), ["tset()", "hir"]);
}

#[test]
fn a_block_of_code_and_a_quote_are_not_ours_to_correct() {
    let words = || vec![run("Hauss", false, false)];
    assert!(text_of(&block(RichBlockKind::Heading(1), 0, words())).is_some());
    assert!(text_of(&block(RichBlockKind::Bullet(0), 0, words())).is_some());
    assert!(text_of(&block(RichBlockKind::Code(AzString::from("rust")), 0, words())).is_none());
    assert!(text_of(&block(RichBlockKind::Paragraph, 1, words())).is_none(), "what somebody else wrote");
}

#[test]
fn no_two_editors_share_a_paragraph() {
    assert_ne!(key(0, 1), key(1, 0));
    assert_ne!(key(1, 0), key(2, 0));
    assert_eq!(key(3, 7), key(3, 7));
}

#[test]
fn every_word_it_says_is_there_in_english_and_german() {
    let mut keys: Vec<&str> = SpellError::KEYS.to_vec();
    keys.extend(CATALOG.iter().map(|d| d.name_key));
    keys.extend([
        "spell-title", "spell-check", "spell-language", "spell-language-all", "spell-download", "spell-stop", "spell-remove", "spell-licence", "spell-learn",
        "spell-ignore", "spell-menu-download", "spell-menu-stop", "spell-job-loading", "spell-job-downloading",
    ]);
    for key in keys {
        for (name, text) in [("en", EN), ("de", DE)] {
            assert!(text.lines().any(|l| l.starts_with(&format!("{key} = "))), "{key} is not in {name}.ftl");
        }
    }
}
