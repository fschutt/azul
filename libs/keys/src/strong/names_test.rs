//! The key of the names in the team log, from the device that opens the account to the second person.

use super::check::Expected;
use super::names::{names_ctx, open_names_key, wrap_names_key, NamesKey};
use super::*;
use crate::ids::{AccountId, Epoch};
use crate::seam::SeededEntropy;

const SCHMIDT: AccountId = AccountId::from_bytes([0x5c; 16]);
const LAPTOP: DeviceId = DeviceId::from_bytes([1; 16]);

fn ent(seed: u64) -> SeededEntropy {
    SeededEntropy::from_u64(seed)
}

fn keys(seed: u64) -> StrongKeys {
    StrongKeys::from_bundle(&KeyBundle::generate(&mut ent(seed)).expect("a bundle")).expect("keys")
}

fn public(keys: &StrongKeys) -> StrongPublic {
    keys.public().expect("public halves")
}

/// The key of the names, as Anna's laptop draws it with the account.
fn key_of_the_names() -> NamesKey {
    NamesKey::generate(&SCHMIDT, &mut ent(4)).expect("a key")
}

fn open(envelope: &StrongEnvelope, account: &AccountId, named: &NamesKey, me: &StrongKeys) -> Result<KeyId, StrongError> {
    open_names_key(&Policy::strongest(), envelope, account, &named.id(), me.kem_secret()).map(|key| key.id())
}

#[test]
fn whoever_is_let_in_opens_the_key_of_the_names() {
    let (laptop, bob, mallory) = (keys(1), keys(2), keys(3));
    let (key, to) = (key_of_the_names(), public(&bob).kem);
    let signer = Signer { device: &LAPTOP, keys: &laptop };
    let envelope = wrap_names_key(&Policy::strongest(), &key, &to, &signer, &mut ent(9)).expect("sealed");
    let opened = open_names_key(&Policy::strongest(), &envelope, &SCHMIDT, &key.id(), bob.kem_secret()).expect("opens");
    assert_eq!((opened.account(), opened.id()), (&SCHMIDT, key.id()));
    assert!(opened.secret().ct_eq(key.secret()));
    assert!(matches!(open(&envelope, &SCHMIDT, &key, &mallory), Err(StrongError::Crypto(_))));

    // A server opens it with no key of its own. It checks what stands outside with the public half of Bob.
    let (to, by) = (KeyId::of_kem(&to), public(&laptop).verify);
    let expected = Expected { ctx: &names_ctx(&SCHMIDT, &key.id()), to: &to, signer: &LAPTOP, keys: &by };
    assert_eq!(envelope.check(&Policy::strongest(), &expected), Ok(()));
}

#[test]
fn another_key_than_the_one_in_the_first_entry_is_refused() {
    let (laptop, bob) = (keys(1), keys(2));
    let (key, to) = (key_of_the_names(), public(&bob).kem);
    let another = NamesKey::generate(&SCHMIDT, &mut ent(6)).expect("a key");
    let signer = Signer { device: &LAPTOP, keys: &laptop };
    let made_up = wrap_names_key(&Policy::strongest(), &another, &to, &signer, &mut ent(9)).expect("sealed");
    assert_eq!(open(&made_up, &SCHMIDT, &key, &bob), Err(StrongError::CtxMismatch));

    // An envelope that names the right key on the outside.
    let seal = |inside: &[u8]| {
        let ctx = key.ctx();
        wrap(&Policy::strongest(), &Target { to: &to, ctx: &ctx }, inside, &signer, &mut ent(7)).expect("sealed")
    };
    let swapped = seal(another.secret().expose());
    assert_eq!(open(&swapped, &SCHMIDT, &key, &bob), Err(StrongError::Key(KeyError::BundleMismatch)));
    assert_eq!(open(&seal(&[1; 31]), &SCHMIDT, &key, &bob), Err(StrongError::Malformed("names-key")));

    // The envelope of one account does not open as that of another one.
    let right = seal(key.secret().expose());
    assert_eq!(open(&right, &SCHMIDT, &key, &bob), Ok(key.id()));
    assert_eq!(open(&right, &AccountId::from_bytes([0x5d; 16]), &key, &bob), Err(StrongError::CtxMismatch));
}

#[test]
fn the_id_belongs_to_one_key_of_one_account() {
    let key = key_of_the_names();
    let same_bytes_elsewhere = NamesKey::generate(&AccountId::from_bytes([0x5d; 16]), &mut ent(4)).expect("a key");
    assert!(key.secret().ct_eq(same_bytes_elsewhere.secret()));
    assert_ne!(key.id(), same_bytes_elsewhere.id());
    assert_eq!(key.ctx().to_string(), format!("names/{SCHMIDT}/1/{}", key.id()));
    assert_eq!(key.ctx().epoch, Epoch::FIRST);
}
