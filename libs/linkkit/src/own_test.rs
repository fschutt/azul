use azlin_keys::{Secret, SeededEntropy};

use super::*;
use crate::testing::{id, SPACE};

fn space_key(epoch: u32, byte: u8) -> SealKey {
    SealKey {
        epoch: Epoch::new(epoch).unwrap(),
        key: Secret::from_bytes([byte; 32]),
    }
}

fn keys(password: bool, people: bool) -> Own {
    Own {
        address: Zeroizing::new([1; 32]),
        password: password.then(|| Zeroizing::new([2; 32])),
        people: people.then(|| Zeroizing::new([3; 32])),
    }
}

/// Anna makes a link on her computer. On her phone she presses "Copy link".
#[test]
fn a_link_is_copied_again_on_another_device() {
    let mut entropy = SeededEntropy::from_u64(1);
    let first = LinkUrl::new("https://drive.azlin.io", id(), [1; 32]).unwrap();
    for (password, people) in [(false, false), (true, false), (false, true), (true, true)] {
        let own = keys(password, people);
        let copy = own
            .seal(&SPACE, id(), &space_key(3, 7), &mut entropy)
            .unwrap();
        // This is all that comes from the storage.
        let copy = SealedLinkKey::new(copy.as_bytes().to_vec()).unwrap();
        // The space has got newer keys since then. The copy says which of them it needs.
        assert_eq!(Own::sealed_with(&copy), Epoch::new(3));
        let read = Own::open(&copy, &SPACE, id(), &space_key(3, 7)).unwrap();
        assert!(read == own, "{password} {people}");
        let again = read.address("https://drive.azlin.io", id()).unwrap();
        assert!(again == first);
        assert_eq!(read.for_people(), people.then_some(&[3; 32]));
        assert!(!format!("{read:?}").contains("[1, 1"), "{read:?}");
    }
}

/// The storage keeps the copies of all links. When it gives one out for another link, the app would show the title of one and
/// copy the address of the other.
#[test]
fn the_key_of_one_link_does_not_pass_for_another() {
    let mut entropy = SeededEntropy::from_u64(1);
    let key = space_key(3, 7);
    let copy = keys(true, true)
        .seal(&SPACE, id(), &key, &mut entropy)
        .unwrap();
    let open = |space: &SpaceId, link, key: &SealKey| Own::open(&copy, space, link, key).is_some();
    assert!(open(&SPACE, id(), &key));
    assert!(!open(&SPACE, "mnopqrstuvwx".parse().unwrap(), &key));
    assert!(!open(&SpaceId::from_bytes([8; 16]), id(), &key));
    assert!(!open(&SPACE, id(), &space_key(3, 8)));
    assert!(!open(&SPACE, id(), &space_key(4, 7)));

    // The same bytes under the number of a newer key.
    let mut newer = copy.as_bytes().to_vec();
    newer[..NUMBER].copy_from_slice(&4u32.to_be_bytes());
    let newer = SealedLinkKey::new(newer).unwrap();
    assert!(Own::open(&newer, &SPACE, id(), &space_key(4, 7)).is_none());
}

#[test]
fn a_changed_or_a_shorter_copy_does_not_open() {
    let mut entropy = SeededEntropy::from_u64(1);
    let key = space_key(3, 7);
    let copy = keys(true, false)
        .seal(&SPACE, id(), &key, &mut entropy)
        .unwrap();
    let whole = copy.as_bytes();
    for at in 0..whole.len() {
        let mut changed = whole.to_vec();
        changed[at] ^= 1;
        let changed = SealedLinkKey::new(changed).unwrap();
        assert!(
            Own::open(&changed, &SPACE, id(), &key).is_none(),
            "byte {at}"
        );
        if at > 0 {
            let short = SealedLinkKey::new(whole[..at].to_vec()).unwrap();
            assert!(Own::open(&short, &SPACE, id(), &key).is_none(), "{at}");
        }
    }

    // Sealed by somebody who has the key of the space, and still no copy: a key too many, one too few, and an unknown mark.
    for plain in [
        [&[0u8][..], &[1; 64]].concat(),
        [&[3u8][..], &[1; 64]].concat(),
        [&[4u8][..], &[1; 64]].concat(),
        Vec::new(),
    ] {
        let mut odd = 3u32.to_be_bytes().to_vec();
        let bound = bound(&SPACE, key.epoch, id());
        odd.extend(seal(&OWN, key.key.expose(), &bound, &plain, &mut entropy).unwrap());
        let odd = SealedLinkKey::new(odd).unwrap();
        assert!(Own::open(&odd, &SPACE, id(), &key).is_none(), "{plain:?}");
    }
}
