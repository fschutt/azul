//! What the tests share: a cheap Argon2id cost (the tests run in debug builds), a sample vault, a
//! clock and a small deterministic random source.

use crate::container::Limits;
use crate::crypto::KdfParams;
use crate::file::{self, CreateSpec, FileState};
use crate::model::{Field, Item, Kind, PastPassword, Vault};

pub const NOW: u64 = 1_790_000_000;
pub const ID: &str = "5d0f8d4e-6b8e-4c1e-9a43-1f4c2b7e9a10";

pub fn cheap() -> KdfParams {
    KdfParams::with_cost(64, 1, 1).expect("random salt")
}

pub fn limits() -> Limits {
    Limits::standard()
}

/// A small vault of three items (a login with a folder, history and a field, a card, a note).
pub fn sample_vault() -> Vault {
    let mut v = Vault::new("Personal", 100);
    v.id = ID.to_string();
    let mut a = Item::new(Kind::Login, "CodeHost (example)", 100);
    a.username = "dev@example.org".to_string();
    a.password = "q7#Rt!vW2m".to_string();
    a.urls = vec!["https://code.example.org/login".to_string()];
    a.tags = vec!["dev".to_string(), "work".to_string()];
    a.favorite = true;
    a.folder = "Work/Servers".to_string();
    a.fields.push(Field {
        name: "PIN".to_string(),
        value: "1234".to_string(),
        hidden: true,
    });
    a.history.push(PastPassword {
        password: "old-one".to_string(),
        until: 90,
    });
    let mut c = Item::new(Kind::Card, "Bank (card)", 100);
    c.card.number = "4242 4242 4242 4242".to_string();
    c.card.expiry = "09/2028".to_string();
    let mut d = Item::new(Kind::Note, "2FA recovery", 100);
    d.notes = "Recovery codes\nabc-def".to_string();
    v.items = vec![a, c, d];
    // Ids that do not change from call to call, in the order the database reads them back.
    for (n, item) in v.items.iter_mut().enumerate() {
        item.id = format!("00000000-0000-4000-8000-00000000000{n}");
    }
    v
}

pub fn create_file(password: &str, vault: &Vault) -> (Vec<u8>, FileState) {
    file::create(
        CreateSpec {
            id: ID,
            name: &vault.name,
            password,
            kdf: cheap(),
            now: NOW,
        },
        vault,
        &limits(),
    )
    .expect("a new vault file")
}

pub fn unlock_password(bytes: &[u8], password: &str) -> (FileState, Vault) {
    file::unlock(bytes, file::Unlock::Password(password), &limits()).expect("unlocks")
}

/// A xorshift random source: the same bytes on every run.
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}
