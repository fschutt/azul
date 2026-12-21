use super::{keep_held_share, HeldShare};

fn share(split: &str, sealed: &str, label: &str) -> HeldShare {
    HeldShare {
        key_id: String::from("bob"),
        label: String::from(label),
        sealed: String::from(sealed),
        split: String::from(split),
        made: 9,
        received: Some(9),
    }
}

/// An owner with two drives sends the shares of both to the one key file the contact made. The second
/// took the place of the first, which was gone without a word: the first drive could not be recovered.
#[test]
fn a_share_of_a_second_drive_stays_beside_the_first_ones() {
    let mut held = vec![HeldShare {
        key_id: String::from("bob"),
        made: 1,
        ..HeldShare::default()
    }];
    keep_held_share(
        &mut held,
        share("AAAA0001", "photos", "the drive \"Photos\""),
    );
    assert_eq!(held.len(), 1, "it takes the place of the key that waited");
    assert_eq!((held[0].made, held[0].received), (1, Some(9)));

    keep_held_share(&mut held, share("BBBB0002", "work", "the drive \"Work\""));
    let kept: Vec<&str> = held.iter().map(|h| h.sealed.as_str()).collect();
    assert_eq!(kept, vec!["photos", "work"]);

    // The same split again (sealed anew) replaces its own row and no other.
    keep_held_share(
        &mut held,
        share("AAAA0001", "photos again", "the drive \"Photos\""),
    );
    let kept: Vec<&str> = held.iter().map(|h| h.sealed.as_str()).collect();
    assert_eq!(kept, vec!["photos again", "work"]);
}

/// A share taken before the split was written down stays, and the same text taken again is one row.
#[test]
fn a_share_kept_by_an_older_version_is_not_replaced_by_another() {
    let mut held = vec![share("", "old", "the drive \"Photos\"")];
    keep_held_share(&mut held, share("BBBB0002", "work", "the drive \"Work\""));
    assert_eq!(held.len(), 2);
    keep_held_share(&mut held, share("AAAA0001", "old", "the drive \"Photos\""));
    assert_eq!(held.len(), 2);
    assert_eq!(held[0].split, "AAAA0001");
}

/// Two shares under one key are two entries when two windows' settings are merged.
#[test]
fn the_settings_merge_tells_two_shares_of_one_key_apart() {
    let key = |s: &HeldShare| {
        crate::settings_key(".recovery.held", &serde_json::to_value(s).unwrap()).unwrap()
    };
    assert_ne!(
        key(&share("AAAA0001", "photos", "")),
        key(&share("BBBB0002", "work", ""))
    );
}
