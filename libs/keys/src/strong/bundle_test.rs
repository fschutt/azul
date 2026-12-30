//! The seeds of a person and of a device: how they are drawn, kept and read again.

use super::*;
use crate::seam::{FailingEntropy, SeededEntropy};

#[test]
fn a_bundle_is_the_bytes_that_were_drawn_and_reads_back() {
    let mut ent = SeededEntropy::from_u64(1);
    let drawn = KeyBundle::generate(&mut ent).expect("a bundle").to_plaintext();
    assert_eq!(ent.drawn(), KeyBundle::LEN);
    let mut bytes = [0u8; KeyBundle::LEN];
    SeededEntropy::from_u64(1).fill(&mut bytes).expect("bytes");
    assert_eq!(drawn.expose(), &bytes, "the seeds are kept in the order in which they are drawn");

    let again = KeyBundle::from_plaintext(drawn.expose()).expect("128 bytes");
    for same in [again.duplicate(), again] {
        assert!(same.to_plaintext().ct_eq(&drawn));
    }
    let other = KeyBundle::generate(&mut SeededEntropy::from_u64(2)).expect("a bundle");
    assert!(!other.to_plaintext().ct_eq(&drawn));
    for length in [0, 1, 31, 32, 64, 127, 129, 160, 256] {
        assert_eq!(KeyBundle::from_plaintext(&vec![7; length]).err(), Some(KeyError::BadPlaintext), "{length} bytes");
    }
}

/// The first seed is the one of the Ed25519 key. The public key of this one is known from elsewhere.
#[test]
fn the_seed_that_signs_is_the_first_one() {
    let mut bytes = [0u8; KeyBundle::LEN];
    for (slot, number) in bytes.iter_mut().zip(1u8..) {
        *slot = number;
    }
    let bundle = KeyBundle::from_plaintext(&bytes).expect("128 bytes");
    let public: String = bundle.signer().verify_key().as_bytes().iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(public, "79b5562e8fe654f94078b112e8a98ba7901f853ae695bed7e0e3910bad049664");
}

/// Anna is in two accounts, with the same phone. No server can see from her keys that both are hers.
#[test]
fn the_keys_of_one_person_in_two_accounts_have_no_part_in_common() {
    let mut ent = SeededEntropy::from_u64(11);
    let publics: Vec<StrongPublic> = (0..3)
        .map(|_| {
            let bundle = KeyBundle::generate(&mut ent).expect("a bundle");
            StrongKeys::from_bundle(&bundle).expect("keys").public().expect("public halves")
        })
        .collect();
    for (one, other) in [(0, 1), (0, 2), (1, 2)] {
        assert_ne!(publics[one].kem, publics[other].kem);
        for (a, b) in publics[one].verify.parts.iter().zip(&publics[other].verify.parts) {
            assert_ne!(a.public, b.public);
        }
    }
}

#[test]
fn a_source_that_fails_gives_no_bundle() {
    for bytes in [0, 31, 32, 63, 64, 127] {
        let made = KeyBundle::generate(&mut FailingEntropy::after(bytes));
        assert_eq!(made.err(), Some(KeyError::Entropy(EntropyError::Exhausted)), "after {bytes} bytes");
    }
    assert!(KeyBundle::generate(&mut FailingEntropy::after(KeyBundle::LEN)).is_ok());
}

/// A check by the compiler. The first implementation fits every type, the second one a type with `Clone`, the third one a
/// type with `==`. When more than one fits, the call below is ambiguous, and this file does not compile.
trait Copied<Which> {
    fn cannot_be_copied_or_compared() {}
}
impl<T: ?Sized> Copied<()> for T {}
impl<T: Clone> Copied<u8> for T {}
impl<T: PartialEq> Copied<u16> for T {}

#[test]
fn no_secret_can_be_copied_by_accident_or_shown() {
    use super::names::NamesKey;
    use super::recovery::{split, ContactShare, ContactsSecret, StrongCode, WayForm, WayKeys, WayOwner};
    use super::space::{first_space_key, SpaceKey};
    use crate::ids::{AccountId, MemberId, SpaceId};

    <KeyBundle as Copied<_>>::cannot_be_copied_or_compared();
    <StrongKeys as Copied<_>>::cannot_be_copied_or_compared();
    <SpaceKey as Copied<_>>::cannot_be_copied_or_compared();
    <NamesKey as Copied<_>>::cannot_be_copied_or_compared();
    <StrongCode as Copied<_>>::cannot_be_copied_or_compared();
    <ContactsSecret as Copied<_>>::cannot_be_copied_or_compared();
    <ContactShare as Copied<_>>::cannot_be_copied_or_compared();
    <WayKeys as Copied<_>>::cannot_be_copied_or_compared();

    // Every byte of every secret here is 0xab, or is made from it, so a printed one would be seen.
    struct Same;
    impl Entropy for Same {
        fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
            out.fill(0xab);
            Ok(())
        }
    }
    let ent = &mut Same;
    let account = AccountId::from_bytes([1; 16]);
    let bundle = KeyBundle::generate(ent).expect("a bundle");
    let secret = ContactsSecret::generate(ent).expect("a secret");
    let share = split(&secret, 2, 3, ent).expect("shares").remove(0);
    let code = StrongCode::generate(ent).expect("a code");
    let owner = WayOwner { account, member: MemberId::from_bytes([2; 16]) };
    let way = WayKeys::of_code(&Policy::strongest(), &code, &owner, WayForm::ForTests).expect("keys");
    let shown = [
        format!("{bundle:?}"),
        format!("{:?}", StrongKeys::from_bundle(&bundle).expect("keys")),
        format!("{:?}", first_space_key(&SpaceId::from_bytes([3; 16]), ent).expect("a key")),
        format!("{:?}", NamesKey::generate(&account, ent).expect("a key")),
        format!("{code:?}"),
        format!("{secret:?}"),
        format!("{share:?}"),
        format!("{way:?}"),
    ];
    for text in shown {
        let text = text.to_lowercase();
        assert!(!text.contains("abab") && !text.contains("171, 171"), "{text}");
        assert!(text.contains("***"), "{text}");
    }
}

#[test]
fn the_errors_say_what_is_wrong() {
    let of_the_source = KeyError::from(EntropyError::Os);
    assert!(std::error::Error::source(&of_the_source).is_some());
    let mut said = std::collections::BTreeSet::new();
    for why in [
        of_the_source,
        KeyError::BadPlaintext,
        KeyError::BundleMismatch,
        KeyError::WrongSpace,
        KeyError::NotNextEpoch,
        KeyError::MissingPrevious,
    ] {
        assert!(said.insert(why.to_string()), "{why}");
    }
}
