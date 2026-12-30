use azul_crypto::rng::OsRng;

use super::*;
use crate::key_store::MemoryKeyStore;

fn key(text: &str) -> Secret {
    Secret::from_string(text.to_string())
}

fn at(store: &dyn KeyStore, name: &str) -> Option<String> {
    store.get(name).unwrap().map(|key| key.expose().to_string())
}

/// A store that says yes and keeps nothing.
struct Forgets(MemoryKeyStore);

impl KeyStore for Forgets {
    fn put(&self, _name: &str, _key: &Secret) -> Outcome<()> {
        Ok(())
    }

    fn get(&self, name: &str) -> Outcome<Option<Secret>> {
        self.0.get(name)
    }

    fn remove(&self, name: &str) -> Outcome<()> {
        self.0.remove(name)
    }
}

#[test]
fn a_key_of_before_is_never_lost() {
    let store = MemoryKeyStore::new();
    let mut made = Vec::new();
    for _ in 0..3 {
        change(&store, &mut OsRng).unwrap();
        made.push(at(&store, SIGNING_KEY_NAME).unwrap());
    }
    let before = keys_before(&store).unwrap();
    // the newest first
    assert_eq!(before.iter().map(|keys| keys_text(keys).expose().to_string()).collect::<Vec<_>>(), [made[1].clone(), made[0].clone()]);
    // the same key takes no second place
    put_aside(&store, &key(&made[0])).unwrap();
    assert_eq!(keys_before(&store).unwrap().len(), 2);
}

#[test]
fn a_full_store_or_one_that_forgets_leaves_the_key_of_today() {
    let store = MemoryKeyStore::new();
    store.put(SIGNING_KEY_NAME, &key("today")).unwrap();
    for name in names_before() {
        store.put(&name, &key(&name)).unwrap();
    }
    assert_eq!(change(&store, &mut OsRng).unwrap_err().key, "azworkspace-new-key-full");
    assert_eq!(at(&store, SIGNING_KEY_NAME).as_deref(), Some("today"));

    let store = Forgets(MemoryKeyStore::new());
    store.0.put(SIGNING_KEY_NAME, &key("today")).unwrap();
    assert_eq!(change(&store, &mut OsRng).unwrap_err().key, "azworkspace-key-store-failed");
}

#[test]
fn a_server_is_done_when_it_took_an_order_of_the_new_key() {
    let mut signing = SigningChange::default();
    signing.came_back(vec!["one".into(), "two".into()], vec!["SHA256:a".into()]);
    // the key of today is still the one that the lost computer has too
    signing.takes("one");
    signing.takes("three");
    assert_eq!((signing.step, signing.still.len()), (Step::Waits, 3));
    signing.gone("three");
    signing.changed();
    signing.takes("one");
    assert_eq!((signing.step, signing.still.clone()), (Step::Changed, vec!["two".to_string()]));
    signing.takes("other");
    assert!(!signing.is_settled());
    signing.gone("two");
    assert!(signing.is_settled() && !signing.is_over(), "the SSH key of the lost computer still opens a server");
    let saved: SigningChange = serde_json::from_str(&serde_json::to_string(&signing).unwrap()).unwrap();
    assert_eq!(saved, signing);
    signing.logins.clear();
    assert!(signing.is_over());
    assert_eq!(signing, SigningChange::default());
    // one that this computer did not know of says later that it still has the old key
    signing.takes("three");
    assert!(signing.is_settled());
    signing.keeps("three");
    signing.keeps("three");
    assert_eq!((signing.step, signing.still.clone()), (Step::Changed, vec!["three".to_string()]));
    signing.takes("three");
    assert!(signing.is_settled());
}

#[test]
fn the_question_is_noted_until_the_new_key_is_there() {
    let dir = azul_storage::testing::TempDir::new("signing-key-back");
    let folder = dir.path().join("workspace");
    assert_eq!(noted(&folder), Noted::No);
    note(&folder).unwrap();
    note(&folder).unwrap();
    assert_eq!(noted(&folder), Noted::CameBack);
    forget(&folder);
    forget(&folder);
    assert_eq!(noted(&folder), Noted::No);
}
