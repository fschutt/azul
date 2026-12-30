//! The access file of a site: how visitors sign in, and the keys of their tokens. The owner's computer writes it, signs it with the
//! control key and gives it to every server of the site; a server takes it when its serial is higher than the one it holds, as it takes a
//! server list ([`crate::serverlist`]). So every server of a network has the same settings and the same keys.
//!
//! ```text
//! azproxy-access 1
//! {"v":1,"site":"shop.example.org","servers":["32 HEX@32 HEX"],"serial":4,"issued":1800000000,"signed_out":0,"settings":{...},"subject_key":"HEX","keys":[...]}
//! sig HEX
//! ```
//!
//! `servers` are the servers that the file is for, each with the network in which it is one ([`ForServer`]). A server hands it to no other one,
//! whatever networks they share, and takes none that does not name it in the network where it is now.
//!
//! Which of two files is the newer one is decided by the serial, then by the time it was signed, then by its hash: two changes that were made
//! at the same moment end on every server with the same one.
//!
//! A site that had settings once is never open because the file is missing: `state/access.txt` ([`mark`]) says that there are some.
//!
//! It holds secrets (the keys, the client secret of the identity provider, the login of the mail server), so it is a file of mode 0600 in
//! `sites/HOST/visitor/`, it travels over ssh or sealed to one server ([`super::share`]), and [`Settings::to_json`] leaves the secrets out
//! for everything that a person reads.
//!
//! The ring of keys: a new key has a time from which it is used, [`KEY_LEAD_SECONDS`] after it was made, so that it is on every server
//! before the first token is made with it. An old key opens tokens until the last session under it has ended. A rotation signs nobody out.

use std::{
    collections::BTreeMap,
    path::PathBuf,
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::{
    access::{MAX_PATTERN, MAX_REQUIRE, WHOLE_SITE},
    text::{hex, unhex, unhex_vec},
};
use azul_crypto::{
    sig::{self, SigSet, SigningKeys, VerifyKeys},
    Policy, Rng,
};
use serde_json::{json, Map, Value};
use zeroize::{Zeroize, Zeroizing};

use crate::{
    control,
    limits::Limits,
    records::{not_for, ForServer, NotFor, Refusal, FINGERPRINT_DIGITS, MAX_SIGNATURE_HEX, MAX_SKEW_SECONDS},
    service_state::{ServiceState, Word},
    store::Store,
};

pub use azlin_sdt::access::{Mode, MODES};

/// The first line of the file.
pub const HEADER: &str = "azproxy-access 1";
/// The domain of the signature: a signature of an access file is no signature of a record or a list.
pub const DOMAIN: &str = "azproxy-access-1";
/// The most bytes of the file.
pub const MAX_BYTES: usize = 192 * 1024;
/// The seconds between the making of a key and its first use: the time a server that was off has to get it.
pub const KEY_LEAD_SECONDS: u64 = 3_600;
/// The most keys of a ring.
pub const MAX_KEYS: usize = 8;
/// The longest life of a session, in hours (90 days).
pub const MAX_SESSION_HOURS: u64 = 90 * 24;
/// The life of a session when the owner names none, in hours (7 days).
pub const DEFAULT_SESSION_HOURS: u64 = 7 * 24;
/// The most people in the list of the mode team.
pub const MAX_TEAM: usize = 500;
/// The most servers of a site (a network has at most as many).
pub const MAX_SERVERS: usize = 64;
/// The most claims that a token carries.
pub const MAX_CLAIMS: usize = 16;

fn malformed(text: impl Into<String>) -> Refusal {
    Refusal::new("access-malformed", text)
}

/// The user table of the mode users: names of a table and its columns, checked to be plain names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserTable {
    pub table: String,
    pub id: String,
    pub login: String,
    /// A second column that a visitor may type instead (the address beside the name).
    pub login2: Option<String>,
    pub hash: String,
    /// The kinds of hash the table holds: `bcrypt`, `argon2id`, `phpass`.
    pub kinds: Vec<String>,
    /// The column with the mail address, when a sign-in by a link in a mail is offered too.
    pub email_link: Option<String>,
    /// Claim name to column. `user.id` is always the id column.
    pub claims: BTreeMap<String, String>,
}

/// The identity provider of the modes idp and team.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Idp {
    pub issuer: String,
    pub client_id: String,
    pub client_secret: Option<Zeroizing<String>>,
    /// The words on the button.
    pub name: String,
    pub scopes: String,
    /// The provider has no post-quantum key exchange: a classical one is allowed for its host and no other.
    pub classical: bool,
    /// The provider checks every mail address and does not say so in `email_verified` (a company's own directory).
    pub trust_email: bool,
    /// Claim name to `CLAIM` (its value) or `CLAIM=VALUE` (1 when the claim is or holds that value).
    pub claims: BTreeMap<String, String>,
}

/// Who may make an account with a passkey.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Signup {
    Open,
    /// Only with an invitation that the owner made.
    #[default]
    Invite,
}

/// One person of the mode team.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub email: String,
    pub groups: Vec<String>,
}

/// The mail server that sends the sign-in links.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mail {
    pub host: String,
    pub port: u16,
    /// TLS from the first byte (port 465); else STARTTLS, which is then required.
    pub implicit_tls: bool,
    pub user: Option<String>,
    pub password: Option<Zeroizing<String>>,
    pub from: String,
}

impl Mail {
    /// The settings as JSON; the password as [`Settings::to_json`] says it.
    #[must_use]
    pub fn to_json(&self, secrets: bool) -> Value {
        json!({
            "host": self.host, "port": self.port, "implicit_tls": self.implicit_tls, "user": self.user,
            "password": secret_or_true(self.password.as_ref(), secrets), "from": self.from,
        })
    }

