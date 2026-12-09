//! The key store of the system as the core's `KeyStore`: the keyring of the device.
//!
//! The core names a seam ([`azworkspace_core::key_store::KeyStore`]) and the app binds it here to
//! `azlin_keyring`, the one place the Azlin apps' keyring is built. A value goes in and comes out as
//! a [`Secret`], which is wiped when it is dropped. A refusal of the keyring is words that name the
//! entry and never its value.

use azul_storage::{
    azul_keyring::azlin_keyring,
    keyring::{Asking, KeyringStore},
};
use azworkspace_core::{
    key_store::KeyStore,
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The keyring of this device. `Asking::User` may show the system's unlock dialog, `Asking::Never`
/// answers a refusal where it would have had to.
pub(crate) struct DeviceKeys {
    asking: Asking,
}

impl DeviceKeys {
    pub(crate) fn new(asking: Asking) -> DeviceKeys {
        DeviceKeys { asking }
    }
}

fn failed(name: &str) -> Words {
    Words::new("azworkspace-key-store-failed").arg("name", name)
}

impl KeyStore for DeviceKeys {
    fn put(&self, name: &str, key: &Secret) -> Outcome<()> {
        azlin_keyring(self.asking).set(name, key.expose()).map_err(|_| failed(name))
    }

    fn get(&self, name: &str) -> Outcome<Option<Secret>> {
        azlin_keyring(self.asking).get(name).map(|found| found.map(Secret::from_string)).map_err(|_| failed(name))
    }

    fn remove(&self, name: &str) -> Outcome<()> {
        azlin_keyring(self.asking).delete(name).map_err(|_| failed(name))
    }
}

#[cfg(test)]
#[path = "ws_keystore_test.rs"]
mod ws_keystore_test;
