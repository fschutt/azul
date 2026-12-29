//! The stores that are SQL databases: the local file, and libsql over its HTTP API
//! (`/v2/pipeline`). The values in them are sealed.

use std::path::PathBuf;

use serde_json::{json, Value as Json};
use zeroize::Zeroizing;

use crate::{
    seal, secrets::Backend, seen::{Known, Seen}, stores::private_folder, Access, HttpRequest, Keyring, Result, Scope,
    SecretInfo, SecretsError, Transport, VersionInfo,
};

/// The table, as the real database has it. A database that has one keeps its own.
const TABLE: &str = "CREATE TABLE IF NOT EXISTS secrets(\
    scope TEXT NOT NULL CHECK(scope IN ('org','repo','env','runner')), \
    target TEXT NOT NULL DEFAULT '', name TEXT NOT NULL, version INTEGER NOT NULL DEFAULT 1, \
    sealed BLOB NOT NULL, \
    created_at INTEGER NOT NULL DEFAULT (CAST(strftime('%s','now') AS INTEGER)), \
    PRIMARY KEY(scope, target, name, version))";

/// `created_at` in seconds, whether the table keeps a number or a date.
const CREATED: &str = "coalesce(CASE typeof(created_at) WHEN 'integer' THEN created_at \
                       ELSE CAST(strftime('%s', created_at) AS INTEGER) END, 0)";

pub(crate) enum Database {
    File(PathBuf),
    Server { url: String, token: Zeroizing<String>, seen: Seen },
}

/// An SQL string literal.
fn text(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let digit = |c: u8| (c as char).to_digit(16);
    text.as_bytes()
        .chunks(2)
        .map(|pair| match pair {
            [high, low] => Some((digit(*high)? * 16 + digit(*low)?) as u8),
            _ => None,
        })
        .collect()
}

fn number(text: &str) -> Result<u64> {
    text.parse().map_err(|_| SecretsError::Damaged)
}

/// The rows (first column) of a `/v2/pipeline` answer.
fn rows(answer: &str) -> Result<Vec<String>> {
    let answer: Json = serde_json::from_str(answer)
        .map_err(|_| SecretsError::Other("the server did not answer JSON".into()))?;
    let results = answer["results"]
        .as_array()
        .ok_or_else(|| SecretsError::Other("the server answered without results".into()))?;
    let mut values = Vec::new();
    for result in results {
        if result["type"] == "error" {
            let why = result["error"]["message"].as_str().unwrap_or("unknown error");
            return Err(SecretsError::Other(why.to_string()));
        }
        for row in result["response"]["result"]["rows"].as_array().into_iter().flatten() {
            if let Some(value) = row[0]["value"].as_str() {
                values.push(value.to_string());
            }
        }
    }
    Ok(values)
}

fn which(scope: &Scope, name: &str) -> String {
    format!(
        "scope = {} AND target = {} AND name = {}",
        text(scope.kind()),
        text(scope.target()),
        text(name)
    )
}

/// What a sealed value is bound to.
fn context(scope: &Scope, name: &str, version: u64) -> String {
    format!(
        "azlin-secrets/1/{}/{}/{name}/{version}",
        scope.kind(),
        scope.target()
    )
}

/// A database with its root key.
pub(crate) struct Sealed<'a> {
    pub database: Database,
    pub key_id: String,
    pub keyring: &'a dyn Keyring,
    pub transport: &'a dyn Transport,
}

