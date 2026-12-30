use azlin_creds::{Scope, Scopes};
use azlin_keys::UnixTime;
use azlin_regbase::{AccountId, DeviceId, MemberId};

use super::*;
use crate::testkit_test::{
    at, claims, credential, key, laptop, nonce, own, TakesAll, LIFE, MEMBER, SERVER_NOW,
};

fn grant() -> Grant {
    Grant::sent(credential(claims(0)), None, at(40), &laptop(), &TakesAll).unwrap()
}

#[test]
fn a_record_comes_back_as_it_was_written() {
    let notice = Some(AccountNotice::Banned {
        closes_on: own()[0].last_seen,
    });
    let written = Grant { notice, ..grant() }.to_record().unwrap();
    let read = Grant::from_record(&written, &laptop()).unwrap();
    assert_eq!(read.credential.to_vec(), credential(claims(0)));
    assert_eq!(read.notice, notice);
    assert_eq!(read.issued, UnixTime::from_secs(SERVER_NOW));
    assert_eq!(read.life, Span::secs(LIFE));
    assert_eq!(read.came, at(40));
    assert_eq!(read.place, claims(0).place);
    assert_eq!(read.nonce, nonce(0));
}

#[test]
fn a_record_that_was_cut_off_is_damaged() {
    let whole = grant().to_record().unwrap();
    for length in 0..whole.len() {
        let read = Grant::from_record(&whole[..length], &laptop());
        assert_eq!(read.unwrap_err(), Damaged, "{length} bytes");
    }
    let longer = [whole.as_slice(), &[0]].concat();
    let read = Grant::from_record(&longer, &laptop());
    assert_eq!(read.unwrap_err(), Damaged);
}

/// A later version of the program may write another record, and an older program finds it.
#[test]
fn a_record_with_another_mark_is_damaged() {
    let mut other = grant().to_record().unwrap();
    other[3] = b'9';
    let read = Grant::from_record(&other, &laptop());
    assert_eq!(read.unwrap_err(), Damaged);
}

/// Two people use one computer, and one folder was copied to the other.
#[test]
fn the_record_of_somebody_else_is_not_taken() {
    let Holder::Key(key) = claims(0).holder else {
        panic!("the credential of the tests names a key");
    };
    let other = Me {
        who: Who::Device {
            device: DeviceId::from_bytes([99; 16]),
            key,
        },
        ..laptop()
    };
    let read = Grant::from_record(&grant().to_record().unwrap(), &other);
    assert_eq!(read.unwrap_err(), Damaged);
}

#[test]
fn a_credential_for_somebody_else_is_not_taken() {
    let other_account = CredentialClaims {
        account: AccountId::from_bytes([99; 16]),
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
        let said = Grant::sent(credential(claims), None, at(0), &laptop(), &TakesAll);
        assert_eq!(said.unwrap_err(), NotTaken::ForSomebodyElse, "{what}");
    }
}

/// An app and a person with a paper code have no device, and their credential names them.
#[test]
fn an_app_takes_its_own_credential_only() {
    let Holder::Key(key) = claims(0).holder else {
        panic!("the credential of the tests names a key");
    };
    let me = |member| Me {
        account: claims(0).account,
        who: Who::App { member, key },
    };
    // It lists no spaces: the servers look up what was given to the app.
    let mine = CredentialClaims {
        device: None,
        scopes: Some(Scopes::new(vec![Scope::AppItself]).unwrap()),
        ..claims(0)
    };
    let mine = credential(mine);
    assert!(Grant::sent(mine.clone(), None, at(0), &me(MEMBER), &TakesAll).is_ok());
    let other = MemberId::from_bytes([99; 16]);
    let said = Grant::sent(mine, None, at(0), &me(other), &TakesAll);
    assert_eq!(said.unwrap_err(), NotTaken::ForSomebodyElse);
    let of_a_device = Grant::sent(credential(claims(0)), None, at(0), &me(MEMBER), &TakesAll);
    assert_eq!(of_a_device.unwrap_err(), NotTaken::ForSomebodyElse);
}

#[test]
fn a_credential_that_is_none_is_not_taken() {
    let ends_at_once = CredentialClaims {
        expires_at: claims(0).issued_at,
        ..claims(0)
    };
    let ended_before = CredentialClaims {
        expires_at: UnixTime::from_secs(SERVER_NOW - 1),
        ..claims(0)
    };
    for bytes in [
        vec![1, 2, 3],
        credential(ends_at_once),
        credential(ended_before),
    ] {
        let said = Grant::sent(bytes, None, at(0), &laptop(), &TakesAll);
        assert_eq!(said.unwrap_err(), NotTaken::Unreadable);
    }
}

#[test]
fn a_log_line_shows_no_credential() {
    let line = format!("{:?}", grant());
    assert!(line.contains("credential_len"), "{line}");
    let bytes = credential(claims(0));
    let part = format!("{:?}", &bytes[bytes.len() - 8..]);
    assert!(!line.contains(part.trim_matches(['[', ']'])), "{line}");
}
