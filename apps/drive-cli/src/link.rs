//! `/etc/azlin/drive.json`: where the team drive is and how this server signs in. The `drop`
//! member (the public drop key) is not in this file: it is `drop.json`, which the deliver side
//! reads. This file holds the credentials, so the deliver side cannot read it.

use std::{fs, io::Read, path::Path};

use azul_storage::{trust::host_of_url, Credentials};
use serde::Deserialize;
use zeroize::Zeroizing;

/// The version of the link this build reads.
pub const LINK_VERSION: u32 = 1;
/// The most bytes of the link file that are read.
pub const MAX_FILE_BYTES: usize = 1024 * 1024;
/// The most bytes of a credentials file that are read.
pub const MAX_CREDENTIALS_BYTES: usize = 64 * 1024;
/// The longest folder a key is held to, in bytes.
pub const MAX_PREFIX_BYTES: usize = 256;
/// The longest text of a field.
pub const MAX_FIELD_CHARS: usize = 4096;

fn yes() -> bool {
    true
}

fn auto() -> String {
    "auto".to_string()
}

/// An access key. `Debug` shows none of it.
#[derive(Clone, Deserialize)]
pub struct Creds {
    pub access_key_id: String,
    pub secret_access_key: String,
    #[serde(default)]
    pub session_token: Option<String>,
    /// When the key stops working, seconds since 1970 (the file of a refreshed key says it).
    #[serde(default)]
    pub expire: Option<u64>,
}

impl std::fmt::Debug for Creds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Creds")
            .field("expire", &self.expire)
            .finish_non_exhaustive()
    }
}

/// The link.
#[derive(Clone, Debug, Deserialize)]
pub struct DriveLink {
    pub version: u32,
    #[serde(default)]
    pub drive: String,
    pub endpoint: String,
    #[serde(default = "auto")]
    pub region: String,
    pub bucket: String,
    #[serde(default = "yes")]
    pub path_style: bool,
    #[serde(default)]
    pub credentials: Option<Creds>,
    /// A file with the same shape as `credentials`, read again before every pass: whoever
    /// refreshes the 12 hour credentials rewrites this one file.
    #[serde(default)]
    pub credentials_file: Option<String>,
    #[serde(default)]
    pub credentials_expire: Option<u64>,
    /// The folder the key is held to (`backups/web1/`): the backups of this computer go below it.
    /// Empty: the whole drive.
    #[serde(default)]
    pub prefix: String,
    /// What the key may do, as whoever made it says: `wo` only adds new objects. Empty: not said.
    #[serde(default)]
    pub rights: String,
}

fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

impl DriveLink {
    /// Whether the key only adds new objects: nothing of the drive can be listed or read with it.
    #[must_use]
    pub fn only_adds(&self) -> bool {
        self.rights == "wo"
    }

    /// Reads the bytes of `drive.json`.
    ///
    /// # Errors
    ///
    /// A stable code: `link-bad:size`, `link-bad:json`, `link-bad:version` (a newer file is
    /// refused), `link-bad:endpoint` (a password-signed request goes over `https`, or to this
    /// computer), `link-bad:region`, `link-bad:bucket`, `link-bad:prefix`, `link-bad:credentials`.
    pub fn parse(bytes: &[u8]) -> Result<DriveLink, String> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err("link-bad:size".to_string());
        }
        let link: DriveLink =
            serde_json::from_slice(bytes).map_err(|_| "link-bad:json".to_string())?;
        if link.version == 0 || link.version > LINK_VERSION {
            return Err("link-bad:version".to_string());
        }
        let secure = link.endpoint.starts_with("https://")
            || (link.endpoint.starts_with("http://") && host_of_url(&link.endpoint).is_some_and(|host| is_loopback(&host)));
        if !secure
            || link.endpoint.chars().count() > MAX_FIELD_CHARS
            || link
                .endpoint
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
        {
            return Err("link-bad:endpoint".to_string());
        }
        if link.region.trim().is_empty() || link.region.chars().count() > MAX_FIELD_CHARS {
            return Err("link-bad:region".to_string());
        }
        if link.bucket.is_empty()
            || link.bucket.chars().count() > 255
            || link
                .bucket
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || c == '/')
        {
            return Err("link-bad:bucket".to_string());
        }
        let prefix = link.prefix.as_str();
        let folder = prefix.strip_suffix('/').unwrap_or(prefix);
        if !prefix.is_empty()
            && (prefix.len() > MAX_PREFIX_BYTES
                || prefix.chars().any(|c| c.is_control() || matches!(c, '=' | '\\'))
                || folder.split('/').any(|part| matches!(part, "" | "." | "..")))
        {
            return Err("link-bad:prefix".to_string());
        }
        if link.credentials.is_none() && link.credentials_file.is_none() {
            return Err("link-bad:credentials".to_string());
        }
        if link.credentials_file.as_ref().is_some_and(|p| {
            !p.starts_with('/') || p.chars().count() > MAX_FIELD_CHARS || p.contains('\0')
        }) {
            return Err("link-bad:credentials".to_string());
        }
        Ok(link)
    }

    /// The credentials to sign with now, and when they stop working.
    ///
    /// # Errors
    ///
    /// `credentials-missing` (the file is not there or not readable), `link-bad:credentials` (it
    /// does not parse), `credentials-expired` (their time has come).
    pub fn credentials(&self, now: u64) -> Result<(Credentials, Option<u64>), String> {
        let file = self.credentials_file.as_ref().map(|path| read_creds(Path::new(path))).transpose()?;
        self.credentials_from(file.as_deref().map(Vec::as_slice), now)
    }

    /// As [`DriveLink::credentials`], with the bytes of the file that `credentials_file` names: a caller that asks who else can read or change this
    /// file has opened it already.
    ///
    /// # Errors
    ///
    /// `link-bad:credentials` and `credentials-expired`, as there.
    pub fn credentials_from(&self, file: Option<&[u8]>, now: u64) -> Result<(Credentials, Option<u64>), String> {
        let creds = match file {
            Some(bytes) => serde_json::from_slice::<Creds>(bytes).map_err(|_| "link-bad:credentials".to_string())?,
            None => self
                .credentials
                .clone()
                .ok_or_else(|| "link-bad:credentials".to_string())?,
        };
        if creds.access_key_id.is_empty() || creds.secret_access_key.is_empty() {
            return Err("link-bad:credentials".to_string());
        }
        let expire = creds.expire.or(self.credentials_expire);
        if expire.is_some_and(|at| at <= now) {
            return Err("credentials-expired".to_string());
        }
        let mut out = Credentials::new(&creds.access_key_id, &creds.secret_access_key);
        if let Some(token) = creds.session_token.as_ref().filter(|t| !t.is_empty()) {
            out = out.with_session_token(token);
        }
        Ok((out, expire))
    }
}

fn read_creds(path: &Path) -> Result<Zeroizing<Vec<u8>>, String> {
    let file = fs::File::open(path).map_err(|_| "credentials-missing".to_string())?;
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(MAX_CREDENTIALS_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "credentials-missing".to_string())?;
    if bytes.len() > MAX_CREDENTIALS_BYTES {
        return Err("link-bad:credentials".to_string());
    }
    Ok(bytes)
}
