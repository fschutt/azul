//! Names and scopes.

use crate::{Caps, Result, SecretsError};

/// Whom a secret is for. It is part of the secret's identity: the same name in two scopes
/// is two secrets.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    /// The whole organization.
    Org,
    /// One repository: `name`, `owner/name`, or one on another server than GitHub with the server in front, `gitlab.com/group/owner/name`. The servers make
    /// no difference between `Alice/Shop` and `alice/shop`, so a store has it in small letters: see [`Scope::known`].
    Repo(String),
    /// One environment.
    Env(String),
    /// One runner.
    Runner(String),
}

impl Scope {
    /// `org`, `repo`, `env` or `runner`.
    pub fn kind(&self) -> &'static str {
        match self {
            Scope::Org => "org",
            Scope::Repo(_) => "repo",
            Scope::Env(_) => "env",
            Scope::Runner(_) => "runner",
        }
    }

    /// Which repository, environment or runner; `""` for the organization.
    pub fn target(&self) -> &str {
        match self {
            Scope::Org => "",
            Scope::Repo(t) | Scope::Env(t) | Scope::Runner(t) => t,
        }
    }

    pub(crate) fn from_parts(kind: &str, target: &str) -> Option<Scope> {
        let target = target.to_string();
        match kind {
            "org" => Some(Scope::Org),
            "repo" => Some(Scope::Repo(target)),
            "env" => Some(Scope::Env(target)),
            "runner" => Some(Scope::Runner(target)),
            _ => None,
        }
    }

    /// This scope as every store knows it, once its words are checked. All that a person or a job says about a scope comes through here, so a secret that was
    /// saved for `Alice/Shop` is the one that a run of `alice/shop` reads, and the one that `--repo ALICE/shop` deletes.
    pub(crate) fn known(&self, caps: &Caps) -> Result<Scope> {
        let good = |word: &str| is_word(word, caps.target_chars);
        let ok = match self {
            Scope::Org => true,
            Scope::Repo(t) => t.len() <= caps.target_chars && t.split('/').all(good),
            Scope::Env(t) | Scope::Runner(t) => good(t),
        };
        if !ok {
            return Err(SecretsError::BadName);
        }
        Ok(match self {
            Scope::Repo(t) => Scope::Repo(t.to_ascii_lowercase()),
            Scope::Org | Scope::Env(_) | Scope::Runner(_) => self.clone(),
        })
    }
}

/// Where a job runs. It decides which value of a name the job gets: the narrowest scope
/// wins, runner before environment before repository before organization.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JobScope {
    pub runner: String,
    pub environment: Option<String>,
    pub repository: Option<String>,
}

impl JobScope {
    /// The scopes the job looks in, the narrowest first.
    pub fn scopes(&self) -> Vec<Scope> {
        let runner = (!self.runner.is_empty()).then(|| Scope::Runner(self.runner.clone()));
        runner
            .into_iter()
            .chain(self.environment.clone().map(Scope::Env))
            .chain(self.repository.clone().map(Scope::Repo))
            .chain([Scope::Org])
            .collect()
    }
}

/// Whether a text looks like a secret itself (a token, a key) and not like the name of one.
/// The rule of AzWorkspace (`azul-workspace-core/src/runners.rs`).
pub fn looks_like_value(text: &str) -> bool {
    let text = text.trim();
    let marker = text.contains("-----BEGIN") || text.contains("PRIVATE KEY");
    let prefix = ["ghp_", "gho_", "github_pat_", "glpat-", "sk-", "xoxb-", "xoxp-", "AKIA", "eyJ"]
        .iter()
        .any(|p| text.starts_with(p))
        && !text.contains(' ');
    let blob = text.chars().count() >= 24
        && !text.contains(' ')
        && text.chars().any(|c| c.is_ascii_uppercase())
        && text.chars().any(|c| c.is_ascii_lowercase())
        && text.chars().any(|c| c.is_ascii_digit());
    marker || prefix || blob
}

/// A secret's name: it must work as an environment variable
/// (`[A-Za-z_][A-Za-z0-9_]*`, at most 80 characters) and, by AzWorkspace's rule, must not
/// look like a value.
pub fn check_name(name: &str) -> Result<()> {
    let variable = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if variable && name.len() <= Caps::default().name_chars && !looks_like_value(name) {
        Ok(())
    } else {
        Err(SecretsError::BadName)
    }
}

/// One word of letters, digits, `.`, `_` and `-`.
pub(crate) fn is_word(word: &str, max: usize) -> bool {
    !word.is_empty()
        && word.len() <= max
        && !word.starts_with('-')
        && word != "."
        && word != ".."
        && word.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

#[cfg(test)]
#[path = "name_test.rs"]
mod tests;
