//! The window as the host of the login screen (`ws_login`, `ws_login_ui`): what it hands the screen, and what it does
//! with what the screen asks. A press sends the work to a worker with the key store of the device, and until its answer comes back
//! through [`apply`] the keyring's gate lets nothing else through: it opens when somebody signed in, and not with the press.

use std::time::{Duration, Instant};

use azul_storage::keyring::AfterProof;
use azworkspace_core::{
    account::{self, AccountFile},
    account_remove,
    accounts_here::{folder_of, AccountsHere, Known},
    admin_model,
    words::Words,
};

use crate::{
    ws::{Sheet, Ws},
    ws_access::LastSave,
    ws_actions::{work, Act, Effect},
    ws_host::{carry, facts, next_of, Pre},
    ws_jobs::{Next, WsJob},
    ws_keystore::Owner,
    ws_login::{self, Answer, Came, Doing, Folder, Going, Job, LoginAct, Out, Person, Refusal, Step, Way},
    ws_person::{Guard, How, Question, SystemCheck},
};

/// How long the line about the question of the system is on the screen before the question comes.
const SAID_BEFORE: Duration = Duration::from_millis(900);

/// How long the work waits before it reads the key. The dialog that this program opens is there already.
pub(crate) const fn pause_before(question: &Question) -> Duration {
    match question {
        Question::OnRead => SAID_BEFORE,
        Question::NotYet | Question::InDialog(_) | Question::NotNeeded => Duration::ZERO,
    }
}

/// Whether the home folder is free for the workspace of a new account: no account has it, and what lies there names nobody.
fn is_home_free(ws: &Ws) -> bool {
    !ws.login.accounts.has_home() && admin_model::load(&ws.home, &ws.limits).is_ok_and(|loaded| !loaded.workspace.names_an_account())
}

/// The accounts whose removal was cut off before all of them was gone.
fn going(ws: &Ws) -> Vec<Going> {
    let going = |known: &Known| Going { id: known.id().to_string(), entry: known.entry.clone(), quiet: ws.services.for_proof(&known.dir_in(&ws.home), &Owner { entry: known.entry.clone(), id: Some(known.id().to_string()) }).timer_keyring };
    ws.login.accounts.going().map(going).collect()
}

/// The work with the key of the account of `file`, which has the keyring for itself until its answer is here. `question`: how the person is asked,
/// and the screen says so already. `is_sure`: the person wants a new account although a key is here.
fn job(ws: &mut Ws, doing: Doing, file: Option<AccountFile>, question: Question, is_sure: bool) -> Job {
    ws.services.gate.open_for_proof(match doing {
        Doing::Create => "create an account",
        Doing::LogIn => "log in",
    });
    // a sample run has one workspace and one keyring
    let is_first = doing == Doing::Create && (!ws.services.is_real() || (!is_sure && is_home_free(ws)));
    let (dir, owner) = if doing == Doing::Create { (ws.home.clone(), Owner::not_yet()) } else { (ws.dir.clone(), ws.login.owner()) };
    let services = ws.services.for_proof(&dir, &owner);
    let any_account = doing == Doing::LogIn && file.as_ref().is_some_and(|file| !ws.workspace.names(file.key_id())) && ws.login.accounts.all().count() < 2;
    if let Some(file) = &file {
        crate::ws_accounts::introduce(services.keyring.as_ref(), &ws.login.accounts, file.key_id(), &ws.system_language);
    }
    // a sample run asks nobody
    let question = if services.is_real() { question } else { Question::NotNeeded };
    let stop = if question.is_said() { ws.login.wait.asks(question.how()) } else { ws.login.wait.begin() };
    Job {
        doing,
        file,
        quiet: if services.is_real() { services.timer_keyring.clone() } else { services.keyring.clone() },
        pause: pause_before(&question),
        question,
        keyring: services.keyring,
        entry: owner.entry,
        home: ws.home.clone(),
        dir,
        now: azul_appkit::update::unix_now(),
        any_account,
        is_first,
        recover: None,
        copy: None,
        going: going(ws),
        pages: services.timer_owner,
        unnamed: services.unnamed,
        stop,
    }
}

