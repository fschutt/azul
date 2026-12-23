//! The accounts of this computer in the window: which one signs in, what the person calls it, and how this computer forgets it.
//!
//! An account is made with one press and has no name then. Until the person gives it one, the window says what it knows: the first
//! letters of the key, the workspace, when it was used last. A name stays on this computer (`accounts_here`) and stands in the
//! label of the key in the keyring, so that the system's question names the account too.

use std::{path::PathBuf, sync::Arc};

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azul_storage::keyring::{KeyringStore, Remake};
use azworkspace_core::{
    account::{self, Account, ACCOUNT_KEY_NAME},
    accounts_here::{AccountsHere, Known},
    checks::Level,
    limits::Limits,
    secret_stores::Zeroizing,
    words::{Outcome, Words},
};

use crate::{
    ws::{Field, Sheet, Ws},
    ws_actions::{work, Act, Effect},
    ws_jobs::{Next, WsJob},
    ws_login::{Job as LoginJob, LoginAct, Step},
    ws_look::{button, button_text, controls, danger, dot, field, muted, plain, primary, say},
};

/// What the window shows of the accounts.
#[derive(Clone, Debug, Default)]
pub(crate) struct AccountsUi {
    /// The field for the name is open.
    naming: bool,
    /// The letters of the key are shown.
    details: bool,
    problem: Option<Words>,
}

/// The first letters of an account: what it is called until it has a name.
fn letters(id: &str) -> String {
    id.chars().take(4).collect()
}

/// "Anna's work", or "Account 2f55".
pub(crate) fn title(accounts: &AccountsHere, id: &str) -> String {
    let name = accounts.get(id).and_then(|known| known.name.clone());
    name.unwrap_or_else(|| t_args("azworkspace-login-account", &[("id", Arg::from(letters(id)))]))
}

/// "Sign in as Anna's work", or "Sign in with account 2f55".
fn sign_in_words(accounts: &AccountsHere, id: &str) -> String {
    match accounts.get(id).and_then(|known| known.name.as_deref()) {
        Some(name) => t_args("azworkspace-login-as", &[("name", Arg::from(name))]),
        None => t_args("azworkspace-login-with", &[("id", Arg::from(letters(id)))]),
    }
}

/// A moment as the window says it: today, yesterday, or its date.
fn day_words(then: u64, now: u64) -> String {
    use chrono::{Datelike as _, TimeZone as _};
    let day = |at: u64| i64::try_from(at).ok().and_then(|at| chrono::Local.timestamp_opt(at, 0).single()).map(|at| at.date_naive().num_days_from_ce());
    let (Some(then), Some(now)) = (day(then), day(now)) else { return String::new() };
    match now - then {
        0 => t("azworkspace-day-today"),
        1 => t("azworkspace-day-yesterday"),
        _ => {
            // days since 1970
            let day = u32::try_from(then - 719_163).unwrap_or(0);
            t_args("azworkspace-day-on", &[("day", Arg::from(crate::ws_groups::date_words(day)))])
        }
    }
}

