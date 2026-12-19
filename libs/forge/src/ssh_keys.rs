//! The SSH keys of an account: list, add a PUBLIC key, remove one. The key pair itself is made by
//! the system's `ssh-keygen` and its private half never reaches this layer: a text that looks like
//! a private key is refused before anything is sent, and the sentence does not repeat it.

use serde_json::{json, Value};

use crate::error::ForgeError;
use crate::extras::list_page;
use crate::github::{id_text, nonempty, parse_err, text, when, GithubProvider};
use crate::gitlab::GitlabProvider;
use crate::write::{check_numeric_id, check_text, json_request, bare_request, MAX_NAME_LEN};
use crate::transport::ApiMethod;

/// The longest public key text: a 16,384-bit RSA key is under 4 KiB.
pub const MAX_PUBLIC_KEY: usize = 8 * 1024;

/// The key types a forge accepts that this layer lets through. `ssh-mldsa44-ed25519` is the
/// post-quantum hybrid of ML-DSA-44 and Ed25519 (OpenSSH 10.6, draft-ietf-sshm-composite-sigs):
/// GitLab takes it from 19.7 on; a host that does not says so in its own answer.
pub static KEY_TYPES: [&str; 8] = [
    "ssh-mldsa44-ed25519",
    "ssh-ed25519",
    "ssh-rsa",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp384",
    "ecdsa-sha2-nistp521",
    "sk-ssh-ed25519@openssh.com",
    "sk-ecdsa-sha2-nistp256@openssh.com",
];

/// One key of an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshKey {
    pub id: String,
    pub title: String,
    /// The public key text as the host holds it.
    pub key: String,
    /// UTC milliseconds.
    pub created_at: Option<i64>,
    pub expires_at: Option<i64>,
}

/// The one line of a public key (`type base64 [comment]`), trimmed.
///
/// # Errors
///
/// [`ForgeError::Limit`] for a private key (never repeated in the sentence), several lines, an
/// unknown type, or a body that is no base64.
pub fn check_public_key(raw: &str) -> Result<String, ForgeError> {
    if raw.contains("PRIVATE KEY") || raw.trim_start().starts_with("-----") {
        return Err(ForgeError::Limit(String::from(
            "that is a private key; only the public half (the .pub file) is ever sent",
        )));
    }
    let key = raw.trim();
    check_text("the public key", key, MAX_PUBLIC_KEY, true)?;
    if key.contains(['\n', '\r']) || key.chars().any(char::is_control) {
        return Err(ForgeError::Limit(String::from("a public key is one line")));
    }
    let mut parts = key.split_whitespace();
    let kind = parts.next().unwrap_or_default();
    let body = parts.next().unwrap_or_default();
    if !KEY_TYPES.contains(&kind) {
        return Err(ForgeError::Limit(String::from("this is not a kind of public key a forge accepts")));
    }
    let padding = body.bytes().rev().take_while(|b| *b == b'=').count();
    let payload = &body[..body.len() - padding.min(body.len())];
    let base64 = payload.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'));
    if body.len() < 16 || body.len() & 3 != 0 || padding > 2 || !base64 {
        return Err(ForgeError::Limit(String::from("the key text is not a public key")));
    }
    Ok(key.to_string())
}

/// The SSH keys of the signed-in account. Blocking.
pub trait SshKeys {
    /// # Errors
    ///
    /// The door's or host's error; a token without the key scope is [`ForgeError::Forbidden`]
    /// with the scopes the host names.
    fn ssh_keys(&mut self) -> Result<Vec<SshKey>, ForgeError>;

    /// Adds a public key under `title`.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Limit`] for a title or key that cannot be right (before anything is sent).
    fn add_ssh_key(&mut self, title: &str, public_key: &str) -> Result<SshKey, ForgeError>;

    /// Removes a key.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Limit`] for an id that is no number; the host's error.
    fn delete_ssh_key(&mut self, id: &str) -> Result<(), ForgeError>;
}

fn key_from(v: &Value) -> Option<SshKey> {
    Some(SshKey {
        id: id_text(v, "id")?,
        title: text(v, "title").unwrap_or_default(),
        key: nonempty(v, "key")?,
        created_at: when(v, "created_at"),
        expires_at: when(v, "expires_at"),
    })
}

macro_rules! ssh_keys_through_user_keys {
    ($provider:ty) => {
        impl SshKeys for $provider {
            fn ssh_keys(&mut self) -> Result<Vec<SshKey>, ForgeError> {
                let (session, _) = self.parts_mut();
                let (items, _) = list_page(session, "user/keys?per_page=100")?;
                Ok(items.iter().filter_map(key_from).collect())
            }

            fn add_ssh_key(&mut self, title: &str, public_key: &str) -> Result<SshKey, ForgeError> {
                check_text("the key's name", title, MAX_NAME_LEN, true)?;
                let key = check_public_key(public_key)?;
                let request = json_request(ApiMethod::Post, "user/keys", &json!({ "title": title, "key": key }))?;
                let (session, _) = self.parts_mut();
                let reply = session.send(&request)?;
                key_from(&crate::http::json::<Value>(&reply)?).ok_or_else(|| parse_err("key"))
            }

            fn delete_ssh_key(&mut self, id: &str) -> Result<(), ForgeError> {
                check_numeric_id("the key id", id)?;
                let (session, _) = self.parts_mut();
                session.send(&bare_request(ApiMethod::Delete, &format!("user/keys/{id}"))).map(|_| ())
            }
        }
    };
}

ssh_keys_through_user_keys!(GithubProvider);
ssh_keys_through_user_keys!(GitlabProvider);

#[cfg(test)]
#[path = "ssh_keys_test.rs"]
mod ssh_keys_test;