    /// Reads the settings of a mail server; a password that is `true` or left out is the one of `before`, as in [`Settings::from_json`].
    ///
    /// # Errors
    ///
    /// `access-malformed` with a sentence for the first thing that is wrong.
    pub fn from_json(value: &Value, before: Option<&Mail>) -> Result<Mail, Refusal> {
        mail_of(value, before)
    }
}

/// Which paths only a visitor reaches who has signed in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Require {
    /// All of them. Settings that name no path mean this one: a mode was chosen to close something.
    #[default]
    Site,
    /// The ones of these patterns (as in `[routes] deny`). The files of the page and its data are closed with it; a script of the build that holds
    /// text of the page is not: name `/assets/*` as well then.
    Paths(Vec<String>),
    /// None: everybody sees the site, and its pages offer the sign-in (`azl.signIn()`). Only [`NOTHING`] says so.
    Nothing,
}

/// The word of [`Require::Nothing`].
pub const NOTHING: &str = "nothing";

impl Require {
    fn from_json(all: &Members<'_>) -> Result<Require, Refusal> {
        match all.get("require") {
            Some(Value::String(word)) if word == NOTHING => return Ok(Require::Nothing),
            Some(Value::String(_)) => return Err(malformed(format!("require is a list of paths, or {NOTHING:?} when everybody may see the site and a sign-in is only offered"))),
            Some(_) | None => {}
        }
        let paths = all.texts("require", MAX_REQUIRE, MAX_PATTERN)?;
        for pattern in &paths {
            azlin_sdt::access::check(pattern).map_err(malformed)?;
        }
        Ok(if paths.is_empty() || paths == [WHOLE_SITE] { Require::Site } else { Require::Paths(paths) })
    }

    fn to_json(&self) -> Value {
        match self {
            Require::Site => json!([WHOLE_SITE]),
            Require::Paths(paths) => json!(paths),
            Require::Nothing => json!(NOTHING),
        }
    }

    /// The patterns of the paths.
    #[must_use]
    pub fn patterns(&self) -> Vec<String> {
        match self {
            Require::Site => vec![WHOLE_SITE.to_string()],
            Require::Paths(paths) => paths.clone(),
            Require::Nothing => Vec::new(),
        }
    }
}

/// What the owner chooses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub mode: Mode,
    /// It counts when `mode` has a sign-in.
    pub require: Require,
    pub session_hours: u64,
    /// What the sign-in page calls the site.
    pub title: String,
    /// The colour of its button, `#rrggbb`.
    pub accent: Option<String>,
    pub users: Option<UserTable>,
    pub idp: Option<Idp>,
    pub signup: Signup,
    pub team: Vec<Member>,
    pub mail: Option<Mail>,
}

impl Settings {
    /// Whether nobody has to sign in anywhere.
    #[must_use]
    pub fn lets_everybody_in(&self) -> bool {
        self.mode == Mode::Anonymous || self.require == Require::Nothing
    }

    /// Whether everybody whom these settings let in is let in by `other` too, to the same paths. Example: the list of the team was `anna, ben`, and the owner took
    /// ben away: the later settings let in no more than the ones of before, and the ones of before let in more. A difference that this does not know counts as more.
    #[must_use]
    pub fn lets_in_no_more_than(&self, other: &Settings) -> bool {
        if other.lets_everybody_in() {
            return true;
        }
        let covers = self.require == Require::Site || other.require.patterns().iter().all(|path| self.require.patterns().contains(path));
        let team = self.team.iter().all(|one| other.team.iter().any(|two| (&one.id, &one.email) == (&two.id, &two.email)));
        let provider = match (&self.idp, &other.idp) {
            (Some(one), Some(two)) => (&one.issuer, &one.client_id, one.trust_email) == (&two.issuer, &two.client_id, two.trust_email),
            (None, _) => true,
            (Some(_), None) => false,
        };
        self.mode == other.mode && covers && team && provider && self.users == other.users && (self.signup == other.signup || self.signup == Signup::Invite) && (self.mail.is_none() || other.mail.is_some()) && self.session_hours <= other.session_hours
    }
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { mode: Mode::Anonymous, require: Require::Site, session_hours: DEFAULT_SESSION_HOURS, title: String::new(), accent: None, users: None, idp: None, signup: Signup::Invite, team: Vec::new(), mail: None }
    }
}

/// Reads the members of an object by name and says which one is not known.
struct Members<'a> {
    what: &'static str,
    map: &'a Map<String, Value>,
}

