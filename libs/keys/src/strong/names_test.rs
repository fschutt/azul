//! The key of the names in the team log, from the device that opens the account to the second person.

use super::check::{Expected, SealedBy};
use super::names::{names_ctx, open_names_key, wrap_names_key, NamesKey};
use super::*;
use crate::ids::{AccountId, Epoch};
use crate::seam::SeededEntropy;

const SCHMIDT: AccountId = AccountId::from_bytes([0x5c; 16]);

fn ent(seed: u64) -> SeededEntropy {
    SeededEntropy::from_u64(seed)
}

fn keys(seed: u64) -> StrongKeys {
    StrongKeys::from_bundle(&KeyBundle::generate(&mut ent(seed)).expect("a bundle")).expect("keys")
}

/// The device of Anna that opens the account.
struct Laptop {
    id: DeviceId,
    keys: StrongKeys,
    public: StrongPublic,
}

fn laptop() -> Laptop {
    let keys = keys(1);
    let public = keys.public().expect("public halves");
    Laptop { id: DeviceId::from_bytes([1; 16]), keys, public }
}

impl Laptop {
    fn seals(&self, key: &NamesKey, to: &StrongKeys) -> StrongEnvelope {
        let signer = Signer { device: &self.id, keys: &self.keys };
        let to = to.public().expect("public halves").kem;
        wrap_names_key(&Policy::strongest(), key, &to, &signer, &mut ent(9)).expect("sealed")
    }

    fn by(&self) -> SealedBy<'_> {
        SealedBy { device: &self.id, keys: &self.public.verify }
    }
}

fn open(envelope: &StrongEnvelope, account: &AccountId, by: &SealedBy<'_>, me: &StrongKeys) -> Result<KeyId, StrongError> {
    open_names_key(&Policy::strongest(), envelope, account, by, me.kem_secret()).map(|key| key.id())
}

#[test]
fn whoever_is_let_in_opens_the_key_of_the_names() {
    let (laptop, bob, mallory) = (laptop(), keys(2), keys(3));
    let key = NamesKey::generate(&SCHMIDT, &mut ent(4)).expect("a key");
    let envelope = laptop.seals(&key, &bob);
    let opened = open_names_key(&Policy::strongest(), &envelope, &SCHMIDT, &laptop.by(), bob.kem_secret()).expect("opens");
    assert_eq!((opened.account(), opened.id()), (&SCHMIDT, key.id()));
    assert!(opened.secret().ct_eq(key.secret()));

    // A server has no key of a person. It checks the envelope with the public half of Bob.
    let to = KeyId::of_kem(&bob.public().expect("public halves").kem);
    let ctx = names_ctx(&SCHMIDT, &envelope.ctx().key);
    let expected = Expected { ctx: &ctx, to: &to, signer: &laptop.id, keys: &laptop.public.verify };
    assert_eq!(envelope.check(&Policy::strongest(), &expected), Ok(()));
    assert_eq!(open(&envelope, &SCHMIDT, &laptop.by(), &mallory), Err(StrongError::OtherRecipient));
}

#[test]
fn a_key_that_a_server_made_up_is_refused() {
    let (laptop, bob) = (laptop(), keys(2));
    let key = NamesKey::generate(&SCHMIDT, &mut ent(4)).expect("a key");
    // The server knows the public key of Bob and can seal to it. It cannot sign as the laptop.
    let server = Laptop { id: laptop.id, keys: keys(5), public: keys(5).public().expect("public halves") };
    let forged = server.seals(&key, &bob);
    assert!(matches!(open(&forged, &SCHMIDT, &laptop.by(), &bob), Err(StrongError::Unverified(_))));

    let stranger = SealedBy { device: &DeviceId::from_bytes([2; 16]), keys: &laptop.public.verify };
    assert_eq!(open(&laptop.seals(&key, &bob), &SCHMIDT, &stranger, &bob), Err(StrongError::OtherSigner));
}

#[test]
fn a_key_that_is_not_the_one_on_the_envelope_is_refused() {
    let (laptop, bob) = (laptop(), keys(2));
    let key = NamesKey::generate(&SCHMIDT, &mut ent(4)).expect("a key");
    let other = AccountId::from_bytes([0x5d; 16]);
    assert_eq!(open(&laptop.seals(&key, &bob), &other, &laptop.by(), &bob), Err(StrongError::CtxMismatch));

    // The laptop of somebody who means harm signs an envelope that names one key and has another inside.
    let another = NamesKey::generate(&SCHMIDT, &mut ent(6)).expect("a key");
    let signer = Signer { device: &laptop.id, keys: &laptop.keys };
    let to = bob.public().expect("public halves").kem;
    let seal = |inside: &[u8]| {
        let ctx = key.ctx();
        wrap(&Policy::strongest(), &Target { to: &to, ctx: &ctx }, inside, &signer, &mut ent(7)).expect("sealed")
    };
    let swapped = seal(another.secret().expose());
    assert_eq!(open(&swapped, &SCHMIDT, &laptop.by(), &bob), Err(StrongError::CtxMismatch));
    let short = seal(&[1; 31]);
    assert_eq!(open(&short, &SCHMIDT, &laptop.by(), &bob), Err(StrongError::Malformed("names-key")));
}

#[test]
fn the_id_belongs_to_one_key_of_one_account() {
    let key = NamesKey::generate(&SCHMIDT, &mut ent(4)).expect("a key");
    let same_bytes_elsewhere = NamesKey::generate(&AccountId::from_bytes([0x5d; 16]), &mut ent(4)).expect("a key");
    assert!(key.secret().ct_eq(same_bytes_elsewhere.secret()));
    assert_ne!(key.id(), same_bytes_elsewhere.id());
    assert_eq!(key.ctx().to_string(), format!("names/{SCHMIDT}/1/{}", key.id()));
    assert_eq!(key.ctx().epoch, Epoch::FIRST);
}
