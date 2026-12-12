//! The first-run set-up, the sign-in and the lock after too many wrong passwords (design sections
//! 6.4 to 6.7 and 17.2). Plain Rust: nothing here knows a widget or a thread; the window calls it
//! on a `DbJob`'s thread and shows what it returns.
//!
//! - The password is made into a record and checked ONLY through `azlin-crypto`
//!   (`password_record_new`, `password_record_verify`: Argon2id, suite 3, a salt per record, the tag
//!   compared in constant time). The record is the text of the column `users.password_hash`. This
//!   file holds no hash function of its own.
//! - A record whose cost is under the floor of the policy (an old record) opens, and is made again
//!   at the cost of this device right after the password was found right: rehash on login. The
//!   password is in memory only for that call.
//! - Three wrong passwords are free. The fourth locks the user for 30 seconds, then 60, 120, 240 and
//!   300 seconds at most. The count and the end of the lock are columns of the user
//!   (`failed_login_attempts`, `locked_until`), so they outlive the window. A locked user is
//!   refused WITHOUT the password being looked at (no hash is computed), a correct password too.
//! - One sentence for every wrong sign-in: an unknown email, a wrong password and a switched-off
//!   user are the same answer, and a record for an unknown email costs the same time (a hash of the
//!   password is made and thrown away).
//! - Nothing here writes a password, a hash or a salt into a log line, an error or an audit row. The
//!   types that hold a password print `<hidden>` for it.
//! - Every counted thing is capped with a line in the log (`AZERP_CAPPED`), never a crash.

use std::collections::BTreeSet;

use azul_crypto::{
    pwhash::{self, DeviceMemory, KdfCost, PasswordRecord},
    rng::Rng,
    Policy,
};
use azul_erp_core::{limits, DbError, ErpDb, Tx, Val};
use azul_erp_glue::ctx::Session;
use chrono::{Duration, NaiveDateTime};

/// The wrong passwords that cost nothing.
pub const FREE_TRIES: i64 = 3;
/// The first lock, in seconds.
pub const LOCK_FIRST_S: i64 = 30;
/// The longest lock, in seconds.
pub const LOCK_MAX_S: i64 = 300;

/// The most permission rows of one role that are read (a role holds some hundreds of keys at most;
/// a list without a limit would stop at the first hundred).
const PERMISSION_ROWS: i64 = 5_000;
/// The format of a time in the database (what `CURRENT_TIMESTAMP` writes), in UTC.
const STAMP: &str = "%Y-%m-%d %H:%M:%S";

/// The roles the set-up makes: the id and the name.
pub const SEED_ROLES: [(&str, &str); 6] = [
    ("administrator", "Administrator"),
    ("accountant", "Accountant"),
    ("sales", "Sales"),
    ("purchasing", "Purchasing"),
    ("warehouse", "Warehouse"),
    ("viewer", "Viewer"),
];

/// The seconds a user is locked after `failed` wrong passwords in a row: none for the first three,
/// then 30, 60, 120, 240 and 300 at most.
#[must_use]
pub fn lock_seconds(failed: i64) -> i64 {
    if failed <= FREE_TRIES {
        return 0;
    }
    let doublings = u32::try_from((failed - FREE_TRIES - 1).clamp(0, 10)).unwrap_or(0);
    (LOCK_FIRST_S << doublings).min(LOCK_MAX_S)
}

/// Whether the key starts with one of the prefixes.
fn starts_with_any(key: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|p| key.starts_with(p))
}

