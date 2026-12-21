//! From a repository to a provider: which account, which door.
//!
//! The mapping ([`crate::mapping::choose`]) says which account serves a repository. This module
//! turns that answer into a provider the views can call.
//!
//! The doors of an account, in order:
//! 1. The stored token over HTTPS. The API is the first door.
//! 2. The user's own `gh` or `glab`, when the account was added from it. The CLI keeps the
//!    credential; this process never reads it.
//!
//! A repository with no account at all is read anonymously through the public door. A host that
//! the app does not know as GitHub or GitLab needs an account to say what it is.
//!
//! Nothing here keeps state. The app owns the index, the grants and the doors, and calls
//! [`Connector::reach`] on a worker thread. A signed-out answer is the app's to remember: it sets
//! the account's state, and a repository that worked is recorded with [`Reach::remember`].

use std::sync::Arc;

use azul_storage::Transport;

use crate::accounts::{AccountId, AccountState, GrantStore, Index, IndexFile, Refresher};
use crate::cli::{probe, CliTool, CliTransport, Spawner};
use crate::error::ForgeError;
use crate::forgejo::ForgejoProvider;
use crate::github::GithubProvider;
use crate::gitlab::GitlabProvider;
use crate::http::Session;
use crate::mapping::{choose_for_repo, Choice, Why};
use crate::model::ForgeKind;
use crate::provider::Provider;
use crate::remote_url::RemoteRef;
use crate::secret::Secret;
use crate::signin::{bitbucket, root_for};
use crate::transport::{ApiRoot, ApiTransport, HttpTransport, TransportKind};

/// Makes the doors. The app's own makes the real ones; the tests make stand-ins.
pub trait DoorMaker: Send + Sync {
    /// The HTTPS door to `root`; `token` `None` is the anonymous, read-only door.
    fn http(&self, root: &ApiRoot, token: Option<Secret>) -> Box<dyn ApiTransport>;

    /// The CLI door of `tool` to `host`, for the account `login`.
    ///
    /// # Errors
    ///
    /// [`ForgeError::DoorClosed`] when the CLI is not there, too old, signed in nowhere for the
    /// host or as another account.
    fn cli(
        &self,
        tool: CliTool,
        host: &str,
        login: &str,
    ) -> Result<Box<dyn ApiTransport>, ForgeError>;
}

/// The real doors: azul's HTTP client and the user's own programs.
pub struct RealDoors {
    http: Arc<dyn Transport>,
    spawner: Arc<dyn Spawner>,
}

impl RealDoors {
    #[must_use]
    pub fn new(http: Arc<dyn Transport>, spawner: Arc<dyn Spawner>) -> Self {
        RealDoors { http, spawner }
    }
}

impl DoorMaker for RealDoors {
    fn http(&self, root: &ApiRoot, token: Option<Secret>) -> Box<dyn ApiTransport> {
        Box::new(HttpTransport::new(
            Arc::clone(&self.http),
            root.clone(),
            token,
        ))
    }

    fn cli(
        &self,
        tool: CliTool,
        host: &str,
        login: &str,
    ) -> Result<Box<dyn ApiTransport>, ForgeError> {
        probe(
            self.spawner.as_ref(),
            tool,
            tool.program(),
            host,
            Some(login),
        )
        .map_err(ForgeError::DoorClosed)?;
        Ok(Box::new(CliTransport::new(
            tool,
            host,
            Arc::clone(&self.spawner),
        )?))
    }
}

/// A provider with the account and the door it speaks through.
pub struct Reach {
    /// The calls of the views. One worker owns it.
    pub provider: Box<dyn Provider + Send>,
    pub forge: ForgeKind,
    pub host: String,
    /// The account; `None` for the anonymous public door.
    pub account: Option<AccountId>,
    /// The login of the account, for the strip.
    pub login: Option<String>,
    /// Why the mapping chose the account; `None` when it was named, or no account is used.
    pub why: Option<Why>,
    pub door: TransportKind,
}

impl std::fmt::Debug for Reach {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reach")
            .field("forge", &self.forge)
            .field("host", &self.host)
            .field("account", &self.account)
            .field("why", &self.why)
            .field("door", &self.door)
            .finish_non_exhaustive()
    }
}

