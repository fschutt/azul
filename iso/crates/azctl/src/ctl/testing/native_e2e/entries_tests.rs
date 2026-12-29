//! The log of the test's space on one device.

use super::*;
use azlin_keys::OsEntropy;
use azlin_regbase::DocumentKey;

fn entry(number: u8, hash: u8) -> Named {
    let bytes = [&[0, 0, 0, 0, 0, 0, 0, number][..], &[hash; 48]].concat();
    Named(EntryRef::of(&HeadValue::new(bytes)).unwrap())
}

#[test]
fn an_entry_has_one_name_and_the_storage_takes_it() {
    let text = String::from(entry(7, 0xab));
    assert!(text.starts_with("0000000000000007abab"), "{text}");
    assert_eq!(Named::try_from(text), Ok(entry(7, 0xab)));
    entry(7, 0xab).object().unwrap();
    assert_eq!(entry(7, 0xab).head().number, 7);
    let (nothing, longer) = ("00".repeat(56), "01".repeat(57));
    for bad in ["", "07", "zz", nothing.as_str(), longer.as_str()] {
        assert!(Named::try_from(bad.to_string()).is_err(), "{bad:?}");
    }
}

/// A process that was started again knows its newest state, also one that was never confirmed, and sends the
/// same entry again.
#[test]
fn what_a_device_wrote_down_is_there_after_its_end() {
    let dir = tempfile::tempdir().unwrap();
    let open = || Newest::open(dir.path());
    assert_eq!(open().unwrap().ours(), Read::NotThere);
    let work = Work {
        mark: 5,
        after: Some(entry(2, 1)),
        made: entry(3, 1),
    };
    let first = open().unwrap();
    first.keep(work.made, b"an entry").unwrap();
    first.is_now(Stands::Unsent(work)).unwrap();

    let second = open().unwrap();
    let after = Some(entry(2, 1).0);
    let root = root_of(5);
    assert_eq!(second.ours(), Read::Known(Ours::Unsent { after, root }));
    assert_eq!(second.made(work.made), Read::Known(b"an entry".to_vec()));
    assert_eq!(second.made(entry(3, 2)), Read::NotThere);
    second.is_now(Stands::At(work.made)).unwrap();
    assert_eq!(open().unwrap().ours(), Read::Known(Ours::At(work.made.0)));

    std::fs::write(dir.path().join(NEWEST), "{\"at\":").unwrap();
    assert!(open().is_err(), "it must not begin from nothing");
}

/// Somebody with a key of his own writes nothing into the space, and a signature fits one text only.
#[test]
fn only_the_devices_of_the_space_can_write_in_its_log() {
    let key = || DocumentKey::generate(&mut OsEntropy).unwrap();
    let signed = |key: &DocumentKey, text: &[u8]| {
        let signature = key.sign(&ENTRY, text, &mut OsEntropy).unwrap();
        signature.as_bytes().to_vec()
    };
    let (anna, bob) = (key(), key());
    let annas = anna.public().to_bytes();
    let writers = Writers::read(&[BASE64.encode(&annas)]).unwrap();
    let wrote = |signer: &[u8], text: &[u8], signature: &[u8]| {
        writers.wrote(&SpaceId::from_bytes([1; 16]), signer, text, signature)
    };
    let hers = signed(&anna, b"text");
    let his = signed(&bob, b"text");
    let bobs = bob.public().to_bytes();
    assert_eq!(wrote(&annas, b"text", &hers), Read::Known(Wrote::ByMember));
    assert_eq!(wrote(&bobs, b"text", &his), Read::Known(Wrote::ByStranger));
    for (signer, text, signature) in [
        (&annas, &b"other"[..], &hers),
        (&annas, &b"text"[..], &his),
        (&bobs, &b"text"[..], &hers),
        (&Vec::new(), &b"text"[..], &hers),
        (&annas, &b"text"[..], &Vec::new()),
    ] {
        assert_eq!(wrote(signer, text, signature), Read::Known(Wrote::ByNobody));
    }
}
