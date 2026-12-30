use std::fs;

use azlin_keys::SeededEntropy;
use azlin_regbase::{verify_hello_proof, HelloFrom};

use super::*;
use crate::testdir::TestDir;

fn key() -> ServerKey {
    ServerKey {
        account: AccountId::from_bytes([1; 16]),
        member: MemberId::from_bytes([2; 16]),
        key: DocumentKey::generate(&mut SeededEntropy::from_u64(3)).unwrap(),
    }
}

#[test]
fn the_text_of_a_key_is_read_back() {
    let dir = TestDir::new("server-key");
    let file = dir.join("drive-key");
    fs::write(&file, &*key().to_text()).unwrap();
    let read = ServerKey::read(&file).unwrap();
    assert_eq!((read.account, read.member), (key().account, key().member));
    assert_eq!(read.key.public().id(), key().key.public().id());
}

#[test]
fn a_file_without_a_key_says_why() {
    let dir = TestDir::new("server-key-bad");
    let read = |text: &str| {
        fs::write(dir.join("key"), text).unwrap();
        ServerKey::read(&dir.join("key")).unwrap_err()
    };
    assert_eq!(ServerKey::read(&dir.join("nothing")).unwrap_err(), NoKey::Missing);
    assert_eq!(ServerKey::read(&dir.join(".")).unwrap_err(), NoKey::Unreadable);
    let good = key().to_text();
    let digits = good.split('"').rev().nth(1).unwrap();
    // the key of a bucket, as this program had it before
    assert_eq!(read(r#"{"version":1,"access_key_id":"AK","secret_access_key":"SK"}"#), NoKey::Unfit);
    assert_eq!(read(&good.replace("\"version\":2", "\"version\":3")), NoKey::Unfit);
    assert_eq!(read(&good.replace(digits, &digits[2..])), NoKey::Unfit, "a key that is too short");
    assert_eq!(read(&good.replace(digits, &digits[1..])), NoKey::Unfit, "half a byte");
    assert_eq!(read(&good.replace(digits, &digits.to_uppercase())), NoKey::Unfit);
    assert_eq!(read(&good.replace(&key().member.to_string(), "02")), NoKey::Unfit);
    assert_eq!(read(""), NoKey::Unfit);
}

#[test]
fn nothing_prints_the_key() {
    let shown = format!("{:?}", key());
    let text = key().to_text();
    let digits = text.split('"').rev().nth(1).unwrap();
    assert!(!shown.contains(&digits[4..20]) && shown.contains("***"), "{shown}");
}

/// Before the first credential it says nothing at all. The question for one is signed as the app of the file, for one connection.
#[test]
fn the_server_speaks_as_the_app_of_the_file() {
    let account = Arc::new(ServerAccount::new(key(), ClientVersion::new(1, 0, 0)).unwrap());
    let exporter = Exporter::from_bytes([9; Exporter::LEN]);
    assert!(matches!(account.show(), Show::RenewFirst));
    assert!(account.hello(&exporter).is_err());
    let renews = Renews::of(Arc::clone(&account));
    let first = renews.question(&exporter).unwrap();
    // no answer came, and the next server is asked
    let second = renews.question(&Exporter::from_bytes([8; Exporter::LEN])).unwrap();
    assert_eq!((first.account, second.account), (key().account, key().account));
    let azlin_creds::refresh::RefreshFrom::App { member, .. } = second.from else {
        panic!("{:?}", second.from);
    };
    assert_eq!(member, key().member);
    // the proof of a `hello` names the same app
    let proof = account.session.me().hello(&exporter, Signs::Key(&account.key), &mut OsEntropy).unwrap();
    let from = HelloFrom::App(key().member);
    verify_hello_proof(&from, &key().account, &exporter, &key().key.public().id(), None, &proof).unwrap();
}