/// What the role `role_id` holds, of the `all` keys of the endpoints. The rules are by prefix of the
/// key (`accounting:journal:post` starts with `accounting:`), so a key the index gets later is
/// sorted without a change here:
///
/// - Administrator: every key.
/// - Viewer: every `:read` and `:read_own` key.
/// - Accountant: `accounting:` `ar:` `ap:` `banking:` `assets:` `billing:`.
/// - Sales: `sales:` `crm:` `returns:` `ecommerce:`, and the `:read` keys of `ar:`.
/// - Purchasing: `procurement:` `ap:` `inventory:`.
/// - Warehouse: `inventory:` `logistics:` `returns:`.
///
/// Every role besides the viewer's rules also holds the `self:` keys (a user's own page).
#[must_use]
pub fn seed_permissions(role_id: &str, all: &BTreeSet<String>) -> BTreeSet<String> {
    let reading = |key: &str| key.ends_with(":read") || key.ends_with(":read_own");
    all.iter()
        .filter(|key| {
            let key = key.as_str();
            if role_id == "administrator" {
                return true;
            }
            if key.starts_with("self:") {
                return true;
            }
            match role_id {
                "viewer" => reading(key),
                "accountant" => starts_with_any(key, &["accounting:", "ar:", "ap:", "banking:", "assets:", "billing:"]),
                "sales" => {
                    starts_with_any(key, &["sales:", "crm:", "returns:", "ecommerce:"])
                        || (key.starts_with("ar:") && reading(key))
                }
                "purchasing" => starts_with_any(key, &["procurement:", "ap:", "inventory:"]),
                "warehouse" => starts_with_any(key, &["inventory:", "logistics:", "returns:"]),
                _ => false,
            }
        })
        .cloned()
        .collect()
}

// ==== The password's cost ====

/// How passwords are made and checked on this device: the policy and the cost of a new record.
pub struct Passwords {
    policy: Policy,
    cost: KdfCost,
}

impl Passwords {
    /// The strongest cost this kind of device affords: 512 MiB on a phone, 1 GiB on a desktop.
    ///
    /// # Errors
    ///
    /// The crypto crate's sentence when the device cannot afford the floor.
    pub fn for_device(phone: bool) -> Result<Passwords, String> {
        let policy = Policy::strongest();
        let max_kib = if phone { pwhash::COST_PHONE.memory_kib } else { pwhash::COST_DESKTOP.memory_kib };
        let cost = pwhash::password_cost_for(&policy, DeviceMemory { max_kib: u64::from(max_kib) })
            .map_err(|e| e.to_string())?;
        Ok(Passwords { policy, cost })
    }

    /// A policy with another floor and a cost to match: the tests' light cost, and the test of the
    /// rehash.
    #[cfg(test)]
    pub(crate) fn with_cost(floor_kib: u32, memory_kib: u32) -> Passwords {
        let mut policy = Policy::strongest();
        policy.limits.min_new_kdf_memory_kib = floor_kib;
        Passwords { policy, cost: KdfCost { memory_kib, passes: 1, lanes: 1 } }
    }

    /// The light cost of the tests (64 KiB under a floor of 8 KiB).
    #[cfg(test)]
    pub(crate) fn light() -> Passwords {
        Passwords::with_cost(8, 64)
    }

    /// The cost of a new record.
    #[must_use]
    pub fn cost(&self) -> KdfCost {
        self.cost
    }
}

// ==== What the screens hand in ====

/// The texts of the set-up screen. `Debug` hides the passwords.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SetUpInput {
    pub company: String,
    /// `en` or `de`.
    pub language: String,
    pub name: String,
    pub email: String,
    pub password: String,
    pub again: String,
}

impl std::fmt::Debug for SetUpInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SetUpInput")
            .field("company", &self.company)
            .field("language", &self.language)
            .field("name", &self.name)
            .field("email", &self.email)
            .field("password", &"<hidden>")
            .field("again", &"<hidden>")
            .finish()
    }
}

/// The texts of the login screen. `Debug` hides the password.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct LoginInput {
    pub email: String,
    pub password: String,
}

impl std::fmt::Debug for LoginInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginInput").field("email", &self.email).field("password", &"<hidden>").finish()
    }
}

/// Why the set-up did not happen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetUpProblem {
    /// A field is empty.
    Empty,
    /// The email is not an address.
    Email,
    /// The password has fewer characters than the least (the number).
    Short(usize),
    /// The password has more characters than the most (the number).
    Long(usize),
    /// The two passwords differ.
    Same,
    /// The ERP has a user already.
    Done,
    /// The database or the crypto failed (the reason is in the log).
    Failed,
}

/// Why the sign-in did not happen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoginProblem {
    /// The email or the password is not right (one answer for every cause).
    Wrong,
    /// The user is locked for this many more seconds.
    Locked(i64),
    /// The database or the crypto failed (the reason is in the log).
    Failed,
}

/// A signed-in user: the session and what the window shows of the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Opened {
    pub session: Session,
    pub email: String,
    pub name: String,
}

