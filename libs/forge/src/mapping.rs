//! Which account serves which repository. ONE function for the app and the git credential helper,
//! so the terminal and the window agree.
//!
//! Order, first step that decides wins:
//! 1. A pin (a glob rule the user wrote or confirmed): `github.com/acme/*` belongs to the work
//!    account. The most specific pin wins; ties go to the first written.
//! 2. The account that worked for this repository before (a probe). A 404 on a private repository
//!    means "wrong account", not "missing repository": the caller forgets the probe and asks again.
//! 3. The organisation: the account that is a member of the repository's owner (or group), or
//!    whose login IS the owner. Two accounts that fit are ambiguous.
//! 4. The default of the host, else the only account on the host.
//!
//! It never guesses: when two accounts fit, the answer is [`Choice::Ambiguous`] with the
//! candidates, the app asks once and offers to save a pin, and the helper prints nothing and says
//! why. An account that is signed out is never chosen by steps 2 to 4.

use crate::accounts::{Account, AccountId, AccountState, Index};
use crate::remote_url::{from_credential, RemoteError};

/// Why an account was chosen: the UI says it ("because of your rule github.com/acme/*").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// A pin; its pattern.
    Pin(String),
    /// It worked for this repository before.
    Probe,
    /// It is a member of the repository's organisation or group.
    Organisation,
    /// The repository is under the account's own name.
    Personal,
    /// The default the user set for the host.
    HostDefault,
    /// The only account on the host.
    OnlyAccount,
}

impl Why {
    /// A stable code the UI maps to its words.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Why::Pin(_) => "why-pin",
            Why::Probe => "why-probe",
            Why::Organisation => "why-organisation",
            Why::Personal => "why-personal",
            Why::HostDefault => "why-host-default",
            Why::OnlyAccount => "why-only-account",
        }
    }
}

/// The answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Account { id: AccountId, why: Why },
    /// Several accounts fit and nothing decides between them.
    Ambiguous(Vec<AccountId>),
    /// No account on this host (or none that may be used).
    NoAccount,
}

impl Choice {
    /// The chosen account, if the answer is one.
    #[must_use]
    pub fn account(&self) -> Option<&AccountId> {
        match self {
            Choice::Account { id, .. } => Some(id),
            _ => None,
        }
    }
}

/// Chooses the account for `host` and `path` (`owner/name`, with or without `.git`; `None` when
/// git sent no path).
#[must_use]
pub fn choose(index: &Index, host: &str, path: Option<&str>) -> Choice {
    let (host, repo) = match from_credential(host, path) {
        Ok(found) => found,
        // A host or a path we cannot read decides nothing; the caller shows its own message.
        Err(_) => return Choice::NoAccount,
    };
    if let Some(repo) = &repo {
        let key = repo.key();
        // 1. Pins.
        if let Some(pin) = best_pin(index, &key) {
            if index.get(&pin.account).is_some() {
                return Choice::Account {
                    id: pin.account.clone(),
                    why: Why::Pin(pin.pattern.clone()),
                };
            }
        }
        // 2. What worked.
        if let Some(account) = index.probe_of(&host, &repo.repo_path()) {
            if usable(account, &host) {
                return Choice::Account {
                    id: account.id.clone(),
                    why: Why::Probe,
                };
            }
        }
        // 3. The organisation, or the account's own name.
        let owner = repo.owner();
        let mut personal: Vec<&Account> = Vec::new();
        let mut member: Vec<&Account> = Vec::new();
        for account in index.accounts.iter().filter(|a| usable(a, &host)) {
            if account.login.eq_ignore_ascii_case(&owner) {
                personal.push(account);
            } else if namespaces_of(&owner).iter().any(|ns| account.in_org(ns)) {
                member.push(account);
            }
        }
        // The owner's own account outranks a membership: a repository under mia-k belongs to mia-k.
        for (found, why) in [(&personal, Why::Personal), (&member, Why::Organisation)] {
            match found.as_slice() {
                [] => {}
                [only] => {
                    return Choice::Account {
                        id: only.id.clone(),
                        why,
                    }
                }
                many => return Choice::Ambiguous(many.iter().map(|a| a.id.clone()).collect()),
            }
        }
    }

    // 4. The host's default, else its only account.
    if let Some(account) = index.default_for(&host) {
        if usable(account, &host) {
            let why = if index.host_defaults.contains_key(&host) {
                Why::HostDefault
            } else {
                Why::OnlyAccount
            };
            return Choice::Account {
                id: account.id.clone(),
                why,
            };
        }
    }
    let on_host: Vec<&Account> = index
        .accounts
        .iter()
        .filter(|a| usable(a, &host))
        .collect();
    match on_host.as_slice() {
        [] => Choice::NoAccount,
        [only] => Choice::Account {
            id: only.id.clone(),
            why: Why::OnlyAccount,
        },
        many => Choice::Ambiguous(many.iter().map(|a| a.id.clone()).collect()),
    }
}

