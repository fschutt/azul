//! The accounts of this computer in the window: which one signs in, what the person calls it, and how this computer forgets it.
//!
//! An account is made with one press and has no name then. Until the person gives it one, the window says what it knows: the first
//! letters of the key, the workspace, when it was used last. A name is given on the page of the settings. It stays on this computer
//! (`accounts_here`) and stands in the label of the key in the keyring, so that the system's question names the account too.
//!
//! "Remove this account from this computer" ([`Removal`]) wants the login first, anew each time: the key is read from the system again, or
//! the recovery code is typed. Then comes the one question, and then the key, the sign-in and the files of the account go. Who cannot log in
//! removes nothing: the account stays in the list, and a new one can always be made beside it.
//!
//! One account has no login any more: its key is gone from the keyring, and this computer has no recovery code for it. For this one the computer
//! asks who sits at it (Touch ID, a fingerprint, the password of the computer), and the page says what is lost for good. A computer that cannot
//! ask, and a question that is closed, are no yes: the account stays ([`confirm`]). A key or a code that turns up before the last click keeps
//! it too ([`login_left`]).

use std::{path::{Path, PathBuf}, sync::Arc, time::{Duration, Instant}};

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
use azul_storage::{
    keyring::{KeyringError, KeyringStore, Remake},
    lock::LockFailure,
};
use azworkspace_core::{
    account::{self, Account, AccountFile, ACCOUNT_KEY_NAME},
    account_remove,
    accounts_here::{AccountsHere, Known, OldKeys, Removal as Mark, Told, SOMEBODY},
    checks::Level,
    limits::Limits,
    secret_stores::Zeroizing,
    signed_doc::keys_of_text,
    stalwart_plan::Secret,
    words::Words,
};

use crate::{
    ws::{Field, Sheet, Ws},
    ws_actions::{work, Act, Effect},
    ws_host_login::leave_work,
    ws_jobs::{Next, WsJob},
    ws_keystore::Owner,
    ws_login::{Doing, Job as LoginJob, LoginAct, Open, Person, Refusal, Step, Stop, Wait},
    ws_login_log as log,
    ws_lock::Locked,
    ws_person::{Guard, How, Question, Said, SystemCheck},
    ws_look::{button, controls, danger, dot, field, muted, plain, primary, say},
    ws_recovery::{CodeFile, RecoveryAct, WayBack, NEWEST},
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
    /// Somebody signed in: nothing is left of the page that signs in. The field for the name of the account stays as he left it.
    pub(crate) fn after_sign_in(&mut self) {
        *self = AccountsUi { naming: self.naming, ..AccountsUi::default() };
    }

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

/// The work of a removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum During {
    /// The key is read, or the code is tried.
    Proving,
    /// The system asks the person for the key now.
    Asking,
    /// The account goes.
    Going,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Stage {
    /// Work runs, and the person waits for it.
    Runs(During),
    /// The same, and nothing came for [`crate::ws_login::LATE`].
    NoAnswer(During),
    /// The field for the recovery code.
    Code,
    /// The account is the person's: the one question.
    Sure(WayBack),
    /// Nobody can log in to the account here any more, and the person said yes to the question of this computer: the one question, with what is
    /// lost for good.
    SureWithoutKey,
    /// The account stays: why.
    Refused(Stays),
}

impl Stage {
    /// The work that is waited for.
    fn during(&self) -> Option<During> {
        match self {
            Stage::Runs(during) | Stage::NoAnswer(during) => Some(*during),
            Stage::Code | Stage::Sure(_) | Stage::SureWithoutKey | Stage::Refused(_) => None,
        }
    }
}

/// Why an account stays on this computer.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Stays {
    /// Nobody showed that it is his: as at a login.
    NoLogin(Refusal),
    /// There is no login any more, and this computer did not see who sits at it: nobody could be asked, or the answer was no yes.
    NotConfirmed(Refusal),
    /// The yes to that question was good for an account without a login. There is one after all, or nobody knows.
    HasLogin(LoginLeft),
    /// The keyring did not remove the key, and it is there: what it said.
    KeyKept(KeyringError),
    /// The keyring says that it removed the key, and it is there.
    KeyThere,
    /// The keyring reported an error, and does not say whether the key is there. The files are.
    KeyNotKnown(KeyringError),
    /// Another window removes an account this moment, or brings one back; or nobody knows, because the lock cannot be made.
    NotItsTurn(LockFailure),
    /// The mark that the account goes could not be written: nothing was begun.
    NotMarked(Words),
    /// The list of this computer does not have the account.
    NotListed,
}

impl Stays {
    /// The sentence the person reads.
    fn words(&self) -> Words {
        match self {
            // the sentence of a login speaks of a key, and there is none
            Stays::NotConfirmed(Refusal::Closed) => Words::new("azworkspace-forget-not-confirmed"),
            Stays::NoLogin(refusal) | Stays::NotConfirmed(refusal) => refusal.words(),
            Stays::HasLogin(LoginLeft::None | LoginLeft::Key | LoginLeft::Code) => Words::new("azworkspace-forget-has-login"),
            Stays::HasLogin(LoginLeft::NotKnown) => Words::new("azworkspace-login-not-read"),
            Stays::KeyKept(KeyringError::Closed) => Refusal::Closed.words(),
            Stays::KeyKept(KeyringError::WrongPassword) => Refusal::WrongPassword.words(),
            Stays::KeyKept(KeyringError::LockedOut) => Refusal::LockedOut.words(),
            Stays::KeyKept(KeyringError::Denied | KeyringError::NotAsked | KeyringError::Deferred | KeyringError::Unavailable | KeyringError::Failed(_))
            | Stays::KeyThere
            | Stays::NotItsTurn(LockFailure::Unsupported | LockFailure::Failed)
            | Stays::NotListed => Words::new("azworkspace-forget-failed"),
            Stays::NotItsTurn(LockFailure::Busy) => Words::new("azworkspace-other-window"),
            Stays::KeyNotKnown(_) => Words::new("azworkspace-forget-key-unknown"),
            Stays::NotMarked(words) => words.clone(),
        }
    }

    /// The reason as the log and "Details" name it.
    pub(crate) fn code(&self) -> String {
        match self {
            Stays::NoLogin(refusal) => refusal.code(),
            Stays::NotConfirmed(refusal) => format!("the key is gone, and the person was not confirmed: {}", refusal.code()),
            Stays::NotMarked(words) => words.key.clone(),
            Stays::HasLogin(_) | Stays::KeyKept(_) | Stays::KeyThere | Stays::KeyNotKnown(_) | Stays::NotItsTurn(_) | Stays::NotListed => format!("{self:?}"),
        }
    }
}

/// What is left of an account that is not listed any more. The next start and the next press go on with it.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Left {
    Nothing,
    /// Nothing of the account. The key in the entry it had is another account's, and stays.
    ForeignKey,
    /// A file could not be removed: which one.
    File(Words),
    /// Everything is gone but its line in the list.
    Line(Words),
    /// The keyring refused to remove the key: what it said. Whether the key is there is not known, or it is.
    Key(KeyringError),
    /// The keyring says that it removed the key, and it is there.
    KeyThere,
    /// The key could not be removed, nor the mark that the account goes: it goes at the next press.
    Everything(Words),
}

