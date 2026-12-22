//! The window as the host of the login screen (`ws_login`, `ws_login_ui`): what it hands the screen, and what it does
//! with what the screen asks. A press opens the keyring's gate (it is the person's action) and sends the work to a
//! worker with the key store of the device; its answer comes back through [`apply`].

use std::sync::Arc;

use azworkspace_core::account::{self, AccountFile};

use crate::{
    ws::{Sheet, Ws},
    ws_actions::{work, Act, Effect},
    ws_host::{carry, facts, next_of, Pre},
    ws_jobs::{Next, WsJob},
    ws_keystore::KeyringKeys,
    ws_login::{self, Answer, Doing, Job, LoginAct, Out, Step},
};

/// Sends the work with the key to a worker: the keyring's gate opens (it is the person's action).
fn start(ws: &mut Ws, doing: Doing, file: Option<AccountFile>, out: &mut Vec<Effect>) {
    let _opened = ws.services.gate.open(match doing {
        Doing::Create => "create an account",
        Doing::LogIn => "log in",
    });
    let job = Job { doing, file, store: Arc::new(KeyringKeys::new(ws.services.keyring.clone())), dir: ws.dir.clone(), now: azul_appkit::update::unix_now() };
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

/// What the window does with what the screen asks only for itself: the gate opens, then the work goes to a worker.
fn carry_out(ws: &mut Ws, asked: Out, out: &mut Vec<Effect>) {
    match asked {
        Out::Job { doing, file } => start(ws, doing, file, out),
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
    let pre = Pre::of(ws);
    let cmds = {
        let f = facts!(ws, pre, true);
        ws_login::update(&mut ws.login, &f, act)
    };
    carry(ws, cmds, |()| Sheet::None, carry_out, out);
}

/// Puts an answer into the window. Signed in, the window goes on to the first setup or the workspace.
pub(crate) fn apply(ws: &mut Ws, answer: Answer) -> Next {
    if let Some(act) = ws.proving.take() {
        // the workspace stays open for a look when the key is not there
        if let Err(words) = answer.result {
            ws.notice = Some(words);
            return Next::nothing();
        }
        let _nothing = ws_login::apply(&mut ws.login, answer);
        return Next { act: Some(*act), ..Next::nothing() };
    }
    if !matches!(ws.login.step, Step::Working(_)) {
        // somebody signed out while the key was proven: what the work wrote of the sign-in goes again
        if !ws.login.signed_in() {
            let _forgotten = account::forget(&ws.dir);
        }
        return Next::nothing();
    }
    let cmds = ws_login::apply(&mut ws.login, answer);
    let mut out = Vec::new();
    if ws.login.signed_in() && ws.claim() {
        out.push(Effect::Save);
    }
    carry(ws, cmds, |()| Sheet::None, carry_out, &mut out);
    next_of(out)
}

#[cfg(test)]
#[path = "ws_host_login_test.rs"]
mod ws_host_login_test;
