//! The window as the host of the login screen (`ws_login`, `ws_login_ui`): what it hands the screen, and what it does
//! with what the screen asks. A press opens the keyring's gate (it is the person's action) and sends the work to a
//! worker with the key store of the device; its answer comes back through [`apply`].

use std::time::{Duration, Instant};

use azul_storage::keyring::Asking;
use azworkspace_core::{
    account::{self, AccountFile},
    account_remove,
    accounts_here::{folder_of, AccountsHere, Known},
    admin_model,
    words::Words,
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Act, Effect},
    ws_host::{carry, facts, next_of, Pre},
    ws_jobs::{Next, WsJob},
    ws_login::{self, Answer, Came, Doing, Folder, Going, Job, LoginAct, Out, Step, Way},
};

/// How long the line about the question of the system is on the screen before the question comes.
pub(crate) const SAID_BEFORE: Duration = Duration::from_millis(900);

/// Whether the home folder is free for the workspace of a new account: no account has it, and what lies there names nobody.
fn is_home_free(ws: &Ws) -> bool {
    !ws.login.accounts.has_home() && admin_model::load(&ws.home, &ws.limits).is_ok_and(|loaded| !loaded.workspace.names_an_account())
}

/// The accounts whose removal was cut off before all of them was gone.
fn going(ws: &Ws) -> Vec<Going> {
    let going = |known: &Known| Going { id: known.id().to_string(), entry: known.entry.clone(), quiet: ws.services.at(&known.dir_in(&ws.home), &known.entry).timer_keyring };
    ws.login.accounts.going().map(going).collect()
}

/// The work with the key of the account of `file`: the keyring's gate opens (it is the person's action). `asks`: the system may ask the person,
/// and the screen says so already. `is_sure`: the person wants a new account although a key is here.
fn job(ws: &mut Ws, doing: Doing, file: Option<AccountFile>, asks: bool, is_sure: bool) -> Job {
    let _opened = ws.services.gate.open(match doing {
        Doing::Create => "create an account",
        Doing::LogIn => "log in",
    });
    // a sample run has one workspace and one keyring
    let is_first = doing == Doing::Create && (!ws.services.is_real() || (!is_sure && is_home_free(ws)));
    let (dir, entry) = if doing == Doing::Create { (ws.home.clone(), account::ACCOUNT_KEY_NAME.to_string()) } else { (ws.dir.clone(), ws.login.entry()) };
    let services = if doing == Doing::Create { ws.services.at(&dir, &entry) } else { ws.services.clone() };
    let any_account = doing == Doing::LogIn && file.as_ref().is_some_and(|file| !ws.workspace.names(file.key_id())) && ws.login.accounts.all().count() < 2;
    if let Some(file) = &file {
        crate::ws_accounts::introduce(services.keyring.as_ref(), &ws.login.accounts, file.key_id());
    }
    let stop = if asks { ws.login.wait.asks() } else { ws.login.wait.begin() };
    Job {
        doing,
        file,
        // a sample run asks nobody
        quiet: if services.is_real() { services.timer_keyring.clone() } else { services.keyring.clone() },
        asking: if asks || !services.is_real() { Asking::User } else { Asking::Never },
        keyring: services.keyring,
        entry,
        pause: if asks { SAID_BEFORE } else { Duration::ZERO },
        home: ws.home.clone(),
        dir,
        now: azul_appkit::update::unix_now(),
        any_account,
        is_first,
        recover: None,
        copy: None,
        going: going(ws),
        stop,
    }
}

/// Sends the work with the key to a worker.
fn start(ws: &mut Ws, doing: Doing, file: Option<AccountFile>, is_sure: bool, out: &mut Vec<Effect>) {
    let job = job(ws, doing, file, false, is_sure);
    work(ws, "azworkspace-busy-login", WsJob::Login(Box::new(job)), out);
}

