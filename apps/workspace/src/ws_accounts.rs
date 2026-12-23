//! The accounts of this computer in the window: which one signs in, what the person calls it, and how this computer forgets it.
//!
//! An account is made with one press and has no name then. Until the person gives it one, the window says what it knows: the first
//! letters of the key, the workspace, when it was used last. A name is given on the page of the settings. It stays on this computer
//! (`accounts_here`) and stands in the label of the key in the keyring, so that the system's question names the account too.
//!
//! "Remove this account from this computer" ([`Removal`]) wants the login first, anew each time: the key is read from the system again, or
//! the recovery code is typed. Then comes the one question, and then the key, the sign-in and the files of the account go. Who cannot log in
//! removes nothing: the account stays in the list, and a new one can always be made beside it.

use std::{path::PathBuf, sync::Arc, time::{Duration, Instant}};

use azul::{
    callbacks::DropDownOnChoiceChangeCallbackType,
    prelude::*,
    str::String as AzString,
    vec::StringVec,
    widgets::DropDown,
};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azul_storage::keyring::{KeyringStore, Remake};
use azworkspace_core::{
    account::{self, Account, AccountFile, ACCOUNT_KEY_NAME},
    account_remove,
    accounts_here::{AccountsHere, Known},
    checks::Level,
    limits::Limits,
    runner_publish::keys_of_text,
    secret_stores::Zeroizing,
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

use crate::{
    ws::{Field, Sheet, Ws},
    ws_actions::{work, Act, Effect},
    ws_host_login::{leave_work, SAID_BEFORE},
    ws_jobs::{Next, WsJob},
    ws_login::{Job as LoginJob, LoginAct, Stop, Wait},
    ws_login_log as log,
    ws_look::{button, controls, danger, dot, field, muted, plain, primary, say},
    ws_recovery::{RecoveryAct, NEWEST},
};

/// What the window shows of the accounts.
#[derive(Clone, Debug, Default)]
pub(crate) struct AccountsUi {
    /// The field for the name is open.
    naming: bool,
    /// What went wrong is shown in a line for whoever helps.
    pub(crate) details: bool,
    problem: Option<Words>,
    removal: Option<Removal>,
    /// After the next sign-in the sheet with a new recovery code opens.
    pub(crate) code_next: bool,
}

impl AccountsUi {
    /// Whether an account is being removed: the steps of that have the page.
    pub(crate) fn removes(&self) -> bool {
        self.removal.is_some()
    }
}

/// How far the removal of one account is.
#[derive(Clone, Debug)]
struct Removal {
    id: String,
    stage: Stage,
    wait: Wait,
    /// The recovery code is the proof.
    is_by_code: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Stage {
    /// The key is read, or the code is tried.
    Proving,
    /// The system asks the person for the key now.
    Asking,
    /// The field for the recovery code.
    Code,
    /// The account is the person's: the one question.
    Sure { has_code: bool },
    /// It goes.
    Going,
    /// Nothing went: why.
    Refused(Words),
}

impl Stage {
    fn waits(&self) -> bool {
        matches!(self, Stage::Proving | Stage::Asking | Stage::Going)
    }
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
    let mut here = AccountsHere::load(&job.home);
    here.know(&signed.file, &job.entry, signed.made, job.dir != job.home);
    if !job.stop.is_set() {
        here.used(&signed.key_id, job.now);
    }
    let name = here.get(&signed.key_id).and_then(|known| known.name.clone());
    let is_named = here.get(&signed.key_id).is_none_or(|known| known.labelled == name);
    // A bound key is gone with the password of the computer and does not come along to a new one: it is bound when a code brings it back.
    let has_code = || azworkspace_core::recovery::load(&job.dir).ok().flatten().is_some_and(|file| file.is_of(&signed.file.public));
    // one that was made this moment has its label and its protection
    let is_bound = !signed.made && job.keyring.could_be_bound(ACCOUNT_KEY_NAME) && has_code();
    if !signed.made && !job.stop.is_set() && (!is_named || is_bound) {
        job.keyring.called(ACCOUNT_KEY_NAME, name.as_deref().unwrap_or_default(), "");
        // read a moment ago: the system is not asked again
        if let Ok(Some(key)) = job.keyring.get(ACCOUNT_KEY_NAME).map(|key| key.map(Zeroizing::new)) {
            if job.keyring.remake(ACCOUNT_KEY_NAME, &key, Remake { is_bound, is_just_read: true }).is_ok() {
                here.labelled(&signed.key_id, name);
            }
        }
    }
    // a list that is not written only means that the next start knows less of the account
    let _unwritten = here.save(&job.home, limits);
    here
}

// ---- the work ----

#[derive(Clone)]
enum What {
    /// The label of the key follows the name.
    Relabel,
    /// The key is the account's: read from the system, not from what this program remembers.
    Prove,
    ProveByCode(Zeroizing<String>),
    /// The person showed that the account is his, and said yes.
    Remove,
}

/// Work on one account of this computer.
#[derive(Clone)]
pub(crate) struct Job {
    what: What,
    /// "The key of the account" is this account's in both. `quiet` asks the person nothing.
    keyring: Arc<dyn KeyringStore>,
    quiet: Arc<dyn KeyringStore>,
    /// `keyring` may ask at once: the window said so.
    asks: bool,
    pause: Duration,
    account: AccountFile,
    home: PathBuf,
    dir: PathBuf,
    stop: Stop,
}

/// What the work came to.
#[derive(Clone, Debug)]
enum Came {
    Relabelled,
    /// The system has to ask the person: the window says so first.
    HasToAsk,
    IsHis { has_code: bool },
    Gone,
}

#[derive(Clone, Debug)]
pub(crate) struct Answer {
    id: String,
    accounts: AccountsHere,
    result: Outcome<Came>,
    detail: Option<String>,
    stop: Stop,
}

impl Answer {
    /// Nobody waits for it any more.
    pub(crate) fn is_stopped(&self) -> bool {
        self.stop.is_set()
    }
}

/// Runs `job`. Blocking.
pub(crate) fn run(job: &Job, limits: &Limits) -> Answer {
    let id = job.account.key_id().to_string();
    let mut why = None;
    let result = match &job.what {
        What::Relabel => relabel(job, limits).map(|()| Came::Relabelled),
        What::Prove => prove(job, &mut why),
        What::ProveByCode(code) => crate::ws_recovery::proves(&job.dir, &job.account, code).map(|()| is_his(job)),
        What::Remove => remove(job, limits).map(|()| Came::Gone),
    };
    let detail = result.as_ref().err().map(|words| format!("{}{}", words.key, why.map(|why| format!(", {why}")).unwrap_or_default()));
    let (what, said) = match (&job.what, &result) {
        (What::Relabel, _) => ("name", "done"),
        (What::Remove, Ok(_)) => ("remove", "done"),
        (_, Ok(Came::HasToAsk)) => ("remove", "the system has to ask for the key"),
        (_, Ok(_)) => ("remove", "the account is the person's"),
        (_, Err(_)) => ("remove", detail.as_deref().unwrap_or_default()),
    };
    log::note(&job.home, what, &id, said);
    Answer { id, accounts: AccountsHere::load(&job.home), result, detail, stop: job.stop.clone() }
}

fn relabel(job: &Job, limits: &Limits) -> Outcome<()> {
    let mut accounts = AccountsHere::load(&job.home);
    let name = accounts.get(job.account.key_id()).and_then(|known| known.name.clone());
    if let Ok(Some(key)) = job.keyring.get(ACCOUNT_KEY_NAME).map(|key| key.map(Zeroizing::new)) {
        if job.keyring.remake(ACCOUNT_KEY_NAME, &key, Remake::default()).is_ok() {
            accounts.labelled(job.account.key_id(), name);
            accounts.save(&job.home, limits)?;
        }
    }
    Ok(())
}

/// Whether the system gives this person the key of the account.
fn prove(job: &Job, why: &mut Option<String>) -> Outcome<Came> {
    std::thread::sleep(job.pause);
    let found = if job.asks { job.keyring.get(ACCOUNT_KEY_NAME) } else { job.quiet.get(ACCOUNT_KEY_NAME) };
    let key = match found {
        Ok(Some(key)) => Zeroizing::new(key),
        Ok(None) => return Err(Words::new("azworkspace-login-key-gone")),
        Err(_) if !job.asks => return Ok(Came::HasToAsk),
        Err(error) => {
            *why = Some(format!("{error:?}"));
            return Err(Words::new("azworkspace-login-not-read"));
        }
    };
    let is_the_one = keys_of_text(&Secret::new(&key)).is_ok_and(|keys| keys.verify_keys().bundle_id().to_hex() == job.account.key_id());
    if is_the_one { Ok(is_his(job)) } else { Err(Words::new("azworkspace-login-other-key")) }
}

fn is_his(job: &Job) -> Came {
    Came::IsHis { has_code: crate::ws_recovery::brings_back(&job.dir, &job.account, job.quiet.as_ref()) }
}

/// Removes the key of the account from the keyring. `quiet` looks whether it is really gone, and asks nobody.
pub(crate) fn remove_key(keyring: &dyn KeyringStore, quiet: Option<&dyn KeyringStore>) -> Outcome<()> {
    let failed = || Words::new("azworkspace-forget-failed");
    keyring.delete(ACCOUNT_KEY_NAME).map_err(|_| failed())?;
    match quiet.map(|quiet| quiet.get(ACCOUNT_KEY_NAME)) {
        None | Some(Ok(None)) => Ok(()),
        Some(_) => Err(failed()),
    }
}

/// The account goes: first the mark that it does, then its key, then its files, then its line in the list. A key that cannot be removed leaves
/// everything as it is. When the program is ended in the middle, the next start goes on ([`account_remove::go_on`]).
fn remove(job: &Job, limits: &Limits) -> Outcome<()> {
    let id = job.account.key_id();
    let mut accounts = AccountsHere::load(&job.home);
    let known = accounts.get(id).cloned().ok_or_else(|| Words::new("azworkspace-forget-failed"))?;
    if job.stop.is_set() {
        return Err(Words::new("azworkspace-forget-failed"));
    }
    let has_code = crate::ws_recovery::brings_back(&job.dir, &job.account, job.quiet.as_ref());
    accounts.removes(id);
    accounts.save(&job.home, limits)?;
    if let Err(words) = remove_key(job.keyring.as_ref(), Some(job.quiet.as_ref())) {
        accounts.keeps(id);
        accounts.save(&job.home, limits)?;
        return Err(words);
    }
    if !has_code {
        let _only_a_date = job.keyring.delete(NEWEST);
    }
    account_remove::remove_files(&job.home, &known)?;
    account_remove::is_gone(&job.home, id, limits).map(|_| ())
}

// ---- the buttons ----

/// The account the page is about: the one that is signed in, or the one that is chosen to.
fn current(ws: &Ws) -> Option<String> {
    ws.login.signed_in_id().map(str::to_string).or_else(|| ws.login.file.as_ref().map(|file| file.key_id().to_string()))
}

/// What the buttons do.
pub(crate) fn reduce(ws: &mut Ws, act: LoginAct, out: &mut Vec<Effect>) {
    if ws.accounts_ui.removal.is_some() {
        removing(ws, act, out);
        return;
    }
    if ws.login.is_busy() {
        return;
    }
    match act {
        LoginAct::Forget(id) => begin(ws, &id, out),
        LoginAct::Details => ws.accounts_ui.details = !ws.accounts_ui.details,
        LoginAct::CopyDetails => out.push(Effect::Copy(details(ws))),
        LoginAct::Naming if ws.login.signed_in() => {
            let name = current(ws).and_then(|id| ws.login.accounts.get(&id)?.name.clone());
            ws.accounts_ui.naming = !ws.accounts_ui.naming;
            ws.accounts_ui.problem = None;
            ws.drafts.account_name = name.unwrap_or_default();
        }
        LoginAct::SaveName if ws.login.signed_in() => {
            if let Some(id) = current(ws) {
                save_name(ws, &id, out);
            }
        }
        _ => {}
    }
}

/// "Remove this account from this computer": first the login, read anew from the system.
fn begin(ws: &mut Ws, id: &str, out: &mut Vec<Effect>) {
    if ws.login.accounts.get(id).is_none() || ws.proving.is_some() {
        return;
    }
    ws.accounts_ui = AccountsUi { removal: Some(Removal { id: id.to_string(), stage: Stage::Proving, wait: Wait::default(), is_by_code: false }), ..AccountsUi::default() };
    ws.login.detail = None;
    ws.drafts.recovery_code.clear();
    if ws.login.signed_in() {
        ws.sheet = Sheet::ForgetAccount;
    } else {
        ws.login.step = crate::ws_login::Step::Idle;
    }
    send(ws, What::Prove, Stage::Proving, out);
}

/// The steps after it.
fn removing(ws: &mut Ws, act: LoginAct, out: &mut Vec<Effect>) {
    let Some(removal) = &ws.accounts_ui.removal else { return };
    let (stage, is_by_code, id) = (removal.stage.clone(), removal.is_by_code, removal.id.clone());
    match act {
        LoginAct::Cancel => {
            closed(ws);
            if ws.sheet == Sheet::ForgetAccount {
                ws.sheet = Sheet::None;
            }
        }
        LoginAct::Details => ws.accounts_ui.details = !ws.accounts_ui.details,
        LoginAct::CopyDetails => out.push(Effect::Copy(details(ws))),
        LoginAct::ForgetWithCode if stage != Stage::Going => {
            stop(ws);
            to(ws, Stage::Code);
            ws.drafts.recovery_code.clear();
        }
        LoginAct::Recover if !stage.waits() => by_code(ws, out),
        LoginAct::Again if stage == Stage::Going => {}
        LoginAct::Again => {
            stop(ws);
            if is_by_code { by_code(ws, out) } else { send(ws, What::Prove, Stage::Proving, out) }
        }
        LoginAct::ForgetNow if matches!(stage, Stage::Sure { .. }) => {
            if ws.login.signed_in_id() == Some(id.as_str()) {
                sign_out_first(ws);
            }
            send(ws, What::Remove, Stage::Going, out);
        }
        LoginAct::ForgetCodeFirst if matches!(stage, Stage::Sure { .. }) => code_first(ws, &id, out),
        _ => {}
    }
}

/// The account that goes is the one of the window: its workspace is closed first, so that nothing writes into its folder any more. The page
/// that signs in shows the rest.
fn sign_out_first(ws: &mut Ws) {
    let ui = std::mem::take(&mut ws.accounts_ui);
    ws.sheet = Sheet::None;
    ws.lock();
    let _it_goes_with_the_files = account::forget(&ws.dir);
    ws.login.session_expires_at = None;
    ws.login.step = crate::ws_login::Step::Idle;
    ws.accounts_ui = ui;
}

fn to(ws: &mut Ws, stage: Stage) {
    if let Some(removal) = &mut ws.accounts_ui.removal {
        removal.stage = stage;
    }
}

fn by_code(ws: &mut Ws, out: &mut Vec<Effect>) {
    let code = Zeroizing::new(ws.drafts.recovery_code.to_string());
    if let Some(removal) = &mut ws.accounts_ui.removal {
        removal.is_by_code = true;
    }
    send(ws, What::ProveByCode(code), Stage::Proving, out);
}

/// The job for the account that is being removed.
fn job(ws: &Ws, what: What, asks: bool, stop: Stop) -> Option<Job> {
    let known = ws.login.accounts.get(&ws.accounts_ui.removal.as_ref()?.id)?;
    let _opened = ws.services.gate.open("remove an account");
    // what this program remembers of the key is no proof: the system is asked again
    ws.services.gate.forget(&known.entry);
    let dir = known.dir_in(&ws.home);
    let services = ws.services.at(&dir, &known.entry);
    introduce(services.keyring.as_ref(), &ws.login.accounts, known.id());
    Some(Job { what, asks, pause: if asks { SAID_BEFORE } else { Duration::ZERO }, account: known.account.clone(), home: ws.home.clone(), dir, stop, keyring: services.keyring, quiet: services.timer_keyring })
}

fn send(ws: &mut Ws, what: What, stage: Stage, out: &mut Vec<Effect>) {
    let words = if stage == Stage::Going { "azworkspace-busy-forget" } else { "azworkspace-forget-checking" };
    to(ws, stage);
    let Some(stop) = ws.accounts_ui.removal.as_mut().map(|removal| removal.wait.begin()) else { return };
    if let Some(job) = job(ws, what, false, stop) {
        work(ws, words, WsJob::Account(Box::new(job)), out);
    } else {
        to(ws, Stage::Code);
        closed(ws);
    }
}

/// Nobody waits any more for the step that runs.
fn stop(ws: &mut Ws) {
    let Some(removal) = &mut ws.accounts_ui.removal else { return };
    removal.wait.end();
    if removal.stage.waits() {
        leave_work(ws);
    }
}

/// The page or the sheet of the removal closes: nothing goes any more that did not go yet.
pub(crate) fn closed(ws: &mut Ws) {
    if ws.accounts_ui.removal.is_some() {
        stop(ws);
        ws.drafts.recovery_code.clear();
        ws.login.detail = None;
    }
    ws.accounts_ui = AccountsUi::default();
}

/// A step of the timer: whether the sentence about an answer that does not come is due.
pub(crate) fn tick(ws: &mut Ws, now: Instant) -> bool {
    ws.accounts_ui.removal.as_mut().is_some_and(|removal| removal.wait.turns_late(now))
}

/// The recovery code before the removal: the account signs in, and the sheet with a new code opens.
fn code_first(ws: &mut Ws, id: &str, out: &mut Vec<Effect>) {
    let is_signed_in = ws.login.signed_in_id() == Some(id);
    closed(ws);
    if ws.sheet == Sheet::ForgetAccount {
        ws.sheet = Sheet::None;
    }
    if is_signed_in {
        out.extend(crate::ws_actions::reduce(ws, Act::Recovery(RecoveryAct::Open)));
        return;
    }
    if ws.login.signed_in() {
        // the one that is signed in makes way
        crate::ws_host_login::reduce(ws, LoginAct::SignOut, out);
    }
    if ws.login.file.as_ref().is_none_or(|file| file.key_id() != id) {
        crate::ws_host_login::choose(ws, id);
    }
    ws.accounts_ui.code_next = true;
    crate::ws_host_login::reduce(ws, LoginAct::LogIn, out);
}

fn save_name(ws: &mut Ws, id: &str, out: &mut Vec<Effect>) {
    let mut accounts = AccountsHere::load(&ws.home);
    let saved = accounts.call(id, &ws.drafts.account_name).and_then(|()| accounts.save(&ws.home, &ws.limits));
    if let Err(words) = saved {
        ws.accounts_ui.problem = Some(words);
        return;
    }
    ws.login.accounts = accounts;
    ws.accounts_ui = AccountsUi::default();
    introduce(ws.services.keyring.as_ref(), &ws.login.accounts, id);
    // The label of the key follows at once when it was read in this run, else at the next sign-in.
    if let Some(account) = ws.login.account().map(|account| account.file.clone()) {
        let job = Job { what: What::Relabel, keyring: ws.services.keyring.clone(), quiet: ws.services.timer_keyring.clone(), asks: false, pause: Duration::ZERO, account, home: ws.home.clone(), dir: ws.dir.clone(), stop: Stop::default() };
        // its answer takes one off
        ws.running += 1;
        out.push(Effect::Job(Box::new(WsJob::Account(Box::new(job)))));
    }
}

/// Puts the answer into the window.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    // what went is gone, also when nobody waited for it any more, and when a file of it is left for the next start
    let is_stopped = answer.is_stopped();
    if ws.services.is_real() {
        if answer.accounts.get(&answer.id).is_none() {
            return gone(ws, &answer.id, answer.result.err().filter(|words| words.key == "azworkspace-forget-files"));
        }
        ws.login.accounts = answer.accounts;
    }
    if is_stopped {
        return Next::nothing();
    }
    let Some(removal) = ws.accounts_ui.removal.as_mut().filter(|removal| removal.id == answer.id && removal.stage.waits()) else {
        return Next::nothing();
    };
    let stage = match answer.result {
        Ok(Came::HasToAsk) => {
            removal.stage = Stage::Asking;
            let stop = removal.wait.stop.clone();
            let asked = job(ws, What::Prove, true, stop);
            return Next { jobs: asked.map(|job| WsJob::Account(Box::new(job))).into_iter().collect(), ..Next::nothing() };
        }
        Ok(Came::IsHis { has_code }) => Stage::Sure { has_code },
        Ok(Came::Relabelled | Came::Gone) => return Next::nothing(),
        Err(words) => Stage::Refused(words),
    };
    removal.wait.is_over();
    removal.stage = stage;
    ws.login.detail = answer.detail.map(|detail| format!("remove: {detail}"));
    Next::nothing()
}

/// The account `id` is gone from this computer. When it was the one of the window, the page that signs in shows the others.
fn gone(ws: &mut Ws, id: &str, left: Option<Words>) -> Next {
    let was_here = current(ws).as_deref() == Some(id);
    if ws.accounts_ui.removal.as_ref().is_some_and(|removal| removal.id == id) {
        // its answer is this one: there is nothing to leave
        to(ws, Stage::Refused(Words::new("azworkspace-forget-done")));
        closed(ws);
        if ws.sheet == Sheet::ForgetAccount {
            ws.sheet = Sheet::None;
        }
    }
    if was_here {
        if ws.login.signed_in() {
            ws.lock();
        }
        let next = AccountsHere::load(&ws.home);
        let first = next.all().next().map(|known| known.account.clone());
        match first {
            Some(file) => {
                let login = ws.login.with_chosen(file, next);
                ws.go_to(login);
            }
            None => {
                let login = crate::ws_login::LoginUi { route: ws.login.route, month: ws.login.month, ..crate::ws_login::LoginUi::at_start(&ws.home, ws.phone) };
                ws.go_to(login);
            }
        }
    } else {
        ws.login.accounts = AccountsHere::load(&ws.home);
    }
    ws.notice = Some(left.unwrap_or_else(|| Words::new("azworkspace-forget-done")));
    Next::nothing()
}

// ---- the window ----

struct ChoiceRef {
    app: RefAny,
    /// The accounts in the order of the list.
    ids: Vec<String>,
    /// The one whose removal is the last line.
    chosen: String,
}

impl ChoiceRef {
    /// What the line `index` does: an account is chosen by it; the last line is the removal.
    fn act(&self, index: usize) -> LoginAct {
        self.ids.get(index).map_or_else(|| LoginAct::Forget(self.chosen.clone()), |id| LoginAct::Choose(id.clone()))
    }
}

extern "C" fn on_choice(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    let Some((mut app, act)) = data.downcast_ref::<ChoiceRef>().map(|list| (list.app.clone(), list.act(index))) else {
        return Update::DoNothing;
    };
    crate::ws_actions::run(&mut app, &mut info, Act::Login(act))
}

/// The account that "Log in" signs in: its name, and with several a list of them, the one that was used last first. The last line of the list
/// removes the one that is chosen from this computer.
pub(crate) fn chooser(ws: &Ws, app: &RefAny) -> Option<Dom> {
    let chosen = ws.login.file.as_ref()?.key_id().to_string();
    let accounts = &ws.login.accounts;
    let ids: Vec<String> = accounts.all().map(|known| known.id().to_string()).collect();
    if ids.len() < 2 {
        return Some(pieces::block("font-size: 18px; font-weight: bold; min-width: 0px; flex-grow: 1;", pieces::text(title(accounts, &chosen))).with_id("workspace-login-account"));
    }
    let mut lines: Vec<AzString> = ids.iter().map(|id| AzString::from(title(accounts, id))).collect();
    lines.push(AzString::from(t_args("azworkspace-forget-line", &[("name", Arg::from(title(accounts, &chosen)))])));
    let at = ids.iter().position(|id| *id == chosen).unwrap_or(0);
    let list = DropDown::create(StringVec::from(lines))
        .with_selected(at)
        .with_accessibility_name(AzString::from(t("azworkspace-account-title")))
        .with_on_choice_change(RefAny::new(ChoiceRef { app: app.clone(), ids, chosen }), on_choice as DropDownOnChoiceChangeCallbackType)
        .dom()
        .with_id("workspace-login-accounts");
    Some(pieces::column("flex-grow: 1; min-width: 0px;", vec![list]))
}

/// The small line about the account that is chosen: its workspace, when it was used last.
pub(crate) fn about_chosen(ws: &Ws) -> Option<Dom> {
    let id = ws.login.file.as_ref()?.key_id();
    let about = about(ws, ws.login.accounts.get(id), id, azul_appkit::update::unix_now());
    (!about.is_empty()).then(|| muted(&about).with_id("workspace-login-about"))
}

/// What went wrong, for whoever helps: the step and what the system said, the letters of the key, the file with the log.
fn details(ws: &Ws) -> String {
    let id = ws.accounts_ui.removal.as_ref().map(|removal| removal.id.clone()).or_else(|| current(ws)).unwrap_or_default();
    let mut lines: Vec<String> = ws.login.detail.clone().into_iter().collect();
    if !id.is_empty() {
        lines.push(t_args("azworkspace-login-letters", &[("id", Arg::from(account::short_id(&id)))]));
    }
    lines.push(ws.home.join(log::FILE).display().to_string());
    lines.join("\n")
}

/// The sentence about what went wrong, with its "Details".
pub(crate) fn problem(ws: &Ws, app: &RefAny, words: &Words) -> Vec<Dom> {
    let mut rows = vec![pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&say(words))]).with_id("workspace-login-problem")];
    if ws.login.detail.is_none() {
        return rows;
    }
    if ws.accounts_ui.details {
        rows.push(pieces::column("gap: 2px; min-width: 0px;", details(ws).lines().map(muted).collect()).with_id("workspace-login-letters"));
    }
    let mut buttons = vec![button(app, "azworkspace-login-details", "workspace-login-details", Act::Login(LoginAct::Details))];
    if ws.accounts_ui.details {
        buttons.push(button(app, "azworkspace-copy", "workspace-login-details-copy", Act::Login(LoginAct::CopyDetails)));
    }
    rows.push(controls(buttons));
    rows
}