impl Sealed<'_> {
    /// Whether there is anything to read: a local file is made by the first write.
    fn exists(&self) -> bool {
        match &self.database {
            Database::File(file) => file.exists(),
            Database::Server { .. } => true,
        }
    }

    /// The statements in order. A server goes on after one that fails, so statements that
    /// depend on each other are written as one.
    fn run(&self, statements: &[String]) -> Result<Vec<String>> {
        match &self.database {
            Database::File(file) => self
                .transport
                .sqlite(file, statements)
                .map_err(SecretsError::Other),
            Database::Server { url, token, .. } => {
                let mut requests: Vec<Json> = statements
                    .iter()
                    .map(|sql| json!({"type": "execute", "stmt": {"sql": sql}}))
                    .collect();
                requests.push(json!({"type": "close"}));
                let answer = self
                    .transport
                    .http(&HttpRequest {
                        method: "POST",
                        url: format!("{url}/v2/pipeline"),
                        headers: vec![
                            ("Authorization", format!("Bearer {}", token.as_str())),
                            ("Content-Type", "application/json".to_string()),
                        ],
                        body: Some(json!({ "requests": requests }).to_string()),
                    })
                    .map_err(|_| SecretsError::Unreachable)?;
                match answer.status {
                    200..=299 => rows(&answer.body),
                    401 | 403 => Err(SecretsError::TokenRejected),
                    status => Err(SecretsError::Other(format!("the server answered {status}"))),
                }
            }
        }
    }

    /// The row of the highest version that the database shows, opened.
    fn newest(&self, scope: &Scope, name: &str) -> Result<Option<(u64, Zeroizing<String>)>> {
        if !self.exists() {
            return Ok(None);
        }
        let rows = self.run(&[format!(
            "SELECT version || ' ' || hex(sealed) FROM secrets WHERE {} \
             ORDER BY version DESC LIMIT 1",
            which(scope, name)
        )])?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        let (version, sealed) = row.split_once(' ').ok_or(SecretsError::Damaged)?;
        let version = number(version)?;
        let sealed = unhex(sealed).ok_or(SecretsError::Damaged)?;
        let key = self
            .root_key()?
            .ok_or_else(|| SecretsError::MissingKey(self.key_id.clone()))?;
        let value = seal::open(&key, &context(scope, name, version), &sealed)
            .map_err(|_| SecretsError::Damaged)?;
        let value = std::str::from_utf8(&value).map_err(|_| SecretsError::Damaged)?;
        Ok(Some((version, Zeroizing::new(value.to_string()))))
    }

    /// What this machine knows of a secret on a server. Nobody but the person changes a file of theirs, so nothing is remembered of one.
    fn known(&self, scope: &Scope, name: &str) -> Result<Known> {
        match &self.database {
            Database::File(_) => Ok(Known::Nothing),
            Database::Server { seen, .. } => seen.known(scope, name),
        }
    }

    fn can_read(&self) -> Result<()> {
        self.run(&["SELECT count(*) FROM secrets".to_string()]).map(|_| ())
    }

    fn root_key(&self) -> Result<Option<seal::RootKey>> {
        let Some(stored) = self.keyring.get(&self.key_id)? else {
            return Ok(None);
        };
        let key = std::str::from_utf8(&stored)
            .ok()
            .and_then(unhex)
            .and_then(|b| <[u8; 32]>::try_from(b).ok())
            .ok_or(SecretsError::Damaged)?;
        Ok(Some(Zeroizing::new(key)))
    }

    /// The root key, made by the first write to an empty store.
    fn root_key_to_write(&self) -> Result<seal::RootKey> {
        if let Some(key) = self.root_key()? {
            return Ok(key);
        }
        let count = self.run(&["SELECT count(*) FROM secrets".to_string()])?;
        if count.first().is_none_or(|c| c != "0") {
            return Err(SecretsError::MissingKey(self.key_id.clone()));
        }
        let key = seal::new_root_key()
            .ok_or_else(|| SecretsError::Other("no random numbers".into()))?;
        let stored = Zeroizing::new(hex(&*key));
        self.keyring.put(&self.key_id, stored.as_bytes())?;
        // a key the keyring did not keep would lose every value sealed with it
        match self.root_key()? {
            Some(kept) if *kept == *key => Ok(key),
            _ => Err(SecretsError::Other("the keyring did not keep the new key".into())),
        }
    }
}