/// The small line under the name: the letters when there is a name, the workspace, when it was used or made.
fn about(ws: &Ws, known: Option<&Known>, id: &str, now: u64) -> String {
    let mut parts = Vec::new();
    if known.is_some_and(|known| known.name.is_some()) {
        parts.push(t_args("azworkspace-login-account", &[("id", Arg::from(letters(id)))]));
    }
    if ws.workspace.names(id) {
        parts.extend(ws.workspace.domains.first().map(|domain| domain.name.clone()).or_else(|| Some(ws.workspace.name.clone())).filter(|name| !name.is_empty()));
    }
    match known {
        Some(Known { last_used: Some(at), .. }) => parts.push(t_args("azworkspace-login-used", &[("day", Arg::from(day_words(*at, now)))])),
        Some(known) if known.made_here => parts.push(t_args("azworkspace-login-made", &[("day", Arg::from(day_words(known.account.created, now)))])),
        _ => {}
    }
    let line = parts.join(" \u{b7} ");
    let mut letters = line.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// Tells the keyring what the key of the account `id` is called, and what the system's own sheet says (only a Mac shows words of ours).
pub(crate) fn introduce(keyring: &dyn KeyringStore, accounts: &AccountsHere, id: &str) {
    let name = accounts.get(id).and_then(|known| known.name.clone()).unwrap_or_default();
    let reason = if !cfg!(target_os = "macos") {
        String::new()
    } else if name.is_empty() {
        t_args("azworkspace-login-reason-with", &[("id", Arg::from(letters(id)))])
    } else {
        t_args("azworkspace-login-reason-as", &[("name", Arg::from(name.as_str()))])
    };
    keyring.called(ACCOUNT_KEY_NAME, &name, &reason);
}

/// Whether this program is one whose keys the person confirms with Touch ID or the password of the Mac (it is signed for that).
fn can_be_confirmed() -> bool {
    use azul::misc::{Keyring, KeyringProtection, KeyringSupport};
    cfg!(target_os = "macos") && Keyring::support(KeyringProtection::UserPresence) == KeyringSupport::Hardware
}

/// What the system is about to ask, in one line.
pub(crate) fn question() -> Words {
    Words::new(match cfg!(target_os = "macos") {
        true if can_be_confirmed() => "azworkspace-login-asks-confirm",
        true => "azworkspace-login-asks-mac",
        false => "azworkspace-login-asks",
    })
}

/// The account `signed` proved its key: this computer knows it from now on, and the label of the key says its name. Blocking.
pub(crate) fn signed_in(job: &LoginJob, signed: &Account, limits: &Limits) -> AccountsHere {
    let mut here = AccountsHere::load(&job.dir);
    here.know(&signed.file, &job.entry, signed.made);
    here.used(&signed.key_id, job.now);
    let name = here.get(&signed.key_id).and_then(|known| known.name.clone());
    if let Some(keyring) = &job.keyring {
        let is_named = here.get(&signed.key_id).is_none_or(|known| known.labelled == name);
        let could_be_bound = keyring.could_be_bound(ACCOUNT_KEY_NAME);
        // A bound key is gone with the password of the computer and does not come along to a new one: it is bound when a code brings it back.
        let is_bound = could_be_bound && azworkspace_core::recovery::load(&job.dir).ok().flatten().is_some_and(|file| file.is_of(&signed.file.public));
        // The system had to ask about an entry of another program (an earlier build): made anew it is this one's, and the next start asks nothing.
        // One that is bound already is asked for each time, as it should be.
        let was_foreign = cfg!(target_os = "macos") && !job.pause.is_zero() && !can_be_confirmed();
        if !is_named || was_foreign || is_bound {
            keyring.called(ACCOUNT_KEY_NAME, name.as_deref().unwrap_or_default(), "");
            // read a moment ago: the system is not asked again
            if let Ok(Some(key)) = job.store.get(ACCOUNT_KEY_NAME) {
                if keyring.remake(ACCOUNT_KEY_NAME, key.expose(), Remake { is_bound, is_just_read: true }).is_ok() {
                    here.labelled(&signed.key_id, name);
                }
            }
        }
    }
    // a list that is not written only means that the next start knows less of the account
    let _unwritten = here.save(&job.dir, limits);
    here
}

// ---- the work ----

/// The label of the key of an account that got a name, or this computer forgets one account.
#[derive(Clone)]
pub(crate) struct Job {
    is_forgotten: bool,
    keyring: Arc<dyn KeyringStore>,
    id: String,
    /// The entry the keyring reads and removes as the key of the account.
    entry: String,
    dir: PathBuf,
}

#[derive(Clone, Debug)]
pub(crate) struct Answer {
    is_forgotten: bool,
    accounts: AccountsHere,
    result: Outcome<()>,
}

/// Runs `job`. Blocking.
pub(crate) fn run(job: &Job, limits: &Limits) -> Answer {
    let mut accounts = AccountsHere::load(&job.dir);
    let result = if job.is_forgotten { forget(job, &mut accounts, limits) } else { relabel(job, &mut accounts, limits) };
    Answer { is_forgotten: job.is_forgotten, accounts, result }
}

fn relabel(job: &Job, accounts: &mut AccountsHere, limits: &Limits) -> Outcome<()> {
    let name = accounts.get(&job.id).and_then(|known| known.name.clone());
    if let Ok(Some(key)) = job.keyring.get(ACCOUNT_KEY_NAME).map(|key| key.map(Zeroizing::new)) {
        if job.keyring.remake(ACCOUNT_KEY_NAME, &key, Remake::default()).is_ok() {
            accounts.labelled(&job.id, name);
            accounts.save(&job.dir, limits)?;
        }
    }
    Ok(())
}

/// The one entry of the account goes, then what this computer knows of it. A key that cannot be removed leaves everything as it is. Nothing goes when
/// another window put another account into the place meanwhile, or when no code brings this one back.
fn forget(job: &Job, accounts: &mut AccountsHere, limits: &Limits) -> Outcome<()> {
    let failed = || Words::new("azworkspace-forget-failed");
    if accounts.get(&job.id).is_none_or(|known| known.entry != job.entry) {
        return Err(failed());
    }
    if !crate::ws_recovery::brings_back(&job.dir, &job.id, job.keyring.as_ref()) {
        return Err(Words::new("azworkspace-recovery-dead"));
    }
    job.keyring.delete(ACCOUNT_KEY_NAME).map_err(|_| failed())?;
    accounts.forget(&job.id);
    accounts.save(&job.dir, limits)?;
    account::forget(&job.dir)?;
    match std::fs::remove_file(account::path_in(&job.dir)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(Words::new("azworkspace-login-save-failed").arg("path", job.dir.display())),
        _ => Ok(()),
    }
}

// ---- the buttons ----

/// The account the page is about: the one that is signed in, or the one that is chosen to.
fn current(ws: &Ws) -> Option<String> {
    ws.login.signed_in_id().map(str::to_string).or_else(|| ws.login.file.as_ref().map(|file| file.key_id().to_string()))
}

/// What the buttons do.
pub(crate) fn reduce(ws: &mut Ws, act: LoginAct, out: &mut Vec<Effect>) {
    if ws.login.is_busy() {
        return;
    }
    let Some(id) = current(ws) else { return };
    match act {
        LoginAct::Choose(id) if ws.login.shown() => {
            if let Some(known) = ws.login.accounts.get(&id) {
                ws.login.file = Some(known.account.clone());
                ws.login.step = Step::Idle;
                ws.accounts_ui = AccountsUi::default();
                ws.services.chosen.set(&ws.login.entry());
            }
        }
        LoginAct::Naming => {
            ws.accounts_ui.naming = !ws.accounts_ui.naming;
            ws.accounts_ui.problem = None;
            ws.drafts.account_name = ws.login.accounts.get(&id).and_then(|known| known.name.clone()).unwrap_or_default();
        }
        LoginAct::SaveName => save_name(ws, &id, out),
        LoginAct::Details => ws.accounts_ui.details = !ws.accounts_ui.details,
        LoginAct::AskForget if ws.login.signed_in() => ws.sheet = Sheet::ForgetAccount,
        LoginAct::Forget if ws.login.signed_in() && ws.recovery.is_made == Some(true) => {
            let job = Job { is_forgotten: true, keyring: ws.services.keyring.clone(), id, entry: ws.services.chosen.get(), dir: ws.dir.clone() };
            work(ws, "azworkspace-busy-forget", WsJob::Account(Box::new(job)), out);
        }
        _ => {}
    }
}

fn save_name(ws: &mut Ws, id: &str, out: &mut Vec<Effect>) {
    let mut accounts = AccountsHere::load(&ws.dir);
    if accounts.get(id).is_none() {
        if let Some(file) = ws.login.file.as_ref().filter(|file| file.key_id() == id) {
            accounts.know(file, &ws.services.chosen.get(), false);
        }
    }
    let saved = accounts.call(id, &ws.drafts.account_name).and_then(|()| accounts.save(&ws.dir, &ws.limits));
    if let Err(words) = saved {
        ws.accounts_ui.problem = Some(words);
        return;
    }
    ws.login.accounts = accounts;
    ws.accounts_ui = AccountsUi { details: ws.accounts_ui.details, ..AccountsUi::default() };
    introduce(ws.services.keyring.as_ref(), &ws.login.accounts, id);
    // The label of the key follows at once when it was read in this run, else at the next sign-in.
    if ws.login.account().is_some() {
        let job = Job { is_forgotten: false, keyring: ws.services.keyring.clone(), id: id.to_string(), entry: ws.services.chosen.get(), dir: ws.dir.clone() };
        // it has no words of its own; its answer ends one that runs, like every other
        ws.running += 1;
        out.push(Effect::Job(Box::new(WsJob::Account(Box::new(job)))));
    }
}

/// Puts the answer into the window.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    ws.login.accounts = answer.accounts;
    match answer.result {
        Ok(()) if answer.is_forgotten => {
            ws.lock();
            // another account of this computer is there to be chosen
            ws.login.file = ws.login.accounts.all().first().map(|known| known.account.clone());
            ws.login.session_expires_at = None;
            ws.login.step = Step::Idle;
            ws.services.chosen.set(&ws.login.entry());
            ws.look_recovery();
            ws.notice = Some(Words::new("azworkspace-forget-done"));
        }
        Ok(()) => {}
        Err(words) => ws.notice = Some(words),
    }
    Next::nothing()
}