/// Sends the work with the key to a worker.
fn start(ws: &mut Ws, doing: Doing, file: Option<AccountFile>, is_sure: bool, out: &mut Vec<Effect>) {
    let job = job(ws, doing, file, Question::NotYet, is_sure);
    work(ws, "azworkspace-busy-login", WsJob::Login(Box::new(job)), out);
}

/// Whether a copy of a workspace may come to this computer: the home folder has none, or an empty one.
pub(crate) fn takes_copy(ws: &Ws) -> bool {
    ws.dir == ws.home && ws.workspace.has_nothing() && ws.team.file.is_none() && ws.unreadable.is_none()
}

/// Where the code may bring an account back: the home folder for a copy, else the account that is chosen, else those that were removed from
/// this computer and left their file.
fn ways(ws: &Ws) -> Vec<Way> {
    let way = |dir: std::path::PathBuf, owner: Owner| {
        let services = ws.services.for_proof(&dir, &owner);
        Way { keyrings: services.keyrings(), quiet: services.quiet_keyrings(), dir, entry: owner.entry }
    };
    if ws.recovery.asks == crate::ws_recovery::Asks::Copy {
        return vec![way(ws.home.clone(), Owner::not_yet())];
    }
    if has_code_here(ws) {
        return vec![way(ws.dir.clone(), ws.login.owner())];
    }
    account_remove::left_behind(&ws.home, &ws.login.accounts).into_iter().map(|id| way(folder_of(&ws.home, &id), Owner { entry: account::own_entry(&id), id: Some(id) })).collect()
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
    if let Some(refusal) = missing(ws) {
        ws.login.step = Step::Refused(refusal);
        ws.close_keyring();
        return;
    }
    ws.login.step = Step::Working(Doing::LogIn);
    ws.login.is_by_code = true;
    let job = recovery_job(ws, Question::NotYet);
    work(ws, "azworkspace-busy-login", WsJob::Login(Box::new(job)), out);
}

/// The field that is empty still.
fn missing(ws: &Ws) -> Option<Refusal> {
    let has_no_file = match ws.recovery.asks {
        crate::ws_recovery::Asks::Copy => ws.drafts.recovery_path.trim().is_empty(),
        crate::ws_recovery::Asks::Code | crate::ws_recovery::Asks::Nothing => false,
    };
    if has_no_file {
        return Some(Refusal::NoFileChosen);
    }
    ws.drafts.recovery_code.trim().is_empty().then_some(Refusal::NoCodeTyped)
}

/// The work with the code that was typed.
fn recovery_job(ws: &mut Ws, question: Question) -> Job {
    let code = azworkspace_core::secret_stores::Zeroizing::new(ws.drafts.recovery_code.to_string());
    let ways = ways(ws);
    let copy = match ws.recovery.asks {
        crate::ws_recovery::Asks::Copy => Some(std::path::PathBuf::from(ws.drafts.recovery_path.trim())),
        crate::ws_recovery::Asks::Code | crate::ws_recovery::Asks::Nothing => None,
    };
    Job { recover: Some((code, ways)), copy, ..job(ws, Doing::LogIn, None, question, false) }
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
        ws.close_password();
        ws.close_keyring();
        crate::ws_login_log::note(&ws.home, "sign-in", ws.login.file.as_ref().map(AccountFile::key_id).unwrap_or_default(), "cancelled");
    }
}

/// "Cancel" below the fields for the code and the backup, while nothing runs: the page is the one without them.
fn close_fields(ws: &mut Ws) {
    ws.recovery.asks = crate::ws_recovery::Asks::Nothing;
    ws.drafts.recovery_path.clear();
    if ws.login.refusal().is_some() {
        ws.login.step = Step::Idle;
    }
}

