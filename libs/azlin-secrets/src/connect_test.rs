use std::path::Path;

use super::*;
use crate::{test_folder, Access, HttpRequest, HttpResponse, MemoryKeyring, Transport};

/// A transport that must not be used.
struct Silent;

impl Transport for Silent {
    fn http(&self, _: &HttpRequest) -> std::result::Result<HttpResponse, String> {
        panic!("the server was asked");
    }

    fn sqlite(&self, _: &Path, _: &[String]) -> std::result::Result<Vec<String>, String> {
        panic!("the database was asked");
    }
}

/// `{"org_id":17}`
const ACCOUNT: &str = "eyJhbGciOiJSUzI1NiJ9.eyJvcmdfaWQiOjE3fQ.c2ln";
/// `{"a":"rw","id":"x"}`
const DATABASE: &str = "eyJhbGciOiJFZERTQSJ9.eyJhIjoicnciLCJpZCI6IngifQ.c2ln";

#[test]
fn an_account_token_is_refused_before_anything_is_sent() {
    assert!(is_account_token(ACCOUNT));
    assert!(!is_account_token(DATABASE));
    assert!(!is_account_token("not-a-jwt"));
    let root = test_folder("connect-account");
    let keyring = Box::new(MemoryKeyring::default());
    let mut secrets = Secrets::open_with(&root, keyring, Box::new(Silent)).expect("open");
    assert_eq!(
        secrets.connect(
            "team",
            StoreKind::Libsql,
            "libsql://x.example.com",
            Some(Zeroizing::new(ACCOUNT.to_string())),
        ),
        Err(SecretsError::AccountToken)
    );
    assert_eq!(secrets.stores().len(), 1);
    assert!(!root.exists());
}

#[test]
fn stores_are_added_switched_and_deleted() {
    let root = test_folder("connect-stores");
    let mut secrets =
        Secrets::open(&root, Box::new(MemoryKeyring::default())).expect("open");
    assert_eq!(secrets.delete_store(LOCAL_STORE), Err(SecretsError::BuiltInStore));
    assert_eq!(secrets.delete_store("nope"), Err(SecretsError::NotFound));
    let file = root.join("other.db");
    assert_eq!(
        secrets.connect_local("other", &file, "io.azlin.ci.other"),
        Ok(Access::ReadWrite)
    );
    assert_eq!(
        secrets.connect("other", StoreKind::Azlin, "", None),
        Err(SecretsError::Exists)
    );
    assert_eq!(secrets.active(), LOCAL_STORE, "connecting does not switch");
    assert_eq!(secrets.switch("other"), Ok(()));
    assert_eq!(secrets.delete_store("other"), Err(SecretsError::ActiveStore));
    assert_eq!(secrets.switch(LOCAL_STORE), Ok(()));
    secrets.caps.stores = 2;
    assert_eq!(
        secrets.connect("third", StoreKind::Azlin, "", None),
        Err(SecretsError::TooMany { max: 2 })
    );
    assert_eq!(secrets.delete_store("other"), Ok(()));
    assert_eq!(secrets.switch("other"), Err(SecretsError::NotFound));
    assert_eq!(secrets.stores().len(), 1);
}

#[test]
fn bad_stores_are_refused() {
    let root = test_folder("connect-bad");
    let mut secrets =
        Secrets::open_with(&root, Box::new(MemoryKeyring::default()), Box::new(Silent))
            .expect("open");
    let token = || Some(Zeroizing::new("t".to_string()));
    assert_eq!(
        secrets.connect("a b", StoreKind::Vault, "https://v.example.com", token()),
        Err(SecretsError::BadName)
    );
    assert_eq!(
        secrets.connect("v", StoreKind::Vault, "http://v.example.com", token()),
        Err(SecretsError::BadAddress)
    );
    assert_eq!(
        secrets.connect("v", StoreKind::Vault, "https://v.example.com", None),
        Err(SecretsError::TokenRejected)
    );
    assert_eq!(
        secrets.connect(LOCAL_STORE, StoreKind::Azlin, "", None),
        Err(SecretsError::Exists)
    );
}