/// While something runs or the system asks: what it is, "Cancel" at any time, and after a while that nothing came.
pub(crate) fn waiting(app: &RefAny, words: &str, is_asking: bool, is_late: bool, can_again: bool) -> Vec<Dom> {
    let mut rows = vec![plain(words).with_id(if is_asking { "workspace-login-asks" } else { "workspace-login-works" })];
    let mut buttons = Vec::new();
    if is_late {
        rows.push(plain(&t(if cfg!(target_os = "macos") { "azworkspace-login-late-mac" } else { "azworkspace-login-late" })).with_id("workspace-login-late"));
        if can_again {
            buttons.push(primary(app, "azworkspace-login-again", "workspace-login-again", Act::Login(LoginAct::Again)));
        }
    }
    buttons.push(button(app, "azworkspace-cancel", "workspace-login-cancel", Act::Login(LoginAct::Cancel)));
    rows.push(controls(buttons).with_id("workspace-login-buttons"));
    rows
}

/// The steps of the removal of an account, on the page that signs in and in the sheet of the settings. `None`: none is being removed.
pub(crate) fn removal(ws: &Ws, app: &RefAny) -> Option<Vec<Dom>> {
    let removal = ws.accounts_ui.removal.as_ref()?;
    let known = ws.login.accounts.get(&removal.id);
    let name = title(&ws.login.accounts, &removal.id);
    let has_file = known.is_some_and(|known| known.dir_in(&ws.home).join(azworkspace_core::recovery::FILE).is_file());
    let act = |act| Act::Login(act);
    let cancel = || button(app, "azworkspace-cancel", "workspace-login-cancel", act(LoginAct::Cancel));
    let mut rows = vec![pieces::block("font-size: 15px; font-weight: bold; min-width: 0px;", pieces::text(t_args("azworkspace-forget-line", &[("name", Arg::from(name.clone()))]))).with_id("workspace-forget-title")];
    match &removal.stage {
        Stage::Proving => rows.extend(waiting(app, &t("azworkspace-forget-checking"), false, removal.wait.is_late, true)),
        Stage::Asking => rows.extend(waiting(app, &say(&question()), true, removal.wait.is_late, true)),
        Stage::Going => rows.extend(waiting(app, &t("azworkspace-busy-forget"), false, removal.wait.is_late, false)),
        Stage::Code => rows.extend([
            crate::ws_recovery::code_field(ws, app),
            controls(vec![primary(app, "azworkspace-forget-code-go", "workspace-forget-code-go", act(LoginAct::Recover)), cancel()]),
        ]),
        Stage::Refused(words) => {
            rows.extend(problem(ws, app, words));
            rows.push(muted(&t("azworkspace-forget-needs-login")).with_id("workspace-forget-needs-login"));
            let mut buttons = vec![primary(app, "azworkspace-login-again", "workspace-login-again", act(LoginAct::Again))];
            if has_file {
                buttons.push(button(app, "azworkspace-recovery-enter", "workspace-forget-code", act(LoginAct::ForgetWithCode)));
            }
            buttons.push(cancel());
            rows.push(controls(buttons));
        }
        Stage::Sure { has_code } => {
            rows.push(plain(&t_args("azworkspace-forget-what", &[("name", Arg::from(name))])).with_id("workspace-forget-what"));
            rows.push(plain(&t("azworkspace-forget-stays")));
            let mut buttons = vec![danger(app, "azworkspace-forget-yes", "workspace-forget-yes", act(LoginAct::ForgetNow))];
            if *has_code {
                rows.push(plain(&t("azworkspace-forget-code-there")).with_id("workspace-forget-code-there"));
            } else {
                rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&t("azworkspace-forget-no-code"))]).with_id("workspace-forget-no-code"));
                buttons.push(button(app, "azworkspace-forget-code-first", "workspace-forget-code-first", act(LoginAct::ForgetCodeFirst)));
            }
            buttons.push(cancel());
            rows.push(controls(buttons));
        }
    }
    Some(rows)
}