impl Backend for Sealed<'_> {
    fn prepare(&self) -> Result<()> {
        if let Database::File(file) = &self.database {
            if let Some(folder) = file.parent() {
                private_folder(folder).map_err(|e| SecretsError::Other(e.to_string()))?;
            }
        }
        self.run(&[TABLE.to_string()]).map(|_| ())
    }

    fn list(&self, most: usize) -> Result<Vec<SecretInfo>> {
        if !self.exists() {
            return Ok(Vec::new());
        }
        // the row of the highest version of each secret, joined by its key: every engine reads the other columns from that row
        let rows = self.run(&[format!(
            "SELECT s.scope || ' ' || CASE s.target WHEN '' THEN '-' ELSE s.target END || ' ' \
             || s.name || ' ' || s.version || ' ' || {CREATED} \
             FROM secrets s JOIN (SELECT scope, target, name, max(version) AS top FROM secrets GROUP BY scope, target, name) m \
             ON s.scope = m.scope AND s.target = m.target AND s.name = m.name AND s.version = m.top LIMIT {most}"
        )])?;
        rows.iter()
            .map(|row| {
                let [kind, target, name, version, created] = row.split(' ').collect::<Vec<_>>()[..]
                else {
                    return Err(SecretsError::Damaged);
                };
                Ok(SecretInfo {
                    scope: Scope::from_parts(kind, target).ok_or(SecretsError::Damaged)?,
                    name: name.to_string(),
                    version: number(version)?,
                    created_at: number(created)?,
                })
            })
            .collect()
    }

    fn versions(&self, scope: &Scope, name: &str) -> Result<Vec<VersionInfo>> {
        if !self.exists() {
            return Ok(Vec::new());
        }
        let rows = self.run(&[format!(
            "SELECT version || ' ' || {CREATED} FROM secrets WHERE {} ORDER BY version DESC",
            which(scope, name)
        )])?;
        rows.iter()
            .map(|row| {
                let (version, created) = row.split_once(' ').ok_or(SecretsError::Damaged)?;
                Ok(VersionInfo { version: number(version)?, created_at: number(created)? })
            })
            .collect()
    }

    fn other_spellings(&self, repository: &str) -> Result<Vec<String>> {
        if !self.exists() {
            return Ok(Vec::new());
        }
        let (same, small) = (text(repository), text(&repository.to_ascii_lowercase()));
        self.run(&[format!("SELECT DISTINCT target FROM secrets WHERE scope = 'repo' AND target <> {same} AND lower(target) = {small} ORDER BY target")])
    }

    fn read(&self, scope: &Scope, name: &str) -> Result<Option<(u64, Zeroizing<String>)>> {
        let found = self.newest(scope, name)?;
        if let Database::Server { seen, .. } = &self.database {
            seen.judge(scope, name, found.as_ref().map(|(version, _)| *version))?;
        }
        Ok(found)
    }

    fn write(&self, scope: &Scope, name: &str, current: u64, value: &str) -> Result<Option<u64>> {
        let key = self.root_key_to_write()?;
        // a number that was used once is not used again, also when the server shows no row with it: an old value would fit it
        let version = current.max(self.known(scope, name)?.version()).checked_add(1).ok_or(SecretsError::Damaged)?;
        let sealed = seal::seal(&key, &context(scope, name, version), value.as_bytes())
            .ok_or_else(|| SecretsError::Other("encrypting failed".into()))?;
        // one statement, so the check and the write are one transaction
        let changed = self.run(&[
            format!(
                "INSERT INTO secrets(scope, target, name, version, sealed) \
                 SELECT {}, {}, {}, {version}, X'{}' \
                 WHERE (SELECT coalesce(max(version), 0) FROM secrets WHERE {}) = {current}",
                text(scope.kind()),
                text(scope.target()),
                text(name),
                hex(&sealed),
                which(scope, name)
            ),
            "SELECT changes()".to_string(),
        ])?;
        match changed.last().map(String::as_str) {
            Some("1") => {
                if let Database::Server { seen, .. } = &self.database {
                    seen.saw(scope, name, version)?;
                }
                Ok(Some(version))
            }
            Some("0") => Ok(None),
            _ => Err(SecretsError::Other("the database did not say what it wrote".into())),
        }
    }

    fn delete(&self, scope: &Scope, name: &str) -> Result<u64> {
        if !self.exists() {
            return Err(SecretsError::NotFound);
        }
        let known = self.known(scope, name)?;
        let said = self.versions(scope, name)?.first().map_or(0, |newest| newest.version);
        let changed = self.run(&[
            format!("DELETE FROM secrets WHERE {}", which(scope, name)),
            "SELECT changes()".to_string(),
        ])?;
        let removed = number(changed.last().map_or("", String::as_str))?;
        if let Database::Server { seen, .. } = &self.database {
            seen.deleted(scope, name, said)?;
        }
        match (removed, known) {
            (0, Known::Nothing | Known::Deleted(_)) => Err(SecretsError::NotFound),
            // 0: it was deleted on another machine, and this one knows it now
            (removed, _) => Ok(removed),
        }
    }

    /// For a server, found out with writes that change nothing.
    fn access(&self) -> Result<Access> {
        if matches!(self.database, Database::File(_)) {
            if self.exists() {
                self.can_read()?;
            }
            return Ok(Access::ReadWrite);
        }
        self.run(&["SELECT 1".to_string()])?;
        let write = self.run(&[TABLE.to_string(), "DELETE FROM secrets WHERE 1 = 0".to_string()]);
        match write {
            Ok(_) => Ok(Access::ReadWrite),
            // it may not write; can it read the secrets?
            Err(why) => match self.can_read() {
                Ok(()) => Ok(Access::ReadOnly),
                Err(_) => Err(why),
            },
        }
    }
}

#[cfg(test)]
#[path = "sql_test.rs"]
mod tests;