/// A step of the timer: whether a sentence about an answer that does not come is due now.
pub(crate) fn tick(ws: &mut Ws, now: Instant) -> bool {
    if ws.password_field().is_some() {
        ws.login.wait.goes_on(now);
    }
    let is_late = ws.login.wait.turns_late(now);
    if is_late {
        ws.login.no_answer();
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

/// What the window does with what the screen asks only for itself.
fn carry_out(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { doing, file, is_sure } => start(ws, doing, file, is_sure, out),
        Out::SignOut => {
            ws.lock();
            // whoever signs in next is asked anew
            ws.waiting.clear();
            out.push(Effect::ForgetCopied);
            if crate::ws_team::waits_untold(ws) {
                out.push(Effect::Save);
            }
        }
    }
}

fn is_other(ws: &Ws, id: &str) -> bool {
    ws.login.file.as_ref().is_none_or(|file| file.key_id() != id)
}

/// Whether the account that is chosen has a recovery code.
fn has_code_here(ws: &Ws) -> bool {
    ws.dir.join(azworkspace_core::recovery::FILE).is_file()
}

/// Why the window cannot go to another account now. With this workspace would go what is not on the disk yet, and what work that runs has to
/// say: the page of a new site, a password that is shown once.
pub(crate) fn stays_for(ws: &Ws) -> Option<Words> {
    let is_kept = match ws.access_ui.last_save {
        LastSave::Kept => true,
        LastSave::Failed { .. } => false,
    };
    let key = if ws.newsite_ui.making {
        "azworkspace-newsite-wait"
    } else if crate::ws_close::works_on_servers(ws) {
        "azworkspace-login-wait-work"
    } else if !is_kept {
        "azworkspace-login-wait-unsaved"
    } else if ws.saving || ws.save_again {
        "azworkspace-login-wait-save"
    } else {
        return None;
    };
    Some(Words::new(key))
}

/// Whether a press can open the workspace of another account.
fn leads_elsewhere(ws: &Ws, act: &LoginAct) -> bool {
    match act {
        LoginAct::Choose(id) => is_other(ws, id),
        // The workspace of the window closes with its account, and the removal of another one can sign in to that.
        LoginAct::Forget(_) | LoginAct::Create => true,
        // the code of the account that is chosen brings that one back
        LoginAct::Recover => ws.recovery.asks == crate::ws_recovery::Asks::Copy || !has_code_here(ws),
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
    if let Some(words) = stays_for(ws).filter(|_| leads_elsewhere(ws, &act)) {
        if ws.login.refusal().is_some() {
            // the page says one thing at a time
            ws.login.step = Step::Idle;
        }
        ws.notice = Some(words);
        return;
    }
    let act = match act {
        LoginAct::Cancel => {
            if ws.login.is_busy() {
                cancel(ws);
            } else {
                close_fields(ws);
            }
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
            if ws.login.shown() && !ws.login.is_busy() && is_other {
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
    ws.login.accounts = AccountsHere::load(&ws.home);
    let first = ws.login.accounts.all().next().map(|known| known.id().to_string());
    if let Some(first) = first.filter(|_| ws.login.shown() && !ws.login.is_busy() && ws.login.file.is_none()) {
        choose(ws, &first);
    }
}

/// What the dialog of the system says the question is for.
fn reason(ws: &Ws, doing: Doing) -> Words {
    match doing {
        Doing::Create => Words::new("azworkspace-login-reason-create"),
        // the code may be the one of another account than the one that is chosen
        Doing::LogIn => crate::ws_accounts::reason_to_log_in(&ws.login.accounts, ws.login.file.as_ref().filter(|_| !ws.login.is_by_code).map(AccountFile::key_id)),
    }
}

/// The person has to be asked: the window says what comes, and the work is done once more with the question. `guard`: who asks him. Whoever does
/// not wait any more is not asked.
fn ask(ws: &mut Ws, doing: Doing, guard: &Guard) -> Next {
    if !ws.login.is_busy() {
        return Next::nothing();
    }
    let question = SystemCheck::question(ws.services.secrets.system.as_ref(), guard);
    let question = match question {
        Ok(question) => question,
        Err(refusal) => {
            let _no_commands = ws_login::apply(&mut ws.login, Err(refusal));
            ws.close_keyring();
            return Next::nothing();
        }
    };
    let ask = match question.how() {
        How::InDialog => Some(reason(ws, doing)),
        How::OnRead => None,
    };
    ws.login.step = Step::Asking(doing);
    let again = if ws.login.is_by_code {
        recovery_job(ws, question)
    } else {
        let (file, is_sure) = (ws.login.file.clone(), ws.login.is_sure);
        job(ws, doing, file, question, is_sure)
    };
    Next { jobs: vec![WsJob::Login(Box::new(again))], ask, ..Next::nothing() }
}

/// Another account proved its key, and the window cannot leave this one now: the account is in the list, nobody is signed in, and `words` say why.
fn stays_here(ws: &mut Ws, accounts: AccountsHere, was_locked: Option<crate::ws_lock::Why>, words: Words) -> Next {
    ws.login.wait.end();
    (ws.login.accounts, ws.login.step, ws.login.locked) = (accounts, Step::Idle, was_locked);
    ws.close_keyring();
    ws.notice = Some(words);
    Next::nothing()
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
        Came::HasToAsk(guard) => return ask(ws, answer.doing, &guard),
        // the stop that ends the work is the one of `answer.stop`: whoever set it has the page already
        Came::Stopped => return Next::nothing(),
        Came::SignedIn(signed) => Ok(*signed),
        Came::Refused(refusal) => Err(refusal),
    };
    if !ws.login.is_busy() {
        return Next::nothing();
    }
    // the keyring opens for the window now, and not before: whoever pressed the button showed who they are
    let came = came.and_then(|signed| match ws.services.gate.proven() {
        AfterProof::Opened => Ok(signed),
        AfterProof::TooLate => Err(Refusal::NotAsked),
    });
    let code_next = ws.accounts_ui.code_next;
    let (mut proof, mut person, mut old_keys) = (None, Person::NotSeen, crate::ws_old_keys::Found::default());
    let was_locked = ws.login.locked.take();
    if let Ok(signed) = &came {
        // the page and the texts behind a locked window are for him who left it
        let is_another = was_locked.is_some() && ws.login.file.as_ref().map(AccountFile::key_id) != Some(signed.account.key_id.as_str());
        let goes = ws.services.is_real() && (answer.dir != ws.dir || is_another);
        if let Some(words) = stays_for(ws).filter(|_| goes) {
            return stays_here(ws, signed.accounts.clone(), was_locked, words);
        }
        (proof, person, old_keys) = (signed.proof.clone(), signed.person, signed.old_keys.clone());
        if goes {
            // a new account, or one that the code brought back, has a workspace of its own
            let login = ws.login.with_chosen(signed.account.file.clone(), signed.accounts.clone());
            ws.go_to(login);
        }
    }
    let cmds = ws_login::apply(&mut ws.login, came);
    let mut out = Vec::new();
    if ws.login.signed_in() {
        ws.has_its_own_keys();
        crate::ws_old_keys::found(ws, old_keys);
        ws.claim();
        match person {
            Person::Showed => ws.proof.given(),
            Person::NotSeen => ws.proof.forget(),
        }
        ws.drafts.recovery_code.clear();
        ws.accounts_ui.after_sign_in();
        ws.tell_left();
    } else {
        // the window is locked as it was
        ws.login.locked = was_locked;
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
    if ws.login.signed_in() {
        let mut out = Vec::new();
        ws.comes_back(was_locked, &mut out);
        crate::ws_old_keys::opens(ws);
        next.jobs.extend(next_of(out).jobs);
        let asked = crate::ws_new_key::after_sign_in(ws);
        next.save |= asked.save;
        next.jobs.extend(asked.jobs);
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
