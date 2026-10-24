//! The secrets store screen: where the passwords and keys of the system are kept encrypted, the
//! key on this computer that opens them, and the recovery key. A new store is made on this
//! computer, or an existing one (a git address or a folder) is used; either way the key on this
//! computer is made by azctl and its private half, the recovery key, comes back as data once: it
//! opens in a step of its own (crate::recovery) to copy or save, never in a progress panel or a
//! log, and the day the person ticks "I stored it" is what the checklist remembers.

use azul::prelude::*;

use super::calls::SetupCall;
use super::{
    always, field, plan_call, recovery_kept, refuse, screen_button, screen_primary, state_note, status_doc,
    status_only, store_status, stored_badge, submit_call, SetupAct, SetupAction, SetupScreen,
};
use crate::l10n::{t, t_args, tr, Arg};
use crate::ui::{card_help, facts_dom, form_row, note, quiet, text, vcol, Tone};
use crate::AzCtl;

/// The screen's id.
pub const ID: &str = "store";

static ACTIONS: [SetupAction; 2] = [
    SetupAction {
        label: super::SECRETS_INIT,
        words: "azctl-setup-job-secrets-init",
        secret: None,
        long: false,
    },
    SetupAction {
        label: "setup config-set",
        words: "azctl-setup-job-config-set",
        secret: None,
        long: false,
    },
];

/// The secrets store's screen.
#[must_use]
pub fn screen() -> SetupScreen {
    SetupScreen { id: ID, shown: always, fetches: status_only, view, act, actions: &ACTIONS }
}

/// Whether `place` can be a secrets store: a git address (`git@host:path`, `ssh://`, `https://`)
/// or a folder (an absolute path).
#[must_use]
pub fn store_place_ok(place: &str) -> bool {
    let p = place.trim();
    !p.is_empty()
        && !p.contains(char::is_whitespace)
        && (p.starts_with('/')
            || p.starts_with("~/")
            || p.starts_with("ssh://")
            || p.starts_with("https://")
            || (p.starts_with("git@") && p.contains(':'))
            || (p.len() > 2 && p.as_bytes()[1] == b':' && p.as_bytes()[0].is_ascii_alphabetic()))
}

fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let doc = status_doc(s);
    let kept = recovery_kept(s);
    let mut state = vcol("min-width: 0px;", Vec::new());
    if let Some(d) = doc {
        state.add_child(facts_dom(vec![
            ("azctl-setup-store-where", text(crate::ui::or_dash(d.secrets.repo.as_deref()))),
            ("azctl-setup-store-key-here", stored_badge(d.secrets.identity)),
            ("azctl-setup-store-keys", text(d.secrets.recipients.to_string())),
            (
                "azctl-setup-store-recovery-kept",
                text(kept.clone().unwrap_or_else(|| t("azctl-word-no"))),
            ),
        ]));
    }
    state.add_child(state_note(&store_status(doc, kept.as_deref())));
    col.add_child(card_help("azctl-setup-store-card", "azctl-setup-store-card-tip", Vec::new(), state));

    let Some(d) = doc else { return };
    if d.secrets.repo.is_none() {
        // no store yet: make one here, or name the one there is
        col.add_child(card_help(
            "azctl-setup-store-new",
            "azctl-setup-store-new-tip",
            Vec::new(),
            vcol(
                "min-width: 0px;",
                vec![
                    quiet(tr("azctl-setup-store-new-text")),
                    form_row(vec![screen_primary(
                        "azctl-setup-store-make",
                        "setup-store-make",
                        app,
                        SetupAct::new(ID, "make"),
                    )]),
                ],
            ),
        ));
        col.add_child(card_help(
            "azctl-setup-store-existing",
            "azctl-setup-store-existing-tip",
            Vec::new(),
            vcol(
                "min-width: 0px;",
                vec![form_row(vec![
                    field(s, app, "store.place", "azctl-setup-store-place", "git@host:azlin-secrets.git", 360.0),
                    screen_button("azctl-setup-store-use", "setup-store-use", app, SetupAct::new(ID, "use")),
                ])],
            ),
        ));
        return;
    }
    if !d.secrets.identity {
        // a store, but no key here: make this computer's key
        col.add_child(card_help(
            "azctl-setup-store-this",
            "azctl-setup-store-this-tip",
            Vec::new(),
            vcol(
                "min-width: 0px;",
                vec![
                    note(tr("azctl-setup-store-this-text"), Tone::Warn),
                    form_row(vec![screen_primary(
                        "azctl-setup-store-this-go",
                        "setup-store-this",
                        app,
                        SetupAct::new(ID, "this"),
                    )]),
                ],
            ),
        ));
        return;
    }
    // the recovery key: shown once when the key was made; here the person says they keep it
    let mut recovery = vcol("min-width: 0px;", vec![quiet(tr("azctl-setup-store-recovery-text"))]);
    match &kept {
        Some(day) => recovery.add_child(note(
            t_args("azctl-setup-store-recovery-done", &[("day", Arg::from(day.as_str()))]),
            Tone::Ok,
        )),
        None => recovery.add_child(form_row(vec![screen_button(
            "azctl-setup-store-kept",
            "setup-store-kept",
            app,
            SetupAct::new(ID, "kept"),
        )])),
    }
    col.add_child(card_help("azctl-setup-store-recovery-card", "azctl-setup-store-recovery-card-tip", Vec::new(), recovery));
}

fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: &SetupAct) {
    match a.action {
        "make" => plan_call(app, s, info, &SetupCall::SecretsInit { local: true, dry_run: true }),
        "this" => plan_call(app, s, info, &SetupCall::SecretsInit { local: false, dry_run: true }),
        "use" => {
            let place = s.setup.forms.get("store.place").trim().to_string();
            if !store_place_ok(&place) {
                refuse(s, &t("azctl-setup-store-bad-place"));
                return;
            }
            submit_call(app, s, info, &SetupCall::ConfigSet { key: "secrets.repo".to_string(), value: place });
        }
        "kept" => {
            super::recovery_closed(s, info, "");
            s.say(t("azctl-setup-store-kept-noted"));
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "../tests/setup_store_tests.rs"]
mod tests;
