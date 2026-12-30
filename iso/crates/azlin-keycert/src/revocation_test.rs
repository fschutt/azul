use azlin_proto::placement::fixture::{issuer, map_key, map_key_of, root, root_of, vouched};
use azlin_proto::placement::sign::{key_trust, Use, Uses};

use super::*;

const T0: i64 = 1_760_000_000;

fn at(secs: i64) -> UnixSecs<AnyClock> {
    UnixSecs::new(secs)
}

fn stolen() -> SignerId {
    SignerId::from_bytes([0xab; SignerId::LEN])
}

fn word(role: Role, by: &MapKey) -> SignerRevocation {
    SignerRevocation::issue(role, stolen(), at(T0 - 3_600), by).unwrap()
}

/// The text, written by hand: a reader of another program can go by this.
#[test]
fn the_text_has_one_form() {
    let key = map_key(0);
    let word = word(Role::Payments, &key);
    let ab = "ab".repeat(48);
    let hand = format!(
        "azlin-key-revoke-v1\nrole=payments\nkey={ab}\nfrom=1759996400\nvoucher={}\nsig={}\n",
        key.public().map_key_id(),
        b64(&word.sig),
    );
    assert_eq!(word.to_text(), hand);
    assert_eq!(SignerRevocation::parse(&hand), Ok(word));
}

#[test]
fn a_word_of_the_operator_counts() {
    let key = map_key(0);
    let trust = key_trust(Some(&issuer()), &[], &[vouched(&key, T0)]);
    for role in Role::ALL {
        let read = SignerRevocation::parse(&word(role, &key).to_text()).unwrap();
        assert_eq!(read.role, role);
        assert_eq!(read.check(&trust, T0), Ok(()));
    }
}

/// Whoever ends a key of others stops their work, so nobody but the operator can: not with a map key of his own, not with one that signs
/// maps only, and not by changing the word for the payments key into one for the key of the group.
#[test]
fn nobody_else_ends_a_key() {
    let key = map_key(0);
    let trust = key_trust(Some(&issuer()), &[], &[vouched(&key, T0)]);
    let his = map_key_of(&root_of(9), 0, 9);
    let refused = word(Role::Group, &his).check(&trust, T0);
    let voucher = his.public().map_key_id();
    assert_eq!(refused, Err(RestoreSigRefusal::UnknownKey { key: voucher }));

    let maps_only = root().vouch(&key, Uses::of(&[Use::Map]), 0, T0).unwrap();
    let maps_only = key_trust(Some(&issuer()), &[], &[maps_only]);
    let word = word(Role::Payments, &key);
    assert_eq!(
        word.check(&maps_only, T0),
        Err(RestoreSigRefusal::NotItsUse { key_gen: 0 })
    );

    let bad = Err(RestoreSigRefusal::BadSignature { key_gen: 0 });
    let changes: [&dyn Fn(&mut SignerRevocation); 4] = [
        &|word| word.role = Role::Group,
        &|word| word.key = SignerId::from_bytes([1; SignerId::LEN]),
        &|word| word.from = at(0),
        &|word| word.sig.truncate(100),
    ];
    for change in changes {
        let mut changed = word.clone();
        change(&mut changed);
        assert_eq!(changed.check(&trust, T0), bad);
    }
}

#[test]
fn a_text_that_is_not_exact_is_refused() {
    let good = word(Role::Payments, &map_key(0)).to_text();
    let ab = "ab".repeat(48);
    let edited = |find: &str, with: &str| {
        assert_eq!(good.matches(find).count(), 1, "{find}");
        good.replace(find, with)
    };
    for (text, want) in [
        (String::new(), TextError::WrongFormat),
        (edited("revoke-v1", "revoke-v2"), TextError::WrongFormat),
        (edited("role=payments", "role=admin"), TextError::Role),
        (edited("role=payments", "role=Payments"), TextError::Role),
        (edited("role=payments", "role=operator"), TextError::Role),
        (edited("role=payments", "role= payments"), TextError::Role),
        (edited("role=payments\n", ""), TextError::Lines),
        (
            edited("role=payments\n", "role=payments\nrole=payments\n"),
            TextError::Lines,
        ),
        (edited(&ab, &ab[2..]), TextError::Key),
        (edited(&ab, &ab.to_uppercase()), TextError::Lines),
        (edited("from=1759996400", "from=-1"), TextError::From),
        (edited("from=1759996400", "from="), TextError::From),
        (
            edited("from=1759996400", "from=+1759996400"),
            TextError::Lines,
        ),
        (
            edited("from=1759996400", "from=01759996400"),
            TextError::Lines,
        ),
        (edited("voucher=", "voucher=g"), TextError::Voucher),
        (edited("sig=", "sig=!"), TextError::Signature),
        (good.replace('\n', "\r\n"), TextError::WrongFormat),
        (format!("{good}more\n"), TextError::Lines),
        (good.trim_end().to_string(), TextError::Lines),
        ("x".repeat(20_000), TextError::TooLong),
    ] {
        assert_eq!(SignerRevocation::parse(&text), Err(want), "{text}");
    }
}

#[test]
fn a_time_before_1970_makes_no_word() {
    let made = SignerRevocation::issue(Role::Group, stolen(), at(-1), &map_key(0));
    assert_eq!(made, Err(NotIssued::From));
}
