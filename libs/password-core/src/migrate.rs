//! The upgrade of the earlier vault file (`<uuid>.azkv`, a JSON envelope) to the container: one way,
//! automatic, the same vault.
//!
//! What the upgrade keeps, so that nothing the user set up stops working:
//! - the DATA KEY is the earlier file's vault key, so a device unlock that holds it (the earlier
//!   build kept the vault key in the keychain) still opens the new file
//!   ([`crate::file::Unlock::DataKey`]);
//! - the PASSWORD SLOT is the earlier file's own key wrap, carried over byte for byte with its
//!   Argon2id cost and salt (it is bound the way the earlier file bound it, [`LEGACY_BINDING`]): the
//!   master password opens the new file without the upgrade having needed it, and the upgrade
//!   works from a device unlock as well;
//! - the content, item for item, with the ids, the dates and the history.
//!
//! The caller writes the new file, then keeps the earlier one next to it as a backup (the app puts
//! it at `keys/vaults/<uuid>.azkv.bak`, which no listing takes for a vault) until the user deletes
//! it. A new file that does not read back is an error, and nothing is replaced.

use zeroize::Zeroizing;

use crate::container::{
    Assembly, Container, Limits, Slot, SlotKind, LEGACY_BINDING, PASSWORD_SLOT,
};
use crate::crypto::{key_check, Envelope, SecretKey, VaultError};
use crate::db::{self, VaultData};
use crate::engine::{MemDb, SqlEngine};
use crate::file::{self, FileState};
use crate::model::Vault;
use crate::schema::SCHEMA_VERSION;

/// What opens the earlier file.
pub enum LegacyUnlock<'a> {
    Password(&'a str),
    /// The vault key (what the earlier build kept in the keychain).
    VaultKey(&'a SecretKey),
}

/// Whether `bytes` is an earlier vault file (a JSON envelope), whatever its content.
#[must_use]
pub fn is_legacy(bytes: &[u8]) -> bool {
    bytes.first() == Some(&b'{') && Envelope::parse(bytes).is_ok()
}

/// The earlier vault file `legacy` as a container: the bytes to write, the state and the vault.
pub fn upgrade(
    legacy: &[u8],
    how: LegacyUnlock<'_>,
    now: u64,
    limits: &Limits,
) -> Result<(Vec<u8>, FileState, Vault), VaultError> {
    let envelope = Envelope::parse(legacy)?;
    let key = match how {
        LegacyUnlock::Password(password) => {
            envelope.kdf.check()?;
            limits.free_memory.require(envelope.kdf.memory_kib)?;
            envelope.unwrap_key(password)?
        }
        LegacyUnlock::VaultKey(key) => {
            if key_check(key) != envelope.check {
                return Err(VaultError::WrongKey);
            }
            key.clone()
        }
    };
    let json = envelope.open_data(&key)?;
    let mut vault = Vault::from_json(&json).map_err(VaultError::Corrupt)?;
    vault.id = envelope.id.clone();
    vault.name = envelope.name.clone();
    db::normalize(&mut vault);

    let database = MemDb::empty().map_err(|e| VaultError::Corrupt(e.to_string()))?;
    let data = VaultData {
        vault: vault.clone(),
        ..VaultData::default()
    };
    db::create(&database, &data, now)?;
    let image = Zeroizing::new(
        database
            .image()
            .map_err(|e| VaultError::Corrupt(e.to_string()))?,
    );
    let slot = Slot {
        kind: SlotKind::Password,
        id: PASSWORD_SLOT.to_string(),
        binding: LEGACY_BINDING.to_string(),
        label: String::new(),
        created: now,
        // Any password change since counts as newer than this slot.
        changed: 0,
        kdf: Some(envelope.kdf.clone()),
        key: envelope.key.clone(),
    };
    let container = Container::assemble(
        Assembly {
            id: &envelope.id,
            name: &envelope.name,
            created: vault.created,
            slots: vec![slot],
            schema: SCHEMA_VERSION,
            now,
            revision: 0,
        },
        &key,
        &image,
        limits,
    )?;
    let bytes = container.to_bytes();
    file::verify(&bytes, &key, &vault, limits)?;
    let state = file::state_of(&container, key, &bytes, &vault);
    Ok((bytes, state, vault))
}
