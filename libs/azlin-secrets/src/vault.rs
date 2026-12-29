//! A Vault server: the KV version 2 engine at `secret/`, one secret per path
//! `azci/<scope>/<target>/<name>` with the field `value`
//! (<https://developer.hashicorp.com/vault/api-docs/secret/kv/kv-v2>).

use serde_json::{json, Value as Json};
use zeroize::Zeroizing;

use crate::{
    secrets::Backend, Access, HttpRequest, Result, Scope, SecretInfo, SecretsError, Transport,
    VersionInfo,
};

pub(crate) struct Vault<'a> {
    pub url: String,
    pub token: Zeroizing<String>,
    pub transport: &'a dyn Transport,
}

/// The folder of a target. The organization has none, so `_`; the `/` of `owner/name`
/// would be a folder of its own, so `~`.
fn folder(target: &str) -> String {
    if target.is_empty() {
        "_".to_string()
    } else {
        target.replace('/', "~")
    }
}

fn path(scope: &Scope, name: &str) -> String {
    format!("azci/{}/{}/{name}", scope.kind(), folder(scope.target()))
}

/// Seconds since 1970 of a time such as `2018-03-22T02:24:06.945319214Z` (UTC).
pub(crate) fn seconds_of(time: &str) -> Option<u64> {
    let field = |from: usize, to: usize| time.get(from..to)?.parse::<i64>().ok();
    let (year, month, day) = (field(0, 4)?, field(5, 7)?, field(8, 10)?);
    let (hour, minute, second) = (field(11, 13)?, field(14, 16)?, field(17, 19)?);
    // days since 1970, with years that begin in March
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = of_era * 365 + of_era / 4 - of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    u64::try_from(days * 86_400 + hour * 3600 + minute * 60 + second).ok()
}

fn texts(list: &Json) -> Vec<String> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .map(str::to_string)
        .collect()
}

impl Vault<'_> {
    /// The status and the JSON of the answer. 400 and 404 are answers for the caller.
    fn call(&self, method: &'static str, path: &str, body: Option<Json>) -> Result<(u16, Json)> {
        let mut headers = vec![("X-Vault-Token", self.token.to_string())];
        if body.is_some() {
            headers.push(("Content-Type", "application/json".to_string()));
        }
        let answer = self
            .transport
            .http(&HttpRequest {
                method,
                url: format!("{}/v1/{path}", self.url),
                headers,
                body: body.map(|b| b.to_string()),
            })
            .map_err(|_| SecretsError::Unreachable)?;
        let json: Json = serde_json::from_str(&answer.body).unwrap_or(Json::Null);
        match answer.status {
            200..=299 | 400 | 404 => Ok((answer.status, json)),
            401 | 403 => Err(SecretsError::TokenRejected),
            status => Err(SecretsError::Other(format!(
                "Vault answered {status} {}",
                texts(&json["errors"]).join("; ")
            ))),
        }
    }

    fn refusal(status: u16, answer: &Json) -> SecretsError {
        SecretsError::Other(format!(
            "Vault answered {status} {}",
            texts(&answer["errors"]).join("; ")
        ))
    }

    /// What Vault knows about a secret apart from its values; `None`: there is none.
    fn about(&self, path: &str) -> Result<Option<Json>> {
        let (status, mut answer) = self.call("GET", &format!("secret/metadata/{path}"), None)?;
        match status {
            200 => Ok(Some(answer["data"].take())),
            404 => Ok(None),
            _ => Err(Vault::refusal(status, &answer)),
        }
    }

    /// The names in a folder; folders end in `/`.
    fn names(&self, folder: &str) -> Result<Vec<String>> {
        let (status, answer) =
            self.call("GET", &format!("secret/metadata/{folder}?list=true"), None)?;
        match status {
            200 | 404 => Ok(texts(&answer["data"]["keys"])),
            _ => Err(Vault::refusal(status, &answer)),
        }
    }
}

