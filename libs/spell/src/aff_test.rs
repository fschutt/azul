use super::*;
use crate::testkit::{within, Dice, DE_AFF, EN_AFF};
use std::time::Duration;

fn text(aff: &str) -> Result<Aff, SpellError> {
    read(format!("SET UTF-8\n{aff}").as_bytes())
}

fn line_of(aff: &str) -> usize {
    match text(aff) {
        Err(SpellError::Line { line, .. }) => line,
        other => panic!("{aff:?}: {other:?}"),
    }
}

#[test]
fn the_encoding_is_the_one_the_file_names() {
    assert_eq!(read(b"SET UTF-8\n").expect("a file").encoding, Encoding::Utf8);
    assert_eq!(read(b"SET ISO8859-1\nTRY \xe4\n").expect("a file").try_letters, "ä");
    assert_eq!(read(b"SET iso-8859-1\n").expect("a file").encoding, Encoding::Latin1);
    assert_eq!(read(b"TRY \xe4\n").expect("no SET line").try_letters, "ä");
    assert_eq!(read("\u{feff}# x\nTRY ä\n".as_bytes()).expect("a mark").try_letters, "ä");
    assert_eq!(read("\u{feff}SET UTF-8\nTRY ä\n".as_bytes()).expect("a mark").try_letters, "ä");
    assert_eq!(read(b"SET KOI8-R\n"), Err(SpellError::Encoding("KOI8-R".into())));
    assert_eq!(read(b"SET UTF-8\n\nTRY \xe4\n"), Err(SpellError::NotText { what: "affix file", line: 3 }));
}

#[test]
fn a_block_of_affixes() {
    let aff = text("SFX a Y 2\nSFX a y ies/bc [^aeiou]y extra\nSFX a 0 0 .\n").expect("two rules");
    assert_eq!(aff.rules.len(), 2);
    let rule = &aff.rules[0];
    assert_eq!((rule.side, rule.cross, rule.strip.as_str(), rule.add.as_str()), (Side::Suffix, true, "y", "ies"));
    assert_eq!(rule.continuation, vec![u32::from('b'), u32::from('c')]);
    assert_eq!(rule.condition, vec![Place::NotIn(vec!['a', 'e', 'i', 'o', 'u']), Place::One('y')]);
    assert_eq!((aff.rules[1].strip.as_str(), aff.rules[1].add.as_str()), ("", ""));
    assert!(aff.notes.is_empty());
    // a wrong number of lines is told and read around
    let aff = text("SFX a Y 3\nSFX a 0 x .\nPFX b N 1\nPFX b 0 y .\nPFX b 0 z .\n").expect("three rules");
    assert_eq!(aff.rules.len(), 3);
    assert_eq!(aff.notes.len(), 2);
}

#[test]
fn a_line_that_means_nothing_is_named() {
    assert_eq!(line_of("SFX a 0 x .\n"), 2);
    assert_eq!(line_of("\nSFX a Y one\n"), 3);
    assert_eq!(line_of("SFX a Y 1\nSFX a 0 x [ab\n"), 3);
    assert_eq!(line_of("SFX ab Y 1\n"), 2);
    assert_eq!(line_of("COMPOUNDMIN x\n"), 2);
    assert_eq!(line_of("NEEDAFFIX\n"), 2);
    assert_eq!(line_of("FLAG num\nNEEDAFFIX x\n"), 3);
    assert_eq!(line_of("REP 1\nREP x\n"), 3);
    assert_eq!(line_of("AF 1\nAF A\nSFX a Y 1\nSFX a 0 x/7 .\n"), 5);
    assert!(matches!(text("COMPLEXPREFIXES\n"), Err(SpellError::Unsupported(_))));
    assert!(matches!(text("FLAG other\n"), Err(SpellError::Unsupported(_))));
}

