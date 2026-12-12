//! The context a tool runs in, the registry of tools, and the traits that keep the tools testable.
//!
//! The types and the signatures below are the contract of design section 14.3. Lane L0 wrote
//! them. A tool is `fn(&mut Ctx, &serde_json::Value) -> Result<serde_json::Value, ToolError>`,
//! registered by the name it has in the tools JSON. A tool of wave 2 is registered as not built, so
//! no `todo!()` can panic.
//!
//! No global state: the clock, the id source, the session, the outbox and the PDF output are
//! handed to the tool in the [`Ctx`]. The tests pass a fixed clock, a counter and a `Vec`
//! ([`crate::testkit`]); the app passes the system clock, uuids and AzMail.
//!
//! lane L0: owns this file; the lanes L3a, L3b and L3c do not edit it. They register their tools in
//! their own folder (`ledger::register`, `ops::register`, `services::register`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use azul_erp_core::db::{DbError, ErpDb};
use serde::{Deserialize, Serialize};

use crate::ledger::PostError;

/// What time it is, as the tool is to see it. The tests fix it (`AZERP_TODAY`).
pub trait Clock {
    /// Today's date.
    fn today(&self) -> chrono::NaiveDate;
    /// Milliseconds since the Unix epoch.
    fn now_ms(&self) -> i64;
}

/// The ids new rows get: a uuid in the app, a counter in the tests.
pub trait IdSource {
    /// A new id; never the same twice.
    fn next(&mut self) -> String;
}

/// Where an email goes: AzMail's outbox in the app, a `Vec` in the tests.
pub trait Outbox {
    /// Puts the mail in the outbox.
    ///
    /// # Errors
    ///
    /// A [`ToolError`] when the outbox refuses the mail.
    fn send(&mut self, mail: &OutgoingMailDto) -> Result<(), ToolError>;
}

/// Where a document becomes a PDF: the DOM-to-PDF path of azul in the app, a stand-in in the tests.
pub trait PdfOut {
    /// The PDF of `doc`.
    ///
    /// # Errors
    ///
    /// A [`ToolError`] when the document cannot be rendered.
    fn render(&mut self, doc: &DocumentDto) -> Result<Vec<u8>, ToolError>;
}

/// A file that goes with a mail.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentDto {
    /// The file name.
    pub name: String,
    /// The media type.
    pub mime: String,
    /// The bytes.
    pub bytes: Vec<u8>,
}

/// A mail a tool wants sent.
///
/// lane L3c: may add fields (cc, reply-to) when the mail tools are built, through main.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutgoingMailDto {
    /// The recipients.
    pub to: Vec<String>,
    /// The subject.
    pub subject: String,
    /// The text of the mail.
    pub body: String,
    /// The files.
    pub attachments: Vec<AttachmentDto>,
}

/// A document a tool wants as a PDF: what kind it is, its number, and the data the layout reads.
///
/// lane L3c: may refine `data` into typed fields when the PDF tools are built, through main.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DocumentDto {
    /// The kind (`invoice`, `credit_note`, ...).
    pub kind: String,
    /// The number of the document.
    pub number: String,
    /// What the layout needs.
    pub data: serde_json::Value,
}

/// The idle time after which a session locks, in seconds (15 minutes).
pub const DEFAULT_IDLE_LIMIT_S: u32 = 900;

/// Who is signed in, and what they may do (design section 6.4). It lives in the app's root state as
/// an `Option<Session>`; nothing is global. It holds no password, no hash and no key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    /// The user.
    pub user_id: String,
    /// The role of the user.
    pub role_id: String,
    /// The permission keys of the role, read once when the user signs in.
    pub permissions: BTreeSet<String>,
    /// When the session started, in milliseconds since the Unix epoch.
    pub started: i64,
    /// When the user last did something, in milliseconds since the Unix epoch.
    pub last_activity: i64,
    /// The idle time after which the session locks, in seconds.
    pub idle_limit_s: u32,
}

impl Session {
    /// A session of this user and role, started at `started`, with the default idle limit.
    #[must_use]
    pub fn new(user_id: &str, role_id: &str, permissions: BTreeSet<String>, started: i64) -> Session {
        Session {
            user_id: user_id.to_string(),
            role_id: role_id.to_string(),
            permissions,
            started,
            last_activity: started,
            idle_limit_s: DEFAULT_IDLE_LIMIT_S,
        }
    }