impl Reach {
    /// Records that the account worked for the repository, so the next open skips the guessing.
    /// Call it after the first answer. An anonymous reach records nothing.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Store`] from the index file.
    pub fn remember(
        &self,
        index: &IndexFile,
        repo: &RemoteRef,
        now_ms: i64,
    ) -> Result<(), ForgeError> {
        let Some(account) = &self.account else {
            return Ok(());
        };
        let (host, path) = (repo.host.clone(), repo.repo_path());
        index.edit(|i| {
            i.record_probe(&host, &path, account, now_ms);
            Ok(())
        })?;
        Ok(())
    }
}

/// What opening a repository came to.
#[derive(Debug)]
pub enum Outcome {
    Reached(Reach),
    /// Several accounts fit and nothing decides between them. The app asks once, offers to save a
    /// pin, and calls [`Connector::reach_account`] with the pick.
    Ambiguous(Vec<AccountId>),
}

/// The things a reach reads: the index, the grants, the doors. All borrowed; nothing is kept.
pub struct Connector<'a> {
    pub index: &'a Index,
    pub grants: &'a GrantStore,
    pub doors: &'a dyn DoorMaker,
    /// Renews a token near its end; `None` when no sign-in method of this build can.
    pub refresher: Option<&'a dyn Refresher>,
}

/// The forge a well-known host is. Any other host needs an account to say.
#[must_use]
pub fn forge_of_known_host(host: &str) -> Option<ForgeKind> {
    if host.eq_ignore_ascii_case("github.com") {
        Some(ForgeKind::Github)
    } else if host.eq_ignore_ascii_case("gitlab.com") {
        Some(ForgeKind::Gitlab)
    } else if host.eq_ignore_ascii_case("codeberg.org") {
        Some(ForgeKind::Forgejo)
    } else if host.eq_ignore_ascii_case("bitbucket.org") {
        Some(ForgeKind::Bitbucket)
    } else {
        None
    }
}

fn provider_for(
    forge: ForgeKind,
    host: &str,
    door: Box<dyn ApiTransport>,
    root: ApiRoot,
) -> Result<Box<dyn Provider + Send>, ForgeError> {
    let session = Session::new(door, root);
    match forge {
        ForgeKind::Github => Ok(Box::new(GithubProvider::new(session, host))),
        ForgeKind::Gitlab => Ok(Box::new(GitlabProvider::new(session, host))),
        ForgeKind::Forgejo => Ok(Box::new(ForgejoProvider::new(session, host))),
        ForgeKind::Bitbucket => Err(bitbucket()),
    }
}

