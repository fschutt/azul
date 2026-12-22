//! Where the production release key lives on the owner's computer: one item of the macOS
//! data-protection Keychain that opens for a fingerprint of the set enrolled when it was made
//! (`biometryCurrentSet`), each time it is read. The login password never opens it, it does not
//! leave the computer, and a change of the enrolled fingers ends it (the shares bring it back).
//!
//! macOS gives such an item only to a program signed with a Developer ID that has the Keychain
//! access group in its provisioning profile. Any other build gets [`NOT_ENTITLED`] from the system,
//! and that is an error here: nothing falls back to a file, a variable or the login Keychain.
//! Another system has no store of this kind: there the offline signer signs
//! (`azctl release offline-sign`).

use zeroize::Zeroizing;

use super::out;

/// Whether this system has the store. What a status says without asking for a fingerprint. A test
/// build never has it: a test must not reach the Keychain of the computer it runs on.
pub const BUILT: bool = cfg!(all(target_os = "macos", not(test)));

/// `errSecMissingEntitlement`.
#[cfg(any(target_os = "macos", test))]
const NOT_ENTITLED: i32 = -34018;
/// `errSecItemNotFound`.
#[cfg(any(target_os = "macos", test))]
const NOT_FOUND: i32 = -25300;
/// `errSecUserCanceled`.
#[cfg(any(target_os = "macos", test))]
const CANCELLED: i32 = -128;
/// What was read back is not what was written: no status of the Keychain.
#[cfg(any(target_os = "macos", test))]
const NOT_THE_SAME: i32 = 1;
/// `errSecDuplicateItem`.
#[cfg(any(target_os = "macos", test))]
const DUPLICATE: i32 = -25299;

/// Why there is no store here.
pub const NO_STORE: &str =
    "this computer has no key store that asks for a fingerprint for every signature (macOS has \
     one): the release key signs on the offline signer, `azctl release offline-sign`";

/// The words for a status of the Keychain.
#[cfg(any(target_os = "macos", test))]
fn words(status: i32) -> String {
    match status {
        NOT_ENTITLED => {
            "macOS gives the release key only to an AzCtl signed with the Developer ID and its \
             Keychain access group, and this build is not: sign on the offline signer, `azctl \
             release offline-sign`"
                .into()
        }
        NOT_FOUND => {
            "there is no release key on this computer: `azctl release key new`, or `release key \
             import` from two shares or the next key's export. The item also ends when the \
             enrolled fingerprints change"
                .into()
        }
        CANCELLED => {
            "the fingerprint was not given: nothing was signed and no key was changed".into()
        }
        NOT_THE_SAME => "the Keychain did not give back the key it took: no key was changed".into(),
        DUPLICATE => "a release key is on this computer already: it is not written over".into(),
        other => format!("the Keychain answered with status {other}"),
    }
}

/// The two items of the store, by their account.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Item {
    /// The key this computer signs with.
    Current,
    /// A key on its way in: written, and not yet read back.
    Incoming,
}

/// What the Keychain does for this file, by status. A read asks for the fingerprint, the rest does not.
#[cfg(any(target_os = "macos", test))]
trait Items {
    fn read(&mut self, item: Item) -> Result<Zeroizing<Vec<u8>>, i32>;
    fn write(&mut self, item: Item, text: &[u8]) -> Result<(), i32>;
    fn delete(&mut self, item: Item) -> Result<(), i32>;
    fn there(&mut self, item: Item) -> Result<bool, i32>;
}

/// Removes an item; one that is not there is removed.
#[cfg(any(target_os = "macos", test))]
fn removed(store: &mut dyn Items, item: Item) -> Result<(), i32> {
    match store.delete(item) {
        Err(NOT_FOUND) => Ok(()),
        other => other,
    }
}

/// Keeps `text` as the current key. It goes in beside the key that is there and is read back (the one
/// fingerprint) before that key is touched, so a fingerprint that is not given changes nothing: the
/// old key stays, or there is none as before.
#[cfg(any(target_os = "macos", test))]
fn keep(store: &mut dyn Items, text: &[u8], replace: bool) -> Result<(), i32> {
    if store.there(Item::Current)? {
        if !replace {
            return Err(DUPLICATE);
        }
        // never read back, so never taken for the key
        removed(store, Item::Incoming)?;
    } else if store.there(Item::Incoming)? {
        // an earlier move was cut off: this is the key of this computer, the only copy here
        if !replace {
            return Err(DUPLICATE);
        }
        let key = store.read(Item::Incoming)?;
        store.write(Item::Current, &key)?;
        removed(store, Item::Incoming)?;
    }
    store.write(Item::Incoming, text)?;
    let back = store.read(Item::Incoming);
    if !matches!(&back, Ok(b) if b.as_slice() == text) {
        removed(store, Item::Incoming)?;
        return Err(back.err().unwrap_or(NOT_THE_SAME));
    }
    if let Err(e) = removed(store, Item::Current) {
        removed(store, Item::Incoming)?;
        return Err(e);
    }
    // from here on `Incoming` holds the key, read back and good: the move into its place is taken up by
    // the next read or the next `keep` when it does not end here, so nothing after this is an error
    if store.write(Item::Current, text).is_ok() {
        let _ = removed(store, Item::Incoming);
    }
    Ok(())
}

