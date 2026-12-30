use azlin_keys::UnixTime;
use azlin_regbase::DeviceId;

use super::*;
use crate::testkit_test::{
    at, claims, credential, granted, key, token, with_key, with_token, FAMILY, LIFE, MEMBER,
    SERVER_NOW,
};

fn grant(me: &Me) -> Grant {
    Grant::of(granted(claims(0), 7), at(0), me).unwrap().0
}

/// Whether the 32 bytes of token number `number` stand somewhere in `bytes`.
fn has_token(bytes: &[u8], number: u8) -> bool {
    bytes.windows(32).any(|part| part == [number; 32])
}

#[test]
fn a_record_comes_back_as_it_was_written() {
    let me = with_token();
    for asked in [Asked::No, Asked::At(at(40))] {
        let read = Record::read(&grant(&me).to_bytes(asked).unwrap(), &me).unwrap();
        assert_eq!(read.asked, asked);
        assert_eq!(read.grant.credential.to_vec(), credential(claims(0)));
        assert_eq!(read.grant.issued, UnixTime::from_secs(SERVER_NOW));
        assert_eq!(read.grant.life, Span::secs(LIFE));
        assert_eq!(read.grant.came, at(0));
        assert_eq!(read.grant.place, claims(0).place);
        let Next::Token { token, ends } = read.grant.next else {
            panic!("the token is gone");
        };
        assert_eq!(token.family(), FAMILY);
        assert_eq!(token.secret().expose(), &[7; 32]);
        assert!(ends.is_some());
    }
}

/// A token that lies on the disk of a device with a key would be a second way in, and nobody would look
/// after it.
#[test]
fn a_device_with_a_key_keeps_no_token() {
    let with_token = grant(&with_token()).to_bytes(Asked::No).unwrap();
    assert!(
        has_token(&with_token, 7),
        "the test looks for the right bytes"
    );
    let with_key = grant(&with_key()).to_bytes(Asked::No).unwrap();
    assert!(!has_token(&with_key, 7));
}

#[test]
fn a_record_that_was_cut_off_is_damaged() {
    let me = with_token();
    let whole = grant(&me).to_bytes(Asked::No).unwrap();
    for length in 0..whole.len() {
        let read = Record::read(&whole[..length], &me);
        assert_eq!(read.unwrap_err(), KeepFault::Damaged, "{length} bytes");
    }
    let longer = [whole.as_slice(), &[0]].concat();
    assert_eq!(Record::read(&longer, &me).unwrap_err(), KeepFault::Damaged);
}

/// It could be the mark of a question that is on its way. To read it as "none" would show the token twice.
#[test]
fn a_mark_that_nobody_wrote_is_damaged() {
    let me = with_token();
    let good = grant(&me).to_bytes(Asked::No).unwrap();
    for (place, byte) in [(12, 2), (12, 255), (20, 1), (0, b'x')] {
        let mut bad = good.to_vec();
        bad[place] = byte;
        assert_eq!(
            Record::read(&bad, &me).unwrap_err(),
            KeepFault::Damaged,
            "byte {place} is {byte}"
        );
    }
}

/// Two people use one computer, and one folder was copied to the other.
#[test]
fn the_record_of_somebody_else_is_not_taken() {
    let bytes = grant(&with_token()).to_bytes(Asked::No).unwrap();
    let other = Me {
        who: Who::WithoutKey {
            device: DeviceId::from_bytes([99; 16]),
        },
        ..with_token()
    };
    assert_eq!(
        Record::read(&bytes, &other).unwrap_err(),
        KeepFault::Damaged
    );
}

#[test]
fn a_credential_for_somebody_else_is_not_taken() {
    let other_account = CredentialClaims {
        account: azlin_regbase::AccountId::from_bytes([99; 16]),
        ..claims(0)
    };
    let other_device = CredentialClaims {
        device: Some(DeviceId::from_bytes([99; 16])),
        ..claims(0)
    };
    let of_an_app = CredentialClaims {
        device: None,
        ..claims(0)
    };
    let other_key = CredentialClaims {
        holder: Holder::Key(key(12).public().id()),
        ..claims(0)
    };
    let of_nobody = CredentialClaims {
        holder: Holder::WhoeverHasIt,
        ..claims(0)
    };
    for (what, claims) in [
        ("account", other_account),
        ("device", other_device),
        ("app", of_an_app),
        ("key", other_key),
        ("no key", of_nobody),
    ] {
        let said = Grant::of(granted(claims, 7), at(0), &with_key());
        assert_eq!(said.unwrap_err(), NotTaken::ForSomebodyElse, "{what}");
    }
}

/// An app and a person with a paper code have no device, and their credential names them.
#[test]
fn an_app_takes_its_own_credential_only() {
    let id = claims(0).holder;
    let Holder::Key(key) = id else {
        panic!("the credential of the tests names a key");
    };
    let me = |member| Me {
        account: claims(0).account,
        who: Who::App { member, key },
    };
    let mine = || CredentialClaims {
        device: None,
        family: None,
        ..claims(0)
    };
    assert!(Grant::of(granted(mine(), 7), at(0), &me(MEMBER)).is_ok());
    let other = azlin_regbase::MemberId::from_bytes([99; 16]);
    let said = Grant::of(granted(mine(), 7), at(0), &me(other));
    assert_eq!(said.unwrap_err(), NotTaken::ForSomebodyElse);
    let of_a_device = Grant::of(granted(claims(0), 7), at(0), &me(MEMBER));
    assert_eq!(of_a_device.unwrap_err(), NotTaken::ForSomebodyElse);
}

#[test]
fn a_credential_that_is_none_is_not_taken() {
    let me = with_key();
    let garbage = RefreshAnswerWire::granted(vec![1, 2, 3], None, None, Vec::new());
    let ends_at_once = CredentialClaims {
        expires_at: claims(0).issued_at,
        ..claims(0)
    };
    let ended_before = CredentialClaims {
        expires_at: UnixTime::from_secs(SERVER_NOW - 1),
        ..claims(0)
    };
    for answer in [garbage, granted(ends_at_once, 7), granted(ended_before, 7)] {
        let said = Grant::of(answer, at(0), &me);
        assert_eq!(said.unwrap_err(), NotTaken::Unreadable);
    }
}

/// The server has spent the old token, so without a new one this device could never ask again.
#[test]
fn a_grant_without_a_token_does_not_help_somebody_who_needs_one() {
    let answer = || RefreshAnswerWire::granted(credential(claims(0)), None, None, Vec::new());
    let said = Grant::of(answer(), at(0), &with_token());
    assert_eq!(said.unwrap_err(), NotTaken::NoToken);
    assert!(Grant::of(answer(), at(0), &with_key()).is_ok());
}

#[test]
fn a_log_line_shows_neither_the_token_nor_the_credential() {
    let me = with_token();
    let line = format!(
        "{:?} {:?}",
        Record::read(&grant(&me).to_bytes(Asked::No).unwrap(), &me).unwrap(),
        token(7),
    );
    assert!(!line.contains("7, 7, 7"), "{line}");
    assert!(line.contains("credential_len"), "{line}");
}