impl Left {
    /// The sentence the person reads.
    fn words(self) -> Words {
        match self {
            Left::Nothing | Left::ForeignKey => Words::new("azworkspace-forget-done"),
            Left::File(words) | Left::Line(words) => words,
            Left::Everything(_) => Words::new("azworkspace-forget-mark-left"),
            Left::Key(_) | Left::KeyThere => Words::new("azworkspace-forget-key-left"),
        }
    }

    /// The line of the log.
    pub(crate) fn code(&self) -> String {
        match self {
            Left::Nothing => String::from("done"),
            Left::ForeignKey => String::from("done; the key in its entry is another account's and stays"),
            Left::File(words) => format!("a file is left: {}", words.key),
            Left::Line(words) => format!("its line in the list is left: {}", words.key),
            Left::Key(error) => format!("the files are gone, the key may be there: {error:?}"),
            Left::KeyThere => String::from("the files are gone, the key is there"),
            Left::Everything(words) => format!("the key is there, and so is the mark that it goes: {}", words.key),
        }
    }
}

/// What lies in the entry of the key of an account.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
enum Holds {
    Nothing,
    /// The key of the account.
    His,
    /// The key of another account.
    Another,
    /// Something that is no key.
    Damaged,
    /// The keyring did not say.
    NotKnown(KeyringError),
}

/// What `keyring` has in the entry of the account `id`.
fn holds(keyring: &dyn KeyringStore, id: &str) -> Holds {
    match keyring.get(ACCOUNT_KEY_NAME).map(|key| key.map(Zeroizing::new)) {
        Ok(None) => Holds::Nothing,
        Ok(Some(key)) => match keys_of_text(&Secret::new(&key)) {
            Ok(keys) if keys.verify_keys().bundle_id().to_hex() == id => Holds::His,
            Ok(_) => Holds::Another,
            Err(_) => Holds::Damaged,
        },
        Err(error) => Holds::NotKnown(error),
    }
}

/// With what somebody could still log in to an account whose key does not lie in its entry.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoginLeft {
    /// With nothing: neither a key nor a recovery code is on this computer.
    None,
    /// Something lies in an entry of the account.
    Key,
    /// A recovery code opens the file that lies here.
    Code,
    /// The keyring does not say what it has, or the file for the recovery code cannot be read.
    NotKnown,
}

/// Looks for a key and for the file of a recovery code. The keyring asks the person nothing. Blocking.
fn login_left(job: &Job) -> LoginLeft {
    // The entry of its own too: a list of the accounts that was lost and made anew does not know that the key was put there.
    let own = account::own_entry(job.account.key_id());
    for entry in [ACCOUNT_KEY_NAME, own.as_str()] {
        match job.quiet.get(entry).map(|key| key.map(Zeroizing::new)) {
            Ok(None) => {}
            Ok(Some(_)) => return LoginLeft::Key,
            Err(_) => return LoginLeft::NotKnown,
        }
    }
    match crate::ws_recovery::code_file(&job.dir, &job.account) {
        CodeFile::None => LoginLeft::None,
        CodeFile::IsHere(_) => LoginLeft::Code,
        CodeFile::NotKnown => LoginLeft::NotKnown,
    }
}

/// What became of the key of an account that goes.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
enum Key {
    /// It is not in the keyring any more, or it was not there.
    Gone,
    /// What lies in the entry is not the key of this account: it stays, whatever it is.
    Foreign,
    /// The keyring says that it removed it, and it is there.
    There,
    /// The keyring did not remove it, and it is there.
    Kept(KeyringError),
    /// The keyring refused, and does not say whether it is there.
    NotKnown(KeyringError),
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

/// Tells the keyring what the key of the account `id` is called, and what the system's own sheet says (only a Mac shows words of ours), in the
/// language `system` of the system.
pub(crate) fn introduce(keyring: &dyn KeyringStore, accounts: &AccountsHere, id: &str, system: &str) {
    let name = accounts.get(id).and_then(|known| known.name.clone()).unwrap_or_default();
    let reason = if cfg!(target_os = "macos") {
        let _system = azul_appkit::l10n::for_system_dialog(system);
        say(&reason_to_log_in(accounts, Some(id)))
    } else {
        String::new()
    };
    keyring.called(ACCOUNT_KEY_NAME, &name, &reason);
}

/// Whether this program is one whose keys the person confirms with Touch ID or the password of the Mac (it is signed for that).
fn can_be_confirmed() -> bool {
    use azul::misc::{Keyring, KeyringProtection, KeyringSupport};
    cfg!(target_os = "macos") && Keyring::support(KeyringProtection::UserPresence) == KeyringSupport::Hardware
}

/// What the system is about to ask, in one line.
pub(crate) fn question(how: How) -> Words {
    let is_mac = cfg!(target_os = "macos");
    Words::new(match how {
        How::InDialog if is_mac => "azworkspace-login-asks-confirm",
        How::OnRead if is_mac && can_be_confirmed() => "azworkspace-login-asks-confirm",
        How::OnRead if is_mac => "azworkspace-login-asks-mac",
        How::InDialog => "azworkspace-login-asks-person",
        How::OnRead => "azworkspace-login-asks",
    })
}

/// What the dialog of the system says the question is for: "log in as Anna". `id`: the account that is chosen; there is none when only a key is
/// here.
pub(crate) fn reason_to_log_in(accounts: &AccountsHere, id: Option<&str>) -> Words {
    let Some(id) = id else { return Words::new("azworkspace-login-reason") };
    match accounts.get(id).and_then(|known| known.name.clone()).filter(|name| !name.is_empty()) {
        Some(name) => Words::new("azworkspace-login-reason-as").arg("name", name),
        None => Words::new("azworkspace-login-reason-with").arg("id", letters(id)),
    }
}

/// What it says when the account `id` is to go from this computer.
fn reason_to_remove(accounts: &AccountsHere, id: &str) -> Words {
    match accounts.get(id).and_then(|known| known.name.clone()).filter(|name| !name.is_empty()) {
        Some(name) => Words::new("azworkspace-forget-reason").arg("name", name),
        None => Words::new("azworkspace-forget-reason-with").arg("id", letters(id)),
    }
}

/// The system has not answered: its question may still be open somewhere.
pub(crate) const fn late_words() -> &'static str {
    if cfg!(target_os = "macos") { "azworkspace-login-late-mac" } else { "azworkspace-login-late" }
}