impl Connector<'_> {
    /// Opens `repo`: the account the mapping chooses and its first door that works, or the
    /// anonymous door when the host has no account of ours.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Unauthorized`] when the chosen account's token has run out and cannot be
    /// renewed (the app marks the account and offers a new sign-in). [`ForgeError::DoorClosed`]
    /// or [`ForgeError::Keyring`] when no door of the account opens. [`ForgeError::Limit`] for a
    /// host that is no known forge and has no account.
    pub fn reach(&self, repo: &RemoteRef, now_ms: i64) -> Result<Outcome, ForgeError> {
        match choose_for_repo(self.index, repo) {
            Choice::Account { id, why } => {
                let mut reach = self.reach_account(&id, now_ms)?;
                reach.why = Some(why);
                Ok(Outcome::Reached(reach))
            }
            Choice::Ambiguous(ids) => Ok(Outcome::Ambiguous(ids)),
            Choice::NoAccount => {
                let forge = self.forge_of(&repo.host).ok_or_else(|| {
                    ForgeError::Limit(String::from(
                        "this host is not a known forge; add an account for it to say which kind it is",
                    ))
                })?;
                self.reach_public(forge, &repo.host).map(Outcome::Reached)
            }
        }
    }

    /// The forge of `host`: a well-known one, or what an account on it says.
    fn forge_of(&self, host: &str) -> Option<ForgeKind> {
        forge_of_known_host(host).or_else(|| self.index.on_host(host).first().map(|a| a.forge))
    }

    /// Opens through the account `id`, whichever door of it works first.
    ///
    /// # Errors
    ///
    /// As [`Connector::reach`].
    pub fn reach_account(&self, id: &AccountId, now_ms: i64) -> Result<Reach, ForgeError> {
        let account = self
            .index
            .get(id)
            .ok_or_else(|| ForgeError::Limit(String::from("there is no such account")))?;
        if account.state == AccountState::SignedOut {
            return Err(ForgeError::Unauthorized);
        }
        let root = root_for(account.forge, &account.host)?;
        let mut last: Option<ForgeError> = None;
        let open =
            |door: Box<dyn ApiTransport>, kind: TransportKind| -> Result<Reach, ForgeError> {
                Ok(Reach {
                    provider: provider_for(account.forge, &account.host, door, root.clone())?,
                    forge: account.forge,
                    host: account.host.clone(),
                    account: Some(account.id.clone()),
                    login: Some(account.login.clone()),
                    why: None,
                    door: kind,
                })
            };
        if account.has_grant() {
            match self.grants.access_token(id, now_ms, self.refresher) {
                Ok(token) => return open(self.doors.http(&root, Some(token)), TransportKind::Http),
                // No token is stored: the next door may help.
                Err(error @ ForgeError::Keyring(_)) => last = Some(error),
                // A token that ran out is the account's problem, not the door's.
                Err(other) => return Err(other),
            }
        }
        if account.has_cli() {
            let tool = match account.forge {
                ForgeKind::Github => Some(CliTool::Gh),
                ForgeKind::Gitlab => Some(CliTool::Glab),
                ForgeKind::Forgejo | ForgeKind::Bitbucket => None,
            };
            if let Some(tool) = tool {
                match self.doors.cli(tool, &account.host, &account.login) {
                    Ok(door) => return open(door, TransportKind::Cli),
                    Err(error) => last = Some(error),
                }
            }
        }
        Err(last.unwrap_or_else(|| {
            ForgeError::Keyring(String::from("no token is stored for this account"))
        }))
    }

    /// Opens without an account: the public door, read only.
    ///
    /// # Errors
    ///
    /// [`ForgeError::Limit`] for a host that is no name or a forge kind with no API here.
    pub fn reach_public(&self, forge: ForgeKind, host: &str) -> Result<Reach, ForgeError> {
        let root = root_for(forge, host)?;
        let door = self.doors.http(&root, None);
        Ok(Reach {
            provider: provider_for(forge, host, door, root)?,
            forge,
            host: host.to_ascii_lowercase(),
            account: None,
            login: None,
            why: None,
            door: TransportKind::Http,
        })
    }
}

/// The account behind a long copy ([`crate::migrate_run`]): it opens the provider again when a token
/// ran out, with a renewed one, and gives the doors to the files.
pub struct AccountSource<'a> {
    pub connector: Connector<'a>,
    /// `None`: a public repository read without an account.
    pub account: Option<AccountId>,
    pub forge: ForgeKind,
    pub host: String,
    pub now_ms: &'a dyn Fn() -> i64,
}

impl crate::migrate_run::Source for AccountSource<'_> {
    fn open(&mut self) -> Result<Box<dyn Provider + Send>, ForgeError> {
        let reach = match &self.account {
            Some(id) => self.connector.reach_account(id, (self.now_ms)())?,
            None => self.connector.reach_public(self.forge, &self.host)?,
        };
        Ok(reach.provider)
    }

    fn file_door(&mut self, host: &str, signed: bool) -> Result<Box<dyn ApiTransport>, ForgeError> {
        let root = ApiRoot::web(host)?;
        let token = match &self.account {
            // The token goes to the account's own host and nowhere else, whatever was asked for.
            Some(id) if signed => {
                let account = self
                    .connector
                    .index
                    .get(id)
                    .ok_or_else(|| ForgeError::Limit(String::from("there is no such account")))?;
                if account.host.eq_ignore_ascii_case(host) && account.has_grant() {
                    Some(self.connector.grants.access_token(id, (self.now_ms)(), self.connector.refresher)?)
                } else {
                    None
                }
            }
            _ => None,
        };
        Ok(self.connector.doors.http(&root, token))
    }
}

#[cfg(test)]
#[path = "connect_test.rs"]
mod connect_test;
