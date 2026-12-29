use azul_storage::DriveError;

use super::*;

fn space() -> SpaceId {
    SpaceId::from_bytes([7; 16])
}

fn missing() -> Older {
    Older::NotArrived { file: "o/2.box".into() }
}

/// The folder of "plan" for somebody who has `key`, the key of the second epoch.
fn plan(key: &DriveKey, older: &Older, rule: &NameRule, carried: &Carried) -> Option<[u8; 16]> {
    Names::find((&space(), 2), key, older, rule, carried).folder(Named::Document, "plan").ok()
}

#[test]
fn the_folder_is_the_same_with_the_older_keys_and_with_the_entry_alone() {
    let (first, second) = (DriveKey::from_bytes([1; 32]), DriveKey::from_bytes([2; 32]));
    let names = NameKey::of(&first);
    let rule = NameRule::NameKey(names.commitment());
    let carried = names.carried(&space(), 2, &second).unwrap();
    let before = Names::find((&space(), 1), &first, &Older::All(Vec::new()), &rule, &Carried::Unsaid).folder(Named::Document, "plan").unwrap();
    assert_eq!(plan(&second, &Older::All(vec![first]), &rule, &carried), Some(before));
    assert_eq!(plan(&second, &missing(), &rule, &carried), Some(before));
    // A log and a document of the same name are two.
    let log = Names::find((&space(), 2), &second, &missing(), &rule, &carried).folder(Named::Log, "plan").unwrap();
    assert_ne!(log, before);
}

/// A manager seals the hash key of another space, or his own invention, into the entry. Whoever took it would find an empty "plan".
#[test]
fn another_key_in_the_entry_leads_to_no_folder() {
    let (first, second) = (DriveKey::from_bytes([1; 32]), DriveKey::from_bytes([2; 32]));
    let rule = NameRule::NameKey(NameKey::of(&first).commitment());
    let false_one = NameKey::of(&DriveKey::from_bytes([9; 32])).carried(&space(), 2, &second).unwrap();
    // The right key, and sealed for the third epoch.
    let other_epoch = NameKey::of(&first).carried(&space(), 3, &second).unwrap();
    for carried in [false_one, other_epoch, Carried::Under("AAAA".into()), Carried::Under("?".into()), Carried::Unsaid] {
        assert_eq!(plan(&second, &missing(), &rule, &carried), None, "{carried:?}");
        assert!(plan(&second, &Older::All(vec![first.clone()]), &rule, &carried).is_some(), "{carried:?}");
    }
}

/// An older version made the space, and "plan" lies in a folder that this version does not look for. It says so. An empty "plan" would look as if the text
/// were lost.
#[test]
fn a_space_of_an_older_version_says_so() {
    let (first, second) = (DriveKey::from_bytes([1; 32]), DriveKey::from_bytes([2; 32]));
    for older in [Older::All(vec![first]), missing()] {
        let names = Names::find((&space(), 2), &second, &older, &NameRule::Unsaid, &Carried::Unsaid);
        for what in [Named::Log, Named::Document] {
            let why = names.folder(what, "plan").unwrap_err();
            assert!(matches!(&why, DriveError::Denied { message } if message.contains("made by an older version")), "{why}");
        }
    }
}