#[test]
fn what_is_not_done_is_counted() {
    let aff = text("PHONE 2\nPHONE AH A\nPHONE B B\nSYLLABLENUM x\nWORDCHARS -.\n").expect("a file");
    assert_eq!(aff.ignored.get("PHONE"), Some(&3));
    assert_eq!(aff.ignored.get("SYLLABLENUM"), Some(&1));
    assert_eq!(aff.ignored.len(), 2);
}

#[test]
fn the_tables() {
    let aff = text("REP 2\nREP ^f ph\nREP alot$ a_lot\nMAP 1\nMAP uü(ue)\nBREAK 2\nBREAK -\nBREAK ^-\nKEY ab|c\n").expect("a file");
    assert_eq!(aff.rep, vec![("^f".into(), "ph".into()), ("alot$".into(), "a_lot".into())]);
    assert_eq!(aff.map, vec![vec!["u".to_string(), "ü".into(), "ue".into()]]);
    assert_eq!(aff.breaks, vec!["-".to_string(), "^-".into()]);
    assert_eq!(aff.key_rows, vec!["ab".to_string(), "c".into()]);
    assert_eq!(text("").expect("a file").breaks.len(), 3, "without a BREAK line a word breaks at hyphens");
    assert!(text("BREAK 0\n").expect("a file").breaks.is_empty());
}

#[test]
fn compound_rules_in_every_way() {
    let one = |mode, t| compound_rule(mode, t).expect("a rule");
    let a = u32::from('a');
    assert_eq!(one(FlagMode::Letter, "a*bc?"), vec![(a, Times::Any), (a + 1, Times::One), (a + 2, Times::ZeroOrOne)]);
    assert_eq!(one(FlagMode::Number, "(12)*(3)"), vec![(12, Times::Any), (3, Times::One)]);
    assert!(compound_rule(FlagMode::Long, "ab").is_err());
    assert!(compound_rule(FlagMode::Letter, "").is_err());
    assert!(compound_rule(FlagMode::Letter, "()").is_err());
}

#[test]
fn a_million_rules_end_in_an_error() {
    let mut aff = String::from("SFX a Y 1\n");
    aff.push_str(&"SFX a 0 x .\n".repeat(600_000));
    assert!(aff.len() < limits::AFF_BYTES);
    let answer = within(Duration::from_secs(20), || text(&aff));
    assert_eq!(answer, Err(SpellError::TooMany { what: "affix rules", max: limits::AFFIX_RULES }));
    // the number alone is enough
    assert!(matches!(text("SFX a Y 1000000\n"), Err(SpellError::TooMany { .. })));
    assert!(matches!(read(&vec![b' '; limits::AFF_BYTES + 1]), Err(SpellError::TooLarge { .. })));
    let table = "REP a b\n".repeat(limits::TABLE_ROWS + 1);
    assert!(matches!(text(&table), Err(SpellError::TooMany { .. })));
    assert!(matches!(text(&"BREAK x\n".repeat(limits::PATTERNS + 1)), Err(SpellError::TooMany { .. })));
    // names nobody knows do not fill the memory
    let odd: String = (0..100_000).map(|i| format!("ODD{i} x\n")).collect();
    assert!(text(&odd).expect("a file").ignored.len() <= limits::REPORT_NOTES);
}

#[test]
fn files_with_mistakes_in_them_never_end_the_program() {
    let mut dice = Dice(0x5eed);
    for round in 0..3_000 {
        let mut bytes = if round % 2 == 0 { EN_AFF.to_vec() } else { DE_AFF.to_vec() };
        for _ in 0..1 + dice.roll(12) {
            if bytes.is_empty() {
                break;
            }
            let at = dice.roll(bytes.len());
            match dice.roll(4) {
                0 => bytes[at] = dice.roll(256) as u8,
                1 => {
                    bytes.remove(at);
                }
                2 => bytes.insert(at, b"/[]^$0(\n \tY"[dice.roll(11)]),
                _ => bytes.truncate(at.max(1)),
            }
        }
        let _ = read(&bytes);
    }
}
