//! The settings of the remote providers: which engine a use takes, and the address and model of a provider. No key is here: a key
//! lives in the keyring only.
//!
//! The engine of a use is `local` (the models on this device) until the person picks a provider for that use. Picking is the
//! consent: the page says in plain words that the text leaves the device and goes to that provider, and nothing is sent for a use the
//! person did not pick it for. A value that is not a known provider is `local`.

use crate::remote::{preset, Remote, CUSTOM_ID};

/// What a remote provider may be used for. Each use has its own engine and its own consent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// Sorting mail.
    Mail,
    /// Writing meeting notes.
    Meet,
}

impl Use {
    /// The settings key of the engine of this use.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Use::Mail => "ai_engine_mail",
            Use::Meet => "ai_engine_meet",
        }
    }
}

/// The engine that is the models on this device.
pub const ENGINE_LOCAL: &str = "local";

/// The settings key of the address of a provider (only a custom one uses it).
#[must_use]
pub fn url_key(provider: &str) -> String {
    format!("ai_remote_{provider}_url")
}

/// The settings key of the model name of a provider.
#[must_use]
pub fn model_key(provider: &str) -> String {
    format!("ai_remote_{provider}_model")
}

/// The settings key that says a key is saved in the keyring for a provider (`true`): the key itself is never in the settings.
#[must_use]
pub fn key_saved_key(provider: &str) -> String {
    format!("ai_remote_{provider}_key_saved")
}

/// The name of the keyring entry of a provider's key.
#[must_use]
pub fn keyring_name(provider: &str) -> String {
    format!("ai-remote/{provider}")
}

/// The provider `provider` as the settings say: a preset with the person's model name, or the custom server at the typed address.
/// `None` for an unknown provider or a custom one without an address.
#[must_use]
pub fn remote_of(get: &dyn Fn(&str) -> Option<String>, provider: &str) -> Option<Remote> {
    let typed = |key: String| get(&key).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    if provider == CUSTOM_ID {
        let url = typed(url_key(provider))?;
        let model = typed(model_key(provider)).unwrap_or_default();
        return Some(Remote::custom(&url, &model));
    }
    let mut remote = Remote::from_preset(preset(provider)?);
    if let Some(model) = typed(model_key(provider)) {
        remote.model = model;
    }
    Some(remote)
}

/// The provider this use takes, or `None` for the models on this device (the default).
#[must_use]
pub fn engine_choice(get: &dyn Fn(&str) -> Option<String>, use_: Use) -> Option<Remote> {
    let chosen = get(use_.key())?;
    let chosen = chosen.trim();
    if chosen.is_empty() || chosen == ENGINE_LOCAL {
        return None;
    }
    remote_of(get, chosen)
}

/// Whether the person saved a key for this provider.
#[must_use]
pub fn key_saved(get: &dyn Fn(&str) -> Option<String>, provider: &str) -> bool {
    get(&key_saved_key(provider)).is_some_and(|v| v.trim() == "true")
}

#[cfg(test)]
#[path = "remote_settings_test.rs"]
mod remote_settings_test;
