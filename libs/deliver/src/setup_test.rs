use azlin_client::first::StorageAddress;
use azlin_cluster_map::names::{LinkId, RootId};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde_json::{json, Value};

use super::*;
use crate::test_storage::Storage;

/// 66 bytes in digits.
fn digits() -> String {
    "0a".repeat(66)
}

fn setup() -> SetUp {
    let drop = Storage::new(1).dropped;
    let server = "203.0.113.7:12611".parse().unwrap();
    let storage = StorageAddress::new(server, LinkId::from_bytes([7; 48]), drop.place.anchors.root).unwrap();
    SetUp {
        storage: storage.to_string(),
        drop,
        account: AccountId::from_bytes([2; 16]),
        member: MemberId::from_bytes([3; 16]),
        key: Zeroizing::new(digits()),
    }
}

/// The line with something else inside.
fn with(change: impl FnOnce(&mut Value)) -> String {
    let line = setup().to_line().unwrap();
    let (begins, inside) = line.split_once(':').unwrap();
    let mut value: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(inside).unwrap()).unwrap();
    change(&mut value);
    format!("{begins}:{}", URL_SAFE_NO_PAD.encode(value.to_string()))
}

#[test]
fn a_pasted_line_reads_back() {
    let made = setup();
    let line = made.to_line().unwrap();
    // A window has broken it after 80 letters, and the person has copied the empty line below it.
    let chars: Vec<char> = line.chars().collect();
    let broken: Vec<String> = chars.chunks(80).map(|part| part.iter().collect()).collect();
    for pasted in [line.to_string(), format!("  {}\n\n", broken.join("\n"))] {
        let read = SetUp::read(&pasted).unwrap();
        assert_eq!((&read.storage, &read.drop), (&made.storage, &made.drop));
        assert_eq!((read.account, read.member), (made.account, made.member));
        assert_eq!(*read.key, digits());
    }
}

#[test]
fn another_text_a_newer_line_and_a_part_of_one_are_told_apart() {
    let line = setup().to_line().unwrap();
    let why = |text: &str| SetUp::read(text).unwrap_err();
    assert_eq!(why(&setup().storage), NoSetUp::OtherText);
    assert_eq!(why(""), NoSetUp::OtherText);
    assert_eq!(why(&line.replacen("copy-1:", "copy-2:", 1)), NoSetUp::Newer);
    assert_eq!(why(&line[..line.len() / 2]), NoSetUp::Damaged);
    assert_eq!(why("azlin-mail-copy-1"), NoSetUp::Damaged);
}

#[test]
fn a_line_whose_parts_do_not_belong_together_is_refused() {
    let why = |change: &dyn Fn(&mut Value)| SetUp::read(&with(|value| change(value))).map(drop);
    assert_eq!(why(&|_| ()), Ok(()));
    let damaged = Err(NoSetUp::Damaged);
    // An address under another root key than the one that signs for the mails.
    let other = RootId::from_bytes([9; 48]).to_string();
    assert_eq!(why(&|line| line["drop"]["storage"]["root"] = json!(other)), damaged);
    assert_eq!(why(&|line| line["drop"]["key"] = json!("AAAA")), damaged);
    assert_eq!(why(&|line| line["key"] = json!("0A")), damaged);
    assert_eq!(why(&|line| line["key"] = json!("")), damaged);
    assert_eq!(why(&|line| line["member"] = json!("anna")), damaged);
    assert_eq!(why(&|line| line["storage"] = json!("https://example.org")), damaged);
}

#[test]
fn the_key_is_not_in_what_a_program_writes_about_it() {
    assert!(!format!("{:?}", setup()).contains(&digits()));
}

#[test]
fn the_server_of_nobody_reads_back_too() {
    let read = SetUp::read(&SetUp::of_nobody([9; 16]).unwrap().to_line().unwrap()).unwrap();
    assert_eq!((read.member, read.drop.place.anchors.cluster.as_deref()), (MemberId::from_bytes([9; 16]), Some("eu1")));
}