/// `act` needs the key of the account, and the sign-in is only remembered: the key is proven once, then `act` is done. While the system asks for
/// the key a second press does nothing.
pub(crate) fn prove(ws: &mut Ws, act: Act, out: &mut Vec<Effect>) {
    if ws.proving.is_none() {
        ws.proving = Some(Box::new(act));
        let file = ws.login.file.clone();
        start(ws, Doing::LogIn, file, false, out);
    }
}

/// Whether a copy of a workspace may come to this computer: the home folder has none, or an empty one.
pub(crate) fn takes_copy(ws: &Ws) -> bool {
    ws.dir == ws.home && ws.workspace.has_nothing() && ws.team.file.is_none() && ws.unreadable.is_none()
}

/// Where the code may bring an account back: the home folder for a copy, else the account that is chosen, else those that were removed from
/// this computer and left their file.
fn ways(ws: &Ws) -> Vec<Way> {
    let way = |dir: std::path::PathBuf, entry: String| {
        let services = ws.services.at(&dir, &entry);
        Way { keyrings: services.keyrings(), quiet: services.quiet_keyrings(), dir, entry }
    };
    if ws.recovery.asks == crate::ws_recovery::Asks::Copy {
        return vec![way(ws.home.clone(), account::ACCOUNT_KEY_NAME.to_string())];
    }
    if ws.dir.join(azworkspace_core::recovery::FILE).is_file() {
        return vec![way(ws.dir.clone(), ws.login.entry())];
    }
    account_remove::left_behind(&ws.home, &ws.login.accounts).into_iter().map(|id| way(folder_of(&ws.home, &id), account::own_entry(&id))).collect()
}

/// "Use the recovery code": the keys come back, and the account signs in with its key. For somebody whose key is gone. Whoever has a role here
/// needs no code. What was typed stays until it worked.
fn recover(ws: &mut Ws, out: &mut Vec<Effect>) {
    if ws.login.is_busy() || (ws.login.signed_in() && !ws.is_stranger()) {
        return;
    }
    // a save of the empty workspace is being written this moment and would come after the one of the copy: the next press goes on
    if ws.recovery.asks == crate::ws_recovery::Asks::Copy && ws.saving {
        return;
    }
    if ws.login.signed_in() {
        // somebody without a role here: whatever comes of the code, the next start does not open as him
        let dir = ws.dir.clone();
        forget_sign_in(ws, &dir);
    }
    ws.login.step = Step::Working(Doing::LogIn);
    ws.login.is_by_code = true;
    let job = recovery_job(ws, false);
    work(ws, "azworkspace-busy-login", WsJob::Login(Box::new(job)), out);
}

/// The work with the code that was typed. `asks`: as in [`job`].
fn recovery_job(ws: &mut Ws, asks: bool) -> Job {
    let _opened = ws.services.gate.open("recovery code");
    let code = azworkspace_core::secret_stores::Zeroizing::new(ws.drafts.recovery_code.to_string());
    let ways = ways(ws);
    let copy = match ws.recovery.asks {
        crate::ws_recovery::Asks::Copy => Some(std::path::PathBuf::from(ws.drafts.recovery_path.trim())),
        crate::ws_recovery::Asks::Code | crate::ws_recovery::Asks::Nothing => None,
    };
    Job { recover: Some((code, ways)), copy, ..job(ws, Doing::LogIn, None, asks, false) }
}

/// Nobody waits any more for the work that was started last: the window is as free as if its answer had come.
pub(crate) fn leave_work(ws: &mut Ws) {
    ws.one_less();
}

/// "Cancel": the page is as it was before the press. A question of the system that is still open is nobody's any more: whatever it brings is
/// thrown away, and the keyring is closed, so that the next press, whoever's it is, is asked anew.
pub(crate) fn cancel(ws: &mut Ws) {
    if ws.login.is_busy() {
        ws.login.wait.end();
        ws.login.step = Step::Cancelled;
        leave_work(ws);
        ws.close_keyring();
        crate::ws_login_log::note(&ws.home, "sign-in", ws.login.file.as_ref().map(AccountFile::key_id).unwrap_or_default(), "cancelled");
    }
}

