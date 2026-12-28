//! Adding an account that needs no registration: a token the user pastes, and the user's own
//! `gh` / `glab` login. Both end the same way: ask the host who this is, list its organisations,
//! and put the account in the index.
//!
//! - [`add_pasted`]: the token is checked FIRST (`GET /user`). Only a token that works is stored,
//!   in the keyring; a failed check stores nothing. The token is trimmed and bounded; it is never
//!   in a message.
//! - [`import_cli`]: probes `gh` / `glab`, lists the logins the CLI has for the host, and asks the
//!   ACTIVE one who it is. No token is read from the CLI: the account's door is the CLI itself.
//!   The CLI serves its active account only; the other logins are added by name and wait until the
//!   user makes them active.
//!
//! The browser and device-flow sign-ins are in [`crate::oauth`]; they stay dormant until a client
//! id is configured, and nothing here depends on them.

use std::sync::Arc;

use azul_storage::Transport;

use crate::accounts::{Account, Grant, GrantStore, IndexFile, SignIn};
use crate::cli::{probe, CliTool, CliTransport, Spawner};
use crate::error::{DoorProblem, ForgeError};
use crate::http::{json, Session};
use crate::limits::{cap_text, MAX_LOGIN_LEN, MAX_ORGS, MAX_TITLE_LEN};
use crate::model::ForgeKind;
use crate::secret::Secret;
use crate::connect::DoorMaker;
use crate::transport::{valid_host, ApiRequest, ApiRoot, ApiTransport, HttpTransport};

/// The longest token we accept. Fine-grained GitHub tokens are about 100 characters.
pub const MAX_TOKEN_LEN: usize = 1024;

/// Who a host says the signed-in user is. Logins and display names, never emails.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Whoami {
    pub login: String,
    pub user_id: Option<String>,
    pub name: Option<String>,
    pub avatar_url: Option<String>,
    /// The scopes the host reported for the token (GitHub's `X-OAuth-Scopes`).
    pub scopes: Vec<String>,
}

/// The organisations (GitHub) or groups (GitLab) of the account.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OrgList {
    pub names: Vec<String>,
    /// Why the list is empty or short, when the host refused (a token without `read:org`). Not a
    /// reason to fail the sign-in.
    pub problem: Option<ForgeError>,
    /// The list was cut at the cap.
    pub capped: bool,
}

/// What the app offers for Bitbucket: its repositories come in as git.
pub const BITBUCKET_CHOICE: &str = "Export from Bitbucket as git and import it";

pub(crate) fn bitbucket() -> ForgeError {
    ForgeError::Limit(String::from(BITBUCKET_CHOICE))
}

/// The API root of `host` for `forge`.
///
/// # Errors
///
/// [`ForgeError::Limit`] for a host that is no name, or a forge kind with no API here.
pub fn root_for(forge: ForgeKind, host: &str) -> Result<ApiRoot, ForgeError> {
    match forge {
        ForgeKind::Github if host.eq_ignore_ascii_case("github.com") => Ok(ApiRoot::github_com()),
        ForgeKind::Github => ApiRoot::github_enterprise(host),
        ForgeKind::Gitlab => ApiRoot::gitlab(host),
        ForgeKind::Forgejo => ApiRoot::forgejo(host),
        ForgeKind::Bitbucket => Err(bitbucket()),
    }
}

fn text_of(value: &serde_json::Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| cap_text(s, MAX_TITLE_LEN).0)
}

