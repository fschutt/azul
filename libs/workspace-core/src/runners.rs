//! Runners: the servers with the role [`ServerRole::Runner`], and the names of the secrets of the company.
//!
//! What a runner may do is not here: azci keeps it, signed by the owner of its network, and the runner itself holds every job against it
//! ([`crate::runner_rules`]).
//!
//! No secret VALUE is ever here. A secret is a name; the value stays where the secret is kept. A name that looks like a value (a token,
//! a key) is refused, so that a pasted secret never reaches the saved workspace.
//!
//! Every command checks who acts first, then the shape of the request, then the caps, and changes nothing when it refuses.

use serde::{Deserialize, Serialize};

use crate::{
    admin_model::{Action, Added, Id, ServerRole, Workspace},
    checks::Level,
    limits::Limits,
    secret_stores::StoreError,
    words::{Outcome, Words},
};

/// The name of a secret. Never its value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretRef {
    /// `sec-<n>`.
    pub id: Id,
    /// `PAGES_DEPLOY_KEY`.
    pub name: String,
}

/// The names of the secrets of the company.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Runners {
    /// Saved as `kept_names`: the saved file has no word that stands for a secret, and a test of the file keeps it so.
    #[serde(rename = "kept_names")]
    pub secrets: Vec<SecretRef>,
    /// The next number for an id.
    pub counter: u64,
}

impl Default for Runners {
    fn default() -> Runners {
        Runners { secrets: Vec::new(), counter: 1 }
    }
}

impl Runners {
    /// The secret with this id.
    #[must_use]
    pub fn secret(&self, id: &str) -> Option<&SecretRef> {
        self.secrets.iter().find(|s| s.id == id)
    }

    fn next_id(&mut self, prefix: &str) -> Id {
        let id = format!("{prefix}-{}", self.counter);
        self.counter += 1;
        id
    }
}

/// Who acts, and the caps that hold.
#[derive(Clone, Copy, Debug)]
pub struct RunnersCtx<'a> {
    /// The address of the person who acts.
    pub actor: &'a str,
    /// The caps.
    pub limits: &'a Limits,
}

/// One line of the list of runners, with what the screens show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunnerRow {
    /// The id of the server.
    pub id: Id,
    /// Its name.
    pub name: String,
    /// Its address.
    pub host: String,
    /// How it is: the worst thing the last look found.
    pub level: Level,
    /// The state in words.
    pub state: Words,
}

/// Whether a text looks like a secret itself (a token, a key) and not like the name of one.
#[must_use]
pub fn looks_like_value(text: &str) -> bool {
    let text = text.trim();
    let marker = text.contains("-----BEGIN") || text.contains("PRIVATE KEY");
    let prefix = ["ghp_", "gho_", "github_pat_", "glpat-", "sk-", "xoxb-", "xoxp-", "AKIA", "eyJ"].iter().any(|p| text.starts_with(p)) && !text.contains(' ');
    let blob = text.chars().count() >= 24
        && !text.contains(' ')
        && text.chars().any(|c| c.is_ascii_uppercase())
        && text.chars().any(|c| c.is_ascii_lowercase())
        && text.chars().any(|c| c.is_ascii_digit());
    marker || prefix || blob
}

fn lower(text: &str) -> String {
    text.trim().to_lowercase()
}

fn limit(key: &str, max: usize) -> Words {
    Words::new(key).arg("max", max)
}

impl Workspace {
    /// The runners: the servers with the role of one.
    #[must_use]
    pub fn runner_servers(&self) -> Vec<&crate::admin_model::Server> {
        self.servers.iter().filter(|s| s.roles.contains(&ServerRole::Runner)).collect()
    }

    /// The lines of the list of runners.
    #[must_use]
    pub fn runner_rows(&self) -> Vec<RunnerRow> {
        self.runner_servers()
            .into_iter()
            .map(|server| {
                let worst = server.checks.iter().max_by_key(|c| c.level);
                let (level, state) = match worst {
                    None => (Level::Warn, Words::new("azworkspace-runners-state-unknown")),
                    Some(check) if check.level == Level::Ok => (Level::Ok, Words::new("azworkspace-runners-state-ok")),
                    Some(check) => (check.level, check.words.clone()),
                };
                RunnerRow { id: server.id.clone(), name: server.name.clone(), host: server.host.clone(), level, state }
            })
            .collect()
    }