/// The work that was asked for is not waited for any more. The keyring stays open: who is signed in stays, and his next press may go on
/// with the key that a late answer brought.
pub(crate) fn nobody_waits(ws: &mut Ws) {
    ws.login.wait.end();
    if ws.proving.take().is_some() {
        leave_work(ws);
    }
}

/// A step of the timer: whether a sentence about an answer that does not come is due now.
pub(crate) fn tick(ws: &mut Ws, now: Instant) -> bool {
    let is_late = ws.login.wait.turns_late(now);
    if is_late {
        if ws.proving.is_some() {
            // the button that needs the key works again
            nobody_waits(ws);
            ws.notice = Some(Words::new("azworkspace-login-late-inside"));
        } else {
            ws.login.no_answer();
        }
    }
    crate::ws_accounts::tick(ws, now) || is_late
}

/// The window goes to the account `id` of this computer: its workspace, its key. Nothing is asked.
pub(crate) fn choose(ws: &mut Ws, id: &str) {
    let accounts = ws.login.accounts.clone();
    let Some(file) = accounts.get(id).map(|known| known.account.clone()) else { return };
    let login = ws.login.with_chosen(file, accounts);
    if ws.services.is_real() {
        ws.go_to(login);
    } else {
        ws.login = login;
    }
}

/// What the window does with what the screen asks only for itself: the gate opens, then the work goes to a worker.
fn carry_out(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { doing, file, is_sure } => start(ws, doing, file, is_sure, out),
        // close the keyring gate immediately and forget the signed session marker on disk
        Out::SignOut => {
            let now = Instant::now();
            let leaving = ws.door.leaving(now);
            ws.lock();
            // from here on nothing of the workspace is reachable: what moves is the page of the sign-in
            ws.door.close(leaving, now);
            // whoever signs in next is asked anew
            ws.waiting.clear();
            if crate::ws_team::waits_untold(ws) {
                out.push(Effect::Save);
            }
            if let Err(words) = account::forget(&ws.dir) {
                ws.notice = Some(words);
            }
        }
    }
}

fn is_other(ws: &Ws, id: &str) -> bool {
    ws.login.file.as_ref().is_none_or(|file| file.key_id() != id)
}

/// Whether a press can open the workspace of another account.
fn leads_elsewhere(ws: &Ws, act: &LoginAct) -> bool {
    match act {
        LoginAct::Choose(id) => is_other(ws, id),
        // The workspace of the window closes with its account, and the removal of another one can sign in to that.
        LoginAct::Forget(_) | LoginAct::Create | LoginAct::Recover => true,
        LoginAct::LogIn
        | LoginAct::Cancel
        | LoginAct::Again
        | LoginAct::SignOut
        | LoginAct::AskCode
        | LoginAct::AskCopy
        | LoginAct::Naming
        | LoginAct::SaveName
        | LoginAct::Details
        | LoginAct::CopyDetails
        | LoginAct::ForgetWithCode
        | LoginAct::ForgetNow
        | LoginAct::ForgetCodeFirst => false,
    }
}