// ---- the window ----

/// The account the page signs in.
pub(crate) fn on_login(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let Some(id) = ws.login.file.as_ref().map(|file| file.key_id().to_string()) else { return Vec::new() };
    vec![block(ws, app, &id, azul_appkit::update::unix_now())]
}

/// The other accounts of this computer, under the button that signs in: a press puts one into the place of the account above.
pub(crate) fn others(ws: &Ws, app: &RefAny) -> Option<Dom> {
    let id = ws.login.file.as_ref()?.key_id();
    let now = azul_appkit::update::unix_now();
    let accounts = &ws.login.accounts;
    let mut rows = vec![muted(&t("azworkspace-login-others"))];
    for (at, known) in accounts.all().iter().filter(|known| known.id() != id).enumerate() {
        let act = Act::Login(LoginAct::Choose(known.id().to_string()));
        rows.push(pieces::column("gap: 3px; align-items: flex-start; min-width: 0px;", vec![
            button_text(app, &title(accounts, known.id()), &format!("workspace-login-other-{at}"), act),
            muted(&about(ws, Some(known), known.id(), now)),
        ]));
    }
    (rows.len() > 1).then(|| pieces::column("gap: 8px; align-items: flex-start; padding-top: 16px; min-width: 0px;", rows).with_id("workspace-login-others"))
}