/// The account `signed` proved its key: this computer knows it from now on, and the label of the key says its name. `whose`: what this sign-in says of
/// the keys that an earlier version kept without an account. Blocking.
pub(crate) fn signed_in(job: &LoginJob, signed: &Account, whose: OldKeys, limits: &Limits) -> AccountsHere {
    let before = AccountsHere::load(&job.home);
    let name = before.get(&signed.key_id).and_then(|known| known.name.clone());
    let is_named = before.get(&signed.key_id).is_none_or(|known| known.labelled == name);
    let mut is_labelled = false;
    let keyring = crate::ws_login::keyring_of(job);
    // Where the system can, it hands out the key only to the person from now on. A key that is bound is gone with the password of the computer:
    // the page of the settings asks for a recovery code until there is one.
    let is_bound = keyring.could_be_bound(ACCOUNT_KEY_NAME);
    // a new one that nobody waits for is in the keyring all the same
    if (signed.made || !job.stop.is_set()) && (!is_named || is_bound) {
        keyring.called(ACCOUNT_KEY_NAME, name.as_deref().unwrap_or_default(), "");
        // read a moment ago: the system is not asked again
        if let Ok(Some(key)) = keyring.get(ACCOUNT_KEY_NAME).map(|key| key.map(Zeroizing::new)) {
            is_labelled = keyring.remake(ACCOUNT_KEY_NAME, &key, Remake { is_bound, is_just_read: true }).is_ok();
        }
    }
    // The list as it is now, and written at once: another window may have marked an account in between, or taken a mark back.
    let mut here = AccountsHere::load(&job.home);
    here.know(&signed.file, &job.entry, signed.made, job.dir != job.home);
    match whose {
        OldKeys::OfTheOnlyAccount => {}
        OldKeys::NeedAnAnswer => here.asks_whose_the_old_keys_are(),
    }
    if !job.stop.is_set() {
        here.used(&signed.key_id, job.now);
    }
    if is_labelled {
        here.labelled(&signed.key_id, name);
    }
    // a list that is not written only means that the next start knows less of the account
    let _unwritten = here.save(&job.home, limits);
    note_somebody(job, keyring.as_ref(), &signed.key_id);
    here
}

/// The keyring says from now on that somebody signed in on this computer ([`SOMEBODY`]). The note is written once, and the person is asked nothing
/// for it: when the keyring would have to ask, the note waits for the next sign-in, and the log has the reason.
fn note_somebody(job: &LoginJob, keyring: &dyn KeyringStore, id: &str) {
    let noted = match job.quiet.get(SOMEBODY) {
        Ok(Some(_)) => return,
        Ok(None) => keyring.set(SOMEBODY, "yes"),
        Err(error) => Err(error),
    };
    if let Err(error) = noted {
        log::note(&job.home, "sign in", id, &format!("the keyring did not note that somebody is here: {error}"));
    }
}

// ---- the work ----

#[derive(Clone)]
enum What {
    /// The label of the key follows the name.
    Relabel,
    /// The key is the account's: read from the system, not from what this program remembers.
    Prove,
    ProveByCode(Zeroizing<String>),
    /// There is no login any more: this computer asks who sits at it.
    Confirm,
    /// The person showed that the account is his, and said yes.
    Remove(By),
    /// The computer confirmed the person, there is no login any more, and the person said yes to what is lost.
    RemoveWithoutKey,
}

/// How the person showed that the account is his.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    /// The key in its entry is the one of the account.
    Key,
    /// The recovery code. What lies in the entry was not looked at.
    Code,
}

/// Work on one account of this computer.
#[derive(Clone)]
pub(crate) struct Job {
    what: What,
    /// "The key of the account" is this account's in both. `quiet` asks the person nothing.
    keyring: Arc<dyn KeyringStore>,
    quiet: Arc<dyn KeyringStore>,
    /// How the person is asked before the account counts as his.
    question: Question,
    pause: Duration,
    account: AccountFile,
    /// The entry of its key, as the window knows it.
    entry: String,
    home: PathBuf,
    dir: PathBuf,
    stop: Stop,
}

impl Job {
    /// Set when nobody waits for it any more.
    pub(crate) const fn stop(&self) -> &Stop {
        &self.stop
    }
}

/// Why the label of the key does not have the new name yet.
#[must_use]
#[derive(Clone, Debug)]
enum LabelWaits {
    /// The keyring does not have the key.
    NoKey,
    /// The keyring does not hand it out without a question, or does not write it.
    Keyring(KeyringError),
    /// Another window removes an account this moment, or brings one back.
    NotItsTurn(LockFailure),
    /// The account is not listed any more, or its key has another entry by now.
    NotListed,
}

impl LabelWaits {
    /// The reason as the log names it.
    fn code(&self) -> String {
        match self {
            LabelWaits::NoKey => String::from("the keyring does not have the key"),
            LabelWaits::Keyring(error) => format!("{error:?}"),
            LabelWaits::NotItsTurn(why) => format!("not its turn: {why:?}"),
            LabelWaits::NotListed => String::from("the account is not listed"),
        }
    }
}

/// What the work came to.
#[must_use]
#[derive(Clone, Debug)]
enum Came {
    Relabelled,
    /// The label follows the name at the next login.
    LabelWaits(LabelWaits),
    /// The person has to be asked, and this is by whom: the window says first what comes.
    HasToAsk(Guard),
    /// The person showed that the account is his.
    IsHis(WayBack),
    /// Nobody can log in to the account here any more ([`LoginLeft::None`]): the computer has to ask who sits at it.
    HasNoLogin,
    /// It asked, and the person said yes.
    IsConfirmed,
    Gone(Left),
    Refused(Stays),
    /// The person did not want it any more, and nothing went.
    Stopped,
}