// ==== Small things ====

/// `text` cut to `max` characters; a cut says so in the log.
fn capped(what: &str, text: &str, max: usize, log: &mut Vec<String>) -> String {
    let len = text.chars().count();
    if len <= max {
        return text.to_string();
    }
    log.push(format!("AZERP_CAPPED {what} {len} {max}"));
    text.chars().take(max).collect()
}

/// A time as the database writes it.
#[must_use]
pub fn stamp(at: NaiveDateTime) -> String {
    at.format(STAMP).to_string()
}

/// A time the database wrote.
#[must_use]
pub fn parse_stamp(text: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(text, STAMP).ok()
}

/// The milliseconds since 1970 of a time in UTC.
#[must_use]
pub fn millis(at: NaiveDateTime) -> i64 {
    at.and_utc().timestamp_millis()
}

/// Whether `text` looks like an address: one `@`, something before it, a dot inside what follows,
/// no space.
fn looks_like_email(text: &str) -> bool {
    if text.chars().any(char::is_whitespace) || text.chars().count() > limits::MAX_EMAIL_CHARS {
        return false;
    }
    let mut parts = text.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !local.is_empty()
        && domain.len() >= 3
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
}

/// A new row id: the prefix and 16 hex digits from the random source.
fn mint(prefix: &str, rng: &mut dyn Rng) -> Result<String, String> {
    let mut bytes = [0u8; 8];
    rng.fill(&mut bytes).map_err(|_| "the random source failed".to_string())?;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("{prefix}-{hex}"))
}

/// The first number of a count statement's answer.
fn first_int(rows: &azul_erp_core::Rows) -> i64 {
    match rows.rows.first().and_then(|row| row.first()) {
        Some(Val::Int(n)) => *n,
        _ => 0,
    }
}

/// Whether the ERP has no user yet: the first start.
///
/// # Errors
///
/// What the database says.
pub fn needs_setup(db: &dyn ErpDb) -> Result<bool, DbError> {
    Ok(first_int(&db.run("users__count", &[])?) == 0)
}

/// The text of a column of row `at`.
fn text_of(rows: &azul_erp_core::Rows, at: usize, column: &str) -> String {
    match rows.get(at, column) {
        Some(Val::Text(t)) => t.clone(),
        _ => String::new(),
    }
}

/// The whole number of a column of row `at` (0 for none).
fn int_of(rows: &azul_erp_core::Rows, at: usize, column: &str) -> i64 {
    match rows.get(at, column) {
        Some(Val::Int(n)) => *n,
        _ => 0,
    }
}

/// The value of the setting `key` (`company_name`, `language`); `None` when there is none.
///
/// # Errors
///
/// What the database says.
pub fn setting(db: &dyn ErpDb, key: &str) -> Result<Option<String>, DbError> {
    let rows = db.run("tenant_settings__list", &[("key", Val::from(key)), ("limit", Val::Int(1))])?;
    Ok((!rows.rows.is_empty()).then(|| text_of(&rows, 0, "value")))
}

/// The permissions of a role: its rows of `role_permissions`. The administrator with no rows holds
/// every key of `all` (a scene of a state made before the roles were written).
///
/// # Errors
///
/// What the database says.
pub fn permissions_of(db: &dyn ErpDb, role_id: &str, all: &BTreeSet<String>) -> Result<BTreeSet<String>, DbError> {
    let rows = db.run("role_permissions__list", &[("role_id", Val::from(role_id)), ("limit", Val::Int(PERMISSION_ROWS))])?;
    let held: BTreeSet<String> = (0..rows.rows.len()).map(|at| text_of(&rows, at, "permission_key")).collect();
    if held.is_empty() && role_id == "administrator" {
        return Ok(all.clone());
    }
    Ok(held)
}

/// One line of the audit log: who did what to which record. No value is in it.
fn audit(tx: &mut dyn Tx, id: &str, user_id: &str, action: &str, record_id: &str) -> Result<(), DbError> {
    tx.run(
        "audit_logs__insert",
        &[
            ("id", Val::from(id)),
            ("user_id", Val::from(user_id)),
            ("action", Val::from(action)),
            ("table_name", Val::from("users")),
            ("record_id", Val::from(record_id)),
        ],
    )?;
    Ok(())
}

