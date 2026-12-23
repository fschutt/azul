//! Two people change one document at the same time.

use super::*;
use crate::widgets::rich_text::doc::{RichBlockKind, RichFormats, RichRun};

fn doc(texts: &[&str]) -> RichTextDoc {
    RichTextDoc::from_blocks(texts.iter().map(|text| RichBlock::paragraph(*text)).collect())
}

fn texts(doc: &RichTextDoc) -> Vec<String> {
    doc.blocks().iter().map(RichBlock::flat).collect()
}

/// Two people write at one place, a letter each in turn, and each hears the other's letter before the next one: two
/// whole words come out, in whichever order.
#[test]
fn two_words_at_one_place_stay_whole() {
    let mut text = "say ".to_string();
    let mut carets = [4, 4];
    for (one, two) in "anna".chars().zip("BENN".chars()) {
        for (me, letter) in [(0, one), (1, two)] {
            let old = doc(&[&text]);
            text.insert(carets[me], letter);
            carets[me] += 1;
            carets[1 - me] = place_after(old.blocks(), doc(&[&text]).blocks(), (0, carets[1 - me])).1;
        }
    }
    assert!(text == "say annaBENN" || text == "say BENNanna", "{text}");
}

/// The place marked `|` in `before` is the one marked in `after`, whatever the other person did.
fn moves(before: &[&str], after: &[&str]) {
    let find = |texts: &[&str]| {
        let block = texts.iter().position(|text| text.contains('|')).expect("a mark");
        (block, texts[block].find('|').expect("a mark"))
    };
    let plain = |texts: &[&str]| doc(&texts.iter().map(|t| t.replace('|', "")).collect::<Vec<_>>().iter().map(String::as_str).collect::<Vec<_>>());
    let (old, new) = (plain(before), plain(after));
    assert_eq!(place_after(old.blocks(), new.blocks(), find(before)), find(after), "{before:?} -> {after:?}");
}

#[test]
fn a_caret_stays_at_its_letter() {
    moves(&["one", "t|wo"], &["one", "t|wo"]);
    moves(&["one", "t|wo"], &["new", "one", "t|wo"]);
    moves(&["one", "t|wo", "three"], &["t|wo"]);
    moves(&["one", "t|wo"], &["one", "a t|wo b"]);
    // Somebody writes on right where it is: the next letter of this person stands behind their own last one.
    moves(&["one", "two|"], &["one", "two| more"]);
    moves(&["one", "|two"], &["one", "|more two"]);
    moves(&["one", "|"], &["one", "|two"]);
    // Several changes at once, above it and below it.
    moves(&["one", "two", "th|ree", "four", "five"], &["one!", "two", "th|ree", "x", "four", "five!"]);
    // Its paragraph is split, or joined to another one.
    moves(&["one tw|o"], &["one ", "tw|o"]);
    moves(&["one", "tw|o"], &["onetw|o"]);
    // Its words are gone: where they were. Its paragraph is gone: the end of the one above.
    moves(&["one tw|o three"], &["one | three"]);
    moves(&["one", "tw|o", "three"], &["one|", "three"]);
    moves(&["tw|o", "three"], &["|three"]);
}

#[test]
fn an_older_version_takes_in_what_somebody_else_wrote() {
    let with = |mine: &[&str], before: &[&str], after: &[&str]| {
        docs_with(vec![doc(mine)], doc(before).blocks(), doc(after).blocks()).remove(0).map(|doc| texts(&doc))
    };
    let taken = |texts: &[&str]| Some(texts.iter().map(|text| (*text).to_string()).collect::<Vec<_>>());
    // I had typed " more" since; they wrote a line above, below, and in front of it in the same paragraph.
    let before = ["one", "two more"];
    assert_eq!(with(&["one", "two"], &before, &["new", "one", "two more"]), taken(&["new", "one", "two"]));
    assert_eq!(with(&["one", "two"], &before, &["one", "two more", "new"]), taken(&["one", "two", "new"]));
    assert_eq!(with(&["one", "two"], &before, &["one", "and two more"]), taken(&["one", "and two"]));
    assert_eq!(with(&["one", "two"], &before, &["one", "two more!"]), taken(&["one", "two!"]));
    assert_eq!(with(&["one", "two"], &before, &["two more"]), taken(&["two"]));
    // In front of my words and behind them at once, and every paragraph.
    assert_eq!(with(&["one", "two"], &before, &["> one!", "> two more!"]), taken(&["> one!", "> two!"]));
    // I had put in a paragraph; they changed the ones around it.
    assert_eq!(with(&["a", "c"], &["a", "b", "c"], &["a!", "b", "c!"]), taken(&["a!", "c!"]));
    // They took away the only line it had: there is one to write in.
    assert_eq!(with(&["a"], &["a", "b"], &["b"]), taken(&[""]));
    // They changed the very words this step wrote: there is no such older version any more.
    assert_eq!(with(&["one", "two"], &before, &["one", "two MORE"]), None);
    assert_eq!(with(&["one", "two"], &["one", "x", "y"], &["one", "x!", "y"]), None);
}