impl Came {
    /// The line of the log.
    fn code(&self) -> String {
        match self {
            Came::Relabelled => String::from("done"),
            Came::LabelWaits(why) => format!("the label of the key waits for the next login: {}", why.code()),
            Came::HasToAsk(guard) => guard.code(),
            Came::Gone(left) => left.code(),
            Came::IsHis(way_back) => format!("the account is the person's; the recovery code: {way_back:?}"),
            Came::HasNoLogin => String::from("the key is gone, and no recovery code is here: AzWorkspace asks who is at the computer"),
            Came::IsConfirmed => String::from("the key is gone, no recovery code is here, and the computer confirmed the person"),
            Came::Refused(stays) => stays.code(),
            Came::Stopped => String::from("given up"),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Answer {
    id: String,
    accounts: AccountsHere,
    came: Came,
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
    let (what, came) = match &job.what {
        What::Relabel => ("name", relabel(job, limits)),
        What::Prove => ("remove", prove(job)),
        What::ProveByCode(code) => ("remove", prove_by_code(job, code)),
        What::Confirm => ("remove", confirm(job)),
        What::Remove(by) => ("remove", remove(job, |known| whose(job, known, *by), limits)),
        What::RemoveWithoutKey => ("remove", remove(job, |_| nobodys(job), limits)),
    };
    log::note(&job.home, what, &id, &came.code());
    Answer { id, accounts: AccountsHere::load(&job.home), came, stop: job.stop.clone() }
}

/// The key is stored once more, so that its entry has the name of the account. Nothing asks the person: nobody said that a question comes.
fn relabel(job: &Job, limits: &Limits) -> Came {
    let id = job.account.key_id();
    let key = match job.quiet.get(ACCOUNT_KEY_NAME) {
        Ok(Some(key)) => Zeroizing::new(key),
        Ok(None) => return Came::LabelWaits(LabelWaits::NoKey),
        Err(error) => return Came::LabelWaits(LabelWaits::Keyring(error)),
    };
    // a key that is stored once more must not come back after another window removed it
    let _turn = match account_remove::turn(&job.home, Duration::ZERO) {
        Ok(turn) => turn,
        Err(error) => return Came::LabelWaits(LabelWaits::NotItsTurn(error.kind())),
    };
    let Some(known) = AccountsHere::load(&job.home).get(id).filter(|known| known.entry == job.entry).cloned() else {
        return Came::LabelWaits(LabelWaits::NotListed);
    };
    if let Err(error) = job.keyring.remake(ACCOUNT_KEY_NAME, &key, Remake::default()) {
        return Came::LabelWaits(LabelWaits::Keyring(error));
    }
    // the list as it is now: another window may have written it while the system stored the key
    let mut accounts = AccountsHere::load(&job.home);
    accounts.labelled(id, known.name);
    // not noted: the next login writes the label once more
    let _unwritten = accounts.save(&job.home, limits);
    Came::Relabelled
}

/// Whether the account is this person's: he answers the question of the computer, and its key is the account's.
fn prove(job: &Job) -> Came {
    std::thread::sleep(job.pause);
    if job.stop.is_set() {
        return Came::Stopped;
    }
    let refused = |refusal| Came::Refused(Stays::NoLogin(refusal));
    match job.question.wait() {
        Said::Yes => {}
        Said::No(refusal) => return refused(refusal),
    }
    if job.stop.is_set() {
        return Came::Stopped;
    }
    let is_asked = match &job.question {
        Question::NotYet => false,
        Question::OnRead | Question::InDialog(_) | Question::NotNeeded => true,
    };
    match holds(if is_asked { job.keyring.as_ref() } else { job.quiet.as_ref() }, job.account.key_id()) {
        // it came in silence: that is nobody's proof
        Holds::His if !is_asked => Came::HasToAsk(Guard::Nobody),
        Holds::His => is_his(job),
        // he showed the key at the first try, and it went with that
        Holds::Nothing if AccountsHere::load(&job.home).get(job.account.key_id()).is_some_and(|known| known.removal == Mark::KeyMayBeGone) => is_his(job),
        Holds::Nothing => match login_left(job) {
            LoginLeft::None => Came::HasNoLogin,
            // the code is the login; and as long as nobody knows, nobody is asked for more than that
            LoginLeft::Key | LoginLeft::Code | LoginLeft::NotKnown => refused(Refusal::KeyGone),
        },
        Holds::Another => refused(Refusal::OtherKey),
        Holds::Damaged => refused(Refusal::KeyDamaged),
        Holds::NotKnown(error) if !is_asked => Came::HasToAsk(Guard::of(error)),
        Holds::NotKnown(error) => refused(Refusal::of(error, Doing::LogIn)),
    }
}

/// The code says whose account it is, and not who sits at the computer: whoever found it on a note is asked too, as at a login with it. On a
/// computer that cannot ask, the code is the login.
fn prove_by_code(job: &Job, code: &str) -> Came {
    if let Err(words) = crate::ws_recovery::proves(&job.dir, &job.account, code) {
        return Came::Refused(Stays::NoLogin(Refusal::Code(words)));
    }
    if !job.question.is_said() && !matches!(job.question, Question::NotNeeded) {
        return Came::HasToAsk(Guard::Nobody);
    }
    std::thread::sleep(job.pause);
    if job.stop.is_set() {
        return Came::Stopped;
    }
    let said = job.question.wait();
    if job.stop.is_set() {
        return Came::Stopped;
    }
    match said {
        Said::Yes | Said::No(Refusal::NotAsked | Refusal::NobodyAsks | Refusal::NotChecked) => is_his(job),
        Said::No(refusal) => Came::Refused(Stays::NoLogin(refusal)),
    }
}

/// Nobody can log in to the account here any more: the computer asks who sits at it. Only a yes that this program got for its own question counts:
/// without a dialog, without a finger or a password, and after "Cancel" the account stays.
fn confirm(job: &Job) -> Came {
    if job.stop.is_set() {
        return Came::Stopped;
    }
    let not_confirmed = |refusal| Came::Refused(Stays::NotConfirmed(refusal));
    match (job.question.wait(), job.question.person()) {
        (Said::Yes, Person::Showed) => {}
        // nobody was asked
        (Said::Yes, Person::NotSeen) => return not_confirmed(Refusal::NotAsked),
        (Said::No(refusal), Person::Showed | Person::NotSeen) => return not_confirmed(refusal),
    }
    if job.stop.is_set() {
        return Came::Stopped;
    }
    match login_left(job) {
        LoginLeft::None => Came::IsConfirmed,
        left @ (LoginLeft::Key | LoginLeft::Code | LoginLeft::NotKnown) => Came::Refused(Stays::HasLogin(left)),
    }
}

fn is_his(job: &Job) -> Came {
    Came::IsHis(crate::ws_recovery::way_back(&job.dir, &job.account, job.quiet.as_ref()))
}

/// Removes the key of the account from the keyring. `quiet` looks what is there after it, and asks nobody: an error can come from what is
/// noted beside the key, when the key itself is gone.
fn remove_key(keyring: &dyn KeyringStore, quiet: &dyn KeyringStore) -> Key {
    let removed = keyring.delete(ACCOUNT_KEY_NAME);
    let there = quiet.get(ACCOUNT_KEY_NAME).map(|key| key.map(Zeroizing::new));
    match (removed, there) {
        // the second: it says that it removed the key, and nothing speaks against it
        (_, Ok(None)) | (Ok(()), Err(KeyringError::Denied | KeyringError::Deferred | KeyringError::Closed | KeyringError::WrongPassword | KeyringError::LockedOut | KeyringError::Unavailable | KeyringError::Failed(_))) => Key::Gone,
        // the system would have to ask before it hands it out: it is there
        (Ok(()), Ok(Some(_)) | Err(KeyringError::NotAsked)) => Key::There,
        (Err(error), Ok(Some(_)) | Err(KeyringError::NotAsked)) => Key::Kept(error),
        (Err(error), Err(_)) => Key::NotKnown(error),
    }
}

/// How long the turn of another window is waited for ([`account_remove::turn`]).
pub(crate) const TURN: Duration = Duration::from_secs(5);

/// Whether the key in the entry of the account goes with it.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Whose {
    /// It is the account's.
    His,
    /// It is another one's, or nobody knows what it is.
    Foreign,
    /// There is none. The keyring is not told to remove a key.
    Nobodys,
}

/// The account goes on the word of the computer about the person, and of nobody else: this moment there must still be no login. A key that
/// another window brought back since the question keeps the account.
fn nobodys(job: &Job) -> Result<Whose, Came> {
    match login_left(job) {
        LoginLeft::None => Ok(Whose::Nobodys),
        left @ (LoginLeft::Key | LoginLeft::Code | LoginLeft::NotKnown) => Err(Came::Refused(Stays::HasLogin(left))),
    }
}

/// Whose key lies in the entry of `known`. Who showed the key showed that it is his. With the recovery code it is looked at first: the entry
/// may hold the key of another account by now. An error: nobody knows before the system asked, or the person did not let it be seen.
fn whose(job: &Job, known: &Known, by: By) -> Result<Whose, Came> {
    let id = known.id();
    // the name of an entry of its own is made of the id of its key
    let is_own = known.entry == account::own_entry(id);
    let of = |found| match found {
        Holds::Nothing | Holds::His => Ok(Whose::His),
        Holds::Damaged if is_own => Ok(Whose::His),
        Holds::Another | Holds::Damaged => Ok(Whose::Foreign),
        Holds::NotKnown(error) => Err(error),
    };
    let asked = |_error: KeyringError| match by {
        By::Key => Ok(Whose::His),
        By::Code if is_own => Ok(Whose::His),
        // the code was the proof: only the system may have to ask, before it shows what lies there
        By::Code if !job.question.is_said() => Err(Came::HasToAsk(Guard::System)),
        By::Code => of(holds(job.keyring.as_ref(), id)).map_err(|error| Came::Refused(Stays::NoLogin(Refusal::of(error, Doing::LogIn)))),
    };
    of(holds(job.quiet.as_ref(), id)).or_else(asked)
}

/// The account goes: first the mark that it does, then its key, then its files, then its line in the list. A key that cannot be removed leaves
/// everything as it is. When the program is ended in the middle, the next start goes on ([`account_remove::go_on`]). `whose` is asked when no
/// other window can change the accounts any more.
fn remove(job: &Job, whose: impl Fn(&Known) -> Result<Whose, Came>, limits: &Limits) -> Came {
    std::thread::sleep(job.pause);
    let id = job.account.key_id();
    let _turn = match account_remove::turn(&job.home, TURN) {
        Ok(turn) => turn,
        Err(error) => return Came::Refused(Stays::NotItsTurn(error.kind())),
    };
    // another window may have put its key aside since: the entry this one knows is another account's then
    let Some(known) = AccountsHere::load(&job.home).get(id).filter(|known| known.entry == job.entry).cloned() else { return Came::Refused(Stays::NotListed) };
    if job.stop.is_set() {
        return Came::Stopped;
    }
    let whose = match whose(&known) {
        Ok(whose) => whose,
        Err(came) => return came,
    };
    let way_back = crate::ws_recovery::way_back(&job.dir, &job.account, job.quiet.as_ref());
    // the last moment of "Cancel": the system may have asked in between
    if job.stop.is_set() {
        return Came::Stopped;
    }
    let mut accounts = AccountsHere::load(&job.home);
    accounts.removes(id);
    match whose {
        Whose::His | Whose::Nobodys => {}
        // the entry is another account's: whoever goes on with this removal later does not look there again
        Whose::Foreign => accounts.put_aside(id, &account::own_entry(id)),
    }
    if let Err(words) = accounts.save(&job.home, limits) {
        return Came::Refused(Stays::NotMarked(words));
    }
    let key = match whose {
        Whose::His => remove_key(job.keyring.as_ref(), job.quiet.as_ref()),
        Whose::Foreign => Key::Foreign,
        Whose::Nobodys => Key::Gone,
    };
    let stays = match key {
        Key::Gone | Key::Foreign => None,
        // the files stay as long as nobody knows that the key went
        Key::NotKnown(ref error) => Some(Stays::KeyNotKnown(error.clone())),
        Key::There => Some(Stays::KeyThere),
        Key::Kept(ref error) => Some(Stays::KeyKept(error.clone())),
    };
    if let Some(stays) = stays {
        // the list as it is now: another window may have written it while the system asked
        let mut accounts = AccountsHere::load(&job.home);
        match stays {
            Stays::KeyNotKnown(_) => accounts.key_may_be_gone(id),
            Stays::KeyKept(_) | Stays::KeyThere | Stays::NoLogin(_) | Stays::NotConfirmed(_) | Stays::HasLogin(_) | Stays::NotItsTurn(_) | Stays::NotMarked(_) | Stays::NotListed => accounts.keeps(id),
        }
        return match accounts.save(&job.home, limits) {
            Ok(()) => Came::Refused(stays),
            Err(words) => Came::Gone(Left::Everything(words)),
        };
    }
    match (way_back, whose) {
        // the file of the code stays here, and this says which code is its
        (WayBack::Works | WayBack::NotKnown, Whose::His | Whose::Foreign | Whose::Nobodys) => {}
        // the note of another account's code lies beside its key
        (WayBack::None, Whose::Foreign) => {}
        (WayBack::None, Whose::His | Whose::Nobodys) => {
            let _only_a_date = job.keyring.delete(NEWEST);
        }
    }
    Came::Gone(rest(&job.home, &known, key, limits))
}

/// The files of an account that is marked, then its line in the list: the line stays as long as anything is left.
fn rest(home: &Path, known: &Known, key: Key, limits: &Limits) -> Left {
    if let Err(words) = account_remove::remove_files(home, known) {
        return Left::File(words);
    }
    let done = match key {
        Key::There => return Left::KeyThere,
        Key::Kept(error) | Key::NotKnown(error) => return Left::Key(error),
        Key::Gone => Left::Nothing,
        Key::Foreign => Left::ForeignKey,
    };
    match account_remove::is_gone(home, known.id(), limits) {
        Ok(_) => done,
        Err(words) => Left::Line(words),
    }
}

/// Goes on with the removal of `known`, which is marked: it was cut off. `quiet`, its keyring, asks nobody. The mark does not say whose key lies
/// in the entry that every first account has: one that cannot be seen there stays, and so does the line of the account. The caller has the
/// turn ([`account_remove::turn`]).
pub(crate) fn goes_on(home: &Path, known: &Known, quiet: &dyn KeyringStore, limits: &Limits) -> Left {
    // the name of an entry of its own is made of the id of its key
    let is_own = known.entry == account::own_entry(known.id());
    let key = match holds(quiet, known.id()) {
        Holds::Nothing => Key::Gone,
        Holds::His => remove_key(quiet, quiet),
        Holds::Damaged | Holds::NotKnown(_) if is_own => remove_key(quiet, quiet),
        Holds::Another | Holds::Damaged => Key::Foreign,
        Holds::NotKnown(error) => Key::NotKnown(error),
    };
    rest(home, known, key, limits)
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
    if ws.login.accounts.get(id).is_none() {
        return;
    }
    ws.accounts_ui = AccountsUi { removal: Some(Removal { id: id.to_string(), stage: Stage::Runs(During::Proving), wait: Wait::default(), is_by_code: false }), ..AccountsUi::default() };
    ws.drafts.recovery_code.clear();
    if ws.login.signed_in() {
        ws.sheet = Sheet::ForgetAccount;
    } else {
        ws.login.step = Step::Idle;
    }
    send(ws, What::Prove, During::Proving, out);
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
        LoginAct::ForgetWithCode if stage.during() != Some(During::Going) => {
            stop(ws);
            to(ws, Stage::Code);
            ws.drafts.recovery_code.clear();
        }
        LoginAct::Recover if stage.during().is_none() => by_code(ws, out),
        LoginAct::Again if stage.during() == Some(During::Going) => {}
        LoginAct::Again => {
            stop(ws);
            if is_by_code { by_code(ws, out) } else { send(ws, What::Prove, During::Proving, out) }
        }
        LoginAct::ForgetNow => {
            let what = match stage {
                Stage::Sure(_) => What::Remove(if is_by_code { By::Code } else { By::Key }),
                Stage::SureWithoutKey => What::RemoveWithoutKey,
                Stage::Runs(_) | Stage::NoAnswer(_) | Stage::Code | Stage::Refused(_) => return,
            };
            if ws.login.signed_in_id() == Some(id.as_str()) {
                sign_out_first(ws);
            }
            send(ws, what, During::Going, out);
        }
        LoginAct::ForgetCodeFirst if matches!(stage, Stage::Sure(_)) => code_first(ws, &id, out),
        _ => {}
    }
}

/// The account that goes is the one of the window: its workspace is closed first, so that nothing writes into its folder any more. The page
/// that signs in shows the rest.
fn sign_out_first(ws: &mut Ws) {
    let ui = std::mem::take(&mut ws.accounts_ui);
    ws.sheet = Sheet::None;
    ws.lock();
    ws.login.step = Step::Idle;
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
    send(ws, What::ProveByCode(code), During::Proving, out);
}

/// The job for the account that is being removed.
fn job(ws: &Ws, what: What, question: Question, stop: Stop) -> Option<Job> {
    let known = ws.login.accounts.get(&ws.accounts_ui.removal.as_ref()?.id)?;
    // the keyring is there for the removal alone: the window gets nothing of it, also after the person showed that the account is theirs
    ws.services.gate.open_for_proof("remove an account");
    match what {
        // what this program remembers of the key is no proof, and does not say whether it is there: the system is asked again
        What::Prove | What::Confirm | What::RemoveWithoutKey => ws.services.gate.forget(&known.entry),
        What::Relabel | What::ProveByCode(_) | What::Remove(_) => {}
    }
    let dir = known.dir_in(&ws.home);
    let services = ws.services.for_proof(&dir, &Owner { entry: known.entry.clone(), id: Some(known.id().to_string()) });
    introduce(services.keyring.as_ref(), &ws.login.accounts, known.id(), &ws.system_language);
    let question = if ws.services.is_real() { question } else { Question::NotNeeded };
    Some(Job { what, pause: crate::ws_host_login::pause_before(&question), question, account: known.account.clone(), entry: known.entry.clone(), home: ws.home.clone(), dir, stop, keyring: services.keyring, quiet: services.timer_keyring })
}

fn send(ws: &mut Ws, what: What, during: During, out: &mut Vec<Effect>) {
    to(ws, Stage::Runs(during));
    let Some(stop) = ws.accounts_ui.removal.as_mut().map(|removal| removal.wait.begin()) else { return };
    if let Some(job) = job(ws, what, Question::NotYet, stop) {
        work(ws, sentence(during), WsJob::Account(Box::new(job)), out);
    } else {
        to(ws, Stage::Code);
        closed(ws);
    }
}

/// What the page says while the work runs; the question of the system has a sentence of its own ([`question`]).
const fn sentence(during: During) -> &'static str {
    match during {
        During::Proving | During::Asking => "azworkspace-forget-checking",
        During::Going => "azworkspace-busy-forget",
    }
}