// ==== The first-run set-up ====

/// The set-up's texts, trimmed, capped and checked.
struct Clean {
    company: String,
    language: String,
    name: String,
    email: String,
}

/// What is wrong with the texts, or the texts as the database gets them.
fn clean(input: &SetUpInput, log: &mut Vec<String>) -> Result<Clean, SetUpProblem> {
    let company = capped("company", input.company.trim(), limits::MAX_NAME_CHARS, log);
    let name = capped("name", input.name.trim(), limits::MAX_NAME_CHARS, log);
    let email = input.email.trim().to_lowercase();
    if company.is_empty() || name.is_empty() || email.is_empty() || input.password.is_empty() {
        return Err(SetUpProblem::Empty);
    }
    if !looks_like_email(&email) {
        return Err(SetUpProblem::Email);
    }
    let chars = input.password.chars().count();
    if chars < limits::MIN_PASSWORD_CHARS {
        return Err(SetUpProblem::Short(limits::MIN_PASSWORD_CHARS));
    }
    if chars > limits::MAX_PASSWORD_CHARS {
        return Err(SetUpProblem::Long(limits::MAX_PASSWORD_CHARS));
    }
    if input.password != input.again {
        return Err(SetUpProblem::Same);
    }
    let language = if input.language == "de" { "de" } else { "en" };
    Ok(Clean { company, language: language.to_string(), name, email })
}

/// Checks the texts of the set-up screen without touching the database.
///
/// # Errors
///
/// The first thing that is wrong.
pub fn check_setup(input: &SetUpInput, log: &mut Vec<String>) -> Result<(), SetUpProblem> {
    clean(input, log).map(|_| ())
}

/// The first-run set-up: the company's settings, the six roles with their permissions, and the
/// first user, an administrator. All in one transaction: nothing of it is there if any of it fails.
/// A second call finds the user and does nothing (`Done`).
///
/// # Errors
///
/// What is wrong with the texts, `Done` when a user exists, `Failed` (with the reason in `log`)
/// when the database or the crypto fails.
pub fn set_up(
    db: &dyn ErpDb,
    input: &SetUpInput,
    pw: &Passwords,
    all: &BTreeSet<String>,
    rng: &mut dyn Rng,
    now: NaiveDateTime,
    log: &mut Vec<String>,
) -> Result<Opened, SetUpProblem> {
    let clean = clean(input, log)?;
    match needs_setup(db) {
        Ok(true) => {}
        Ok(false) => return Err(SetUpProblem::Done),
        Err(e) => {
            log.push(format!("AZERP_SETUP_FAILED the users could not be counted: {e}"));
            return Err(SetUpProblem::Failed);
        }
    }
    let record = pwhash::password_record_new(&pw.policy, input.password.as_bytes(), &pw.cost, rng).map_err(|e| {
        log.push(format!("AZERP_SETUP_FAILED the password record: {e}"));
        SetUpProblem::Failed
    })?;
    let hash = record.to_text();
    let (user_id, audit_id) = match (mint("usr", rng), mint("aud", rng)) {
        (Ok(user), Ok(audit)) => (user, audit),
        (Err(e), _) | (_, Err(e)) => {
            log.push(format!("AZERP_SETUP_FAILED {e}"));
            return Err(SetUpProblem::Failed);
        }
    };
    let held = seed_permissions("administrator", all);
    let written = db.transaction(&mut |tx: &mut dyn Tx| {
        for (key, value) in [("company_name", clean.company.as_str()), ("language", clean.language.as_str())] {
            tx.run(
                "tenant_settings__insert",
                &[("key", Val::from(key)), ("value", Val::from(value)), ("data_type", Val::from("STRING"))],
            )?;
        }
        for (role_id, name) in SEED_ROLES {
            tx.run(
                "roles__insert",
                &[("id", Val::from(role_id)), ("name", Val::from(name)), ("is_system_role", Val::Int(1))],
            )?;
            for key in seed_permissions(role_id, all) {
                tx.run(
                    "role_permissions__insert",
                    &[("role_id", Val::from(role_id)), ("permission_key", Val::Text(key))],
                )?;
            }
        }
        tx.run(
            "users__insert",
            &[
                ("id", Val::from(user_id.as_str())),
                ("email", Val::from(clean.email.as_str())),
                ("full_name", Val::from(clean.name.as_str())),
                ("password_hash", Val::from(hash.as_str())),
                ("role_id", Val::from("administrator")),
            ],
        )?;
        audit(tx, &audit_id, &user_id, "setup", &user_id)
    });
    if let Err(e) = written {
        log.push(format!("AZERP_SETUP_FAILED the database refused the set-up: {e}"));
        return Err(SetUpProblem::Failed);
    }
    log.push("AZERP_SETUP ok".to_string());
    Ok(Opened {
        session: Session::new(&user_id, "administrator", held, millis(now)),
        email: clean.email,
        name: clean.name,
    })
}