/// What the buttons of the login screen do.
pub(crate) fn reduce(ws: &mut Ws, act: LoginAct, out: &mut Vec<Effect>) {
    // an account that is being removed has the page until that is over
    if ws.accounts_ui.removes() && !matches!(act, LoginAct::SignOut) {
        crate::ws_accounts::reduce(ws, act, out);
        return;
    }
    // The page and the password of a site that is made now are shown in this workspace, and nowhere else.
    if ws.newsite_ui.making && leads_elsewhere(ws, &act) {
        ws.notice = Some(Words::new("azworkspace-newsite-wait"));
        return;
    }
    let act = match act {
        LoginAct::Cancel => {
            cancel(ws);
            ws.drafts.recovery_code.clear();
            return;
        }
        LoginAct::Again => {
            let Some(doing) = ws.login.doing() else { return };
            cancel(ws);
            if ws.login.is_by_code {
                recover(ws, out);
                return;
            }
            match doing {
                Doing::Create => LoginAct::Create,
                Doing::LogIn => LoginAct::LogIn,
            }
        }
        LoginAct::AskCode => {
            ws.recovery.asks = crate::ws_recovery::Asks::Code;
            return;
        }
        LoginAct::AskCopy => {
            ws.recovery.asks = crate::ws_recovery::Asks::Copy;
            return;
        }
        LoginAct::Recover => {
            recover(ws, out);
            return;
        }
        LoginAct::Choose(id) => {
            let is_other = is_other(ws, &id);
            // a save of the workspace before is being written this moment: it ends at once, and the next press goes on
            if ws.login.shown() && !ws.login.is_busy() && is_other && !ws.saving {
                choose(ws, &id);
            }
            return;
        }
        act @ (LoginAct::Create | LoginAct::LogIn | LoginAct::SignOut) => act,
        act => {
            crate::ws_accounts::reduce(ws, act, out);
            return;
        }
    };
    let pre = Pre::of(ws);
    let cmds = {
        let f = facts!(ws, pre, true);
        ws_login::update(&mut ws.login, &f, act)
    };
    carry(ws, cmds, |()| Sheet::None, carry_out, out);
}

/// The file with which the next start would open signed in goes again. One that cannot be deleted is said: it would sign in whoever comes next.
fn forget_sign_in(ws: &mut Ws, dir: &std::path::Path) {
    if let Err(words) = account::forget(dir) {
        ws.notice = Some(words);
    }
}

/// The files of a copy lie in the folder of the window now: it reads them. Whoever is signed in was so in the workspace before. The code stays on
/// the page until the account signed in, and the file is not needed any more.
fn read_copy(ws: &mut Ws, back: azworkspace_core::recovery_copy::Back) {
    if ws.login.signed_in() {
        ws.lock();
        ws.login.step = Step::Idle;
    }
    let (step, wait, is_by_code) = (ws.login.step.clone(), ws.login.wait.clone(), ws.login.is_by_code);
    let code = std::mem::take(&mut ws.drafts.recovery_code);
    let accounts = AccountsHere::load(&ws.home);
    let login = match account::load_file(&ws.dir) {
        Some(file) => ws.login.with_chosen(file, accounts),
        None => ws_login::LoginUi { accounts, ..ws.login.clone() },
    };
    ws.go_to(login);
    (ws.login.step, ws.login.wait, ws.login.is_by_code) = (step, wait, is_by_code);
    ws.drafts.recovery_code = code;
    (ws.recovery.asks, ws.recovery.back) = (crate::ws_recovery::Asks::Code, Some(back));
}

/// The answer of work that nobody waits for any more, also when the window has gone to another account since: nobody is signed in by it. An
/// account that was made in that moment is listed.
pub(crate) fn thrown_away(ws: &mut Ws, answer: &Answer) {
    match &answer.folder {
        Folder::Same => {}
        Folder::OfCopy(back) if ws.dir == answer.dir => read_copy(ws, back.clone()),
        // the window went to another account: the one of the copy is listed beside it
        Folder::OfCopy(_) => ws.login.accounts = AccountsHere::load(&ws.home),
    }
    match &answer.came {
        Came::SignedIn(_) => {}
        Came::HasToAsk(_) | Came::Refused(_) | Came::Stopped => return,
    }
    if !(ws.login.signed_in() && ws.dir == answer.dir) {
        forget_sign_in(ws, &answer.dir);
    }
    ws.login.accounts = AccountsHere::load(&ws.home);
    let first = ws.login.accounts.all().next().map(|known| known.id().to_string());
    if let Some(first) = first.filter(|_| ws.login.shown() && !ws.login.is_busy() && ws.login.file.is_none()) {
        choose(ws, &first);
    }
}