/// Nobody waits any more for the step that runs.
fn stop(ws: &mut Ws) {
    let Some(removal) = &mut ws.accounts_ui.removal else { return };
    removal.wait.end();
    if removal.stage.during().is_some() {
        leave_work(ws);
    }
    ws.close_password();
}

/// The page or the sheet of the removal closes: nothing goes any more that did not go yet, and what was read for it is forgotten.
pub(crate) fn closed(ws: &mut Ws) {
    let id = ws.accounts_ui.removal.as_ref().map(|removal| removal.id.clone());
    leave(ws);
    let Some(id) = id else { return };
    if ws.login.shown() {
        ws.close_keyring();
    } else if ws.login.signed_in_id() != Some(id.as_str()) {
        let entry = ws.login.accounts.entry_of(&id).to_string();
        ws.services.gate.forget(&entry);
    }
}

/// The same, and the keyring stays as it is: the login of the account goes on with the key that was read.
fn leave(ws: &mut Ws) {
    if ws.accounts_ui.removal.is_some() {
        stop(ws);
        ws.drafts.recovery_code.clear();
    }
    ws.accounts_ui = AccountsUi::default();
}

/// The computer slept behind the page that signs in: whoever sits here now did not show that an account to remove is his, and did not type the
/// recovery code that is on the page. The code goes, and with it the work that would need it once more.
pub(crate) fn slept(ws: &mut Ws) -> Locked {
    let is_code_there = !ws.drafts.recovery_code.is_empty();
    // the field stays: who types into it now has to know the password
    let was_typed = !ws.drafts.local_password.is_empty();
    ws.drafts.local_password = Default::default();
    let is_his_way_back = ws.login.is_busy() && ws.login.is_by_code;
    if is_his_way_back {
        crate::ws_host_login::cancel(ws);
    }
    ws.drafts.recovery_code.clear();
    let goes = ws.accounts_ui.removal.as_ref().is_some_and(|removal| match removal.stage {
        Stage::Sure(_) | Stage::SureWithoutKey => true,
        // the next step of the proof, or "Again", would read the code from the page
        Stage::Runs(During::Proving | During::Asking) | Stage::NoAnswer(During::Proving | During::Asking) | Stage::Refused(_) => removal.is_by_code,
        Stage::Runs(During::Going) | Stage::NoAnswer(During::Going) | Stage::Code => false,
    });
    if goes {
        closed(ws);
    }
    if goes || is_his_way_back || is_code_there || was_typed { Locked::Now } else { Locked::AsBefore }
}