// ==== The sign-in ====

/// A password record made and thrown away: the time of a sign-in for an email that is no user's
/// equals the time of a real one.
fn spend_the_time(pw: &Passwords, password: &str, rng: &mut dyn Rng) {
    let _spent = pwhash::password_record_new(&pw.policy, password.as_bytes(), &pw.cost, rng);
}

/// Signs `input` in.
///
/// # Errors
///
/// `Wrong` for an unknown email, a wrong password and a switched-off user alike; `Locked` (the
/// seconds left) while the user is locked, without the password being looked at, and when this
/// wrong password locks the user; `Failed` (with the reason in `log`) when the database or the
/// crypto fails.
pub fn login(
    db: &dyn ErpDb,
    input: &LoginInput,
    pw: &Passwords,
    all: &BTreeSet<String>,
    rng: &mut dyn Rng,
    now: NaiveDateTime,
    log: &mut Vec<String>,
) -> Result<Opened, LoginProblem> {
    let email = capped("email", input.email.trim(), limits::MAX_EMAIL_CHARS, log).to_lowercase();
    let password = if input.password.chars().count() > limits::MAX_PASSWORD_CHARS {
        log.push(format!("AZERP_CAPPED password {} {}", input.password.chars().count(), limits::MAX_PASSWORD_CHARS));
        String::new()
    } else {
        input.password.clone()
    };
    let failed = |log: &mut Vec<String>, what: &str, e: &dyn std::fmt::Display| {
        log.push(format!("AZERP_LOGIN_FAILED {what}: {e}"));
        LoginProblem::Failed
    };
    // a list leaves out the password record: the user is found by the list and read whole by its id
    let listed = match db.run("users__list", &[("email", Val::from(email.as_str())), ("limit", Val::Int(1))]) {
        Ok(rows) => rows,
        Err(e) => return Err(failed(log, "the user could not be found", &e)),
    };
    let found = if listed.rows.is_empty() {
        listed
    } else {
        match db.run("users__get", &[("id", Val::from(text_of(&listed, 0, "id").as_str()))]) {
            Ok(rows) => rows,
            Err(e) => return Err(failed(log, "the user could not be read", &e)),
        }
    };
    if found.rows.is_empty() || email.is_empty() {
        if !password.is_empty() {
            spend_the_time(pw, &password, rng);
        }
        log.push("AZERP_LOGIN refused".to_string());
        return Err(LoginProblem::Wrong);
    }
    let user_id = text_of(&found, 0, "id");
    let attempts = int_of(&found, 0, "failed_login_attempts");
    if let Some(until) = parse_stamp(&text_of(&found, 0, "locked_until")) {
        if until > now {
            let left = (until - now).num_seconds().max(1);
            log.push(format!("AZERP_LOGIN locked {left}"));
            return Err(LoginProblem::Locked(left));
        }
    }
    let record = match PasswordRecord::parse(&text_of(&found, 0, "password_hash")) {
        Ok(record) => record,
        Err(e) => return Err(failed(log, "the stored password record does not read", &e)),
    };
    let right = match pwhash::password_record_verify(&pw.policy, &record, password.as_bytes()) {
        Ok(right) => right,
        Err(e) => return Err(failed(log, "the password could not be checked", &e)),
    };
    let active = int_of(&found, 0, "is_active") != 0;
    let audit_id = mint("aud", rng).map_err(|e| failed(log, "an id could not be made", &e))?;
    if !right || !active {
        return Err(refuse(db, &user_id, attempts, now, &audit_id, log));
    }
    // right: the count starts again; an old cost is made new
    let rehash = if record.cost().below_floor(&pw.policy.limits) {
        match pwhash::password_record_new(&pw.policy, password.as_bytes(), &pw.cost, rng) {
            Ok(fresh) => Some(fresh.to_text()),
            Err(e) => {
                log.push(format!("AZERP_REHASH_FAILED {e}"));
                None
            }
        }
    } else {
        None
    };
    let written = db.transaction(&mut |tx: &mut dyn Tx| {
        let mut args = vec![
            ("id", Val::from(user_id.as_str())),
            ("failed_login_attempts", Val::Int(0)),
            ("locked_until", Val::Null),
            ("last_login_at", Val::Text(stamp(now))),
        ];
        if let Some(text) = &rehash {
            args.push(("password_hash", Val::from(text.as_str())));
        }
        tx.run("users__update", &args)?;
        audit(tx, &audit_id, &user_id, "login", &user_id)
    });
    if let Err(e) = written {
        return Err(failed(log, "the sign-in could not be written", &e));
    }
    let role_id = text_of(&found, 0, "role_id");
    let held = permissions_of(db, &role_id, all).map_err(|e| failed(log, "the permissions could not be read", &e))?;
    if rehash.is_some() {
        log.push("AZERP_REHASHED".to_string());
    }
    log.push("AZERP_LOGIN ok".to_string());
    Ok(Opened {
        session: Session::new(&user_id, &role_id, held, millis(now)),
        email,
        name: text_of(&found, 0, "full_name"),
    })
}

