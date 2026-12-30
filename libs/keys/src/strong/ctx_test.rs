//! What an envelope says about the key inside: its text, and that no envelope takes the place of another.

use super::check::Expected;
use super::hierarchy::{group_ctx, new_group_key};
use super::names::NamesKey;
use super::person::PersonKey;
use super::request::request_ctx;
use super::space::{first_space_key, next_space_key, DedupChoice, NamedSpaceKey};
use super::*;
use crate::ids::{AccountId, Epoch, GroupId, MemberId, RequestId, SpaceId};
use crate::seam::SeededEntropy;

fn ent(seed: u64) -> SeededEntropy {
    SeededEntropy::from_u64(seed)
}

fn person_key(number: u32, seed: u64) -> PersonKey {
    let bundle = KeyBundle::generate(&mut ent(seed)).expect("a bundle");
    let keys = StrongKeys::from_bundle(&bundle).and_then(|keys| keys.public()).expect("public");
    let epoch = Epoch::new(number).expect("a number");
    PersonKey { epoch, keys }
}

/// Every kind of envelope: what it says about key 1, about key 2, and about another key 2 whose entry was refused.
/// A file request and the names of an account have one key for life: here they are three requests and three accounts.
fn every_kind(to: KeyId) -> Vec<(&'static str, [Ctx; 3])> {
    let (key, older) = (WrapName::Key { epoch: Epoch::FIRST, to }, WrapName::Older { epoch: Epoch::FIRST, to });
    let anna = MemberId::from_bytes([7; 16]);
    let persons = [person_key(1, 1), person_key(2, 2), person_key(2, 3)];
    let sales = GroupId::from_bytes([5; 16]);
    let groups = [(1, 4), (2, 5), (2, 6)].map(|(number, seed)| {
        let (public, _) = new_group_key(STRONG_SUITE, &mut ent(seed)).expect("a key");
        group_ctx(&sales, Epoch::new(number).expect("a number"), &public)
    });
    let first = first_space_key(&SpaceId::from_bytes([9; 16]), &mut ent(7)).expect("a key");
    let next = |seed: u64| next_space_key(&first, DedupChoice::Carry, &mut ent(seed)).expect("a key");
    let spaces = [NamedSpaceKey::of(&first), NamedSpaceKey::of(&next(8)), NamedSpaceKey::of(&next(9))];
    let requests = [(1, 10), (2, 11), (2, 12)].map(|(id, seed)| {
        let (public, _) = new_group_key(STRONG_SUITE, &mut ent(seed)).expect("a key");
        request_ctx(&RequestId::from_bytes([id; 16]), &KeyId::of_kem(&public))
    });
    let names = [(1, 13), (2, 14), (2, 15)].map(|(id, seed)| {
        NamesKey::generate(&AccountId::from_bytes([id; 16]), &mut ent(seed)).expect("a key").ctx()
    });
    vec![
        ("person", persons.clone().map(|named| named.ctx(&anna, &key))),
        ("older-person", persons.map(|named| named.ctx(&anna, &older))),
        ("group", groups),
        ("space", spaces.map(|named| named.ctx(&key))),
        ("older-space", spaces.map(|named| named.ctx(&older))),
        ("request", requests),
        ("names", names),
    ]
}

#[test]
fn an_envelope_of_key_1_does_not_open_and_does_not_pass_as_key_2() {
    // The same laptop has sealed all of them to the same phone. A server puts one in the place of another.
    let policy = Policy::strongest();
    let [laptop, phone] = [21, 22].map(|seed| StrongKeys::from_bundle(&KeyBundle::generate(&mut ent(seed)).expect("a bundle")).expect("keys"));
    let (device, phone_public) = (DeviceId::from_bytes([1; 16]), phone.public().expect("public").kem);
    let (to, signed_by) = (KeyId::of_kem(&phone_public), laptop.public().expect("public").verify);
    let signer = Signer { device: &device, keys: &laptop };
    let kinds = every_kind(to);
    let all: Vec<Ctx> = kinds.iter().flat_map(|(_, ctxs)| *ctxs).collect();
    for (word, ctxs) in &kinds {
        for inside in ctxs {
            assert!(inside.to_string().starts_with(&format!("{word}/")));
            let envelope = wrap(&policy, &Target { to: &phone_public, ctx: inside }, b"a key", &signer, &mut ent(30)).expect("sealed");
            for named in &all {
                let expected = Expected { ctx: named, to: &to, signer: &device, keys: &signed_by };
                let (checked, opened) = (envelope.check(&policy, &expected), unseal(&policy, &envelope, named, phone.kem_secret()));
                if named == inside {
                    assert_eq!(checked, Ok(()), "{named}");
                    assert_eq!(opened.expect("opens").as_slice(), b"a key");
                } else {
                    assert_eq!(checked, Err(StrongError::CtxMismatch), "{inside} as {named}");
                    assert_eq!(opened.err(), Some(StrongError::CtxMismatch), "{inside} as {named}");
                }
            }
            // The words on the outside are changed too: they are signed, and they are bound to what is sealed.
            let named = all.iter().find(|named| *named != inside).expect("another one");
            let mut renamed = envelope.clone();
            renamed.ctx = *named;
            let expected = Expected { ctx: named, to: &to, signer: &device, keys: &signed_by };
            assert!(matches!(renamed.check(&policy, &expected), Err(StrongError::Unverified(_))));
            assert!(matches!(unseal(&policy, &renamed, named, phone.kem_secret()), Err(StrongError::Crypto(_))));
        }
    }
}

#[test]
fn there_is_one_text_for_each_and_every_other_is_refused() {
    let to = KeyId::from_bytes([3; 32]);
    for (_, ctxs) in every_kind(to) {
        for ctx in ctxs {
            let text = ctx.to_string();
            assert_eq!(Ctx::parse(&text), Some(ctx));
            assert!(text.len() <= ctx::CTX_MOST);
        }
    }
    let longest = Ctx { of: Holds::OlderPerson(MemberId::from_bytes([0xff; 16])), epoch: Epoch::new(u32::MAX).expect("a number"), key: to };
    assert!(longest.to_string().len() <= ctx::CTX_MOST);

    let (id, key) = ("ab".repeat(16), "cd".repeat(32));
    assert!(Ctx::parse(&format!("space/{id}/3/{key}")).is_some());
    assert!(Ctx::parse(&format!("request/{id}/1/{key}")).is_some());
    assert!(Ctx::parse(&format!("names/{id}/1/{key}")).is_some());
    for text in [
        String::new(),
        format!("space/{id}/3"),
        format!("space/{id}/3/{key}/"),
        format!("space/{id}/0/{key}"),
        format!("space/{id}/03/{key}"),
        format!("space/{id}/+3/{key}"),
        format!("space/{id}/4294967296/{key}"),
        format!("Space/{id}/3/{key}"),
        format!("chain/{id}/3/{key}"),
        format!("space/{}/3/{key}", id.to_uppercase()),
        format!("space/{id}/3/{}", key.to_uppercase()),
        format!("space/{id}/3/{id}"),
        format!(" space/{id}/3/{key}"),
        format!("member/{id}/key"),
        format!("request/{id}/2/{key}"),
        format!("names/{id}/2/{key}"),
    ] {
        assert_eq!(Ctx::parse(&text), None, "{text}");
    }
}
