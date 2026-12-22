//! Keys for servers that make backups: a key of the drive that only adds new objects in one folder
//! (`POST /v1/drives/{id}/keys` with `perms: wo`), the list of a drive's keys, and the two files a
//! server gets, `drive.json` and `credentials.json`, which `azdrive login --from-link drive.json
//! --credentials credentials.json` reads. Whoever takes the files of a burgled server can add a
//! backup, and cannot read, replace or delete one: the storage nodes refuse it, not the client.
//!
//! A drive at another provider has no such call. There the person makes the key at the provider;
//! [`provider_policy`] is the text that limits it.

use azul_storage::{
    config::{DriveEntry, DriveLocation},
    time::parse_iso8601,
};
use zeroize::Zeroizing;

use super::*;

/// The folder every backup host has its own folder in.
pub const BACKUPS: &str = "backups/";
/// The longest name of a host.
pub const HOST_NAME_CHARS: usize = 40;
/// The longest time a key works, in days (the token server's limit).
pub const KEY_DAYS_MAX: u32 = 366;
/// The file that says where the drive is.
pub const LINK_FILE: &str = "drive.json";
/// The file that holds the key.
pub const CREDENTIALS_FILE: &str = "credentials.json";

/// The folder of the host `name`: `backups/web1/`. `None` for a name that is no plain folder name:
/// letters, digits, `.`, `_` and `-`, not starting with a dot. Such a name is the same on every
/// system a backup is ever restored to.
#[must_use]
pub fn host_folder(name: &str) -> Option<String> {
    let name = name.trim();
    let plain = !name.is_empty()
        && name.len() <= HOST_NAME_CHARS
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    plain.then(|| format!("{BACKUPS}{name}/"))
}

/// A key just made: the one time its secret is known. `Debug` shows no secret.
#[derive(Clone)]
pub struct HostKey {
    pub access_key_id: String,
    pub secret_access_key: Zeroizing<String>,
    /// The folder the key is held to.
    pub prefix: String,
    /// When it ends, seconds since 1970; `None` for a key of another provider, which does not say.
    pub expires: Option<u64>,
}

impl fmt::Debug for HostKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostKey")
            .field("access_key_id", &self.access_key_id)
            .field("prefix", &self.prefix)
            .field("expires", &self.expires)
            .finish_non_exhaustive()
    }
}

/// A key of a drive as its list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriveKey {
    pub access_key_id: String,
    /// `rw`, `ro` or `wo`.
    pub rights: String,
    /// The folder it is held to; empty for the whole drive.
    pub prefix: String,
    pub created: Option<u64>,
    pub expires: Option<u64>,
}

impl DriveKey {
    /// The name of the backup host whose key this is: a key that only adds, in a folder of its own.
    #[must_use]
    pub fn host(&self) -> Option<&str> {
        let name = self.prefix.strip_prefix(BACKUPS)?.strip_suffix('/')?;
        (self.rights == "wo" && !name.is_empty() && !name.contains('/')).then_some(name)
    }
}

fn time_of(value: &Value) -> Option<u64> {
    value.as_str().and_then(parse_iso8601)
}

impl<'a> TokenServer<'a> {
    /// A key of the drive that only adds new objects under `prefix`, for `days` days. The token
    /// server has no memory of the request: after a lost answer look at [`TokenServer::drive_keys`]
    /// before asking again.
    ///
    /// # Errors
    ///
    /// The token server's refusal (409 `too_many_keys`, 403 `read_only_unpaid`), no answer, an
    /// answer without a key, and a token server from before such keys: it answers a key with other
    /// rights or no folder, which is taken back at once and never handed out.
    pub fn create_backup_key(
        &self,
        drive_id: &str,
        drive_token: &str,
        prefix: &str,
        days: u32,
    ) -> Result<HostKey, TokenError> {
        self.create_key(drive_id, drive_token, ("wo", prefix), days)
    }

    /// A key of the drive that only reads, for `days` days: what signs the addresses of one link
    /// ([`crate::page_links`]). This computer signs with it and forgets it; the storage keeps it sealed, to check the
    /// signatures. Whoever has an address reads one sealed object with it, until its end or until the key is taken
    /// back.
    ///
    /// # Errors
    ///
    /// As [`TokenServer::create_backup_key`].
    pub fn create_link_key(
        &self,
        drive_id: &str,
        drive_token: &str,
        days: u32,
    ) -> Result<HostKey, TokenError> {
        self.create_key(drive_id, drive_token, ("ro", ""), days)
    }