    /// Whether the role holds the permission `key`.
    #[must_use]
    pub fn has_permission(&self, key: &str) -> bool {
        self.permissions.contains(key)
    }
}

/// Everything a tool may use. The database and the clock are shared, the id source is mutated, and
/// the outbox and the PDF output are there only when the app has them.
pub struct Ctx<'a> {
    /// The database.
    pub db: &'a dyn ErpDb,
    /// The clock.
    pub clock: &'a dyn Clock,
    /// The ids of new rows.
    pub ids: &'a mut dyn IdSource,
    /// Who is signed in.
    pub session: &'a Session,
    /// The outbox, if the app has one.
    pub outbox: Option<&'a mut dyn Outbox>,
    /// The PDF output, if the app has one.
    pub pdf: Option<&'a mut dyn PdfOut>,
}

/// Why a tool failed.
#[derive(Clone, Debug, PartialEq)]
pub enum ToolError {
    /// The session does not hold the permission the tool needs.
    Denied(String),
    /// The arguments are wrong: what is wrong, without a value.
    Invalid(String),
    /// The tool is registered and not built yet.
    NotBuilt(String),
    /// A posting rule refused.
    Post(PostError),
    /// The database failed.
    Db(DbError),
    /// Anything else, with a sentence.
    Other(String),
}

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Denied(permission) => write!(f, "you may not do this: it needs the permission {permission}"),
            Self::Invalid(why) => write!(f, "the arguments are not accepted: {why}"),
            Self::NotBuilt(name) => write!(f, "{name} is not built yet"),
            Self::Post(error) => write!(f, "{error}"),
            Self::Db(error) => write!(f, "{error}"),
            Self::Other(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for ToolError {}

impl From<PostError> for ToolError {
    fn from(error: PostError) -> Self {
        Self::Post(error)
    }
}

impl From<DbError> for ToolError {
    fn from(error: DbError) -> Self {
        Self::Db(error)
    }
}

/// A tool: its context and its arguments as JSON in, its result as JSON out.
pub type ToolFn = fn(&mut Ctx, &serde_json::Value) -> Result<serde_json::Value, ToolError>;

/// The tools by name. The names are the ones of the tools JSON.
#[derive(Default)]
pub struct ToolRegistry {
    tools: BTreeMap<&'static str, ToolFn>,
    not_built: BTreeSet<&'static str>,
}

impl ToolRegistry {
    /// A registry with no tool.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `f` as the tool `name`. A second registration of the name replaces the first.
    pub fn register(&mut self, name: &'static str, f: ToolFn) {
        self.not_built.remove(name);
        self.tools.insert(name, f);
    }

    /// Registers the tool `name` as not built: a call returns [`ToolError::NotBuilt`].
    pub fn register_not_built(&mut self, name: &'static str) {
        self.tools.remove(name);
        self.not_built.insert(name);
    }

    /// Calls the tool `name`.
    ///
    /// # Errors
    ///
    /// [`ToolError::NotBuilt`] for a tool registered as not built, [`ToolError::Invalid`] for a
    /// name that is not registered, otherwise what the tool returns.
    pub fn call(&self, name: &str, ctx: &mut Ctx, args: &serde_json::Value) -> Result<serde_json::Value, ToolError> {
        if let Some(tool) = self.tools.get(name) {
            return tool(ctx, args);
        }
        if self.not_built.contains(name) {
            return Err(ToolError::NotBuilt(name.to_string()));
        }
        Err(ToolError::Invalid(format!("there is no tool named {name}")))
    }

    /// Whether `name` is registered, built or not.
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.tools.contains_key(name) || self.not_built.contains(name)
    }

    /// Every registered name, built or not, in order.
    #[must_use]
    pub fn names(&self) -> Vec<&'static str> {
        let mut names: Vec<&'static str> = self.tools.keys().chain(self.not_built.iter()).copied().collect();
        names.sort_unstable();
        names
    }
}

/// Registers every tool of every lane. Each lane writes its own `register`, so no two lanes edit one
/// file.
pub fn register_all(reg: &mut ToolRegistry) {
    crate::ledger::register(reg);
    crate::ops::register(reg);
    crate::services::register(reg);
}

#[cfg(test)]
#[path = "ctx_test.rs"]
mod ctx_test;
