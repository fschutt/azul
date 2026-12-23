use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    account,
    key_store::{KeyStore, MemoryKeyStore},
};

const ACCOUNT: (&str, &str) = ("azlin", account::ACCOUNT_KEY_NAME);

/// An account and its key as the keyring has it.
fn account() -> (account::Account, Secret) {
    let store = MemoryKeyStore::new();
    let made = account::create_now(&store, 1).unwrap();
    let text = store.get(account::ACCOUNT_KEY_NAME).unwrap().unwrap();
    (made, text)
}

/// A file with two keys, its account, and what marks the copies.
fn file(code: &str) -> (RecoveryFile, account::Account, CopyKey) {
    let (made, text) = account();
    let copies = CopyKey::of(&text).unwrap();
    let mut file = RecoveryFile::new(code, &made.key_id, &keys_of_text(&text).unwrap(), &mut OsRng, 7).unwrap();
    for (service, name, secret) in [(ACCOUNT.0, ACCOUNT.1, text.expose()), ("azlin", "ssh-web", "the login of web"), ("io.azlin.azproxy", "control-key", "the key of the pages")] {
        file.keep(service, name, secret, &copies, &mut OsRng).unwrap();
    }
    (file, made, copies)
}

#[test]
fn the_code_brings_back_every_key_and_another_code_none() {
    let code = new_code(&mut OsRng).unwrap();
    let (mut file, made, copies) = file(&code);
    assert!(file.is_of(&made.file.public));
    file.keep("azlin", "ssh-web", "the newer login of web", &copies, &mut OsRng).unwrap();
    // as a person types it
    let typed = code.to_lowercase().replace('-', " ");
    let opened = file.open(&typed, ACCOUNT).unwrap();
    let mut back: Vec<(String, String)> = opened.keys.into_iter().map(|found| (found.name, found.secret.expose().to_string())).collect();
    back.sort();
    assert_eq!(back, [("control-key".to_string(), "the key of the pages".to_string()), ("ssh-web".to_string(), "the newer login of web".to_string())]);
    assert_eq!((keys_of_text(&opened.account).unwrap().verify_keys().bundle_id().to_hex(), opened.broken.len()), (made.key_id, 0));
    assert!(is_same(&code, &typed));
    let other = new_code(&mut OsRng).unwrap();
    assert!(!is_same(&code, &other) && !is_same(&code, "") && !is_same("", ""));
    assert_eq!(file.open(&other, ACCOUNT).unwrap_err().key, "azworkspace-recovery-other-code");
    assert_eq!(file.open("hello", ACCOUNT).unwrap_err().key, "azworkspace-recovery-no-code");
    let text = serde_json::to_string(&file).unwrap();
    assert!(!text.contains("login of web") && !text.contains(code.as_str()));
    file.forget("azlin", "ssh-web");
    assert_eq!((file.has("azlin", "ssh-web"), file.has("io.azlin.azproxy", "control-key")), (false, true));
}

/// Somebody who can write into the folder puts his own key there, to read what is sealed from now on, or takes an older code for the newest one.
#[test]
fn a_file_that_was_changed_is_not_of_the_account() {
    let (file, made, _) = file(&new_code(&mut OsRng).unwrap());
    let (other, text) = account();
    let foreign = RecoveryFile::new(&new_code(&mut OsRng).unwrap(), &other.key_id, &keys_of_text(&text).unwrap(), &mut OsRng, 7).unwrap();
    assert!(!foreign.is_of(&made.file.public));
    for changed in [
        RecoveryFile { key: foreign.key.clone(), ..file.clone() },
        RecoveryFile { key: foreign.key.clone(), signature: foreign.signature.clone(), ..file.clone() },
        RecoveryFile { signature: String::new(), ..file.clone() },
        RecoveryFile { account: other.key_id.clone(), ..file.clone() },
        RecoveryFile { made: 9_999, ..file.clone() },
        RecoveryFile { by_code: foreign.by_code.clone(), ..file.clone() },
    ] {
        assert!(!changed.is_of(&made.file.public));
    }
}

/// One damaged copy keeps nobody from the others, and a key that somebody put there does not come back as one of his.
#[test]
fn a_copy_that_was_changed_or_put_there_is_named_and_the_others_come_back() {
    let code = new_code(&mut OsRng).unwrap();
    let (mut file, _, copies) = file(&code);
    let mallory = CopyKey::of(&account().1).unwrap();
    file.keep("azlin", "ssh-mail", "a login of Mallory", &mallory, &mut OsRng).unwrap();
    let web = file.kept.iter().position(|kept| kept.name == "ssh-web").unwrap();
    file.kept[web].name = "ssh-db".to_string();
    let opened = file.open(&code, ACCOUNT).unwrap();
    assert_eq!(opened.keys.iter().map(|key| key.name.as_str()).collect::<Vec<_>>(), ["control-key"]);
    assert_eq!(opened.broken, ["ssh-db", "ssh-mail"]);
    assert!(!file.holds("azlin", "ssh-db", &copies) && !file.holds("azlin", "ssh-mail", &copies) && file.holds("io.azlin.azproxy", "control-key", &copies));
    file.kept[0].sealed = file.kept[1].sealed.clone();
    assert_eq!(file.open(&code, ACCOUNT).unwrap_err().key, "azworkspace-recovery-failed");
}

#[test]
fn a_file_that_cannot_be_read_stays_and_is_put_aside_for_the_next_one() {
    let dir = TempDir::new("recovery-file");
    assert_eq!((load(dir.path()), put_aside(dir.path(), 5)), (Ok(None), Ok(None)));
    let (file, _, _) = file(&new_code(&mut OsRng).unwrap());
    save(dir.path(), &file).unwrap();
    assert_eq!(load(dir.path()), Ok(Some(file)));
    std::fs::write(dir.path().join(FILE), "{}").unwrap();
    assert_eq!(load(dir.path()).unwrap_err().key, "azworkspace-recovery-not-read");
    for name in ["recovery-until-5.json", "recovery-until-5-1.json"] {
        assert_eq!(put_aside(dir.path(), 5), Ok(Some(name.to_string())));
        assert_eq!(std::fs::read_to_string(dir.path().join(name)).unwrap(), "{}");
    }
    assert!(dir.path().join(FILE).exists());
}

/// Whoever finds the file knows the public half of the code's key. He makes an account of his own and seals its key to that half.
#[test]
fn the_code_opens_no_account_that_somebody_else_sealed_to_it() {
    let code = new_code(&mut OsRng).unwrap();
    let (found, _, _) = file(&code);
    let (his, text) = account();
    let keys = keys_of_text(&text).unwrap();
    for by_code in [found.by_code.clone(), String::new(), "0".repeat(64)] {
        let signature = sig::sign(&Policy::default(), &keys, SIGN_DOMAIN, &message(&his.key_id, &found.key, found.made, &by_code), &mut OsRng).unwrap();
        let mut forged = RecoveryFile { account: his.key_id.clone(), signature: STANDARD.encode(signature.to_bytes()), by_code, kept: Vec::new(), ..found.clone() };
        forged.keep(ACCOUNT.0, ACCOUNT.1, text.expose(), &CopyKey::of(&text).unwrap(), &mut OsRng).unwrap();
        assert!(forged.is_of(&his.file.public), "all that he can make is right");
        assert_eq!(forged.open(&code, ACCOUNT).unwrap_err().key, "azworkspace-recovery-foreign");
    }
}