impl<'a> Members<'a> {
    fn of(what: &'static str, value: &'a Value, known: &[&str]) -> Result<Members<'a>, Refusal> {
        let map = value.as_object().ok_or_else(|| malformed(format!("{what} is an object")))?;
        if let Some(name) = map.keys().find(|name| !known.contains(&name.as_str())) {
            return Err(malformed(format!("{what} has no setting {name:?}")));
        }
        Ok(Members { what, map })
    }

    fn get(&self, name: &str) -> Option<&'a Value> {
        self.map.get(name).filter(|value| !value.is_null())
    }

    fn text(&self, name: &str, most: usize) -> Result<Option<String>, Refusal> {
        let Some(value) = self.get(name) else { return Ok(None) };
        let text = value.as_str().ok_or_else(|| malformed(format!("{name} of {} is text", self.what)))?.trim();
        if text.chars().count() > most || text.chars().any(char::is_control) {
            return Err(malformed(format!("{name} of {} is one line of at most {most} characters", self.what)));
        }
        Ok((!text.is_empty()).then(|| text.to_string()))
    }

    fn need(&self, name: &str, most: usize) -> Result<String, Refusal> {
        self.text(name, most)?.ok_or_else(|| malformed(format!("{} needs {name}", self.what)))
    }

    fn number(&self, name: &str, least: u64, most: u64) -> Result<Option<u64>, Refusal> {
        let Some(value) = self.get(name) else { return Ok(None) };
        value.as_u64().filter(|number| (least..=most).contains(number)).map(Some).ok_or_else(|| malformed(format!("{name} of {} is a number from {least} to {most}", self.what)))
    }

    fn flag(&self, name: &str) -> Result<bool, Refusal> {
        self.get(name).map_or(Ok(false), |value| value.as_bool().ok_or_else(|| malformed(format!("{name} of {} is true or false", self.what))))
    }

    fn texts(&self, name: &str, most: usize, chars: usize) -> Result<Vec<String>, Refusal> {
        let Some(value) = self.get(name) else { return Ok(Vec::new()) };
        let list = value.as_array().filter(|list| list.len() <= most).ok_or_else(|| malformed(format!("{name} of {} is a list of at most {most}", self.what)))?;
        list.iter()
            .map(|item| item.as_str().map(str::trim).filter(|text| !text.is_empty() && text.chars().count() <= chars && !text.chars().any(char::is_control)).map(str::to_string).ok_or_else(|| malformed(format!("{name} of {} holds lines of at most {chars} characters", self.what))))
            .collect()
    }

    fn claims(&self, value_ok: &dyn Fn(&str) -> bool) -> Result<BTreeMap<String, String>, Refusal> {
        let Some(value) = self.get("claims") else { return Ok(BTreeMap::new()) };
        let map = value.as_object().filter(|map| map.len() <= MAX_CLAIMS).ok_or_else(|| malformed(format!("claims of {} is an object of at most {MAX_CLAIMS}", self.what)))?;
        let mut claims = BTreeMap::new();
        for (name, from) in map {
            let plain = name.len() <= 64 && name.starts_with(|c: char| c.is_ascii_lowercase()) && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.');
            let from = from.as_str().filter(|from| value_ok(from)).ok_or_else(|| malformed(format!("the claim {name} of {} names no source", self.what)))?;
            if !plain || name == "user.id" {
                return Err(malformed(format!("{name:?} is no name for a claim: small letters, digits, _ and . (user.id is always there)")));
            }
            claims.insert(name.clone(), from.to_string());
        }
        Ok(claims)
    }
}

/// A plain name of a table or a column. It is written into a statement between quotes, so nothing else is taken.
fn plain_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The host of an address of a provider: `https://` everywhere, `http://` on this computer only (a test bed).
pub(crate) fn web_address(address: &str) -> bool {
    let plain = |rest: &str| {
        let authority = rest.split('/').next().unwrap_or("");
        !authority.is_empty() && !authority.contains('@') && address.bytes().all(|b| b.is_ascii_graphic() && !b"?#\\\"<>".contains(&b))
    };
    if let Some(rest) = address.strip_prefix("https://") {
        return plain(rest);
    }
    let Some(rest) = address.strip_prefix("http://") else { return false };
    let host = rest.split('/').next().unwrap_or("").split(':').next().unwrap_or("");
    plain(rest) && matches!(host, "127.0.0.1" | "localhost")
}

/// Whether `text` can stand as a mail address in an envelope and a header.
#[must_use]
pub fn mail_address(text: &str) -> bool {
    text.len() <= 254
        && text.split_once('@').is_some_and(|(name, domain)| !name.is_empty() && name.len() <= 64 && !domain.contains('@') && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.') && domain.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.'))
        && text.bytes().all(|b| b.is_ascii_graphic() && !b"<>()[]\\,;:\"".contains(&b))
}

/// A secret in the JSON of the settings: itself, or the word `true` for a screen.
fn secret_or_true(value: Option<&Zeroizing<String>>, secrets: bool) -> Value {
    match value {
        None => Value::Null,
        Some(text) if secrets => Value::String(text.to_string()),
        Some(_) => Value::Bool(true),
    }
}

fn members_or_null<T>(value: Option<&T>, to: impl Fn(&T) -> Value) -> Value {
    value.map_or(Value::Null, to)
}

impl Settings {
    /// The settings as JSON. Without `secrets`, a secret is the word `true` when it is set: this is the form for a screen.
    #[must_use]
    pub fn to_json(&self, secrets: bool) -> Value {
        json!({
            "mode": self.mode.word(),
            // Without a sign-in no path needs one.
            "require": if self.mode == Mode::Anonymous && self.require == Require::Site { json!([]) } else { self.require.to_json() },
            "session_hours": self.session_hours,
            "title": self.title,
            "accent": self.accent,
            "users": members_or_null(self.users.as_ref(), |users| json!({
                "table": users.table, "id": users.id, "login": users.login, "login2": users.login2, "hash": users.hash,
                "kinds": users.kinds, "email_link": users.email_link, "claims": users.claims,
            })),
            "idp": members_or_null(self.idp.as_ref(), |idp| json!({
                "issuer": idp.issuer, "client_id": idp.client_id, "client_secret": secret_or_true(idp.client_secret.as_ref(), secrets),
                "name": idp.name, "scopes": idp.scopes, "classical": idp.classical, "trust_email": idp.trust_email, "claims": idp.claims,
            })),
            "signup": match self.signup { Signup::Open => "open", Signup::Invite => "invite" },
            "team": self.team.iter().map(|member| json!({"id": member.id, "name": member.name, "email": member.email, "groups": member.groups})).collect::<Vec<_>>(),
            "mail": members_or_null(self.mail.as_ref(), |mail| mail.to_json(secrets)),
        })
    }