/// The account on the page of the settings: its name, and that it can go from this computer. The other accounts of the computer stand below.
pub(crate) fn setting(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let Some(id) = ws.login.signed_in_id().map(str::to_string) else { return Vec::new() };
    let accounts = &ws.login.accounts;
    let now = azul_appkit::update::unix_now();
    let known = accounts.get(&id);
    let line = |known: Option<&Known>, id: &str, size: u32| {
        pieces::column("gap: 3px; min-width: 0px; flex-grow: 1;", vec![
            pieces::block(&format!("font-size: {size}px; font-weight: bold; min-width: 0px;"), pieces::text(title(accounts, id))),
            muted(&about(ws, known, id, now)),
        ])
    };
    let mut rows = vec![line(known, &id, 18).with_id("workspace-account"), muted(&t_args("azworkspace-login-letters", &[("id", Arg::from(account::short_id(&id)))]))];
    if ws.accounts_ui.naming {
        rows.push(field(app, Field::AccountName, &ws.drafts.account_name, "azworkspace-login-name-field", "azworkspace-login-name-placeholder", "workspace-login-name-field", "gap: 3px; align-items: stretch;"));
        rows.extend(ws.accounts_ui.problem.as_ref().map(|words| pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&say(words))]).with_id("workspace-login-name-problem")));
        rows.push(controls(vec![
            primary(app, "azworkspace-login-name-save", "workspace-login-name-save", Act::Login(LoginAct::SaveName)),
            button(app, "azworkspace-cancel", "workspace-login-name-cancel", Act::Login(LoginAct::Naming)),
        ]));
    } else {
        let label = if known.is_some_and(|known| known.name.is_some()) { "azworkspace-login-rename" } else { "azworkspace-login-name-it" };
        rows.push(controls(vec![
            button(app, label, "workspace-login-name-it", Act::Login(LoginAct::Naming)),
            button(app, "azworkspace-forget", "workspace-account-forget", Act::Login(LoginAct::Forget(id.clone()))),
        ]));
    }
    let others: Vec<&Known> = accounts.all().filter(|known| known.id() != id).collect();
    if !others.is_empty() {
        rows.push(muted(&t("azworkspace-login-others")));
    }
    for (at, known) in others.into_iter().enumerate() {
        rows.push(pieces::flex_row("gap: 10px; align-items: center;", vec![
            line(Some(known), known.id(), 13),
            button(app, "azworkspace-forget", &format!("workspace-account-forget-{at}"), Act::Login(LoginAct::Forget(known.id().to_string()))),
        ]));
    }
    rows
}

/// The title (a key) and the content of the sheet in which an account goes from this computer.
pub(crate) fn sheet(ws: &Ws, app: &RefAny) -> (&'static str, Dom) {
    ("azworkspace-forget-title", pieces::column("gap: 12px; padding: 4px 4px 12px 4px; min-width: 0px;", removal(ws, app).unwrap_or_default()))
}

#[cfg(test)]
#[path = "ws_accounts_test.rs"]
mod ws_accounts_test;
