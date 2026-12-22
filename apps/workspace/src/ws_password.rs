//! The password of a mailbox: the question before a new one is made, the work on the server, and what ended with it.
//!
//! The work itself is `azworkspace_core::access::mail`: open sessions, signed-in programs and the notices of new
//! mail always end; app passwords, API keys and passkeys end unless the admin keeps them.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    access::mail::{Ended, MailAccess, GONE},
    checks::Level,
    limits::Limits,
    ssh::Target,
    stalwart_plan::Secret,
    stalwart_ssh,
    words::Words,
};

use crate::{
    ws::{Services, Sheet, Ws},
    ws_actions::{self, Act, Effect},
    ws_look::{button, controls, dot, plain, primary, say},
    ws_runners_ui::switch,
};

/// The question before a new password is made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ask {
    pub(crate) address: String,
    /// The app passwords, the API keys and the passkeys end as well.
    pub(crate) all: bool,
}

/// What the buttons do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PasswordAct {
    /// "New password" of a mailbox: the question.
    Ask(String),
    /// The switch: whether the app passwords end as well.
    Switch,
    /// The server makes the new password.
    Go,
}

pub(crate) fn reduce(ws: &mut Ws, act: PasswordAct, out: &mut Vec<Effect>) {
    match act {
        PasswordAct::Ask(address) => ws.sheet = Sheet::NewPassword(Ask { address, all: true }),
        PasswordAct::Switch => {
            if let Sheet::NewPassword(ask) = &mut ws.sheet {
                ask.all = !ask.all;
            }
        }
        PasswordAct::Go => {
            let Sheet::NewPassword(ask) = &ws.sheet else { return };
            let ask = ask.clone();
            ws.sheet = Sheet::None;
            let person = ws.workspace.people.iter().find(|p| p.address() == ask.address).map(|p| (p.domain.clone(), p.local_part.clone()));
            if let Some((domain, local)) = person {
                ws_actions::make_mailbox(ws, &domain, &local, Some(ask.all), out);
            }
        }
    }
}

/// Makes the mailbox `local@domain`, or gives it a new password. `again`: it is made already, and whether all its keys
/// end. Without it the mailbox is to be made; one that the server has already gets a new password and nothing the old
/// one opened goes on.
pub(crate) fn run(services: &Services, target: &Target, domain: &str, local: &str, again: Option<bool>, limits: &Limits) -> (Result<Option<Secret>, Words>, Option<Box<Ended>>) {
    let access = MailAccess { ssh: services.ssh.as_ref(), target, limits };
    match access.new_password(&format!("{local}@{domain}"), again == Some(false)) {
        Ok((secret, ended)) => (Ok(Some(secret)), Some(Box::new(ended))),
        Err(off) if again.is_none() && off.why.key == GONE => (stalwart_ssh::create_mailbox(services.ssh.as_ref(), target, domain, local, None, limits), None),
        Err(off) => (Err(off.why), None),
    }
}

/// The question: what the new password ends.
pub(crate) fn sheet(app: &RefAny, ask: &Ask) -> (&'static str, Dom) {
    let rows = vec![
        plain(&t_args("azworkspace-password-new-ask", &[("address", Arg::from(ask.address.as_str()))])),
        switch(app, "workspace-password-all", &t("azworkspace-password-new-all"), ask.all, Act::Password(PasswordAct::Switch), true),
        controls(vec![
            button(app, "azworkspace-cancel", "workspace-sheet-close", Act::CloseSheet),
            primary(app, "azworkspace-password-new-go", "workspace-password-new-go", Act::Password(PasswordAct::Go)),
        ]),
    ];
    ("azworkspace-mailbox-new-password", pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

/// What ended, one line for each kind, and what is still open.
pub(crate) fn ended_words(ended: &Ended) -> Vec<(Level, Words)> {
    let mut lines = if ended.unsure { Vec::new() } else { vec![(Level::Ok, Words::new("azworkspace-password-ended-sessions"))] };
    for (count, key) in [
        (ended.app_passwords, "azworkspace-password-ended-apps"),
        (ended.api_keys, "azworkspace-password-ended-keys"),
        (ended.passkeys, "azworkspace-password-ended-passkeys"),
        (ended.programs, "azworkspace-password-ended-programs"),
        (ended.notices, "azworkspace-password-ended-notices"),
        (ended.kept, "azworkspace-password-kept"),
    ] {
        if count > 0 {
            lines.push((Level::Ok, Words::new(key).arg("count", count)));
        }
    }
    lines.extend(ended.open.iter().map(|words| (Level::Warn, words.clone())));
    lines
}

/// The lines of [`ended_words`] for the sheet with the password.
pub(crate) fn ended_lines(ended: &Ended) -> Dom {
    let rows = ended_words(ended).iter().map(|(level, words)| pieces::flex_row("gap: 8px; align-items: center;", vec![dot(*level), plain(&say(words))])).collect();
    pieces::column("gap: 4px; min-width: 0px;", rows).with_id("workspace-password-ended")
}

#[cfg(test)]
#[path = "ws_password_test.rs"]
mod ws_password_test;