    /// Reads the settings. A secret that is `true` or left out is the one of `before`, as long as it goes to the same place: a screen
    /// that never had the secret can save the rest.
    ///
    /// # Errors
    ///
    /// `access-malformed` with a sentence for the first thing that is wrong.
    pub fn from_json(value: &Value, before: Option<&Settings>) -> Result<Settings, Refusal> {
        let all = Members::of("the access settings", value, &["mode", "require", "session_hours", "title", "accent", "users", "idp", "signup", "team", "mail"])?;
        let word = all.text("mode", 20)?.unwrap_or_else(|| "anonymous".to_string());
        let mode = Mode::from_word(&word).ok_or_else(|| malformed(format!("the mode {word:?} is none of {}", MODES.map(|(_, word)| word).join(", "))))?;
        let require = Require::from_json(&all)?;
        let accent = all.text("accent", 7)?;
        if accent.as_ref().is_some_and(|accent| accent.len() != 7 || !accent.starts_with('#') || !accent[1..].bytes().all(|b| b.is_ascii_hexdigit())) {
            return Err(malformed("accent is a colour of the form #1a2b3c"));
        }
        let signup = match all.text("signup", 10)?.as_deref() {
            None | Some("invite") => Signup::Invite,
            Some("open") => Signup::Open,
            Some(_) => return Err(malformed("signup is open or invite")),
        };
        let settings = Settings {
            mode,
            require,
            session_hours: all.number("session_hours", 1, MAX_SESSION_HOURS)?.unwrap_or(DEFAULT_SESSION_HOURS),
            title: all.text("title", 80)?.unwrap_or_default(),
            accent,
            users: all.get("users").map(users_of).transpose()?,
            idp: all.get("idp").map(|value| idp_of(value, before.and_then(|before| before.idp.as_ref()))).transpose()?,
            signup,
            team: team_of(all.get("team"))?,
            mail: all.get("mail").map(|value| mail_of(value, before.and_then(|before| before.mail.as_ref()))).transpose()?,
        };
        match mode {
            Mode::Users if settings.users.is_none() => Err(malformed("the mode users needs the user table (users)")),
            Mode::Users if settings.users.as_ref().is_some_and(|users| users.email_link.is_some()) && settings.mail.is_none() => Err(malformed("a sign-in by mail needs the mail server (mail)")),
            Mode::Idp if settings.idp.is_none() => Err(malformed("the mode idp needs the identity provider (idp)")),
            Mode::Team if settings.team.is_empty() => Err(malformed("the mode team needs at least one person (team)")),
            _ => Ok(settings),
        }
    }

    /// The seconds a session lasts.
    #[must_use]
    pub fn session_seconds(&self) -> u64 {
        self.session_hours.clamp(1, MAX_SESSION_HOURS) * 3_600
    }
}

/// A secret from the settings: a text, or the one of before for `true` and for a member that is not there.
fn secret_of(all: &Members<'_>, name: &str, before: Option<&Zeroizing<String>>) -> Result<Option<Zeroizing<String>>, Refusal> {
    match all.get(name) {
        None => Ok(before.cloned()),
        // A screen says `true` for a secret that it never saw. When there is none for this place, the owner has to type it.
        Some(Value::Bool(true)) => before.cloned().map(Some).ok_or_else(|| malformed(format!("{name} of {} has to be typed again: the one that was saved was for another address or user", all.what))),
        Some(Value::Bool(false)) => Ok(None),
        Some(Value::String(text)) if text.len() <= 4096 && !text.chars().any(char::is_control) => Ok((!text.is_empty()).then(|| Zeroizing::new(text.clone()))),
        Some(_) => Err(malformed(format!("{name} is one line of text"))),
    }
}

fn users_of(value: &Value) -> Result<UserTable, Refusal> {
    let all = Members::of("users", value, &["table", "id", "login", "login2", "hash", "kinds", "email_link", "claims"])?;
    let users = UserTable {
        table: all.need("table", 64)?,
        id: all.need("id", 64)?,
        login: all.need("login", 64)?,
        login2: all.text("login2", 64)?,
        hash: all.need("hash", 64)?,
        kinds: all.texts("kinds", 3, 10)?,
        email_link: all.text("email_link", 64)?,
        claims: all.claims(&plain_name)?,
    };
    let names = [Some(&users.table), Some(&users.id), Some(&users.login), users.login2.as_ref(), Some(&users.hash), users.email_link.as_ref()];
    if let Some(name) = names.into_iter().flatten().find(|name| !plain_name(name)) {
        return Err(malformed(format!("{name:?} is no name of a table or a column: letters, digits and _")));
    }
    if users.kinds.is_empty() || users.kinds.iter().any(|kind| !matches!(kind.as_str(), "bcrypt" | "argon2id" | "phpass")) {
        return Err(malformed("kinds of users names the hashes of the table: bcrypt, argon2id, phpass"));
    }
    if users.claims.values().any(|column| column.eq_ignore_ascii_case(&users.hash)) {
        return Err(malformed("the column of the password hash is never a claim"));
    }
    Ok(users)
}