/// A step of the timer: whether the sentence about an answer that does not come is due.
pub(crate) fn tick(ws: &mut Ws, now: Instant) -> bool {
    let types = ws.password_field().is_some();
    let Some(removal) = &mut ws.accounts_ui.removal else { return false };
    if types {
        removal.wait.goes_on(now);
    }
    let is_late = removal.wait.turns_late(now);
    if let Some(during) = removal.stage.during().filter(|_| is_late) {
        removal.stage = Stage::NoAnswer(during);
    }
    is_late
}

/// The recovery code before the removal: the account signs in, and the sheet with a new code opens.
fn code_first(ws: &mut Ws, id: &str, out: &mut Vec<Effect>) {
    let is_signed_in = ws.login.signed_in_id() == Some(id);
    leave(ws);
    if ws.sheet == Sheet::ForgetAccount {
        ws.sheet = Sheet::None;
    }
    if is_signed_in {
        out.extend(crate::ws_actions::reduce(ws, Act::Recovery(RecoveryAct::Open)));
        return;
    }
    let goes = ws.login.file.as_ref().is_none_or(|file| file.key_id() != id);
    if let Some(words) = crate::ws_host_login::stays_for(ws).filter(|_| goes) {
        ws.notice = Some(words);
        return;
    }
    if ws.login.signed_in() {
        // the one that is signed in makes way
        crate::ws_host_login::reduce(ws, LoginAct::SignOut, out);
    }
    if goes {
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
    introduce(ws.services.keyring.as_ref(), &ws.login.accounts, id, &ws.system_language);
    // The label of the key follows at once when it was read in this run, else at the next sign-in.
    if let Some(account) = ws.login.account().map(|account| account.file.clone()) {
        let job = Job { what: What::Relabel, keyring: ws.services.keyring.clone(), quiet: ws.services.timer_keyring.clone(), question: Question::NotYet, pause: Duration::ZERO, account, entry: ws.login.entry(), home: ws.home.clone(), dir: ws.dir.clone(), stop: Stop::default() };
        crate::ws_actions::work_quietly(ws, WsJob::Account(Box::new(job)), out);
    }
}

/// Puts the answer into the window.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    // what went is gone, also when nobody waited for it any more, and when a file of it is left for the next start
    let is_stopped = answer.is_stopped();
    if ws.services.is_real() {
        if answer.accounts.get(&answer.id).is_none() {
            let left = match answer.came {
                Came::Gone(left) => left,
                // it went by another window
                Came::Relabelled | Came::LabelWaits(_) | Came::HasToAsk(_) | Came::IsHis(_) | Came::HasNoLogin | Came::IsConfirmed | Came::Refused(_) | Came::Stopped => Left::Nothing,
            };
            return gone(ws, &answer.id, left);
        }
        ws.login.accounts = answer.accounts;
    }
    if is_stopped {
        return Next::nothing();
    }
    let Some(during) = ws.accounts_ui.removal.as_ref().filter(|removal| removal.id == answer.id).and_then(|removal| removal.stage.during()) else {
        return Next::nothing();
    };
    let stage = match answer.came {
        Came::HasToAsk(guard) => {
            // the proof with the code or with the key, or the look whose key goes
            let is_by_code = ws.accounts_ui.removal.as_ref().is_some_and(|removal| removal.is_by_code);
            let what = match during {
                During::Going => What::Remove(By::Code),
                During::Proving | During::Asking if is_by_code => What::ProveByCode(Zeroizing::new(ws.drafts.recovery_code.to_string())),
                During::Proving | During::Asking => What::Prove,
            };
            match asks(ws, &answer.id, &guard, what) {
                Ok(next) => return next,
                Err(refusal) => Stage::Refused(Stays::NoLogin(refusal)),
            }
        }
        Came::HasNoLogin => match asks(ws, &answer.id, &Guard::Nobody, What::Confirm) {
            Ok(next) => return next,
            Err(refusal) => Stage::Refused(Stays::NotConfirmed(refusal)),
        },
        Came::IsHis(way_back) => Stage::Sure(way_back),
        Came::IsConfirmed => Stage::SureWithoutKey,
        Came::Refused(stays) => Stage::Refused(stays),
        Came::Relabelled | Came::LabelWaits(_) | Came::Gone(_) | Came::Stopped => return Next::nothing(),
    };
    if let Some(removal) = &mut ws.accounts_ui.removal {
        removal.wait.is_over();
        removal.stage = stage;
    }
    Next::nothing()
}