/// The system has to ask: the window says what comes, and the work is done once more with the question. Whoever does not wait any more is not
/// asked.
fn ask(ws: &mut Ws, doing: Doing) -> Next {
    if ws.proving.is_some() {
        ws.notice = Some(crate::ws_accounts::question());
    } else if ws.login.is_busy() {
        ws.login.step = Step::Asking(doing);
    } else {
        return Next::nothing();
    }
    let again = if ws.login.is_by_code && ws.proving.is_none() {
        recovery_job(ws, true)
    } else {
        let file = ws.login.file.clone();
        job(ws, doing, file, true, false)
    };
    Next { jobs: vec![WsJob::Login(Box::new(again))], ..Next::nothing() }
}

/// Puts an answer into the window. Signed in, the window goes on to the first setup or the workspace.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    if answer.stop.is_set() {
        thrown_away(ws, &answer);
        return Next::nothing();
    }
    match answer.folder {
        Folder::Same => {}
        Folder::OfCopy(back) => read_copy(ws, back),
    }
    let came = match answer.came {
        Came::HasToAsk(_) => return ask(ws, answer.doing),
        // the stop that ends the work is the one of `answer.stop`: whoever set it has the page already
        Came::Stopped => return Next::nothing(),
        Came::SignedIn(signed) => Ok(*signed),
        Came::Refused(refusal) => Err(refusal),
    };
    if let Some(act) = ws.proving.take() {
        let proof = match &came {
            Ok(signed) => signed.proof.clone(),
            // the workspace stays open for a look when the key is not there
            Err(refusal) => {
                ws.login.wait.is_over();
                ws.notice = Some(refusal.words());
                return Next::nothing();
            }
        };
        ws.notice = None;
        let _nothing = ws_login::apply(&mut ws.login, came);
        return Next { act: Some(*act), jobs: proven(ws, proof), ..Next::nothing() };
    }
    if !ws.login.is_busy() {
        // somebody signed out while the key was proven: what the work wrote of the sign-in goes again
        if !ws.login.signed_in() {
            forget_sign_in(ws, &answer.dir);
        }
        return Next::nothing();
    }
    let code_next = ws.accounts_ui.code_next;
    let mut proof = None;
    if let Ok(signed) = &came {
        proof = signed.proof.clone();
        if ws.services.is_real() && answer.dir != ws.dir {
            // a new account, or one that the code brought back, has a workspace of its own
            let login = ws.login.with_chosen(signed.account.file.clone(), signed.accounts.clone());
            ws.go_to(login);
        }
    }
    let cmds = ws_login::apply(&mut ws.login, came);
    let mut out = Vec::new();
    if ws.login.signed_in() {
        ws.claim();
        ws.drafts.recovery_code.clear();
        ws.accounts_ui = crate::ws_accounts::AccountsUi::default();
        ws.tell_left();
    } else {
        // the page holds no key between two presses
        ws.close_keyring();
    }
    carry(ws, cmds, |()| Sheet::None, carry_out, &mut out);
    let mut next = next_of(out);
    next.jobs.extend(proven(ws, proof));
    // he wanted a recovery code before the account goes from this computer
    next.act = (code_next && ws.login.signed_in()).then_some(Act::Recovery(crate::ws_recovery::RecoveryAct::Open));
    let back = if ws.login.signed_in() { ws.recovery.back.take() } else { None };
    let said = match back {
        Some(back) => crate::ws_recovery::words_of_back(&back, answer.said),
        None => answer.said,
    };
    if said.is_some() {
        ws.notice = said;
    }
    next
}

/// The key was proven: what follows for the recovery code.
fn proven(ws: &mut Ws, proof: Option<crate::ws_recovery::Proof>) -> Vec<WsJob> {
    let account = ws.login.account().map(|account| account.key_id.clone());
    account.zip(proof).map(|(account, proof)| crate::ws_recovery::after_sign_in(ws, &account, proof)).unwrap_or_default()
}

#[cfg(test)]
#[path = "ws_host_login_test.rs"]
mod ws_host_login_test;