fn idp_of(value: &Value, before: Option<&Idp>) -> Result<Idp, Refusal> {
    let all = Members::of("idp", value, &["issuer", "client_id", "client_secret", "name", "scopes", "classical", "trust_email", "claims"])?;
    let (issuer, client_id) = (all.need("issuer", 400)?, all.need("client_id", 255)?);
    if !web_address(&issuer) {
        return Err(malformed(format!("the issuer {issuer:?} is no address of the form https://id.example.org")));
    }
    let same = before.filter(|before| before.issuer == issuer && before.client_id == client_id);
    let scopes = all.text("scopes", 400)?.unwrap_or_else(|| "openid email profile".to_string());
    if !scopes.split(' ').any(|scope| scope == "openid") {
        return Err(malformed("the scopes of idp hold openid"));
    }
    let source = |from: &str| !from.is_empty() && from.chars().count() <= 200 && !from.starts_with('=') && !from.chars().any(char::is_control);
    Ok(Idp { client_secret: secret_of(&all, "client_secret", same.and_then(|same| same.client_secret.as_ref()))?, name: all.text("name", 60)?.unwrap_or_default(), scopes, classical: all.flag("classical")?, trust_email: all.flag("trust_email")?, claims: all.claims(&source)?, issuer, client_id })
}

fn team_of(value: Option<&Value>) -> Result<Vec<Member>, Refusal> {
    let Some(value) = value else { return Ok(Vec::new()) };
    let list = value.as_array().filter(|list| list.len() <= MAX_TEAM).ok_or_else(|| malformed(format!("team is a list of at most {MAX_TEAM} people")))?;
    let mut team: Vec<Member> = Vec::with_capacity(list.len());
    for person in list {
        let all = Members::of("a person of team", person, &["id", "name", "email", "groups"])?;
        let email = all.need("email", 254)?.to_ascii_lowercase();
        if !mail_address(&email) {
            return Err(malformed(format!("{email:?} is no mail address")));
        }
        let member = Member { id: all.text("id", 64)?.unwrap_or_else(|| email.clone()), name: all.text("name", 120)?.unwrap_or_default(), email, groups: all.texts("groups", 32, 64)? };
        if team.iter().any(|other| other.id == member.id || other.email == member.email) {
            return Err(malformed(format!("{} is in team twice", member.email)));
        }
        team.push(member);
    }
    Ok(team)
}

fn mail_of(value: &Value, before: Option<&Mail>) -> Result<Mail, Refusal> {
    let all = Members::of("mail", value, &["host", "port", "implicit_tls", "user", "password", "from"])?;
    let host = all.need("host", 253)?.to_ascii_lowercase();
    if !host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.') {
        return Err(malformed(format!("{host:?} is no name of a mail server")));
    }
    let port = u16::try_from(all.number("port", 1, 65_535)?.unwrap_or(587)).unwrap_or(587);
    let (user, from) = (all.text("user", 254)?, all.need("from", 254)?);
    if !mail_address(&from) {
        return Err(malformed(format!("the sender {from:?} is no mail address")));
    }
    let same = before.filter(|before| before.host == host && before.user == user);
    Ok(Mail { password: secret_of(&all, "password", same.and_then(|same| same.password.as_ref()))?, implicit_tls: all.flag("implicit_tls")? || port == 465, host, port, user, from })
}

/// One key of the ring.
#[derive(Clone, PartialEq, Eq)]
pub struct SiteKey {
    /// Seconds since 1970 from which tokens are made with it.
    pub from: u64,
    pub secret: Zeroizing<[u8; 32]>,
}

impl std::fmt::Debug for SiteKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SiteKey(from {})", self.from)
    }
}

fn fresh(rng: &mut dyn Rng) -> Result<Zeroizing<[u8; 32]>, Refusal> {
    let mut secret = Zeroizing::new([0u8; 32]);
    rng.fill(&mut *secret).map_err(|_| Refusal::new("entropy", "the random source of this computer did not answer"))?;
    Ok(secret)
}

/// What an access file says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Access {
    pub site: String,
    /// The servers that the file is for.
    pub servers: Vec<ForServer>,
    /// For new settings the time they were made, or one more than the serial before when that is higher: settings that a server holds which did
    /// not answer are older, however often they were changed. A change that leaves the settings as they are (a new key, a new server, a sign-out)
    /// has one more than the file it was made from, so that it never puts old settings over newer ones that a silent server holds.
    pub serial: u64,
    pub issued: u64,
    /// When the owner last signed everybody out. The sessions of before are over because their keys are gone, and each server notes the time with
    /// what it learns from visitors ([`super::journal`]): settings that do not know of the sign-out do not undo it.
    pub signed_out: u64,
    pub settings: Settings,
    /// Makes the id of a person from what the provider calls them. It stays the same for the life of the site.
    pub subject_key: Zeroizing<[u8; 32]>,
    /// The ring, the oldest key first.
    pub keys: Vec<SiteKey>,
}

impl Access {
    /// The first access file of a site.
    ///
    /// # Errors
    ///
    /// `entropy` when the random source does not answer.
    pub fn first(site: &str, servers: Vec<ForServer>, settings: Settings, now: u64, rng: &mut dyn Rng) -> Result<Access, Refusal> {
        Ok(Access { site: site.to_string(), servers, serial: now, issued: now, signed_out: 0, settings, subject_key: fresh(rng)?, keys: vec![SiteKey { from: 0, secret: fresh(rng)? }] })
    }

    /// Which settings these are, whatever they say now: two sites of one name that began apart have two. It does not reveal the key.
    #[must_use]
    pub fn family(&self) -> String {
        let text = [b"azproxy-access-family 1\0".as_slice(), self.subject_key.as_slice()].concat();
        azlin_sdt::text::hex(&azul_crypto::hash::blake3_256(&Zeroizing::new(text))[..8])
    }