    /// A key with exactly the rights `perms` in the folder `prefix` (empty: the whole drive).
    fn create_key(
        &self,
        drive_id: &str,
        drive_token: &str,
        (perms, prefix): (&str, &str),
        days: u32,
    ) -> Result<HostKey, TokenError> {
        let path = format!("/v1/drives/{}/keys", check_id(drive_id)?);
        let token = self.token_of(drive_token)?;
        let days = days.clamp(1, KEY_DAYS_MAX);
        let folder = (!prefix.is_empty()).then_some(prefix);
        let body = json!({ "perms": perms, "prefix": folder, "expires_days": days });
        let value = self.call(Method::Post, &path, Some(token), Some(&body))?;
        let text = |name: &str| value[name].as_str().unwrap_or_default().trim().to_string();
        let key = HostKey {
            access_key_id: text("access_key_id"),
            secret_access_key: Zeroizing::new(text("secret_access_key")),
            prefix: text("prefix"),
            expires: time_of(&value["expires_at"]),
        };
        if key.access_key_id.is_empty() || key.secret_access_key.is_empty() {
            return Err(TokenError::Protocol(String::from(
                "the token server answered no key",
            )));
        }
        if text("perms") != perms || key.prefix != prefix {
            // it can do more than it was asked for: nobody gets it
            let what = if perms == "wo" { "add" } else { "read" };
            let taken = self.remove_key(drive_id, drive_token, &key.access_key_id);
            return Err(TokenError::Protocol(match taken {
                Ok(()) => format!("this storage server makes no keys that only {what}"),
                Err(e) => format!(
                    "this storage server makes no keys that only {what}, and the key {} it made was not taken back: {e}",
                    key.access_key_id
                ),
            }));
        }
        Ok(key)
    }

    /// The keys of the drive that work, oldest first, without secrets.
    ///
    /// # Errors
    ///
    /// The token server's refusal or no answer.
    pub fn drive_keys(
        &self,
        drive_id: &str,
        drive_token: &str,
    ) -> Result<Vec<DriveKey>, TokenError> {
        let path = format!("/v1/drives/{}/keys", check_id(drive_id)?);
        let value = self.call(Method::Get, &path, Some(self.token_of(drive_token)?), None)?;
        let Some(keys) = value["keys"].as_array() else {
            return Err(TokenError::Protocol(String::from("the answer has no keys")));
        };
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        Ok(keys
            .iter()
            .map(|k| DriveKey {
                access_key_id: text(&k["access_key_id"]),
                rights: text(&k["perms"]),
                prefix: text(&k["prefix"]),
                created: time_of(&k["created_at"]),
                expires: time_of(&k["expires_at"]),
            })
            .filter(|k| !k.access_key_id.is_empty())
            .collect())
    }

    /// Ends the key `key_id` of the drive. The storage nodes refuse it from their next look at the
    /// control database on. Asked again it is the same: ended.
    ///
    /// # Errors
    ///
    /// The token server's refusal (404 `no_such_key`) or no answer.
    pub fn remove_key(
        &self,
        drive_id: &str,
        drive_token: &str,
        key_id: &str,
    ) -> Result<(), TokenError> {
        let path = format!(
            "/v1/drives/{}/keys/{}",
            check_id(drive_id)?,
            check_id(key_id)?
        );
        self.call_or_null(Method::Delete, &path, Some(self.token_of(drive_token)?), None)?;
        Ok(())
    }
}

/// The two files of a backup host.
#[derive(Clone)]
pub struct HostFiles {
    /// `drive.json`: no secret in it.
    pub link: String,
    /// `credentials.json`: the key.
    pub credentials: Zeroizing<String>,
}

impl fmt::Debug for HostFiles {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostFiles")
            .field("link", &self.link)
            .finish_non_exhaustive()
    }
}

/// A JSON object, one line per field in this order. `azctl key create --backup-host` writes the same
/// two files letter for letter, and a test on each side holds the one written sample.
fn lines(fields: &[(&str, Value)]) -> String {
    let body: Vec<String> = fields
        .iter()
        .map(|(name, value)| format!("  \"{name}\": {value}"))
        .collect();
    format!("{{\n{}\n}}\n", body.join(",\n"))
}

/// The files for the drive `entry` and `key`; `None` for a drive that is no bucket.
#[must_use]
pub fn host_files(entry: &DriveEntry, key: &HostKey) -> Option<HostFiles> {
    let DriveLocation::S3 {
        endpoint,
        region,
        bucket,
        path_style,
        ..
    } = &entry.location
    else {
        return None;
    };
    let link = lines(&[
        ("version", json!(1)),
        ("drive", json!(entry.azlin().unwrap_or_default())),
        ("endpoint", json!(endpoint)),
        ("region", json!(region)),
        ("bucket", json!(bucket)),
        ("path_style", json!(path_style)),
        ("prefix", json!(key.prefix)),
        ("rights", json!("wo")),
    ]);
    let mut fields = vec![
        ("access_key_id", json!(key.access_key_id)),
        ("secret_access_key", json!(key.secret_access_key.as_str())),
    ];
    if let Some(at) = key.expires {
        fields.push(("expire", json!(at)));
    }
    Some(HostFiles {
        link,
        credentials: Zeroizing::new(lines(&fields)),
    })
}

/// The policy of a key at another S3 provider that only adds under `prefix` of `bucket`, in the
/// words of AWS that the others took over. A write over an object cannot be refused there for every
/// provider, so versions belong switched on in the bucket: the page says so beside it.
#[must_use]
pub fn provider_policy(bucket: &str, prefix: &str) -> String {
    let resource = format!("arn:aws:s3:::{bucket}/{prefix}*");
    let policy = json!({
        "Version": "2012-10-17",
        "Statement": [{
            "Effect": "Allow",
            "Action": ["s3:PutObject", "s3:AbortMultipartUpload", "s3:ListMultipartUploadParts"],
            "Resource": resource,
        }],
    });
    serde_json::to_string_pretty(&policy).unwrap_or_default()
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod keys_test;
