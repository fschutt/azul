use super::*;
use crate::{
    dict::Dictionary,
    testkit::{tiny, within, Dice, DE_AFF, DE_DIC, EN_AFF, EN_DIC},
    Verdict,
};
use std::time::Duration;

fn build(aff: &[u8], dic: &[u8]) -> Result<(Vec<u8>, Report), SpellError> {
    compile(&Source { lang: "de_DE", version: "7", aff, dic })
}

#[test]
fn the_same_files_give_the_same_bytes() {
    let (a, report) = build(DE_AFF, DE_DIC).expect("the fixture");
    let (b, _) = build(DE_AFF, DE_DIC).expect("the fixture");
    assert_eq!(a, b);
    assert_eq!((report.skipped, report.notes.len(), report.ignored.len()), (0, 0, 0), "{report:?}");
    let d = Dictionary::from_bytes(a).expect("the compiled fixture");
    assert_eq!(d.lang(), "de_DE");
    assert_eq!(d.meta().version, "7");
    assert_eq!(d.meta().words as usize, report.words);
    assert_eq!(d.meta().aff_digest, digest_text(DE_AFF));
    assert!(d.meta().dic_digest.starts_with("33:") && d.meta().dic_digest.len() == 99);
    let (_, report) = build(EN_AFF, EN_DIC).expect("the fixture");
    assert_eq!((report.skipped, report.notes.len(), report.ignored.len()), (0, 0, 0), "{report:?}");
}

#[test]
fn every_word_of_the_list_is_found_again() {
    let (bytes, report) = build(DE_AFF, DE_DIC).expect("the fixture");
    let d = Dictionary::from_bytes(bytes).expect("the compiled fixture");
    let mut n = 0;
    let text = std::str::from_utf8(DE_DIC).expect("text");
    for line in text.lines().skip(1) {
        let word = line.split('/').next().expect("a word");
        assert!(d.file.find(word).is_some(), "{word}");
        assert!(d.file.find(&format!("{word}\u{1}")).is_none());
        n += 1;
    }
    assert_eq!(n, report.words);
}

#[test]
fn a_bad_line_of_the_list_is_left_out_and_counted() {
    let aff = b"SET UTF-8\nFLAG num\n";
    let dic = format!("5\n# a comment\n\tanother\nfoo/1\nbar/x\n{}\nbaz\n", "a".repeat(101));
    let (_, report) = build(aff, dic.as_bytes()).expect("a list");
    assert_eq!((report.words, report.skipped), (2, 2));
}

#[test]
fn what_a_list_cannot_be() {
    assert_eq!(build(b"SET UTF-8\n", b"0\n"), Err(SpellError::Empty));
    assert_eq!(build(b"SET UTF-8\n", b"1\nfoo\n\xff\n"), Err(SpellError::NotText { what: "word list", line: 3 }));
    let many: String = (0..limits::HOMONYMS as u32 + 1).filter_map(|i| char::from_u32(0x4e00 + i)).map(|c| format!("foo/{c}\n")).collect();
    assert!(matches!(build(b"SET UTF-8\n", many.as_bytes()), Err(SpellError::TooMany { .. })));
    let long = format!("foo/{}\n", (0..limits::FLAGS_PER_WORD as u32 + 1).filter_map(|i| char::from_u32(0x4e00 + i)).collect::<String>());
    assert_eq!(build(b"SET UTF-8\n", long.as_bytes()), Err(SpellError::Empty), "its flags cannot be read, so the word is left out");
}

#[test]
fn a_long_list_is_compiled_and_found() {
    let dic: String = (0..100_000).map(|i| format!("w{i}/S\n")).collect();
    let d = within(Duration::from_secs(60), || tiny("SFX S Y 1\nSFX S 0 s .\n", &dic));
    for i in (0..100_000).step_by(997) {
        assert_eq!(d.check(&format!("w{i}s")), Verdict::Right);
        assert_eq!(d.check(&format!("w{i}x")), Verdict::Wrong);
    }
}

#[test]
fn lists_with_mistakes_in_them_never_end_the_program() {
    let mut dice = Dice(0xd1c);
    for _ in 0..300 {
        let mut dic = DE_DIC.to_vec();
        for _ in 0..1 + dice.roll(20) {
            let at = dice.roll(dic.len());
            match dice.roll(3) {
                0 => dic[at] = dice.roll(256) as u8,
                1 => dic.insert(at, b"/\\ \t#\n"[dice.roll(6)]),
                _ => {
                    dic.remove(at);
                }
            }
        }
        if let Ok((bytes, _)) = build(DE_AFF, &dic) {
            let d = Dictionary::from_bytes(bytes).expect("what was compiled is loaded");
            let _ = d.check("Haustürschlüssel");
        }
    }
}