/// The session of a scene: the user of `email` with the role the scene names, signed in WITHOUT a
/// password (a scene is a test fixture and carries no hash). A user the tables do not list gets an
/// id of its own and its email as its name. A role with no rows of permissions holds what the seed
/// rules give it ([`seed_permissions`]).
///
/// # Errors
///
/// What the database says.
pub fn open_for_scene(
    db: &dyn ErpDb,
    email: &str,
    role_id: &str,
    all: &BTreeSet<String>,
    now: NaiveDateTime,
) -> Result<Opened, DbError> {
    let found = db.run("users__list", &[("email", Val::from(email)), ("limit", Val::Int(1))])?;
    let (user_id, name) = if found.rows.is_empty() {
        ("usr-scene".to_string(), email.to_string())
    } else {
        (text_of(&found, 0, "id"), text_of(&found, 0, "full_name"))
    };
    let mut held = permissions_of(db, role_id, all)?;
    if held.is_empty() {
        held = seed_permissions(role_id, all);
    }
    Ok(Opened { session: Session::new(&user_id, role_id, held, millis(now)), email: email.to_string(), name })
}

/// A sign-in that did not work: the count goes up, the lock is set when the count asks for it, the
/// attempt is in the audit log.
fn refuse(
    db: &dyn ErpDb,
    user_id: &str,
    attempts: i64,
    now: NaiveDateTime,
    audit_id: &str,
    log: &mut Vec<String>,
) -> LoginProblem {
    let count = attempts.saturating_add(1);
    let seconds = lock_seconds(count);
    let until = if seconds > 0 { Val::Text(stamp(now + Duration::seconds(seconds))) } else { Val::Null };
    let written = db.transaction(&mut |tx: &mut dyn Tx| {
        tx.run(
            "users__update",
            &[("id", Val::from(user_id)), ("failed_login_attempts", Val::Int(count)), ("locked_until", until.clone())],
        )?;
        audit(tx, audit_id, user_id, "login_failed", user_id)
    });
    if let Err(e) = written {
        log.push(format!("AZERP_LOGIN_FAILED the refusal could not be written: {e}"));
        return LoginProblem::Failed;
    }
    if seconds > 0 {
        log.push(format!("AZERP_LOGIN locked {seconds}"));
        LoginProblem::Locked(seconds)
    } else {
        log.push("AZERP_LOGIN refused".to_string());
        LoginProblem::Wrong
    }
}

// ==== The idle lock ====

/// Whether a session has been idle for longer than its limit at `now_ms`.
#[must_use]
pub fn idle_expired(session: &Session, now_ms: i64) -> bool {
    now_ms.saturating_sub(session.last_activity) > i64::from(session.idle_limit_s).saturating_mul(1000)
}

#[cfg(test)]
#[path = "auth_test.rs"]
mod auth_test;