/// Asks the host who the session's door is signed in as.
///
/// # Errors
///
/// The door's or the host's error (a 401 means the sign-in is rejected); [`ForgeError::Parse`]
/// for an answer with no login.
pub fn whoami(session: &mut Session, forge: ForgeKind) -> Result<Whoami, ForgeError> {
    if forge == ForgeKind::Bitbucket {
        return Err(bitbucket());
    }
    let reply = session.get(&ApiRequest::get("user"))?;
    let value: serde_json::Value = json(&reply)?;
    let login_key = if forge == ForgeKind::Gitlab { "username" } else { "login" };
    let login = text_of(&value, login_key)
        .filter(|l| l.len() <= MAX_LOGIN_LEN)
        .ok_or_else(|| ForgeError::Parse(String::from("the host named no login")))?;
    let user_id = value.get("id").and_then(|v| match v {
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::String(s) => Some(s.clone()),
        _ => None,
    });
    let scopes = reply
        .header("x-oauth-scopes")
        .map(|h| {
            h.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .take(64)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    Ok(Whoami {
        login,
        user_id,
        name: text_of(&value, if forge == ForgeKind::Forgejo { "full_name" } else { "name" }),
        avatar_url: text_of(&value, "avatar_url"),
        scopes,
    })
}

/// The organisations or groups of the signed-in account. A host that refuses (a token without
/// `read:org`) gives an empty list and the reason, never an error.
#[must_use]
pub fn orgs(session: &mut Session, forge: ForgeKind) -> OrgList {
    let (path, key) = match forge {
        ForgeKind::Github => ("user/orgs?per_page=100", "login"),
        ForgeKind::Gitlab => ("groups?min_access_level=10&per_page=100", "full_path"),
        ForgeKind::Forgejo => ("user/orgs?limit=50", "username"),
        ForgeKind::Bitbucket => return OrgList::default(),
    };
    match session.get_pages(&ApiRequest::get(path)) {
        Ok(pages) => {
            let mut names: Vec<String> = pages
                .items
                .iter()
                .filter_map(|item| text_of(item, key))
                .collect();
            let capped = names.len() > MAX_ORGS || pages.capped;
            names.truncate(MAX_ORGS);
            OrgList {
                names,
                problem: None,
                capped,
            }
        }
        Err(problem) => OrgList {
            names: Vec::new(),
            problem: Some(problem),
            capped: false,
        },
    }
}

/// The account a sign-in found, ready for the index.
#[must_use]
pub fn account_from(
    forge: ForgeKind,
    host: &str,
    who: &Whoami,
    orgs: OrgList,
    method: SignIn,
    now_ms: i64,
) -> Account {
    let mut account = Account::new(forge, host, &who.login, method, now_ms);
    account.user_id = who.user_id.clone();
    account.display_name = who.name.clone();
    account.avatar_url = who.avatar_url.clone();
    account.scopes = who.scopes.clone();
    account.orgs = orgs.names;
    account
}

/// A pasted token, cleaned: trimmed, not empty, plain printable ASCII, bounded.
///
/// # Errors
///
/// [`ForgeError::Limit`] with a sentence that never repeats the token.
pub fn clean_token(text: &str) -> Result<Secret, ForgeError> {
    let token = text.trim();
    if token.is_empty() {
        return Err(ForgeError::Limit(String::from("the token is empty")));
    }
    if token.len() > MAX_TOKEN_LEN {
        return Err(ForgeError::Limit(format!(
            "a token is at most {MAX_TOKEN_LEN} characters"
        )));
    }
    if !token.chars().all(|c| c.is_ascii_graphic()) {
        return Err(ForgeError::Limit(String::from(
            "a token has no spaces, line breaks or special characters; paste it again",
        )));
    }
    Ok(Secret::new(token))
}

/// Adds an account from a pasted token: checks it against the host, stores it in the keyring,
/// puts the account in the index. Nothing is stored for a token that does not work.
///
/// # Errors
///
/// [`ForgeError::Limit`] for a token or host that cannot be right, the host's error for a token
/// it rejects ([`ForgeError::Unauthorized`]), [`ForgeError::Keyring`] or [`ForgeError::Store`].
pub fn add_pasted(
    http: Arc<dyn Transport>,
    index: &IndexFile,
    grants: &GrantStore,
    forge: ForgeKind,
    host: &str,
    pasted: &str,
    now_ms: i64,
) -> Result<Account, ForgeError> {
    add_pasted_with(
        &|root: &ApiRoot, token: &Secret| -> Box<dyn ApiTransport> {
            Box::new(HttpTransport::new(Arc::clone(&http), root.clone(), Some(token.duplicate())))
        },
        index,
        grants,
        forge,
        host,
        pasted,
        now_ms,
    )
}

/// [`add_pasted`] through the doors of the app (the connector's [`crate::connect::DoorMaker`]),
/// so the dialog and the repository views open their doors the same way.
///
/// # Errors
///
/// As [`add_pasted`].
pub fn add_pasted_through(
    doors: &dyn DoorMaker,
    index: &IndexFile,
    grants: &GrantStore,
    forge: ForgeKind,
    host: &str,
    pasted: &str,
    now_ms: i64,
) -> Result<Account, ForgeError> {
    add_pasted_with(
        &|root: &ApiRoot, token: &Secret| doors.http(root, Some(token.duplicate())),
        index,
        grants,
        forge,
        host,
        pasted,
        now_ms,
    )
}

fn add_pasted_with(
    open: &dyn Fn(&ApiRoot, &Secret) -> Box<dyn ApiTransport>,
    index: &IndexFile,
    grants: &GrantStore,
    forge: ForgeKind,
    host: &str,
    pasted: &str,
    now_ms: i64,
) -> Result<Account, ForgeError> {
    let token = clean_token(pasted)?;
    let grant = Grant::pasted(token.duplicate());
    let landing = Landing {
        index,
        grants,
        forge,
        host,
        now_ms,
    };
    add_with_grant(open, &landing, &token, grant, SignIn::Pasted)
}

/// Where a new account lands: the index and the keyring, and which host it signed in at.
#[derive(Clone, Copy)]
pub struct Landing<'a> {
    pub index: &'a IndexFile,
    pub grants: &'a GrantStore,
    pub forge: ForgeKind,
    pub host: &'a str,
    pub now_ms: i64,
}

/// Adds an account from the tokens of a device-flow or browser sign-in, the way [`add_pasted`]
/// does: the host is asked who the access token belongs to first, and nothing is stored for a
/// token that does not work. The grant keeps the refresh token and the expiry.
///
/// # Errors
///
/// [`ForgeError::Limit`] for a host or a method that cannot be right, the host's error for a token
/// it rejects, [`ForgeError::Keyring`] or [`ForgeError::Store`].
pub fn add_oauth(
    http: Arc<dyn Transport>,
    landing: &Landing<'_>,
    tokens: crate::oauth::Tokens,
    method: SignIn,
) -> Result<Account, ForgeError> {
    add_oauth_with(
        &|root: &ApiRoot, token: &Secret| -> Box<dyn ApiTransport> {
            Box::new(HttpTransport::new(Arc::clone(&http), root.clone(), Some(token.duplicate())))
        },
        landing,
        tokens,
        method,
    )
}

/// [`add_oauth`] through the doors of the app (the connector's [`crate::connect::DoorMaker`]).
///
/// # Errors
///
/// As [`add_oauth`].
pub fn add_oauth_through(
    doors: &dyn DoorMaker,
    landing: &Landing<'_>,
    tokens: crate::oauth::Tokens,
    method: SignIn,
) -> Result<Account, ForgeError> {
    add_oauth_with(
        &|root: &ApiRoot, token: &Secret| doors.http(root, Some(token.duplicate())),
        landing,
        tokens,
        method,
    )
}

fn add_oauth_with(
    open: &dyn Fn(&ApiRoot, &Secret) -> Box<dyn ApiTransport>,
    landing: &Landing<'_>,
    tokens: crate::oauth::Tokens,
    method: SignIn,
) -> Result<Account, ForgeError> {
    if !matches!(method, SignIn::DeviceFlow | SignIn::Pkce) {
        return Err(ForgeError::Limit(String::from(
            "only a device or browser sign-in brings OAuth tokens",
        )));
    }
    let access = tokens.access.duplicate();
    let grant = tokens.into_grant(landing.now_ms, None);
    add_with_grant(open, landing, &access, grant, method)
}

/// The end of every sign-in that leaves a grant: ask the host who `token` is, list the
/// organisations, store the grant, put the account in the index.
fn add_with_grant(
    open: &dyn Fn(&ApiRoot, &Secret) -> Box<dyn ApiTransport>,
    landing: &Landing<'_>,
    token: &Secret,
    grant: Grant,
    method: SignIn,
) -> Result<Account, ForgeError> {
    let Landing {
        index,
        grants,
        forge,
        host,
        now_ms,
    } = *landing;
    if !valid_host(host) {
        return Err(ForgeError::Limit(String::from(
            "the host is no plausible name (letters, digits, - and . only)",
        )));
    }
    let root = root_for(forge, host)?;
    let mut session = Session::new(open(&root, token), root);
    let who = whoami(&mut session, forge)?;
    let list = orgs(&mut session, forge);
    let mut account = account_from(forge, host, &who, list, method, now_ms);
    account.expires_at = grant.expires_at;
    let id = account.id.clone();
    // The token first: an account in the index with no token would be a red row for nothing.
    let before = grants.load(&id).unwrap_or(None);
    grants.save(&id, &grant)?;
    match index.edit(|i| i.upsert(account.clone())) {
        Ok(_) => Ok(account),
        Err(error) => {
            // The index refused (full, unwritable): do not leave a token nobody can see. An account that
            // was there before keeps its own.
            let _ = match before {
                Some(old) => grants.save(&id, &old),
                None => grants.delete(&id),
            };
            Err(error)
        }
    }
}

/// Adds the logins of the user's own `gh` / `glab` for `host`. The active login is asked who it
/// is; the others are added by name. Returns the accounts, in the order the CLI listed them.
///
/// `glab`: the format of its status text is read from its documentation and NOT VERIFIED (no
/// `glab` on the development machine); see [`crate::cli::parse_glab_status`].
///
/// # Errors
///
/// [`ForgeError::DoorClosed`] when the CLI is not there, too old, or signed in nowhere for the
/// host; [`ForgeError::Store`] for the index.
pub fn import_cli(
    spawner: &Arc<dyn Spawner>,
    tool: CliTool,
    program: Option<&str>,
    host: &str,
    index: &IndexFile,
    now_ms: i64,
) -> Result<Vec<Account>, ForgeError> {
    let (forge, method) = match tool {
        CliTool::Gh => (ForgeKind::Github, SignIn::GhCli),
        CliTool::Glab => (ForgeKind::Gitlab, SignIn::GlabCli),
    };
    let program_name = program.unwrap_or(tool.program());
    let login = probe(spawner.as_ref(), tool, program_name, host, None)
        .map_err(ForgeError::DoorClosed)?;
    let root = root_for(forge, host)?;
    let mut accounts: Vec<Account> = Vec::new();
    for found in login.accounts.iter().filter(|a| a.ok) {
        let mut account = Account::new(forge, host, &found.login, method, now_ms);
        if found.active {
            let door = CliTransport::new(tool, host, Arc::clone(spawner))?.with_program(program_name);
            let mut session = Session::new(Box::new(door), root.clone());
            // A profile the host will not give leaves the login alone; the row still works.
            if let Ok(who) = whoami(&mut session, forge) {
                if who.login.eq_ignore_ascii_case(&found.login) {
                    let list = orgs(&mut session, forge);
                    account = account_from(forge, host, &who, list, method, now_ms);
                }
            }
        }
        accounts.push(account);
    }
    if accounts.is_empty() {
        return Err(ForgeError::DoorClosed(DoorProblem::LoginRejected));
    }
    index.edit(|i| {
        for account in &accounts {
            i.upsert(account.clone())?;
        }
        Ok(())
    })?;
    Ok(accounts)
}

#[cfg(test)]
#[path = "signin_test.rs"]
mod signin_test;