/// The current key: also one whose move from [`Item::Incoming`] was cut off after the old one went.
#[cfg(any(target_os = "macos", test))]
fn current(store: &mut dyn Items) -> Result<Zeroizing<Vec<u8>>, i32> {
    match store.read(Item::Current) {
        Err(NOT_FOUND) => store.read(Item::Incoming),
        other => other,
    }
}

#[cfg(all(target_os = "macos", not(test)))]
mod store {
    use security_framework::access_control::{ProtectionMode, SecAccessControl};
    use security_framework::passwords::{
        delete_generic_password_options, generic_password, set_generic_password_options,
        AccessControlOptions, PasswordOptions,
    };
    use zeroize::Zeroizing;

    use super::{Item, DUPLICATE, NOT_FOUND};

    const SERVICE: &str = "io.azlin.azctl.release";

    /// The macOS data-protection Keychain.
    pub(super) struct Keychain;

    fn options(item: Item) -> PasswordOptions {
        let account = match item {
            Item::Current => "release-signing-key",
            Item::Incoming => "release-signing-key-incoming",
        };
        let mut o = PasswordOptions::new_generic_password(SERVICE, account);
        o.use_protected_keychain();
        o
    }

    /// The item's attributes are asked for, which needs no fingerprint.
    fn is_there(item: Item) -> Result<bool, i32> {
        use security_framework::item::{ItemClass, ItemSearchOptions};
        let account = match item {
            Item::Current => "release-signing-key",
            Item::Incoming => "release-signing-key-incoming",
        };
        let mut search = ItemSearchOptions::new();
        search
            .class(ItemClass::generic_password())
            .service(SERVICE)
            .account(account)
            .ignore_legacy_keychains()
            .load_attributes(true)
            .limit(1);
        match search.search() {
            Ok(found) => Ok(!found.is_empty()),
            Err(e) if e.code() == NOT_FOUND => Ok(false),
            Err(e) => Err(e.code()),
        }
    }

    impl super::Items for Keychain {
        fn read(&mut self, item: Item) -> Result<Zeroizing<Vec<u8>>, i32> {
            generic_password(options(item))
                .map(Zeroizing::new)
                .map_err(|e| e.code())
        }

        fn write(&mut self, item: Item, text: &[u8]) -> Result<(), i32> {
            // the crate updates an item that is there, value only; here one is never written over
            if is_there(item)? {
                return Err(DUPLICATE);
            }
            // the current fingerprints, on this computer alone, never in a backup or on another one
            let access = SecAccessControl::create_with_protection(
                Some(ProtectionMode::AccessibleWhenPasscodeSetThisDeviceOnly),
                AccessControlOptions::BIOMETRY_CURRENT_SET.bits(),
            )
            .map_err(|e| e.code())?;
            let mut o = options(item);
            o.set_access_control(access);
            o.set_label("Azlin release signing key");
            set_generic_password_options(text, o).map_err(|e| e.code())
        }

        fn delete(&mut self, item: Item) -> Result<(), i32> {
            delete_generic_password_options(options(item)).map_err(|e| e.code())
        }

        fn there(&mut self, item: Item) -> Result<bool, i32> {
            is_there(item)
        }
    }
}

#[cfg(all(target_os = "macos", not(test)))]
fn refused(status: i32) -> anyhow::Error {
    out::err(out::NOT_CONFIGURED, words(status))
}

/// The stored text, for one signature: the system asks for the fingerprint.
///
/// # Errors
/// No store, no key, no fingerprint, or a build macOS does not give it to.
pub fn read() -> anyhow::Result<Zeroizing<String>> {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        let bytes = current(&mut store::Keychain).map_err(refused)?;
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| anyhow::anyhow!("the release key in the Keychain does not read"))?;
        Ok(Zeroizing::new(text.to_string()))
    }
    #[cfg(not(all(target_os = "macos", not(test))))]
    Err(out::err(out::NOT_CONFIGURED, NO_STORE))
}

/// Keeps `text` as the release key ([`keep`]): one fingerprint. Without `replace` a key that is there
/// is an error and stays.
///
/// # Errors
/// As [`read`]: nothing was changed then.
pub fn store(text: &str, replace: bool) -> anyhow::Result<()> {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        keep(&mut store::Keychain, text.as_bytes(), replace).map_err(refused)
    }
    #[cfg(not(all(target_os = "macos", not(test))))]
    {
        let _ = (text, replace);
        Err(out::err(out::NOT_CONFIGURED, NO_STORE))
    }
}