    /// Whether the server with this fingerprint is one of those that the file is for, whatever network it was in.
    #[must_use]
    pub fn names(&self, id: &str) -> bool {
        self.servers.iter().any(|server| server.id == id)
    }

    /// The next one, with other settings. The keys stay.
    #[must_use]
    pub fn with_settings(&self, settings: Settings, now: u64) -> Access {
        Access { serial: self.serial.saturating_add(1).max(now), issued: now, settings, ..self.clone() }
    }

    /// The next one with the same settings.
    fn following(&self, now: u64) -> Access {
        Access { serial: self.serial.saturating_add(1), issued: now, ..self.clone() }
    }

    /// The next one, for other servers. The settings and the keys stay.
    #[must_use]
    pub fn for_servers(&self, servers: Vec<ForServer>, now: u64) -> Access {
        Access { servers, ..self.following(now) }
    }

    /// Whether this one takes the place of `other`: by the serial, the last sign-out for everybody, the time and the hash, so that every server
    /// decides the same. A change that was made in the same moment from the settings of before does not bring back who was signed out.
    #[must_use]
    pub fn replaces(&self, other: &Access) -> bool {
        let rank = |access: &Access| (access.serial, access.signed_out, access.issued, azul_crypto::hash::blake3_256(access.body().as_bytes()));
        rank(self) > rank(other)
    }

    /// The next one, with one more key: it is used from [`KEY_LEAD_SECONDS`] after `now`, and keys whose last session has ended go.
    ///
    /// # Errors
    ///
    /// `access-rotation` when the last rotation has not come into use yet, or when the ring is full of keys that still have sessions.
    pub fn rotated(&self, now: u64, rng: &mut dyn Rng) -> Result<Access, Refusal> {
        if self.keys.last().is_some_and(|last| last.from > now) {
            return Err(Refusal::new("access-rotation", "the last new key is not in use yet: rotate again in an hour"));
        }
        let mut next = self.following(now);
        next.keys = self.keys.iter().enumerate().filter(|(at, _)| self.alive(*at, now)).map(|(_, key)| key.clone()).collect();
        if next.keys.len() >= MAX_KEYS {
            return Err(Refusal::new("access-rotation", format!("{MAX_KEYS} keys still have sessions: rotate again later, or sign everybody out")));
        }
        next.keys.push(SiteKey { from: now + KEY_LEAD_SECONDS, secret: fresh(rng)? });
        Ok(next)
    }

    /// The next one with everybody signed out: every session of before is over and the old keys are gone at once. A server with newer settings
    /// keeps those, and notes the sign-out all the same ([`accept`]).
    ///
    /// # Errors
    ///
    /// `entropy` when the random source does not answer.
    pub fn signed_out(&self, now: u64, rng: &mut dyn Rng) -> Result<Access, Refusal> {
        let mut next = self.following(now);
        next.signed_out = now;
        next.keys = vec![SiteKey { from: 0, secret: fresh(rng)? }];
        Ok(next)
    }

    /// Whether the key at `at` still opens tokens: it is the newest, or the next one has been in use for less than the longest session.
    #[must_use]
    pub fn alive(&self, at: usize, now: u64) -> bool {
        self.keys.get(at + 1).is_none_or(|next| now < next.from.saturating_add(MAX_SESSION_HOURS * 3_600 + KEY_LEAD_SECONDS))
    }

    /// The key that tokens are made with at `now`.
    #[must_use]
    pub fn current(&self, now: u64) -> usize {
        self.keys.iter().rposition(|key| key.from <= now).unwrap_or(0)
    }

    /// The signed part of the file.
    #[must_use]
    pub fn body(&self) -> Zeroizing<String> {
        let mut line = json!({
            "v": 1, "site": self.site, "servers": self.servers.iter().map(ToString::to_string).collect::<Vec<_>>(), "serial": self.serial, "issued": self.issued, "signed_out": self.signed_out,
            "settings": self.settings.to_json(true),
            "subject_key": hex(&*self.subject_key),
            "keys": self.keys.iter().map(|key| json!({"from": key.from, "secret": hex(&*key.secret)})).collect::<Vec<_>>(),
        })
        .to_string();
        let body = Zeroizing::new(format!("{HEADER}\n{line}\n"));
        line.zeroize();
        body
    }