/// Whether the account may be chosen for `host` by steps 2 to 4: on that host and not signed out.
fn usable(account: &Account, host: &str) -> bool {
    account.host.eq_ignore_ascii_case(host) && account.state != AccountState::SignedOut
}

/// Like [`choose`], for an address that was read already.
#[must_use]
pub fn choose_for_repo(index: &Index, repo: &crate::remote_url::RemoteRef) -> Choice {
    choose(index, &repo.host, Some(&repo.repo_path()))
}

/// What a credential request means: the host, the repository when git sent a path, or why it
/// cannot be read.
///
/// # Errors
///
/// [`RemoteError`].
pub fn credential_target(host: &str, path: Option<&str>) -> Result<(String, Option<String>), RemoteError> {
    let (host, repo) = from_credential(host, path)?;
    Ok((host, repo.map(|r| r.repo_path())))
}

/// `group`, `group/sub`, `group/sub/deeper` for the owner `group/sub/deeper`: a GitLab account is
/// a member of the group or of any group above it.
fn namespaces_of(owner: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut acc = String::new();
    for segment in owner.split('/') {
        if !acc.is_empty() {
            acc.push('/');
        }
        acc.push_str(segment);
        out.push(acc.clone());
    }
    out
}

/// The most specific pin that matches `key` (`host/owner/name`); ties go to the first written.
fn best_pin<'a>(index: &'a Index, key: &str) -> Option<&'a crate::accounts::Pin> {
    let mut best: Option<(&crate::accounts::Pin, usize)> = None;
    for pin in &index.pins {
        if !pin_matches(&pin.pattern, key) {
            continue;
        }
        let specificity = pin
            .pattern
            .chars()
            .filter(|c| !matches!(c, '*' | '?'))
            .count();
        if best.is_none_or(|(_, s)| specificity > s) {
            best = Some((pin, specificity));
        }
    }
    best.map(|(pin, _)| pin)
}

/// Whether `pattern` matches the repository `key` (`host/owner/name`) or one of its parents at a
/// segment boundary: `github.com/acme` pins every repository of acme, `github.com/acme/api`
/// that one. Case-insensitive.
#[must_use]
pub fn pin_matches(pattern: &str, key: &str) -> bool {
    let pattern = pattern.trim().trim_end_matches('/').to_ascii_lowercase();
    let key = key.to_ascii_lowercase();
    if glob(&pattern, &key) {
        return true;
    }
    // A parent at a segment boundary.
    let mut end = 0;
    for segment in key.split('/') {
        end += segment.len();
        if let Some(prefix) = key.get(..end) {
            if prefix.len() < key.len() && glob(&pattern, prefix) {
                return true;
            }
        }
        end += 1;
    }
    false
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Token {
    Lit(char),
    /// `?`: one character that is no `/`.
    One,
    /// `*`: any run of characters that holds no `/`.
    Star,
    /// `**`: any run of characters.
    Deep,
}

fn tokens(pattern: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '?' => out.push(Token::One),
            '*' => {
                let mut deep = false;
                while chars.peek() == Some(&'*') {
                    chars.next();
                    deep = true;
                }
                out.push(if deep { Token::Deep } else { Token::Star });
            }
            other => out.push(Token::Lit(other)),
        }
    }
    out
}

/// Glob matching with `?`, `*` (within one segment) and `**` (across segments). Time is the
/// pattern length times the text length: no pattern makes it blow up.
#[must_use]
pub fn glob(pattern: &str, text: &str) -> bool {
    let toks = tokens(pattern);
    let chars: Vec<char> = text.chars().collect();
    // reach[j]: the first i tokens match the first j characters.
    let mut reach = vec![false; chars.len() + 1];
    reach[0] = true;
    for token in &toks {
        let mut next = vec![false; chars.len() + 1];
        match token {
            Token::Lit(want) => {
                for (j, c) in chars.iter().enumerate() {
                    if reach[j] && c == want {
                        next[j + 1] = true;
                    }
                }
            }
            Token::One => {
                for (j, c) in chars.iter().enumerate() {
                    if reach[j] && *c != '/' {
                        next[j + 1] = true;
                    }
                }
            }
            Token::Star | Token::Deep => {
                // A run of any length from zero; a single star does not cross a `/`.
                next[0] = reach[0];
                for (j, c) in chars.iter().enumerate() {
                    let more = *token == Token::Deep || *c != '/';
                    next[j + 1] = reach[j + 1] || (next[j] && more);
                }
            }
        }
        reach = next;
    }
    reach[chars.len()]
}

#[cfg(test)]
#[path = "mapping_test.rs"]
mod mapping_test;
