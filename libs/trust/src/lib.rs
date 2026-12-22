//! What the person said about certificates: the `trust` section of the shared config of the Azlin apps
//! (`~/.azlin/config.json`), read.
//!
//! It is a crate of its own so that EVERY program of ours can follow it: the apps through azlin-appkit-config,
//! which re-exports it, and the command lines and libraries with a TLS client of their own (azci, azproxy, the
//! secret stores) through azlin-tls (`azlin_tls::trust`), without the app kit and its storage engine. Before,
//! those had the public roots whatever the file said, so an authority the person had blocked still counted there.
//!
//! No TLS here: the section comes out as PEM text. A file that is there and cannot be understood is an error,
//! and the program then trusts nothing rather than more than the person asked for.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use serde_json::{Map, Value};

/// The environment variable that names another config file (`off` or empty:
/// none).
pub const CONFIG_VAR: &str = "AZLIN_CONFIG";
/// The folder in the home directory.
pub const CONFIG_DIR: &str = ".azlin";
/// The file in it.
pub const CONFIG_FILE: &str = "config.json";

/// Where the shared config lives: `$AZLIN_CONFIG` if it is set (`None` when
/// it says `off` or nothing), else `<home>/.azlin/config.json`; `None`
/// without a home directory.
#[must_use]
pub fn config_path(var: Option<&str>, home: Option<&Path>) -> Option<PathBuf> {
    match var.map(str::trim) {
        Some(v) if v.is_empty() || v.eq_ignore_ascii_case("off") => None,
        Some(v) => Some(PathBuf::from(v)),
        None => home
            .filter(|h| !h.as_os_str().is_empty())
            .map(|h| h.join(CONFIG_DIR).join(CONFIG_FILE)),
    }
}

/// The top level of a config file's text: `None` for an empty one, which is no opinion.
///
/// # Errors
///
/// It is no JSON, or its top level is no object.
pub fn object_of(text: &str) -> Result<Option<Map<String, Value>>, String> {
    // Windows' Notepad puts a byte order mark in front of what it saves; it is not a typo.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.trim().is_empty() {
        return Ok(None);
    }
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(map)) => Ok(Some(map)),
        Ok(_) => Err(String::from("not a config: the top level is not an object")),
        Err(e) => Err(format!("not a config: {e}")),
    }
}

/// What the shared config at [`config_path`] says about certificates: the word every connection of
/// every Azlin program follows. No file: the public roots. What in the section nobody knows (a misspelt
/// key blocks nothing) is said on the standard error stream.
///
/// # Errors
///
/// The file is no config, or a root it names cannot be read: nothing is trusted then, rather than more
/// than the person asked for.
pub fn shared_trust(var: Option<&str>, home: Option<&Path>) -> Result<TrustPems, String> {
    let Some(path) = config_path(var, home) else {
        return Ok(TrustPems::default());
    };
    let broken =
        |why: String| TrustSection::broken(&format!("{}: {why}", path.display())).pems(None, None);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        // A service whose home folder is no folder (`/dev/null`) has no config either.
        Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => {
            return Ok(TrustPems::default());
        }
        Err(e) => return broken(format!("unreadable: {e}")),
    };
    let mut config = match object_of(&text) {
        Ok(Some(config)) => config,
        Ok(None) => return Ok(TrustPems::default()),
        Err(why) => return broken(why),
    };
    let mut problems = Vec::new();
    let section = TrustSection::take(&mut config, &mut problems);
    for problem in problems {
        say_once(format!("[azlin] {}: {problem}", path.display()));
    }
    section.pems(path.parent(), home)
}

/// Writes `line` to the standard error stream the first time it comes: some clients read the section for every request.
fn say_once(line: String) {
    static SAID: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    let mut said = SAID.lock().unwrap_or_else(PoisonError::into_inner);
    if said.len() < 100 && !said.contains(&line) {
        eprintln!("{line}");
        said.insert(line);
    }
}

/// [`shared_trust`] of the person this process runs as: `$AZLIN_CONFIG`, else the file in the home folder. A service has the
/// home folder of its own user.
///
/// # Errors
///
/// As [`shared_trust`], and a variable that is no text.
pub fn trust_of_this_person() -> Result<TrustPems, String> {
    let var = match std::env::var(CONFIG_VAR) {
        Ok(var) => Some(var),
        Err(std::env::VarError::NotPresent) => None,
        Err(why) => return Err(format!("{CONFIG_VAR}: {why}; every TLS connection is refused until it is fixed")),
    };
    shared_trust(var.as_deref(), std::env::home_dir().as_deref())
}

// ---------------------------------------------------------------------------
// Trust: which certificate authorities the apps' TLS connections trust
// ---------------------------------------------------------------------------