/// One account: its name, what is known of it, and the two small buttons (its name, its letters).
fn block(ws: &Ws, app: &RefAny, id: &str, now: u64) -> Dom {
    let accounts = &ws.login.accounts;
    let known = accounts.get(id);
    let mut rows = vec![pieces::block("font-size: 18px; font-weight: bold; min-width: 0px;", pieces::text(title(accounts, id))).with_id("workspace-login-account")];
    let about = about(ws, known, id, now);
    if !about.is_empty() {
        rows.push(muted(&about).with_id("workspace-login-about"));
    }
    if ws.accounts_ui.naming {
        rows.push(field(app, Field::AccountName, &ws.drafts.account_name, "azworkspace-login-name-field", "azworkspace-login-name-placeholder", "workspace-login-name-field", "gap: 3px; align-items: stretch;"));
        rows.push(controls(vec![
            button(app, "azworkspace-login-name-save", "workspace-login-name-save", Act::Login(LoginAct::SaveName)),
            button(app, "azworkspace-cancel", "workspace-login-name-cancel", Act::Login(LoginAct::Naming)),
        ]));
    } else {
        let label = if known.is_some_and(|known| known.name.is_some()) { "azworkspace-login-rename" } else { "azworkspace-login-name-it" };
        rows.push(controls(vec![
            button(app, label, "workspace-login-name-it", Act::Login(LoginAct::Naming)),
            button(app, "azworkspace-login-details", "workspace-login-details", Act::Login(LoginAct::Details)),
        ]));
    }
    rows.extend(ws.accounts_ui.problem.as_ref().map(|words| pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&say(words))]).with_id("workspace-login-name-problem")));
    if ws.accounts_ui.details {
        rows.push(muted(&t_args("azworkspace-login-letters", &[("id", Arg::from(account::short_id(id)))])).with_id("workspace-login-letters"));
    }
    pieces::column("gap: 6px; min-width: 0px;", rows)
}

/// The words of the button that signs in the account that is chosen.
pub(crate) fn button_words(ws: &Ws) -> Option<String> {
    ws.login.file.as_ref().map(|file| sign_in_words(&ws.login.accounts, file.key_id()))
}

/// The account on the page of the settings.
pub(crate) fn setting(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let Some(id) = ws.login.signed_in_id() else { return Vec::new() };
    vec![
        block(ws, app, id, azul_appkit::update::unix_now()),
        controls(vec![button(app, "azworkspace-forget", "workspace-account-forget", Act::Login(LoginAct::AskForget))]),
    ]
}

/// The title (a key) and the content of the question before this computer forgets the account.
pub(crate) fn sheet(ws: &Ws, app: &RefAny) -> (&'static str, Dom) {
    let name = ws.login.signed_in_id().map(|id| title(&ws.login.accounts, id)).unwrap_or_default();
    let mut rows = vec![plain(&t_args("azworkspace-forget-what", &[("name", Arg::from(name))])).with_id("workspace-forget-what")];
    if ws.recovery.is_made == Some(true) {
        rows.push(plain(&t("azworkspace-forget-code-there")));
        rows.push(controls(vec![
            danger(app, "azworkspace-forget", "workspace-forget-yes", Act::Login(LoginAct::Forget)),
            button(app, "azworkspace-cancel", "workspace-forget-no", Act::CloseSheet),
        ]));
    } else {
        rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&t("azworkspace-forget-code-first"))]).with_id("workspace-forget-first"));
        rows.push(controls(vec![
            primary(app, "azworkspace-recovery-make", "workspace-forget-code", Act::Recovery(crate::ws_recovery::RecoveryAct::Open)),
            button(app, "azworkspace-cancel", "workspace-forget-no", Act::CloseSheet),
        ]));
    }
    ("azworkspace-forget-title", pieces::column("gap: 12px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

#[cfg(test)]
#[path = "ws_accounts_test.rs"]
mod ws_accounts_test;
