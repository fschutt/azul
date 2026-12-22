//! The window as the host of the login screen (`ws_login`, `ws_login_ui`): what it hands the screen, and what it does
//! with what the screen asks. A press opens the keyring's gate (it is the person's action) and sends the work to a
//! worker with the key store of the device; its answer comes back through [`apply`].

use std::sync::Arc;

use azworkspace_core::{
    account::{self, AccountFile},
    key_store::KeyStore,
};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Act, Effect},
    ws_host::{carry, facts, next_of, Pre},
    ws_jobs::{Next, WsJob},
    ws_keystore::KeyringKeys,
    ws_login::{self, Answer, Doing, Job, LoginAct, Out, Step},
};

/// How long the line about the question of the system is on the screen before the question comes.
const SAID_BEFORE: std::time::Duration = std::time::Duration::from_millis(900);

/// The work with the key of the account of `file`: the keyring's gate opens (it is the person's action). `asks`: the system may ask the person,
/// and the screen says so already.
fn job(ws: &Ws, doing: Doing, file: Option<AccountFile>, asks: bool) -> Job {
    let _opened = ws.services.gate.open(match doing {
        Doing::Create => "create an account",
        Doing::LogIn => "log in",
    });
    // a new account, and one that comes back with the code, has the first place
    let entry = file.as_ref().filter(|_| doing == Doing::LogIn).map_or(account::ACCOUNT_KEY_NAME, |file| ws.login.accounts.entry_of(file.key_id())).to_string();
    ws.services.chosen.set(&entry);
    let any_account = doing == Doing::LogIn && file.as_ref().is_some_and(|file| !ws.workspace.names(file.key_id())) && ws.login.accounts.all().len() < 2;
    let keyring = ws.services.keyring.clone();
    if let Some(file) = &file {
        crate::ws_accounts::introduce(keyring.as_ref(), &ws.login.accounts, file.key_id());
    }
    let quiet: Option<Arc<dyn KeyStore>> = (!asks && ws.services.is_real()).then(|| Arc::new(KeyringKeys::new(ws.services.timer_keyring.clone())) as Arc<dyn KeyStore>);
    Job { doing, file, store: Arc::new(KeyringKeys::new(keyring.clone())), quiet, keyring: Some(keyring), entry, pause: if asks { SAID_BEFORE } else { std::time::Duration::ZERO }, dir: ws.dir.clone(), now: azul_appkit::update::unix_now(), any_account, recover: None }
}

/// Sends the work with the key to a worker.
fn start(ws: &mut Ws, doing: Doing, file: Option<AccountFile>, out: &mut Vec<Effect>) {
    let job = job(ws, doing, file, false);
    work(ws, "azworkspace-busy-login", WsJob::Login(Box::new(job)), out);
}

/// `act` needs the key of the account, and the sign-in is only remembered: the key is proven once, then `act` is done. While the system asks for
/// the key a second press does nothing.
pub(crate) fn prove(ws: &mut Ws, act: Act, out: &mut Vec<Effect>) {
    if ws.proving.is_none() {
        ws.proving = Some(Box::new(act));
        let file = ws.login.file.clone();
        start(ws, Doing::LogIn, file, out);
    }
}

/// "Enter your recovery code": the keys come back, and the account signs in with its key. For somebody whose key is gone, also when he made another
/// account since. Whoever has a role here needs no code.
fn recover(ws: &mut Ws, out: &mut Vec<Effect>) {
    let waits = ws.login.is_busy() || (ws.login.signed_in() && !ws.is_stranger());
    if waits || ws.login.newer.is_some() {
        return;
    }
    let _opened = ws.services.gate.open("recovery code");
    let code = azworkspace_core::secret_stores::Zeroizing::new(std::mem::take(&mut ws.drafts.recovery_code));
    ws.login.step = Step::Working(Doing::LogIn);
    let job = Job { recover: Some((code, ws.services.keyrings())), ..job(ws, Doing::LogIn, None, false) };
    work(ws, "azworkspace-busy-login", WsJob::Login(Box::new(job)), out);
}

/// What the window does with what the screen asks only for itself: the gate opens, then the work goes to a worker.
fn carry_out(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { doing, file } => {
            start(ws, doing, file, out);
        }
        // close the keyring gate immediately and forget the signed session marker on disk
        Out::SignOut => {
            ws.lock();
            if let Err(words) = account::forget(&ws.dir) {
                ws.notice = Some(words);
            }
        }
    }
}

/// What the buttons of the login screen do.
pub(crate) fn reduce(ws: &mut Ws, act: LoginAct, out: &mut Vec<Effect>) {
    match act {
        LoginAct::AskCode => {
            ws.recovery.asks = true;
            return;
        }
        LoginAct::Recover => {
            recover(ws, out);
            return;
        }
        LoginAct::Choose(_) | LoginAct::Naming | LoginAct::SaveName | LoginAct::Details | LoginAct::AskForget | LoginAct::Forget => {
            crate::ws_accounts::reduce(ws, act, out);
            return;
        }
        LoginAct::Create | LoginAct::LogIn | LoginAct::SignOut => {}
    }
    let pre = Pre::of(ws);
    let cmds = {
        let f = facts!(ws, pre, true);
        ws_login::update(&mut ws.login, &f, act)
    };
    carry(ws, cmds, |()| Sheet::None, carry_out, out);
}

/// Puts an answer into the window. Signed in, the window goes on to the first setup or the workspace.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    if answer.asks && (ws.proving.is_some() || matches!(ws.login.step, Step::Working(_))) {
        // the system has to ask: the window says what comes, and the work is done once more with the question
        if ws.proving.is_some() {
            ws.notice = Some(crate::ws_accounts::question());
        } else {
            ws.login.step = Step::Asking(answer.doing);
        }
        let again = job(ws, answer.doing, ws.login.file.clone(), true);
        return Next { jobs: vec![WsJob::Login(Box::new(again))], ..Next::nothing() };
    }
    if let Some(act) = ws.proving.take() {
        // the workspace stays open for a look when the key is not there
        if let Err(words) = answer.result {
            ws.notice = Some(words);
            return Next::nothing();
        }
        ws.notice = None;
        let proof = answer.proof.clone();
        let _nothing = ws_login::apply(&mut ws.login, answer);
        return Next { act: Some(*act), jobs: proven(ws, proof), ..Next::nothing() };
    }
    if !ws.login.is_busy() {
        // somebody signed out while the key was proven: what the work wrote of the sign-in goes again
        if !ws.login.signed_in() {
            let _forgotten = account::forget(&ws.dir);
        }
        return Next::nothing();
    }
    let (proof, said) = (answer.proof.clone(), answer.said.clone());
    let cmds = ws_login::apply(&mut ws.login, answer);
    let mut out = Vec::new();
    if ws.login.signed_in() {
        ws.claim();
    }
    carry(ws, cmds, |()| Sheet::None, carry_out, &mut out);
    let mut next = next_of(out);
    next.jobs.extend(proven(ws, proof));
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
