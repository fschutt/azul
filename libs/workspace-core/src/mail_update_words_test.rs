use std::{collections::BTreeSet, fs, path::Path};

use super::*;

fn read(path: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    fs::read_to_string(&path).unwrap_or_else(|why| panic!("{}: {why}", path.display()))
}

#[test]
fn the_command_line_says_the_same_as_the_window() {
    assert!(ENGLISH.windows(2).all(|two| two[0].0 < two[1].0), "in the order of the keys, or a key is not found");
    let window = read("../../apps/workspace/resources/en.ftl");
    for (key, text) in &ENGLISH {
        let line = window.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix(" = ")).unwrap_or_else(|| panic!("{key} is not in en.ftl"));
        // a sentence that depends on a value has more than one line there
        if !line.ends_with("->") {
            assert_eq!(line, *text, "{key}");
        }
    }
}

#[test]
fn every_sentence_of_the_update_is_in_the_list() {
    let mut keys = BTreeSet::new();
    for file in ["src/mail_update.rs", "src/mail_proofs.rs", "src/mail_check.rs", "src/this_machine.rs"] {
        let text = read(file);
        keys.extend(text.split('"').filter(|word| word.starts_with("azworkspace-") && !word.contains(char::is_whitespace)).map(str::to_string));
    }
    assert!(keys.len() > 60, "{}", keys.len());
    // the names of the tests are English in the record already, and `azworkspace-limit-name` is the name of a cap
    keys.retain(|key| !key.starts_with("azworkspace-mailtest-") && key != "azworkspace-limit-name");
    let missing: Vec<&String> = keys.iter().filter(|key| !ENGLISH.iter().any(|(known, _)| known == key)).collect();
    assert!(missing.is_empty(), "{missing:?}");
}

#[test]
fn a_sentence_has_its_values_and_a_value_is_no_place() {
    let space = Words::new("azworkspace-upgrade-space").arg("need_mb", 900).arg("free_mb", "{ $need_mb }");
    let said = said_of(&space);
    assert_eq!(said.to_string(), "There is not enough space on the server: 900 MB are needed, { $need_mb } MB are free.");
    let Said::Key { key, args, .. } = said else { panic!("{said:?}") };
    assert_eq!((key.as_str(), args[0].1.as_str()), ("azworkspace-upgrade-space", "900"));
    assert_eq!(english(&Words::new("azworkspace-new").arg("a", 1)), "azworkspace-new, a: 1");
}
