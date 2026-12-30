//! The password of a mailbox: the question before a new one is made, the work on the server, and what ended with it.
//!
//! The server does the work after a signed order ([`azworkspace_core::server_orders::mail`]): open sessions, signed-in programs and the notices of new
//! mail always end; app passwords, API keys and passkeys end unless the admin keeps them.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{checks::Level, server_orders::mail::{EndedSignIns, Others}, words::Words};

use crate::{
    ws::{Sheet, Ws},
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
            if let Some((local, domain)) = ask.address.split_once('@').filter(|_| ws.workspace.person(&ask.address).is_some()) {
                let others = if ask.all { Others::End } else { Others::Keep };
                ws_actions::make_mailbox(ws, domain, local, Asked::NewPassword(others), out);
            }
        }
    }
}

/// What the mail server is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    /// The mailbox is to be there. One that the server has already gets a new password, and nothing the old one opened goes on.
    Mailbox,
    /// A mailbox that is there gets a new password.
    NewPassword(Others),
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
pub(crate) fn ended_words(ended: &EndedSignIns) -> Vec<(Level, Words)> {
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
pub(crate) fn ended_lines(ended: &EndedSignIns) -> Dom {
    let rows = ended_words(ended).iter().map(|(level, words)| pieces::flex_row("gap: 8px; align-items: center;", vec![dot(*level), plain(&say(words))])).collect();
    pieces::column("gap: 4px; min-width: 0px;", rows).with_id("workspace-password-ended")
}

#[cfg(test)]
#[path = "ws_password_test.rs"]
mod ws_password_test;