/// The person is asked now, and `what` waits for the answer. An error: there is no question, and why.
fn asks(ws: &mut Ws, id: &str, guard: &Guard, what: What) -> Result<Next, Refusal> {
    let question = SystemCheck::question(ws.services.secrets.system.as_ref(), guard)?;
    let how = question.how();
    let Some(removal) = &mut ws.accounts_ui.removal else { return Ok(Next::nothing()) };
    removal.stage = Stage::Runs(During::Asking);
    let stop = removal.wait.asks(how);
    let ask = (how == How::InDialog).then(|| reason_to_remove(&ws.login.accounts, id));
    let asked = job(ws, what, question, stop);
    Ok(Next { jobs: asked.map(|job| WsJob::Account(Box::new(job))).into_iter().collect(), ask, ..Next::nothing() })
}

/// The account `id` is gone from this computer. When it was the one of the window, the page that signs in shows the others.
fn gone(ws: &mut Ws, id: &str, left: Left) -> Next {
    let was_here = current(ws).as_deref() == Some(id);
    if ws.accounts_ui.removal.as_ref().is_some_and(|removal| removal.id == id) {
        // the answer that is here is the one of its work: there is none to leave
        to(ws, Stage::Code);
        closed(ws);
        if ws.sheet == Sheet::ForgetAccount {
            ws.sheet = Sheet::None;
        }
    }
    if was_here {
        // a login of the account that is gone has nothing to bring any more
        crate::ws_host_login::cancel(ws);
    }
    if was_here || !(ws.login.signed_in() || ws.login.is_busy()) {
        // the keyring was there for the removal only
        ws.lock();
    }
    if was_here {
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
    ws.notice = Some(left.words());
    Next::nothing()
}

// ---- the window ----

struct ChoiceRef {
    app: RefAny,
    /// The accounts in the order of the list.
    ids: Vec<String>,
}

extern "C" fn on_choice(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    let Some((mut app, id)) = data.downcast_ref::<ChoiceRef>().map(|list| (list.app.clone(), list.ids.get(index).cloned())) else {
        return Update::DoNothing;
    };
    let Some(id) = id else { return Update::DoNothing };
    crate::ws_actions::run(&mut app, &mut info, Act::Login(LoginAct::Choose(id)))
}

/// "Remove account": every account of this computer can go from the page that signs in, also the last one.
pub(crate) fn remove_button(ws: &Ws, app: &RefAny) -> Option<Dom> {
    let id = ws.login.file.as_ref()?.key_id();
    ws.login.accounts.get(id)?;
    Some(button(app, "azworkspace-forget", "workspace-login-forget", Act::Login(LoginAct::Forget(id.to_string()))))
}

/// The account that "Log in" signs in: its name, and with several a list of them, the one that was used last first.
pub(crate) fn chooser(ws: &Ws, app: &RefAny) -> Option<Dom> {
    let chosen = ws.login.file.as_ref()?.key_id().to_string();
    let accounts = &ws.login.accounts;
    let ids: Vec<String> = accounts.all().map(|known| known.id().to_string()).collect();
    if ids.len() < 2 {
        return Some(pieces::block("font-size: 18px; font-weight: bold; min-width: 0px; flex-grow: 1;", pieces::text(title(accounts, &chosen))).with_id("workspace-login-account"));
    }
    let lines: Vec<AzString> = ids.iter().map(|id| AzString::from(title(accounts, id))).collect();
    let at = ids.iter().position(|id| *id == chosen).unwrap_or(0);
    let list = DropDown::create(StringVec::from(lines))
        .with_selected(at)
        .with_accessibility_name(AzString::from(t("azworkspace-account-title")))
        .with_on_choice_change(RefAny::new(ChoiceRef { app: app.clone(), ids }), on_choice as DropDownOnChoiceChangeCallbackType)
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

/// Which step went wrong, and what the system said. `None`: nothing did, or the sentence says all there is.
fn reason(ws: &Ws) -> Option<String> {
    match ws.accounts_ui.removal.as_ref().map(|removal| &removal.stage) {
        Some(Stage::Refused(stays)) => return Some(format!("remove: {}", stays.code())),
        Some(Stage::Runs(_) | Stage::NoAnswer(_) | Stage::Code | Stage::Sure(_) | Stage::SureWithoutKey) => return None,
        None => {}
    }
    ws.login.refusal().filter(|refusal| refusal.has_details()).map(|refusal| format!("log in: {}", refusal.code()))
}

/// What went wrong, for whoever helps: the step and what the system said, the letters of the key, the file with the log.
fn details(ws: &Ws) -> String {
    let id = ws.accounts_ui.removal.as_ref().map(|removal| removal.id.clone()).or_else(|| current(ws)).unwrap_or_default();
    let mut lines: Vec<String> = reason(ws).map(|said| log::clean(&said)).into_iter().collect();
    if !id.is_empty() {
        lines.push(t_args("azworkspace-login-letters", &[("id", Arg::from(account::short_id(&id)))]));
    }
    lines.push(ws.home.join(log::FILE).display().to_string());
    lines.join("\n")
}

/// The sentence about what went wrong, with its "Details".
pub(crate) fn problem(ws: &Ws, app: &RefAny, words: &Words) -> Vec<Dom> {
    let mut rows = vec![pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), pieces::selectable(plain(&say(words)))]).with_id("workspace-login-problem")];
    if reason(ws).is_none() {
        return rows;
    }
    if ws.accounts_ui.details {
        rows.push(pieces::column("gap: 2px; min-width: 0px; user-select: text;", details(ws).lines().map(muted).collect()).with_id("workspace-login-letters"));
    }
    let mut buttons = vec![button(app, "azworkspace-login-details", "workspace-login-details", Act::Login(LoginAct::Details))];
    if ws.accounts_ui.details {
        buttons.push(button(app, "azworkspace-copy", "workspace-login-details-copy", Act::Login(LoginAct::CopyDetails)));
    }
    rows.push(controls(buttons));
    rows
}

