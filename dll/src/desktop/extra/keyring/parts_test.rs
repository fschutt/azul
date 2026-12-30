use std::{cell::RefCell, collections::BTreeMap};

use super::*;

const TARGET: &str = "org.example:key";
const PLAIN: KeyringProtection = KeyringProtection::DeviceUnlocked;

/// Entries in memory with the limit of Windows. `room`: so many writes still work. `is_stuck`: no entry can be removed.
struct Kept {
    entries: RefCell<BTreeMap<String, Entry>>,
    room: RefCell<usize>,
    is_stuck: bool,
}

impl Kept {
    fn new() -> Self {
        Self { entries: RefCell::default(), room: RefCell::new(usize::MAX), is_stuck: false }
    }

    fn names(&self) -> Vec<String> {
        self.entries.borrow().keys().cloned().collect()
    }
}

impl Entries for Kept {
    fn write(&self, target: &str, blob: &[u8], comment: Option<&str>) -> io::Result<()> {
        assert!(blob.len() <= CREDENTIAL_BLOB_MAX, "the system refuses {} bytes", blob.len());
        assert!(comment.map_or(0, str::len) < 256, "the system refuses such a comment");
        let mut room = self.room.borrow_mut();
        *room = room.checked_sub(1).ok_or_else(|| io::Error::other("no room"))?;
        self.entries.borrow_mut().insert(target.to_string(), Entry { blob: blob.to_vec(), comment: comment.map(str::to_string) });
        Ok(())
    }

    fn read(&self, target: &str) -> io::Result<Option<Entry>> {
        Ok(self.entries.borrow().get(target).cloned())
    }

    fn remove(&self, target: &str) -> io::Result<()> {
        if self.is_stuck {
            return Err(io::Error::other("no entry goes"));
        }
        self.entries.borrow_mut().remove(target);
        Ok(())
    }
}

fn secret(len: usize) -> Vec<u8> {
    (0..len).map(|at| b'a' + u8::try_from(at % 26).unwrap_or(0)).collect()
}

/// Keeps `blob`, and no entry of the secret before is left.
fn keeps(kept: &Kept, blob: &[u8], level: KeyringProtection, label: Option<&str>, version: &str) {
    let before = store(kept, TARGET, blob, level, label, version).expect("kept");
    assert!(matches!(before, Before::Gone), "{before:?}");
}

#[test]
fn a_secret_of_any_length_comes_back_whole() {
    let most = MOST_PARTS * CREDENTIAL_BLOB_MAX;
    for len in [0, 1, CREDENTIAL_BLOB_MAX, CREDENTIAL_BLOB_MAX + 1, 2 * CREDENTIAL_BLOB_MAX, 5000, 9999, most] {
        for level in [PLAIN, KeyringProtection::UserPresence] {
            let kept = Kept::new();
            keeps(&kept, &secret(len), level, Some("Mail"), "1");
            assert_eq!(read(&kept, TARGET).expect("read"), Some((secret(len), level)), "{len}");
            assert_eq!(protection(&kept, TARGET).expect("read"), Some(level));
            assert_eq!(kept.names().len(), len.div_ceil(CREDENTIAL_BLOB_MAX).max(1), "{len}");
            remove(&kept, TARGET).expect("removed");
            assert_eq!(kept.names(), Vec::<String>::new(), "{len}: no part of a secret is left");
        }
    }
    let kept = Kept::new();
    let over = store(&kept, TARGET, &secret(most + 1), PLAIN, None, "1").expect_err("too long");
    assert!(over.to_string().contains(&(most + 1).to_string()), "{over}");
    assert_eq!(kept.names(), Vec::<String>::new());
}

#[test]
fn a_secret_in_one_entry_is_kept_as_before() {
    let kept = Kept::new();
    keeps(&kept, b"short", PLAIN, Some("Mail"), "1");
    assert_eq!(kept.read(TARGET).expect("read"), Some(Entry { blob: b"short".to_vec(), comment: Some("Mail".to_string()) }));
}

#[test]
fn another_secret_at_the_same_name_leaves_nothing_of_the_one_before() {
    let kept = Kept::new();
    keeps(&kept, &secret(9000), PLAIN, None, "1");
    keeps(&kept, &secret(6000), PLAIN, None, "2");
    assert_eq!(read(&kept, TARGET).expect("read"), Some((secret(6000), PLAIN)));
    assert_eq!(kept.names().len(), 3);
    keeps(&kept, b"short", PLAIN, None, "3");
    assert_eq!(kept.names(), [TARGET]);
}

#[test]
fn a_change_that_breaks_off_leaves_the_secret_before() {
    for room in 0..4 {
        let kept = Kept::new();
        keeps(&kept, &secret(6000), PLAIN, None, "1");
        let before = kept.names();
        *kept.room.borrow_mut() = room;
        assert!(store(&kept, TARGET, &secret(9000), PLAIN, None, "2").is_err(), "{room}");
        assert_eq!(read(&kept, TARGET).expect("read"), Some((secret(6000), PLAIN)), "{room}");
        assert_eq!(kept.names(), before, "{room}: nothing of the new one is left");
    }
}

/// The new secret is kept, so the store says so, whatever becomes of the entries before: an app that hears of an error goes on with the old key.
#[test]
fn a_store_that_cannot_clear_the_secret_before_has_kept_the_new_one() {
    for new in [secret(9000), secret(10)] {
        let mut kept = Kept::new();
        keeps(&kept, &secret(6000), PLAIN, None, "1");
        kept.is_stuck = true;
        let before = store(&kept, TARGET, &new, PLAIN, None, "2").expect("the new one is kept");
        assert!(matches!(&before, Before::Left(why) if why.to_string() == "no entry goes"), "{before:?}");
        assert_eq!(read(&kept, TARGET).expect("read"), Some((new, PLAIN)));
    }
}

/// A shortened key must never be taken for the key.
#[test]
fn a_secret_that_lacks_a_part_is_an_error_and_can_be_replaced_and_removed() {
    let broken = || {
        let kept = Kept::new();
        keeps(&kept, &secret(6000), PLAIN, None, "1");
        kept.remove(&format!("{TARGET}:azul-part:1:2")).expect("removed");
        kept
    };
    let kept = broken();
    assert!(read(&kept, TARGET).is_err());
    keeps(&kept, &secret(7000), PLAIN, None, "2");
    assert_eq!(read(&kept, TARGET).expect("read"), Some((secret(7000), PLAIN)));
    let kept = broken();
    remove(&kept, TARGET).expect("removed");
    assert_eq!(kept.names(), Vec::<String>::new());
    for comment in ["parts=1;len=1;version=1", "parts=65;len=1;version=1", "parts=2;len=9999999;version=1", "parts=2;len=3000;version=", "p=1"] {
        let kept = Kept::new();
        kept.write(TARGET, b"a", Some(&format!("{COMMENT_PREFIX}0;{comment}"))).expect("kept");
        assert!(read(&kept, TARGET).is_err(), "{comment}");
    }
}
