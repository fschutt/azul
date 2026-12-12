//! Who is at the window: the gate in front of the ERP, the session, the two drafts of the first-run
//! screens (design sections 6.4 and 17.2). Plain Rust, no widget: it is the root state's own
//! struct (`Erp::access`), nothing of it is global.
//!
//! The gate says what the window shows:
//!
//! - `Opening`: the database is being opened on a thread;
//! - `Unavailable`: it could not be opened (the reason, and a way to try again);
//! - `SetUp`: it has no user: the first-run set-up (one administrator);
//! - `Login`: it has users and nobody is signed in;
//! - `Open`: somebody is signed in: the ERP.
//!
//! The session holds no password and no hash. The drafts hold what is typed; they are wiped (the
//! text overwritten, then cleared) as soon as the sign-in or the set-up has been tried, and their
//! `Debug` hides the passwords.

use std::collections::BTreeSet;

use azul_erp_glue::ctx::Session;

use crate::auth::{idle_expired, millis, LoginInput, LoginProblem, Opened, SetUpInput, SetUpProblem};

/// What the window shows in front of the ERP.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gate {
    /// The database is being opened.
    Opening,
    /// The database could not be opened: why.
    Unavailable(String),
    /// No user yet: the first-run set-up.
    SetUp,
    /// Users, and nobody signed in.
    Login,
    /// Somebody is signed in.
    Open,
}

/// What the screen in front of the ERP says went wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    SetUp(SetUpProblem),
    Login(LoginProblem),
    /// The window was locked after this many minutes without use.
    Idle(u32),
}

/// No permission at all: what a window with no session holds.
static NONE: BTreeSet<String> = BTreeSet::new();

/// The gate, the session and the drafts.
#[derive(Debug)]
pub struct Access {
    pub gate: Gate,
    pub session: Option<Session>,
    /// The email and the name of the signed-in user.
    pub email: String,
    pub name: String,
    /// The company of the books and the language of the screens (`en`, `de`), from the settings
    /// table.
    pub company: String,
    pub language: String,
    pub setup: SetUpInput,
    pub login: LoginInput,
    pub problem: Option<Problem>,
    /// A job (the set-up, a sign-in) is running: the button waits.
    pub busy: bool,
}

/// Overwrites the text with NUL bytes, then clears it: the characters of a password do not stay in
/// the buffer a later allocation could read. (Best effort: the allocator may have moved the buffer
/// while it grew; the text the widget holds is the widget's.)
pub fn wipe(text: &mut String) {
    let len = text.len();
    text.replace_range(.., &"\0".repeat(len));
    text.clear();
}

impl Access {
    /// A window that has not opened its database yet.
    #[must_use]
    pub fn new() -> Access {
        Access {
            gate: Gate::Opening,
            session: None,
            email: String::new(),
            name: String::new(),
            company: String::new(),
            language: String::new(),
            setup: SetUpInput::default(),
            login: LoginInput::default(),
            problem: None,
            busy: false,
        }
    }

    /// The permission keys of the signed-in user; none when nobody is.
    #[must_use]
    pub fn permissions(&self) -> &BTreeSet<String> {
        self.session.as_ref().map_or(&NONE, |s| &s.permissions)
    }

    /// Whether the signed-in user holds `key`.
    #[must_use]
    pub fn holds(&self, key: &str) -> bool {
        self.permissions().contains(key)
    }

    /// Both drafts wiped.
    pub fn wipe_drafts(&mut self) {
        wipe(&mut self.setup.password);
        wipe(&mut self.setup.again);
        wipe(&mut self.login.password);
    }

    /// Somebody signed in (or set the ERP up): the ERP opens, the drafts are gone.
    pub fn signed_in(&mut self, opened: Opened) {
        self.wipe_drafts();
        self.setup = SetUpInput::default();
        self.login = LoginInput::default();
        self.session = Some(opened.session);
        self.email = opened.email;
        self.name = opened.name;
        self.problem = None;
        self.busy = false;
        self.gate = Gate::Open;
    }

    /// The user signs out: the login screen, empty.
    pub fn sign_out(&mut self) {
        self.wipe_drafts();
        self.session = None;
        self.email.clear();
        self.name.clear();
        self.login = LoginInput::default();
        self.problem = None;
        self.busy = false;
        self.gate = Gate::Login;
    }

    /// The window locks after too long without use: the login screen keeps the email.
    pub fn lock_idle(&mut self, minutes: u32) {
        self.wipe_drafts();
        self.login = LoginInput { email: std::mem::take(&mut self.email), password: String::new() };
        self.session = None;
        self.name.clear();
        self.problem = Some(Problem::Idle(minutes));
        self.busy = false;
        self.gate = Gate::Login;
    }

    /// The user did something at `now_ms`.
    pub fn touch(&mut self, now_ms: i64) {
        if let Some(session) = &mut self.session {
            session.last_activity = now_ms;
        }
    }

    /// Locks the window when the session has been idle for its limit at `now_ms`; whether it did.
    pub fn check_idle(&mut self, now_ms: i64) -> bool {
        let Some(session) = &self.session else {
            return false;
        };
        if self.gate != Gate::Open || !idle_expired(session, now_ms) {
            return false;
        }
        let minutes = session.idle_limit_s / 60;
        self.lock_idle(minutes);
        true
    }

    /// A signed-in user without a database: what a scenario's `azerp_reset` starts from, and the
    /// state the asset screens' tests run in. It holds every permission of `all`.
    pub fn fixture_admin(&mut self, all: BTreeSet<String>, now: chrono::NaiveDateTime) {
        self.signed_in(Opened {
            session: Session::new("usr-fixture", "administrator", all, millis(now)),
            email: "administrator@azerp.test".to_string(),
            name: "Administrator".to_string(),
        });
    }
}

impl Default for Access {
    fn default() -> Self {
        Access::new()
    }
}

#[cfg(test)]
#[path = "access_test.rs"]
mod access_test;