/// The key of the trust section.
pub const TRUST_KEY: &str = "trust";
/// The key of the pinned roots in the section.
const PINNED_ROOTS_KEY: &str = "pinned_roots";
/// The key of the distrusted roots in the section.
const DISTRUSTED_ROOTS_KEY: &str = "distrusted_roots";

/// The `trust` section: which certificate authorities every TLS connection of the Azlin apps
/// trusts - azul's (S3 servers, a sync with one) and each app's own (AzMail's IMAP and SMTP) -
/// except to Azlin's own hosts, whose roots are compiled in (`azul_storage::roots`): whoever
/// writes this file would read the drive tokens otherwise. Each entry is a PEM file's path (`~/` for the home folder, else
/// relative to the config's folder) or PEM text itself.
///
/// ```json
/// "trust": {
///   "pinned_roots": ["~/.azlin/roots/company-ca.pem"],
///   "distrusted_roots": ["~/.azlin/roots/emsign-root-ca-g1.pem"]
/// }
/// ```
///
/// `pinned_roots`: only these roots (none: the public roots). `distrusted_roots`: authorities that
/// count no more, matched by their key - the usual hardening when a public authority lost
/// the browsers' trust before the apps' compiled-in roots caught up. A program whose TLS client comes
/// from azlin-tls refuses everything such a key has signed, so an entry may be an intermediate there;
/// azul's own connections take away roots only. Machine-local like the
/// endpoints: the paths are this computer's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrustSection {
    /// `pinned_roots`: PEM files or PEM text; empty: the public roots. A connection to a storage operator takes only
    /// the public ones of them (`azul_storage::trust::public_among`).
    pub pinned_roots: Vec<String>,
    /// `distrusted_roots`: PEM files or PEM text taken out of the set.
    pub distrusted_roots: Vec<String>,
    /// Every other key of the section, as it was read.
    rest: Map<String, Value>,
    /// Why the section cannot be taken as the user meant it (a list that is a text, a root that is
    /// a number, a section that is no object, a config file that is broken): every connection is
    /// refused ([`TrustSection::pems`]) - an unreadable policy is not an empty one, which would
    /// trust the public roots (AZ-CN1). The value itself stays in `rest`, so a write keeps it.
    invalid: Option<String>,
}

/// The `trust` section read into PEM text: what an app makes its `TrustRoots` of.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrustPems {
    /// The pinned roots; `None`: the public roots.
    pub pinned: Option<Vec<String>>,
    /// The distrusted roots.
    pub distrusted: Vec<String>,
}

#[cfg(feature = "roots")]
impl TrustPems {
    /// The roots a connection trusts under this section, PEM, one certificate each: the
    /// pinned roots (else the public ones) without the distrusted ones. azul's
    /// `TrustRoots::certificates`, for a process without libazul (the Bridge, the command
    /// line); an app with libazul hands the same set to `AppConfig::trust_roots`.
    ///
    /// # Errors
    ///
    /// A root that does not parse.
    pub fn certificates_pem(&self) -> Result<Vec<String>, String> {
        use azul_core::tls::TrustRoots;
        let texts = |pems: &[String]| {
            azul_css::StringVec::from_vec(
                pems.iter()
                    .map(|pem| azul_css::AzString::from(pem.clone()))
                    .collect(),
            )
        };
        let roots = match &self.pinned {
            Some(pinned) => TrustRoots::pinned(texts(pinned)),
            None => TrustRoots::public_roots(),
        }
        .with_distrusted(texts(&self.distrusted));
        let certs = roots.certificates()?;
        Ok(certs
            .iter()
            .map(|cert| azul_core::tls::pem_certificate(cert.as_ref()))
            .collect())
    }
}

impl TrustSection {
    /// The trust section of a config file that is no config: it refuses every root.
    #[must_use]
    pub fn broken(why: &str) -> TrustSection {
        TrustSection {
            invalid: Some(format!(
                "the shared config cannot be read ({why}); every TLS connection is refused until \
                 it is fixed"
            )),
            ..TrustSection::default()
        }
    }

    /// Takes the section out of a config's top level. What is no object stays there, so that writing the
    /// file back does not lose it, and refuses every connection.
    pub fn take(config: &mut Map<String, Value>, problems: &mut Vec<String>) -> TrustSection {
        match config.remove(TRUST_KEY) {
            Some(Value::Object(map)) => TrustSection::parse(map, problems),
            Some(other) => {
                problems.push(format!("{TRUST_KEY} is not an object: {other}"));
                let section = TrustSection::not_an_object(&other);
                config.insert(TRUST_KEY.to_string(), other);
                section
            }
            None => TrustSection::default(),
        }
    }

    /// The trust section of a `trust` key that is no object.
    fn not_an_object(found: &Value) -> TrustSection {
        TrustSection {
            invalid: Some(format!(
                "{TRUST_KEY} in the shared config is not an object ({found}); every TLS \
                 connection is refused until it is fixed"
            )),
            ..TrustSection::default()
        }
    }