    /// Reads the signed part.
    ///
    /// # Errors
    ///
    /// `access-malformed`, and `access-unsupported` for a version this program does not know.
    pub fn parse_body(text: &str) -> Result<Access, Refusal> {
        let line = text.strip_prefix(HEADER).and_then(|rest| rest.strip_prefix('\n')).and_then(|rest| rest.strip_suffix('\n')).filter(|line| !line.contains('\n')).ok_or_else(|| malformed("this is no access file"))?;
        let value: Value = serde_json::from_str(line).map_err(|_| malformed("the access file is no JSON"))?;
        let all = Members::of("the access file", &value, &["v", "site", "servers", "serial", "issued", "signed_out", "settings", "subject_key", "keys"])?;
        if all.number("v", 0, u64::MAX)? != Some(1) {
            return Err(Refusal::new("access-unsupported", "this program reads version 1 of the access file"));
        }
        let site = all.need("site", 253)?;
        if !crate::store::valid_site_name(&site) {
            return Err(malformed(format!("{site:?} is no host name")));
        }
        let words = all.texts("servers", MAX_SERVERS, 2 * FINGERPRINT_DIGITS + 1)?;
        let servers = words.iter().map(|word| ForServer::of_word(word)).collect::<Option<Vec<_>>>().filter(|servers| !servers.is_empty()).ok_or_else(|| malformed("the access file names no server that it is for"))?;
        let number = |name: &str| all.number(name, 0, u64::from(u32::MAX) * 1_000)?.ok_or_else(|| malformed(format!("the access file has no {name}")));
        let list = all.get("keys").and_then(Value::as_array).filter(|list| (1..=MAX_KEYS).contains(&list.len())).ok_or_else(|| malformed(format!("the access file has 1 to {MAX_KEYS} keys")))?;
        let mut keys: Vec<SiteKey> = Vec::with_capacity(list.len());
        for item in list {
            let secret = item.get("secret").and_then(Value::as_str).and_then(unhex::<32>);
            let (Some(from), Some(secret)) = (item.get("from").and_then(Value::as_u64), secret) else { return Err(malformed("a key of the access file is not readable")) };
            if keys.last().is_some_and(|last| last.from >= from) {
                return Err(malformed("the keys of the access file are not in order"));
            }
            keys.push(SiteKey { from, secret: Zeroizing::new(secret) });
        }
        let subject_key = Zeroizing::new(all.need("subject_key", 64)?);
        Ok(Access {
            serial: number("serial")?,
            issued: number("issued")?,
            signed_out: number("signed_out")?,
            servers,
            settings: Settings::from_json(all.get("settings").unwrap_or(&Value::Null), None)?,
            subject_key: Zeroizing::new(unhex::<32>(&subject_key).ok_or_else(|| malformed("the subject key is not readable"))?),
            keys,
            site,
        })
    }
}

/// The signed text of `access`.
///
/// # Errors
///
/// `access-too-large` over the cap, `access-signature` when the signature role refuses.
pub fn sign(access: &Access, keys: &SigningKeys, now: u64, rng: &mut dyn Rng) -> Result<Zeroizing<String>, Refusal> {
    let body = access.body();
    if body.len() > MAX_BYTES - MAX_SIGNATURE_HEX {
        return Err(Refusal::new("access-too-large", format!("the access settings are at most {} bytes", MAX_BYTES - MAX_SIGNATURE_HEX)));
    }
    let set = sig::sign(&Policy::strongest().at(now), keys, DOMAIN, body.as_bytes(), rng).map_err(|error| Refusal::new("access-signature", format!("the access file could not be signed: {error:?}")))?;
    Ok(Zeroizing::new(format!("{}sig {}\n", *body, hex(&set.to_bytes()))))
}

/// Checks the signature of `text` against the owner's key, then reads it.
///
/// # Errors
///
/// `access-signature`, `access-future` for one that is dated more than a day ahead, and the refusals of [`Access::parse_body`].
pub fn open(owner: &VerifyKeys, text: &str, now: u64) -> Result<Access, Refusal> {
    let refused = || Refusal::new("access-signature", "the signature of the access file does not verify against the owner key this server trusts");
    if text.len() > MAX_BYTES {
        return Err(Refusal::new("access-too-large", format!("an access file is at most {MAX_BYTES} bytes")));
    }
    let at = text.rfind("\nsig ").ok_or_else(|| malformed("the access file has no signature"))?;
    let (body, signature) = (&text[..=at], text[at + 5..].trim_end_matches('\n'));
    let policy = Policy::strongest().at(now);
    let set = unhex_vec(signature).filter(|_| signature.len() <= MAX_SIGNATURE_HEX).and_then(|bytes| SigSet::from_bytes(&bytes, &policy.limits).ok()).ok_or_else(refused)?;
    if set.suite != owner.suite || !sig::verify(&policy, owner, DOMAIN, body.as_bytes(), &set).is_verified() {
        return Err(refused());
    }
    let access = Access::parse_body(body)?;
    if access.issued > now.saturating_add(MAX_SKEW_SECONDS) {
        return Err(Refusal::new("access-future", "the access file is dated more than a day ahead of the clock of this server"));
    }
    Ok(access)
}

/// The access file of the site whose folder is `site`.
#[must_use]
pub fn file(site: &Store) -> PathBuf {
    site.root().join("visitor").join("access.txt")
}

/// The signed text that the site holds, `None` when it holds none.
///
/// # Errors
///
/// A failure for a file that is open to others or cannot be read: it is never taken for none.
pub fn held_text(site: &Store) -> Result<Option<Zeroizing<String>>, Failure> {
    let path = file(site);
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(Failure::io(&path.display().to_string(), &error)),
        Ok(_) => {}
    }
    perm::check_private(&path, "the access file of a site")?;
    let bytes = perm::read_capped(&path, MAX_BYTES as u64)?;
    String::from_utf8(bytes).map(|text| Some(Zeroizing::new(text))).map_err(|_| Failure::config("access", "the access file is no text"))
}

/// The owner key that the proxy of `store` (the proxy or one of its sites) trusts.
fn owner_of(store: &Store) -> Result<VerifyKeys, Failure> {
    control::read_trusted(&store.proxy())?.ok_or_else(|| Failure::new(exit::REFUSED, "no-owner-control-key", "this server trusts no owner key yet: run azproxy trust with the public control key of the owner"))
}

/// Notes in `state/access.txt` how the sign-in of the site stands, for `azproxy status` and the site list. It is also the mark that the site has
/// settings: as long as it is there, a site without its access file is closed and not open.
///
/// # Errors
///
/// An IO failure (74).
pub fn mark(site: &Store, word: Word, serial: u64, note: &str, now: u64) -> Result<(), Failure> {
    let path = site.access_state_file();
    if let Some(folder) = path.parent() {
        perm::make_private_dir(folder)?;
    }
    ServiceState::new(now, word, serial, note).note_in(&path)
}