/// Letters nobody has heard of yet, and somebody else changed the same words: both are there.
#[test]
fn what_two_people_made_of_one_text_is_all_there() {
    let both = |mine: &[&str], before: &[&str], after: &[&str]| {
        texts(&both_of(doc(mine), doc(before).blocks(), doc(after).blocks()))
    };
    assert_eq!(both(&["one x", "two"], &["one", "two"], &["one", "two y"]), ["one x", "two y"]);
    assert_eq!(both(&["on x"], &["one two"], &["one", " two!"]), ["one", " two!", "on x"]);
    assert_eq!(both(&["a", "bx"], &["a", "b"], &["a"]), ["a", "bx"]);
    assert_eq!(both(&["x"], &["a"], &["b"]), ["b", "x"]);
}

/// Far apart in a long document the changes are told apart, and one that is another text altogether is one.
#[test]
fn a_long_document_keeps_what_did_not_change() {
    let mut old: Vec<usize> = (0..5000).collect();
    let mut new = old.clone();
    new[10] = 9999;
    new.insert(4000, 8888);
    assert_eq!(changes(&old, &new), [(10..11, 10..11), (4000..4000, 4000..4001)]);
    old.iter_mut().for_each(|number| *number += 100_000);
    assert_eq!(changes(&old, &new), [(0..5000, 0..5001)]);
}

#[test]
fn a_place_without_a_text_is_the_nearest_one_that_has_one() {
    let blocks = [RichBlock::paragraph("one"), RichBlock::text(RichBlockKind::Rule, ""), RichBlock::paragraph("two")];
    assert_eq!(place_with_text(&blocks, (1, 0)), Some((0, 3)));
    assert_eq!(place_with_text(&blocks[1..], (0, 0)), Some((1, 0)));
    assert_eq!(place_with_text(&blocks[1..2], (0, 0)), None);
    assert_eq!(place_with_text(&blocks, (2, 99)), Some((2, 3)));
}

#[test]
fn a_format_and_a_word_in_one_paragraph_go_together() {
    let bold = RichFormats { bold: true, ..RichFormats::create() };
    let formatted = |parts: &[(&str, bool)]| {
        let run = |(text, is_bold): &(&str, bool)| RichRun {
            formats: if *is_bold { bold } else { RichFormats::create() },
            ..RichRun::plain(*text)
        };
        RichBlock::new(RichBlockKind::Paragraph, parts.iter().map(run).collect())
    };
    let before = RichBlock::paragraph("one two");
    let is_bold = formatted(&[("one", true), (" two", false)]);
    let longer = RichBlock::paragraph("one two three");
    let both = formatted(&[("one", true), (" two three", false)]);
    assert_eq!(block_with(&is_bold, &before, &longer), Some(both.clone()));
    assert_eq!(block_with(&longer, &before, &is_bold), Some(both));
    assert_eq!(block_with(&is_bold, &before, &formatted(&[("one two", true)])), None, "two formats");

    let item = RichBlock::text(RichBlockKind::Bullet(0), "one two");
    let longer_item = RichBlock::text(RichBlockKind::Bullet(0), "one two three");
    assert_eq!(block_with(&item, &before, &longer), Some(longer_item.clone()));
    assert_eq!(block_with(&longer, &before, &item), Some(longer_item));
    assert_eq!(block_with(&item, &before, &RichBlock::text(RichBlockKind::Heading(1), "one two")), None);
}