/// Removes the release key from this computer. It is gone unless its shares or its export are kept.
///
/// # Errors
/// No store, or the Keychain refuses.
pub fn forget() -> anyhow::Result<()> {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        for item in [Item::Incoming, Item::Current] {
            removed(&mut store::Keychain, item).map_err(refused)?;
        }
        Ok(())
    }
    #[cfg(not(all(target_os = "macos", not(test))))]
    Err(out::err(out::NOT_CONFIGURED, NO_STORE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_status_says_what_to_do() {
        assert!(words(NOT_ENTITLED).contains("offline-sign"));
        assert!(words(NOT_FOUND).contains("release key import"));
        assert!(words(CANCELLED).contains("nothing was signed"));
        assert!(words(DUPLICATE).contains("not written over"));
        assert!(words(-1).contains("-1"));
    }

    /// A Keychain in memory. `deny`: the read that comes then gets no fingerprint; `cut`: the call with
    /// that number does not happen any more (the computer is off).
    #[derive(Default)]
    struct Fake {
        items: std::collections::BTreeMap<Item, Vec<u8>>,
        deny: bool,
        cut: Option<usize>,
        calls: usize,
        fingerprints: usize,
    }

    impl Fake {
        fn step(&mut self) -> Result<(), i32> {
            self.calls += 1;
            if self.cut.is_some_and(|n| self.calls >= n) {
                return Err(-1);
            }
            Ok(())
        }
    }

    impl Items for Fake {
        fn read(&mut self, item: Item) -> Result<Zeroizing<Vec<u8>>, i32> {
            self.step()?;
            let found = self.items.get(&item).cloned().ok_or(NOT_FOUND)?;
            self.fingerprints += 1;
            if self.deny {
                return Err(CANCELLED);
            }
            Ok(Zeroizing::new(found))
        }
        fn write(&mut self, item: Item, text: &[u8]) -> Result<(), i32> {
            self.step()?;
            if self.items.contains_key(&item) {
                return Err(DUPLICATE);
            }
            self.items.insert(item, text.to_vec());
            Ok(())
        }
        fn delete(&mut self, item: Item) -> Result<(), i32> {
            self.step()?;
            self.items.remove(&item).map(|_| ()).ok_or(NOT_FOUND)
        }
        fn there(&mut self, item: Item) -> Result<bool, i32> {
            self.step()?;
            Ok(self.items.contains_key(&item))
        }
    }

    fn with(old: Option<&[u8]>) -> Fake {
        let mut f = Fake::default();
        if let Some(old) = old {
            f.items.insert(Item::Current, old.to_vec());
        }
        f
    }

    #[test]
    fn a_key_goes_in_with_one_fingerprint_and_a_new_one_never_over_another() {
        let mut f = with(None);
        assert_eq!(keep(&mut f, b"new", false), Ok(()));
        assert_eq!((f.items.len(), f.fingerprints), (1, 1));
        assert_eq!(current(&mut f).unwrap().as_slice(), b"new");
        assert_eq!(keep(&mut f, b"other", false), Err(DUPLICATE));
        assert_eq!(current(&mut f).unwrap().as_slice(), b"new");
        assert_eq!(keep(&mut f, b"other", true), Ok(()));
        assert_eq!(current(&mut f).unwrap().as_slice(), b"other");
        assert_eq!(f.items.len(), 1);
    }

    /// The fingerprint is not given: a computer without a key still has none, one with a key keeps it.
    #[test]
    fn a_fingerprint_that_is_not_given_changes_nothing() {
        for old in [None, Some(&b"old"[..])] {
            let mut f = with(old);
            f.deny = true;
            assert_eq!(keep(&mut f, b"new", old.is_some()), Err(CANCELLED));
            f.deny = false;
            let left: Vec<&[u8]> = f.items.values().map(Vec::as_slice).collect();
            assert_eq!(left, old.into_iter().collect::<Vec<_>>());
        }
    }

    /// The computer goes off at any call of a replacement: afterwards the old key or the new one is
    /// there, never none and never a piece of one.
    #[test]
    fn a_replacement_that_is_cut_off_leaves_one_of_the_two_keys() {
        for cut in 1..20 {
            let mut f = with(Some(b"old"));
            f.cut = Some(cut);
            let done = keep(&mut f, b"new", true).is_ok();
            f.cut = None;
            let now = current(&mut f).unwrap();
            assert!(
                [&b"old"[..], b"new"].contains(&now.as_slice()),
                "cut {cut}: {now:?}"
            );
            assert!(!done || now.as_slice() == b"new");
            // the person runs it again: without the fingerprint nothing is lost, and no new key goes
            // in over the one that is there
            f.deny = true;
            assert!(keep(&mut f, b"third", true).is_err());
            f.deny = false;
            assert_eq!(
                current(&mut f).unwrap(),
                now,
                "cut {cut}: the key that was there"
            );
            assert_eq!(keep(&mut f, b"third", false), Err(DUPLICATE), "cut {cut}");
            assert_eq!(keep(&mut f, b"third", true), Ok(()));
            assert_eq!(current(&mut f).unwrap().as_slice(), b"third");
            assert_eq!(f.items.len(), 1, "cut {cut}");
        }
    }

    /// A computer without such a store has no other one: no file, no variable. Every test build is
    /// one, on macOS too.
    #[test]
    fn without_the_store_nothing_is_kept_and_nothing_is_read() {
        assert!(store("azlin-release-seed-1 x", false).is_err());
        let why = read().unwrap_err().to_string();
        assert!(why.contains("offline-sign"), "{why}");
    }
}