    /// Whether one more runner may be added.
    ///
    /// # Errors
    ///
    /// The list is full (`azworkspace-limit-runners`).
    pub fn can_add_runner(&self, limits: &Limits) -> Outcome<()> {
        if self.runner_servers().len() >= limits.runners {
            return Err(limit("azworkspace-limit-runners", limits.runners));
        }
        Ok(())
    }

    fn may_change_runners(&self, c: &RunnersCtx<'_>) -> Outcome<()> {
        let role = self.acting_role(c.actor).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", c.actor))?;
        if role.allows(Action::ManageServers) {
            Ok(())
        } else {
            Err(Words::new("azworkspace-runners-not-allowed"))
        }
    }

    /// A name that a job can have: the rule of azci and of the stores.
    fn clean_secret_name(text: &str) -> Outcome<String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(Words::new("azworkspace-runners-secret-name-empty"));
        }
        if looks_like_value(trimmed) {
            return Err(Words::new("azworkspace-runners-looks-like-value"));
        }
        azlin_secrets::check_name(trimmed).map_err(|_| StoreError::BadName.words())?;
        Ok(trimmed.to_string())
    }

    // ---- secrets ----

    /// Puts the name of a secret into the list.
    ///
    /// # Errors
    ///
    /// The actor may not (`azworkspace-runners-not-allowed`); the name is empty
    /// (`-secret-name-empty`), looks like a value (`-looks-like-value`) or is none a job can have; it is in the list
    /// (`-secret-exists`); the list is full (`-limit-secrets`).
    pub fn add_secret(&mut self, c: &RunnersCtx<'_>, name: &str) -> Outcome<Added> {
        self.may_change_runners(c)?;
        let name = Workspace::clean_secret_name(name)?;
        if self.runners.secrets.iter().any(|s| lower(&s.name) == lower(&name)) {
            return Err(Words::new("azworkspace-runners-secret-exists").arg("name", &name));
        }
        if self.runners.secrets.len() >= c.limits.secrets {
            return Err(limit("azworkspace-runners-limit-secrets", c.limits.secrets));
        }
        let id = self.runners.next_id("sec");
        self.runners.secrets.push(SecretRef { id: id.clone(), name });
        Ok(Added { id, notes: Vec::new() })
    }

    /// Changes the name of a secret.
    ///
    /// # Errors
    ///
    /// As [`Workspace::add_secret`], and no such secret (`-unknown-secret`).
    pub fn rename_secret(&mut self, c: &RunnersCtx<'_>, id: &str, name: &str) -> Outcome<()> {
        self.may_change_runners(c)?;
        if self.runners.secret(id).is_none() {
            return Err(Words::new("azworkspace-runners-unknown-secret"));
        }
        let name = Workspace::clean_secret_name(name)?;
        if self.runners.secrets.iter().any(|s| s.id != id && lower(&s.name) == lower(&name)) {
            return Err(Words::new("azworkspace-runners-secret-exists").arg("name", &name));
        }
        if let Some(secret) = self.runners.secrets.iter_mut().find(|s| s.id == id) {
            secret.name = name;
        }
        Ok(())
    }

    /// Takes the name of a secret out of the list.
    ///
    /// # Errors
    ///
    /// The actor may not; no such secret.
    pub fn remove_secret(&mut self, c: &RunnersCtx<'_>, id: &str) -> Outcome<()> {
        self.may_change_runners(c)?;
        if self.runners.secret(id).is_none() {
            return Err(Words::new("azworkspace-runners-unknown-secret"));
        }
        self.runners.secrets.retain(|s| s.id != id);
        Ok(())
    }

    /// Repairs the list after a load: what is over the cap goes, and the note says how much. Nothing here fails.
    pub fn heal_runners(&mut self, limits: &Limits) -> Vec<Words> {
        let dropped = self.runners.secrets.len().saturating_sub(limits.secrets);
        self.runners.secrets.truncate(limits.secrets);
        if dropped > 0 {
            vec![Words::new("azworkspace-runners-heal").arg("count", dropped)]
        } else {
            Vec::new()
        }
    }
}

#[cfg(test)]
#[path = "runners_test.rs"]
mod runners_test;