    /// Whether the file says nothing about trust.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pinned_roots.is_empty() && self.distrusted_roots.is_empty() && self.rest.is_empty()
    }

    /// Why the section is unreadable as the user meant it (every connection is refused then);
    /// `None` for a section that reads.
    #[must_use]
    pub fn invalid(&self) -> Option<&str> {
        self.invalid.as_deref()
    }

    fn parse(mut map: Map<String, Value>, problems: &mut Vec<String>) -> TrustSection {
        let mut invalid: Option<String> = None;
        let mut list =
            |key: &str, map: &mut Map<String, Value>, rest: &mut Map<String, Value>| match map
                .remove(key)
            {
                Some(Value::Array(items)) => {
                    let names: Option<Vec<String>> = items
                        .iter()
                        .map(|item| item.as_str().map(str::to_string))
                        .collect();
                    names.unwrap_or_else(|| {
                        let why = format!("{TRUST_KEY}.{key} holds something not a text");
                        problems.push(why.clone());
                        invalid.get_or_insert(why);
                        rest.insert(key.to_string(), Value::Array(items));
                        Vec::new()
                    })
                }
                Some(Value::Null) | None => Vec::new(),
                Some(other) => {
                    let why = format!("{TRUST_KEY}.{key} is not a list: {other}");
                    problems.push(why.clone());
                    invalid.get_or_insert(why);
                    rest.insert(key.to_string(), other);
                    Vec::new()
                }
            };
        let mut rest = Map::new();
        let pinned_roots = list(PINNED_ROOTS_KEY, &mut map, &mut rest);
        let distrusted_roots = list(DISTRUSTED_ROOTS_KEY, &mut map, &mut rest);
        for key in map.keys() {
            problems.push(format!(
                "{TRUST_KEY}.{key} is no key this version knows and changes nothing (it knows \
                 {PINNED_ROOTS_KEY} and {DISTRUSTED_ROOTS_KEY})"
            ));
        }
        rest.extend(map);
        TrustSection {
            pinned_roots,
            distrusted_roots,
            rest,
            invalid: invalid.map(|why| {
                format!(
                    "the shared config's {why}; every TLS connection is refused until it is fixed"
                )
            }),
        }
    }

    /// The section as the file holds it; `None` when it says nothing.
    #[must_use]
    pub fn to_value(&self) -> Option<Value> {
        if self.is_empty() {
            return None;
        }
        let mut map = self.rest.clone();
        let texts = |items: &[String]| {
            Value::Array(
                items
                    .iter()
                    .map(|item| Value::String(item.clone()))
                    .collect(),
            )
        };
        if !self.pinned_roots.is_empty() {
            map.insert(PINNED_ROOTS_KEY.to_string(), texts(&self.pinned_roots));
        }
        if !self.distrusted_roots.is_empty() {
            map.insert(
                DISTRUSTED_ROOTS_KEY.to_string(),
                texts(&self.distrusted_roots),
            );
        }
        Some(Value::Object(map))
    }

    /// The section's roots as PEM text: each entry's file read (`~/` from `home`, a relative
    /// path from `base`, the config's folder), PEM text taken as it is.
    ///
    /// # Errors
    ///
    /// A file that cannot be read or holds no PEM certificate, named. The app then trusts
    /// nothing rather than more than the user asked for.
    pub fn pems(&self, base: Option<&Path>, home: Option<&Path>) -> Result<TrustPems, String> {
        // A policy nobody could read is not an empty one: refuse before looking at a root.
        if let Some(why) = &self.invalid {
            return Err(why.clone());
        }
        let read = |entry: &String| -> Result<String, String> {
            if entry.contains("-----BEGIN") {
                return Ok(entry.clone());
            }
            let path = match entry.strip_prefix("~/") {
                Some(tail) => home.map_or_else(|| PathBuf::from(entry), |h| h.join(tail)),
                None => {
                    let path = PathBuf::from(entry);
                    match base {
                        Some(base) if path.is_relative() => base.join(path),
                        _ => path,
                    }
                }
            };
            let text = std::fs::read_to_string(&path)
                .map_err(|e| format!("{TRUST_KEY}: {}: {e}", path.display()))?;
            if text.contains("-----BEGIN CERTIFICATE-----") {
                Ok(text)
            } else {
                Err(format!(
                    "{TRUST_KEY}: {} holds no PEM certificate",
                    path.display()
                ))
            }
        };
        let pinned = if self.pinned_roots.is_empty() {
            None
        } else {
            Some(
                self.pinned_roots
                    .iter()
                    .map(read)
                    .collect::<Result<Vec<_>, _>>()?,
            )
        };
        let distrusted = self
            .distrusted_roots
            .iter()
            .map(read)
            .collect::<Result<_, _>>()?;
        Ok(TrustPems { pinned, distrusted })
    }
}

#[cfg(feature = "testing")]
pub mod testing;

#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
