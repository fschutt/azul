//! `golden.txt` has the bytes of every header, written by another program than this crate. A change of a field, of its number or of its kind changes
//! a line there, so nobody changes the protocol without noticing.

use std::collections::BTreeMap;

use azlin_contract::native::{Status, Verb};

use crate::samples::rows;

static GOLDEN: &str = include_str!("golden.txt");

fn golden() -> BTreeMap<&'static str, Vec<u8>> {
    let lines = GOLDEN
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'));
    let mut golden = BTreeMap::new();
    for line in lines {
        let (name, digits) = line.split_once(": ").unwrap();
        let bytes = (0..digits.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).unwrap())
            .collect();
        assert!(golden.insert(name, bytes).is_none(), "{name} stands twice");
    }
    golden
}

#[test]
fn every_header_has_the_bytes_of_its_line() {
    let mut golden = golden();
    for row in rows() {
        let bytes = golden.remove(row.name.as_str()).unwrap_or_else(|| {
            panic!("golden.txt has no line `{}: {}`", row.name, hex(&row.bytes))
        });
        assert_eq!(hex(&row.bytes), hex(&bytes), "{}", row.name);
        assert_eq!((row.again)(&bytes), Ok(bytes), "{}", row.name);
    }
    assert!(
        golden.is_empty(),
        "no header has these lines: {:?}",
        golden.keys()
    );
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn every_verb_has_its_fields() {
    let golden = golden();
    for verb in Verb::ALL {
        for what in ["question", "answer"] {
            assert!(
                golden.contains_key(format!("{} {what}", verb.name()).as_str()),
                "`{}` has no {what}",
                verb.name()
            );
        }
    }
    for status in Status::ALL.iter().filter(|status| **status != Status::Ok) {
        assert!(
            golden.contains_key(format!("{} refusal", status.name()).as_str()),
            "`{}` has no header",
            status.name()
        );
    }
}