impl Backend for Vault<'_> {
    fn prepare(&self) -> Result<()> {
        Ok(())
    }

    fn list(&self, most: usize) -> Result<Vec<SecretInfo>> {
        let mut secrets = Vec::new();
        for kind in ["org", "repo", "env", "runner"] {
            for target in self.names(&format!("azci/{kind}"))? {
                let Some(target) = target.strip_suffix('/') else {
                    continue;
                };
                let in_folder = format!("azci/{kind}/{target}");
                for name in self.names(&in_folder)? {
                    if name.ends_with('/') || secrets.len() >= most {
                        continue;
                    }
                    let Some(about) = self.about(&format!("{in_folder}/{name}"))? else {
                        continue;
                    };
                    let version = about["current_version"].as_u64().unwrap_or(0);
                    let created = about["versions"][version.to_string()]["created_time"]
                        .as_str()
                        .and_then(seconds_of)
                        .unwrap_or(0);
                    let target = target.replace('~', "/");
                    let Some(scope) = Scope::from_parts(kind, &target) else {
                        continue;
                    };
                    secrets.push(SecretInfo { name, scope, version, created_at: created });
                }
            }
        }
        Ok(secrets)
    }

    fn versions(&self, scope: &Scope, name: &str) -> Result<Vec<VersionInfo>> {
        let Some(about) = self.about(&path(scope, name))? else {
            return Ok(Vec::new());
        };
        let mut versions: Vec<VersionInfo> = about["versions"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(version, facts)| {
                Some(VersionInfo {
                    version: version.parse().ok()?,
                    created_at: facts["created_time"].as_str().and_then(seconds_of).unwrap_or(0),
                })
            })
            .collect();
        versions.sort_by_key(|v| std::cmp::Reverse(v.version));
        Ok(versions)
    }

    fn other_spellings(&self, repository: &str) -> Result<Vec<String>> {
        let saved = self.names("azci/repo")?.into_iter().filter_map(|folder| Some(folder.strip_suffix('/')?.replace('~', "/")));
        Ok(saved.filter(|other| other != repository && other.eq_ignore_ascii_case(repository)).collect())
    }

    fn read(&self, scope: &Scope, name: &str) -> Result<Option<(u64, Zeroizing<String>)>> {
        let (status, answer) =
            self.call("GET", &format!("secret/data/{}", path(scope, name)), None)?;
        match status {
            404 => Ok(None),
            200 => {
                let version = answer["data"]["metadata"]["version"].as_u64();
                let value = answer["data"]["data"]["value"].as_str();
                let (Some(version), Some(value)) = (version, value) else {
                    return Err(SecretsError::Damaged);
                };
                Ok(Some((version, Zeroizing::new(value.to_string()))))
            }
            _ => Err(Vault::refusal(status, &answer)),
        }
    }

    /// KV version 2's check-and-set: `cas` is the version the secret must still have.
    fn write(&self, scope: &Scope, name: &str, current: u64, value: &str) -> Result<Option<u64>> {
        let (status, answer) = self.call(
            "POST",
            &format!("secret/data/{}", path(scope, name)),
            Some(json!({ "options": { "cas": current }, "data": { "value": value } })),
        )?;
        match status {
            200 => answer["data"]["version"]
                .as_u64()
                .map(Some)
                .ok_or_else(|| SecretsError::Other("Vault gave no version".into())),
            400 if texts(&answer["errors"]).iter().any(|e| e.contains("check-and-set")) => Ok(None),
            404 => Err(SecretsError::Other("Vault has no KV engine at secret/".into())),
            _ => Err(Vault::refusal(status, &answer)),
        }
    }

    /// Deleting the metadata removes every version.
    fn delete(&self, scope: &Scope, name: &str) -> Result<u64> {
        let versions = self.versions(scope, name)?.len() as u64;
        if versions == 0 {
            return Err(SecretsError::NotFound);
        }
        let (status, answer) = self.call(
            "DELETE",
            &format!("secret/metadata/{}", path(scope, name)),
            None,
        )?;
        match status {
            200..=299 => Ok(versions),
            _ => Err(Vault::refusal(status, &answer)),
        }
    }

    /// What the token may do with a secret of azci.
    fn access(&self) -> Result<Access> {
        let probe = "secret/data/azci/org/_/PROBE";
        let (status, answer) = self.call(
            "POST",
            "sys/capabilities-self",
            Some(json!({ "paths": [probe] })),
        )?;
        if status != 200 {
            return Err(Vault::refusal(status, &answer));
        }
        let mut may = texts(&answer["data"][probe]);
        may.extend(texts(&answer[probe]));
        let has = |what: &str| may.iter().any(|m| m == what);
        if has("root") || has("create") || has("update") {
            Ok(Access::ReadWrite)
        } else if has("read") {
            Ok(Access::ReadOnly)
        } else {
            Err(SecretsError::TokenRejected)
        }
    }
}

#[cfg(test)]
#[path = "vault_test.rs"]
mod tests;
