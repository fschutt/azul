//! The key of this computer for the phone companion, in the keyring.
//!
//! The rest of the companion holds the key in [`Stored`] and knows nothing of this file. The Threads of `companion_io` call it: what
//! they read gets the key from the keyring ([`fill_in`]), and what they write goes to the disk without it ([`take_out`]). Beside the
//! companion's file, `<name>.identity` refers to the entry (`azul_storage::key_file`). The file of an earlier version held the key;
//! it moves into the keyring at the first look.
//!
//! The keyring is asked quietly: no prompt ever comes from here. It is asked only when this computer has a key, which means that the
//! person has turned the companion on before.

use std::path::{Path, PathBuf};

use azul_storage::{
    key_file::{self, KeyFileError, KeyName, NoKeyring},
    keyring::KeyringStore,
    secret::SecretText,
};

use crate::companion_store::{from_hex_key, to_hex, Stored, KEY_BYTES};

/// The first line of the key's text.
const HEADER: &str = "azreview-companion-key 1";

/// Where the reference to the key of the companion's file `store` is.
#[must_use]
pub fn key_path(store: &Path) -> PathBuf {
    store.with_extension("identity")
}

fn text_of(key: &[u8; KEY_BYTES]) -> SecretText {
    SecretText::new(format!("{HEADER}\nkey={}\n", to_hex(key)))
}

fn key_of(text: &str) -> Option<[u8; KEY_BYTES]> {
    text.strip_prefix(HEADER)?.trim().strip_prefix("key=").and_then(from_hex_key)
}

/// The name of the key in the keyring. Its id is a digest of the key, which tells nothing about it.
fn name_of(text: &str) -> Result<KeyName, String> {
    let key = key_of(text).ok_or("this is no key of the companion")?;
    let id = to_hex(&azul_storage::key_file::public_id("azreview companion", &key));
    Ok(KeyName { item: format!("azreview/companion/{id}"), id })
}

/// Keeps `key` for the companion's file `store`, unless it is kept already.
fn keep(ring: &dyn KeyringStore, store: &Path, key: &[u8; KEY_BYTES]) -> Result<(), String> {
    match key_file::create(ring, &key_path(store), &text_of(key), &name_of) {
        Ok(_) => Ok(()),
        Err(KeyFileError::Exists { .. }) => match read(ring, store)? {
            Some(have) if have == *key => Ok(()),
            _ => Err(format!("{} refers to another key of the companion; it was left as it is", key_path(store).display())),
        },
        Err(why) => Err(why.to_string()),
    }
}

fn read(ring: &dyn KeyringStore, store: &Path) -> Result<Option<[u8; KEY_BYTES]>, String> {
    let loaded = key_file::load(ring, &key_path(store), &name_of).map_err(|e| e.to_string())?;
    Ok(loaded.and_then(|loaded| key_of(loaded.text.expose())))
}

/// The companion's file as the app reads it: `text` with the key of the keyring. The second value is what is written back to the file
/// `store`: the text without the key that an earlier version kept in it.
///
/// # Errors
/// The keyring did not give the key. The companion must not start then, because it would make a new key and every phone would have to
/// be paired again: the text of the error goes with a file that says "off".
pub fn fill_in(ring: &dyn KeyringStore, store: &Path, text: &str) -> Result<(String, Option<String>), (String, String)> {
    let (mut stored, _) = Stored::parse(text);
    match stored.key() {
        Some(key) => match keep(ring, store, &key) {
            Ok(()) => Ok((text.to_string(), Some(stored.without_key().to_json()))),
            // it stays where it is, and the next start tries again
            Err(_) => Ok((text.to_string(), None)),
        },
        None => match read(ring, store) {
            Ok(None) => Ok((text.to_string(), None)),
            Ok(Some(key)) => {
                stored.set_key(key);
                Ok((stored.to_json(), None))
            }
            Err(why) => {
                stored.enabled = false;
                Err((stored.to_json(), why))
            }
        },
    }
}

/// What goes to the disk of the companion's `text`: the text without the key, and the key is in the keyring. `before` is what the
/// file holds now.
///
/// # Errors
/// The keyring did not take the key. The text is still to be written: it keeps a key that the file `before` had (an earlier version
/// put it there, and it is the only copy), and has no key that is new.
pub fn take_out(ring: &dyn KeyringStore, store: &Path, before: Option<&str>, text: &str) -> (String, Result<(), String>) {
    let (stored, _) = Stored::parse(text);
    let Some(key) = stored.key() else { return (stored.to_json(), Ok(())) };
    match keep(ring, store, &key) {
        Ok(()) => (stored.without_key().to_json(), Ok(())),
        Err(why) if before.is_some_and(|before| Stored::parse(before).0.key() == Some(key)) => (stored.to_json(), Err(why)),
        Err(why) => (stored.without_key().to_json(), Err(why)),
    }
}

/// The keyring the Threads ask: the one of the Azlin apps, quietly. A test build has none.
#[must_use]
pub fn ring() -> std::sync::Arc<dyn KeyringStore> {
    if cfg!(test) {
        std::sync::Arc::new(NoKeyring)
    } else {
        azul_storage_azul::azul_keyring::AppKeyrings::opened_for("the phone companion the person turned on").background()
    }
}

#[cfg(test)]
#[path = "companion_key_test.rs"]
mod companion_key_test;