/// Whether the site had settings once.
#[must_use]
pub fn is_marked(site: &Store) -> bool {
    std::fs::symlink_metadata(site.access_state_file()).is_ok()
}

/// The access file that the site holds, checked again. A file that was signed with a key that the owner has replaced since
/// (`azproxy trust --replace`) still counts: the server took it when that key was the owner's. A new one is taken from the owner of now only
/// ([`accept`]).
///
/// # Errors
///
/// A failure for a file that is damaged, or signed by a key that never was the owner's.
pub fn held(site: &Store, now: u64) -> Result<Option<Access>, Failure> {
    let Some(text) = held_text(site)? else { return Ok(None) };
    let mut opened = open(&owner_of(site)?, &text, now);
    if opened.as_ref().is_err_and(|refusal| refusal.code == "access-signature") {
        opened = control::former_owners(&site.proxy()).iter().find_map(|key| open(key, &text, now).ok()).map_or(opened, Ok);
    }
    let access = opened.map_err(|refusal| Failure::new(exit::CONFIG, refusal.code, refusal.text))?;
    if site.site_name().is_some_and(|name| name != access.site) {
        return Err(Failure::new(exit::CONFIG, "access-site", format!("the access file is the one of {}", access.site)));
    }
    Ok(Some(access))
}

/// What a server did with an access file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Taken {
    pub site: String,
    pub serial: u64,
    /// Whether it is a new one; `false` for the one the server held already.
    pub new: bool,
}

impl Taken {
    #[must_use]
    pub fn line(&self) -> String {
        let word = if self.new { "taken" } else { "held already" };
        format!("access of {}: {word}, serial {}", self.site, self.serial)
    }
}

/// Who gave a file to [`accept`].
#[derive(Clone, Copy, Debug)]
pub enum From<'a> {
    /// The owner, over ssh or on this computer. A site that is not here yet gets its folder, when there is room for one more, so that its
    /// settings are here before its first version is.
    Owner(&'a Limits),
    /// Another server of the site.
    Peer,
}

/// Checks a signed access file and keeps it when it is newer than the one held ([`Access::replaces`]).
///
/// # Errors
///
/// A refusal (2): no owner key, a signature that does not verify, a file that is not for this server (`access-not-here`), a site this server
/// does not have (`access-no-site`), an older file (`access-older`); an IO failure (74).
pub fn accept(proxy: &Store, text: &str, from: From<'_>, now: u64) -> Result<Taken, Failure> {
    let refuse = |code: &'static str, words: String| Failure::new(exit::REFUSED, code, words);
    let owner = owner_of(proxy)?;
    let access = open(&owner, text, now).map_err(|refusal| refuse(refusal.code, refusal.text))?;
    match not_for(&access.servers, &crate::serverlist::here(proxy)?) {
        None => {}
        Some(NotFor::OtherServers) => return Err(refuse("access-not-here", format!("the access settings of {} are for other servers", access.site))),
        Some(NotFor::OtherNetwork) => return Err(refuse("access-network", format!("the access settings of {} are for this server in another network than it is in now: azproxy access set --site {} makes the ones for this network", access.site, access.site))),
    }
    let site = match from {
        _ if proxy.site_names().contains(&access.site) => proxy.site(&access.site)?,
        From::Owner(limits) => {
            crate::store::room_for(proxy, &access.site, limits)?;
            proxy.ensure_site(&access.site)?
        }
        From::Peer => return Err(refuse("access-no-site", format!("this server has no site {}", access.site))),
    };
    let path = file(&site);
    if let Some(folder) = path.parent() {
        perm::make_private_dir(folder)?;
    }
    let _lock = azlin_sdt::filelock::hold(&azlin_sdt::filelock::beside(&path)).map_err(|error| Failure::new(exit::IO, "io", error.detail.clone()))?;
    // The sign-out counts whatever comes of the settings: the owner signed it, and newer ones may have been made without it.
    // When no session of before it can be left, there is nothing to note.
    if access.signed_out > 0 && access.signed_out.saturating_add(MAX_SESSION_HOURS * 3_600) >= now {
        super::journal::end_everybody(&site, access.signed_out, now)?;
    }
    // A file that cannot be read is replaced by any that the owner signed; one that is good is replaced by a newer one only.
    if let Ok(Some(before)) = held(&site, now) {
        if before == access {
            return Ok(Taken { site: access.site, serial: access.serial, new: false });
        }
        if !access.replaces(&before) {
            return Err(refuse("access-older", format!("the access settings of {} (serial {}) are older than the ones this server holds (serial {}): read them again and change them again", access.site, access.serial, before.serial)));
        }
    }
    // The mark first: from here on the site is not open, also when the next step does not get to its end.
    mark(&site, Word::Starting, access.serial, access.settings.mode.word(), now)?;
    perm::write_file(&path, text.as_bytes(), 0o600, true)?;
    let change = crate::changes::Change { who: &crate::changes::owner(&owner), what: crate::changes::what::ACCESS, site: &access.site, name: access.settings.mode.word(), more: &format!("number {}", access.serial) };
    crate::changes::note_or_say(proxy.base_root(), now, &change);
    Ok(Taken { site: access.site, serial: access.serial, new: true })
}

#[cfg(test)]
#[path = "access_test.rs"]
mod tests;
