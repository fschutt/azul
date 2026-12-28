use azul_crypto::rng::testing::SeqRng;

use super::*;
use crate::fake::FakeEngine;

#[test]
fn the_code_opens_the_file_as_a_person_types_it() {
    let key = FakeEngine::key(1, "Ada <ada@example.org>");
    let limits = Limits::default();
    let made = make(&key, &FakeEngine, &mut SeqRng::counting(200, 256)).unwrap();
    let code = made.code.with(str::to_string);
    assert_eq!((code.len(), code.split('-').count()), (64, 13));
    assert!(!made.file.contains(&code) && !format!("{made:?}").contains(&code));
    assert!(made.file.contains("Address: ada@example.org\r\n") && made.file.contains("-----BEGIN PGP PRIVATE KEY BLOCK-----\r\n"));
    for typed in [code.clone(), code.to_lowercase().replace('-', " "), code.replace('-', "")] {
        let keys = open(made.file.as_bytes(), &typed, &FakeEngine, &limits).unwrap();
        assert_eq!(keys[0].secret.expose(), key.secret.expose());
    }
    // The next code is another one, and it does not open this file.
    let other = make(&key, &FakeEngine, &mut SeqRng::counting(3, 256)).unwrap();
    for wrong in [other.code.with(str::to_string).as_str(), "", "ABCD", &code[..63]] {
        assert_eq!(open(made.file.as_bytes(), wrong, &FakeEngine, &limits).err(), Some(Error::WrongPassphrase), "{wrong}");
    }
}

#[test]
fn a_file_without_a_secret_key_says_so() {
    let key = FakeEngine::key(1, "Ada <ada@example.org>");
    let limits = Limits::default();
    let public = armor::write(Kind::PublicKey, &key.cert.data);
    assert!(matches!(import(public.as_bytes(), None, &FakeEngine, &limits), Err(Error::Malformed(_))));
    assert!(matches!(import(b"hello", None, &FakeEngine, &limits), Err(Error::Malformed(_))));
    assert!(matches!(import(&vec![b'x'; limits.key_file + 1], None, &FakeEngine, &limits), Err(Error::TooLarge { .. })));
    let open = armor::write(Kind::PrivateKey, key.secret.expose());
    assert_eq!(import(open.as_bytes(), None, &FakeEngine, &limits).unwrap().len(), 1);
}