/// What the page says while something is waited for, and whether an answer came in time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Waits {
    /// Work runs.
    Runs(Open),
    /// Nothing came: the press can be done once more.
    NoAnswer(Open),
    /// Nothing came from work that is not begun a second time.
    NoAnswerYet(Open),
}

/// While something runs or the system asks: what it is, "Cancel" at any time, and after a while that nothing came. `words`: what runs.
pub(crate) fn waiting(ws: &Ws, app: &RefAny, words: &'static str, waits: Waits) -> Vec<Dom> {
    if let Some(field) = ws.password_field() {
        return crate::ws_person_ui::rows(ws, app, field, Act::Login(LoginAct::Cancel));
    }
    let (Waits::Runs(open) | Waits::NoAnswer(open) | Waits::NoAnswerYet(open)) = waits;
    let mut rows = vec![match open {
        Open::Question(how) => plain(&say(&question(how))).with_id("workspace-login-asks"),
        Open::Work => plain(&t(words)).with_id("workspace-login-works"),
    }];
    let late = || plain(&t(late_words())).with_id("workspace-login-late");
    let mut buttons = Vec::new();
    match waits {
        Waits::Runs(_) => {}
        Waits::NoAnswer(_) => {
            rows.push(late());
            buttons.push(primary(app, "azworkspace-login-again", "workspace-login-again", Act::Login(LoginAct::Again)));
        }
        Waits::NoAnswerYet(_) => rows.push(late()),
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
    let warns = |words, id: &'static str| pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&t(words))]).with_id(id);
    // what does not go with the account
    let stays_rows = || {
        let is_last = ws.login.accounts.all().all(|known| known.id() == removal.id);
        [
            plain(&t(if is_last { "azworkspace-forget-stays-last" } else { "azworkspace-forget-stays" })).with_id("workspace-forget-stays"),
            plain(&t("azworkspace-forget-stays-here")).with_id("workspace-forget-stays-here"),
        ]
    };
    let mut rows = vec![pieces::block("font-size: 15px; font-weight: bold; min-width: 0px;", pieces::text(t_args("azworkspace-forget-line", &[("name", Arg::from(name.clone()))]))).with_id("workspace-forget-title")];
    match &removal.stage {
        Stage::Runs(during) => {
            let open = if *during == During::Asking { Open::Question(removal.wait.how) } else { Open::Work };
            rows.extend(waiting(ws, app, sentence(*during), Waits::Runs(open)));
        }
        Stage::NoAnswer(during) => rows.extend(waiting(ws, app, sentence(*during), match during {
            During::Proving => Waits::NoAnswer(Open::Work),
            During::Asking => Waits::NoAnswer(Open::Question(removal.wait.how)),
            During::Going => Waits::NoAnswerYet(Open::Work),
        })),
        Stage::Code => rows.extend([
            crate::ws_recovery::code_field(ws, app),
            controls(vec![primary(app, "azworkspace-forget-code-go", "workspace-forget-code-go", act(LoginAct::Recover)), cancel()]),
        ]),
        Stage::Refused(stays) => {
            rows.extend(problem(ws, app, &stays.words()));
            rows.push(match stays {
                Stays::NotConfirmed(_) => muted(&t("azworkspace-forget-needs-person")).with_id("workspace-forget-needs-person"),
                Stays::NoLogin(_) | Stays::HasLogin(_) | Stays::KeyKept(_) | Stays::KeyThere | Stays::KeyNotKnown(_) | Stays::NotItsTurn(_) | Stays::NotMarked(_) | Stays::NotListed => {
                    muted(&t("azworkspace-forget-needs-login")).with_id("workspace-forget-needs-login")
                }
            });
            let mut buttons = vec![primary(app, "azworkspace-login-again", "workspace-login-again", act(LoginAct::Again))];
            if has_file {
                buttons.push(button(app, "azworkspace-recovery-enter", "workspace-forget-code", act(LoginAct::ForgetWithCode)));
            }
            buttons.push(cancel());
            rows.push(controls(buttons));
        }
        Stage::SureWithoutKey => {
            rows.push(warns("azworkspace-forget-lost", "workspace-forget-lost"));
            rows.push(plain(&t_args("azworkspace-forget-lost-files", &[("name", Arg::from(name))])).with_id("workspace-forget-lost-files"));
            rows.extend(stays_rows());
            rows.push(controls(vec![danger(app, "azworkspace-forget-yes", "workspace-forget-yes", act(LoginAct::ForgetNow)), cancel()]));
        }
        Stage::Sure(way_back) => {
            rows.push(plain(&t_args("azworkspace-forget-what", &[("name", Arg::from(name))])).with_id("workspace-forget-what"));
            rows.extend(stays_rows());
            let mut buttons = vec![danger(app, "azworkspace-forget-yes", "workspace-forget-yes", act(LoginAct::ForgetNow))];
            match way_back {
                WayBack::Works => rows.push(plain(&t("azworkspace-forget-code-there")).with_id("workspace-forget-code-there")),
                WayBack::None => rows.push(warns("azworkspace-forget-no-code", "workspace-forget-no-code")),
                WayBack::NotKnown => rows.push(warns("azworkspace-forget-code-unknown", "workspace-forget-code-unknown")),
            }
            match way_back {
                WayBack::Works => {}
                WayBack::None | WayBack::NotKnown => buttons.push(button(app, "azworkspace-forget-code-first", "workspace-forget-code-first", act(LoginAct::ForgetCodeFirst))),
            }
            buttons.push(cancel());
            rows.push(controls(buttons));
        }
    }
    Some(rows)
}

/// Whether `what` is said now for the first time on this computer. A list that cannot be written says it once more at the next time.
pub(crate) fn tell_once(ws: &mut Ws, what: Told) -> bool {
    // the list as it is now: another window may have written it
    let mut accounts = AccountsHere::load(&ws.home);
    let is_first = accounts.tells(what);
    if is_first {
        let _unwritten = accounts.save(&ws.home, &ws.limits);
        ws.login.accounts = accounts;
    }
    is_first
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
    rows.push(muted(&t(crate::ws_lock::TOLD)).with_id("workspace-account-lock"));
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
