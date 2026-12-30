use std::collections::BTreeSet;

use azlin_client::enroll::NewDevice;
use azlin_enroll::join_code::JoinCode;
use azlin_seams::OsEntropy;

use super::{word, words};

fn code() -> JoinCode {
    let device = NewDevice::draw(None, std::time::Instant::now(), &mut OsEntropy).unwrap();
    device.code(std::time::Instant::now()).unwrap()
}

#[test]
fn both_screens_show_the_same_words_and_another_computer_has_others() {
    let laptop = code();
    let lines = laptop.squares().unwrap().join("\n");
    let read = JoinCode::from_text(&lines).unwrap();
    assert_eq!(words(&laptop), words(&read));
    assert_eq!(words(&laptop).split(' ').count(), 6);
    assert_ne!(words(&laptop), words(&code()));
}

/// Somebody takes the code of the laptop and puts his own number into it, with the same keys. The words are made of all of it.
#[test]
fn a_code_with_one_changed_part_has_other_words() {
    let laptop = code();
    let changed = JoinCode {
        device: code().device,
        ..laptop.clone()
    };
    assert_ne!(words(&laptop), words(&changed));
}

#[test]
fn every_number_has_a_word_of_its_own() {
    let all: BTreeSet<String> = (0..2048).map(word).collect();
    assert_eq!(all.len(), 2048);
    assert!(all.iter().all(|word| word.len() == 4));
}
