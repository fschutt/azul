//! What the move of the DNS to Cloudflare looks like: the card on the names page of a domain, and the
//! sheet that lies over the page. One content for both forms: a phone draws the sheet as a bottom
//! sheet, a desktop as a dialog.
//!
//! The sheet has one page for each `Phase` of `ws_move_dns`: what happens and the key, the table of
//! the old lines against what Cloudflare holds (with the box for a pasted zone file), the page that
//! says what is added, the page of DNSSEC and the two new name servers, the wait, the check of every
//! line at the new servers, the end, and the way back. A page that does something at Cloudflare says
//! what, in words, before its one button.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    checks::Level,
    dns_records::State,
    move_dns::{Dnssec, Row, RowState, Step as CoreStep, Wait},
    words::Words,
};

use crate::{
    ws::{Field, Ws},
    ws_actions::Act,
    ws_group_sheets::said,
    ws_look::{self, button, button_text, card, code, controls, heading, idle_button, line_row, muted, plain, primary, primary_text, say, secret_field},
    ws_move_dns::{act, MoveAct, Phase, ROWS_SHOWN},
};

/// The sheets of the move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MoveSheet {
    /// Every page of the move.
    Run,
}

/// The name of a sheet for the state op.
pub(crate) fn name(sheet: &MoveSheet) -> &'static str {
    match sheet {
        MoveSheet::Run => "move",
    }
}

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &MoveSheet) -> (&'static str, Dom) {
    match sheet {
        MoveSheet::Run => ("azworkspace-move-title", body(ws, app)),
    }
}

fn arg(text: &str) -> Arg {
    Arg::from(text)
}

fn body(ws: &Ws, app: &RefAny) -> Dom {
    let ui = &ws.mover;
    let mut children = vec![muted(&t_args("azworkspace-move-domain", &[("domain", arg(&ui.domain))])).with_id("workspace-move-domain")];
    children.extend(said(ws));
    if let Some((n, key)) = step_of(ui.phase) {
        children.push(muted(&t_args("azworkspace-move-stepline", &[("n", Arg::from(n)), ("total", Arg::from(STEPS)), ("name", Arg::from(t(key).as_str()))])).with_id("workspace-move-stepline"));
    }
    if let Some(why) = &ui.problem {
        children.push(line_row("workspace-move-problem", Level::Warn, "", &say(why), Vec::new()));
    }
    match ui.phase {
        Phase::Idle => {}
        Phase::Opening => children.push(muted(&t("azworkspace-move-opening")).with_id("workspace-move-opening")),
        Phase::Intro => children.extend(intro(ws, app)),
        Phase::Starting => children.push(muted(&t("azworkspace-move-starting")).with_id("workspace-move-starting")),
        Phase::Accounts => children.extend(accounts(ws, app)),
        Phase::Review => children.extend(review(ws, app)),
        Phase::ConfirmCopy => children.extend(confirm_copy(ws, app)),
        Phase::Copying => children.push(muted(&t("azworkspace-move-copying")).with_id("workspace-move-copying")),
        Phase::Servers => children.extend(servers(ws, app)),
        Phase::Waiting => children.extend(waiting(ws, app)),
        Phase::Verify => children.extend(verify(ws, app)),
        Phase::Done => children.extend(done(ws, app)),
        Phase::ConfirmBack => children.extend(confirm_back(ws, app)),
        Phase::Back => children.extend(back(ws, app)),
    }
    pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", children).with_id("workspace-move-sheet")
}

/// How many steps the strip has.
const STEPS: usize = 4;

/// The step of a page: its number and the key of its name. The pages before and after the four have none.
fn step_of(phase: Phase) -> Option<(usize, &'static str)> {
    match phase {
        Phase::Review | Phase::ConfirmCopy | Phase::Copying => Some((1, "azworkspace-move-step-lines")),
        Phase::Servers => Some((2, "azworkspace-move-step-servers")),
        Phase::Waiting => Some((3, "azworkspace-move-step-wait")),
        Phase::Verify => Some((4, "azworkspace-move-step-check")),
        _ => None,
    }
}

/// The button that shuts the sheet.
fn close(app: &RefAny) -> Dom {
    button(app, "azworkspace-close", "workspace-move-close", act(MoveAct::Close))
}

/// A line of a list with a bullet.
fn bullet(id: &str, text: &str) -> Dom {
    pieces::flex_row(
        "gap: 8px; align-items: flex-start; min-width: 0px;",
        vec![pieces::block("font-size: 13px;", pieces::text("•")), pieces::block("font-size: 13px; flex-grow: 1; min-width: 0px;", pieces::text(text))],
    )
    .with_id(id)
}

/// A button that works, or one that says why it does not work now.
fn when(app: &RefAny, on: bool, main: bool, label: &str, id: &str, a: MoveAct, reason: &str) -> Dom {
    match (on, main) {
        (false, _) => idle_button(app, label, id, act(a), reason),
        (true, true) => primary(app, label, id, act(a)),
        (true, false) => button(app, label, id, act(a)),
    }
}

// ---- before the table ----

/// What happens, what the app never does, and the key.
fn intro(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let ui = &ws.mover;
    let domain = ui.domain.as_str();
    let say_with = |key: &str| t_args(key, &[("domain", arg(domain))]);
    let mut out = vec![plain(&say_with("azworkspace-move-intro-lead")).with_id("workspace-move-lead")];
    out.push(heading(&t("azworkspace-move-does-title")));
    for (index, key) in ["azworkspace-move-does-zone", "azworkspace-move-does-read", "azworkspace-move-does-copy"].into_iter().enumerate() {
        out.push(bullet(&format!("workspace-move-does-{index}"), &say_with(key)));
    }
    out.push(heading(&t("azworkspace-move-never-title")));
    for (index, key) in ["azworkspace-move-never-switch", "azworkspace-move-never-delete", "azworkspace-move-never-key"].into_iter().enumerate() {
        out.push(bullet(&format!("workspace-move-never-{index}"), &say_with(key)));
    }
    if ui.key_kept {
        out.push(muted(&t("azworkspace-move-key-kept")).with_id("workspace-move-key-kept"));
    } else {
        out.push(muted(&t("azworkspace-move-key-where")));
        out.push(secret_field(app, Field::MoveKey, &ws.drafts.move_key.0, "azworkspace-move-key", "azworkspace-move-key-placeholder", "workspace-move-key", "gap: 3px; max-width: 420px;"));
    }
    let start = if ws.running > 0 {
        idle_button(app, "azworkspace-move-start", "workspace-move-start", act(MoveAct::Start), "azworkspace-busy")
    } else {
        primary(app, "azworkspace-move-start", "workspace-move-start", act(MoveAct::Start))
    };
    out.push(controls(vec![start, close(app)]));
    out
}

/// The accounts of the key: one button each.
fn accounts(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let mut out = vec![plain(&t("azworkspace-move-accounts-lead")).with_id("workspace-move-accounts")];
    for (index, account) in ws.mover.accounts.iter().enumerate() {
        out.push(button_text(app, &account.name, &format!("workspace-move-account-{index}"), act(MoveAct::Pick(index))));
    }
    out.push(controls(vec![close(app)]));
    out
}

// ---- the table ----

/// The level and the key of the word for a state of a row.
fn state_of(state: RowState) -> (Level, &'static str) {
    match state {
        RowState::Copied => (Level::Ok, "azworkspace-move-state-copied"),
        RowState::ToCopy => (Level::Warn, "azworkspace-move-state-to-copy"),
        RowState::Different => (Level::Warn, "azworkspace-move-state-different"),
        RowState::CannotCopy => (Level::Fail, "azworkspace-move-state-cannot"),
        RowState::OnlyCloudflare => (Level::Ok, "azworkspace-move-state-only-cloudflare"),
    }
}

/// One row: the name and the type, the old value, and what stands at Cloudflare.
fn table_row(index: usize, row: &Row) -> Dom {
    let (level, key) = state_of(row.state);
    let mut text = row.old.clone();
    if text.is_empty() {
        text = row.cloudflare.join(" | ");
    } else if row.state == RowState::Different {
        text = format!("{text}   {}", t_args("azworkspace-move-row-holds", &[("value", Arg::from(row.cloudflare.join(" | ").as_str()))]));
    }
    if let Some(why) = &row.why {
        text = format!("{text}   {}", say(&why.words()));
    }
    let source = format!("{}  {}", row.name, row.kind);
    let mut end = vec![muted(&t(key))];
    if row.alias {
        end.push(muted(&t("azworkspace-move-row-alias")));
    }
    line_row(&format!("workspace-move-row-{index}"), level, &source, &text, end)
}

/// What was found at the old servers, in one line.
fn scan_row(ws: &Ws) -> Option<Dom> {
    match ws.mover.scan.as_ref()? {
        Ok(report) => {
            let words = Words::new("azworkspace-move-scan-found").arg("found", report.found).arg("unreadable", report.unreadable).arg("failed", report.could_not_ask);
            let level = if report.could_not_ask > 0 { Level::Warn } else { Level::Ok };
            Some(line_row("workspace-move-scan", level, "", &say(&words), Vec::new()))
        }
        Err(why) => Some(line_row("workspace-move-scan", Level::Warn, "", &say(why), Vec::new())),
    }
}

/// The table, the paste box, and the buttons of the first step.
fn review(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let ui = &ws.mover;
    let mut out = Vec::new();
    out.extend(scan_row(ws));
    if let Some(table) = &ui.review {
        let count = |state: RowState| table.count(state);
        out.push(
            muted(&t_args(
                "azworkspace-move-counts",
                &[
                    ("copied", Arg::from(count(RowState::Copied))),
                    ("tocopy", Arg::from(count(RowState::ToCopy))),
                    ("different", Arg::from(count(RowState::Different))),
                    ("cannot", Arg::from(count(RowState::CannotCopy))),
                    ("only", Arg::from(count(RowState::OnlyCloudflare))),
                ],
            ))
            .with_id("workspace-move-counts"),
        );
        let rows: Vec<Dom> = table.rows.iter().take(ROWS_SHOWN).enumerate().map(|(index, row)| table_row(index, row)).collect();
        out.push(pieces::column("gap: 6px; min-width: 0px;", rows).with_id("workspace-move-table"));
        let more = table.rows.len().saturating_sub(ROWS_SHOWN);
        if more > 0 {
            out.push(muted(&t_args("azworkspace-move-rows-more", &[("count", Arg::from(more))])).with_id("workspace-move-rows-more"));
        }
    }
    if let Some(Ok(report)) = &ui.copied {
        let level = if report.refused > 0 { Level::Warn } else { Level::Ok };
        let words = Words::new("azworkspace-move-copied").arg("added", report.added).arg("sent", report.sent).arg("refused", report.refused);
        out.push(line_row("workspace-move-copied", level, "", &say(&words), Vec::new()));
    }
    if let Some(dnssec) = &ui.dnssec {
        out.push(line_row("workspace-move-dnssec", dnssec_level(dnssec), "DNSSEC", &say(&dnssec.words()), Vec::new()));
    }
    out.push(heading(&t("azworkspace-move-paste-title")));
    out.push(muted(&t("azworkspace-move-paste-lead")));
    out.push(ws_look::area(app, Field::MoveFile, &ws.drafts.move_file, "azworkspace-move-paste-label", "azworkspace-move-paste-placeholder", "workspace-move-paste"));
    if let Some(file) = &ui.file {
        let words = Words::new("azworkspace-move-file-read").arg("lines", file.lines).arg("cannot", file.cannot);
        out.push(line_row("workspace-move-file", if file.cannot > 0 { Level::Warn } else { Level::Ok }, "", &say(&words), Vec::new()));
        if let Some(cap) = &file.cap {
            out.push(muted(&say(cap)));
        }
    }
    let idle = ws.running > 0;
    let to_copy = ui.to_copy();
    let ready = ui.ready();
    let mut row = vec![
        when(app, !idle, false, "azworkspace-move-paste-read", "workspace-move-paste-read", MoveAct::Paste, "azworkspace-busy"),
        when(app, !idle, false, "azworkspace-move-check", "workspace-move-check", MoveAct::CheckAgain, "azworkspace-busy"),
    ];
    if to_copy > 0 {
        row.push(if idle {
            idle_button(app, "azworkspace-move-copy", "workspace-move-copy", act(MoveAct::AskCopy), "azworkspace-busy")
        } else {
            primary_text(app, &t_args("azworkspace-move-copy-count", &[("count", Arg::from(to_copy))]), "workspace-move-copy", act(MoveAct::AskCopy))
        });
    }
    let next_reason = if idle { "azworkspace-busy" } else { "azworkspace-move-not-ready" };
    row.push(when(app, !idle && ready.is_ok(), to_copy == 0, "azworkspace-move-next", "workspace-move-next", MoveAct::ToServers, next_reason));
    row.push(close(app));
    out.push(controls(row));
    if let (Err(why), false) = (&ready, idle) {
        out.push(muted(&say(why)).with_id("workspace-move-not-ready"));
    }
    out
}

/// The page that says what is added, and where. One button adds it.
fn confirm_copy(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let ui = &ws.mover;
    let count = ui.to_copy();
    let with = |key: &str| t_args(key, &[("domain", arg(&ui.domain)), ("count", Arg::from(count))]);
    let mut out = vec![heading(&with("azworkspace-move-confirm-title"))];
    for (index, key) in ["azworkspace-move-confirm-what", "azworkspace-move-confirm-dns-only", "azworkspace-move-confirm-left-alone", "azworkspace-move-confirm-no-change"].into_iter().enumerate() {
        out.push(bullet(&format!("workspace-move-confirm-{index}"), &with(key)));
    }
    let go = if ws.running > 0 {
        idle_button(app, "azworkspace-move-copy", "workspace-move-copy-go", act(MoveAct::Copy), "azworkspace-busy")
    } else {
        primary_text(app, &with("azworkspace-move-confirm-go"), "workspace-move-copy-go", act(MoveAct::Copy))
    };
    out.push(controls(vec![go, button(app, "azworkspace-move-cancel", "workspace-move-cancel", act(MoveAct::BackToReview))]));
    out
}

// ---- the name servers ----

/// A name server to copy: its name, and a button that puts the name on the clipboard.
fn server_row(app: &RefAny, prefix: &str, index: usize, host: &str) -> Dom {
    pieces::flex_row(
        "gap: 10px; align-items: center; min-width: 0px;",
        vec![pieces::block("flex-grow: 1; min-width: 0px;", code(host)), button(app, "azworkspace-copy", &format!("workspace-move-{prefix}-copy-{index}"), Act::CopyText(host.to_string()))],
    )
    .with_id(format!("workspace-move-{prefix}-{index}").as_str())
}

/// The level of what the registry holds about DNSSEC.
fn dnssec_level(dnssec: &Dnssec) -> Level {
    match dnssec {
        Dnssec::Off => Level::Ok,
        Dnssec::On(_) => Level::Fail,
        Dnssec::Unknown(_) => Level::Warn,
    }
}

/// The two new name servers, with their copy buttons.
fn new_servers(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    ws.mover.new_servers().iter().enumerate().map(|(index, host)| server_row(app, "new", index, host)).collect()
}

/// DNSSEC, the two name servers to enter at the seller, and "I changed them".
fn servers(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let ui = &ws.mover;
    let mut out = Vec::new();
    if let Some(dnssec) = &ui.dnssec {
        out.push(line_row("workspace-move-dnssec", dnssec_level(dnssec), "DNSSEC", &say(&dnssec.words()), Vec::new()));
    }
    out.push(plain(&t_args("azworkspace-move-servers-lead", &[("domain", arg(&ui.domain))])).with_id("workspace-move-servers-lead"));
    out.extend(new_servers(ws, app));
    out.push(muted(&t("azworkspace-move-servers-only")));
    let old = ui.old_servers();
    if !old.is_empty() {
        out.push(heading(&t("azworkspace-move-old-title")));
        out.push(muted(&t("azworkspace-move-old-lead")));
        out.extend(old.iter().enumerate().map(|(index, host)| server_row(app, "old", index, host)));
    }
    let idle = ws.running > 0;
    let ready = ui.ready();
    out.push(muted(&t("azworkspace-move-switched-note")).with_id("workspace-move-switched-note"));
    let reason = if idle { "azworkspace-busy" } else { "azworkspace-move-not-ready" };
    out.push(controls(vec![
        when(app, !idle && ready.is_ok(), true, "azworkspace-move-switched", "workspace-move-switched", MoveAct::Switched, reason),
        when(app, !idle, false, "azworkspace-move-check", "workspace-move-check", MoveAct::CheckAgain, "azworkspace-busy"),
        when(app, !idle, false, "azworkspace-move-to-lines", "workspace-move-to-lines", MoveAct::BackToReview, "azworkspace-busy"),
        close(app),
    ]));
    if let (Err(why), false) = (&ready, idle) {
        out.push(muted(&say(why)).with_id("workspace-move-not-ready"));
    }
    out
}

// ---- the wait ----

/// The level of what the last look at the registry found.
fn wait_level(wait: &Wait) -> Level {
    match wait {
        Wait::Active | Wait::New { .. } => Level::Ok,
        Wait::Old { .. } | Wait::Mixed { .. } | Wait::CouldNotAsk(_) | Wait::Trouble(_) => Level::Warn,
        Wait::Other { .. } => Level::Fail,
    }
}

/// A field for a new key, when no key is in the key store.
fn key_box(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    if ws.mover.key_kept {
        return Vec::new();
    }
    let idle = ws.running > 0;
    vec![
        muted(&t("azworkspace-move-key-lost")).with_id("workspace-move-key-lost"),
        secret_field(app, Field::MoveKey, &ws.drafts.move_key.0, "azworkspace-move-key", "azworkspace-move-key-placeholder", "workspace-move-key", "gap: 3px; max-width: 420px;"),
        controls(vec![when(app, !idle, false, "azworkspace-move-key-save", "workspace-move-key-save", MoveAct::SaveKey, "azworkspace-busy")]),
    ]
}

/// The look at the registry, until Cloudflare says active.
fn waiting(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let ui = &ws.mover;
    let mut out = Vec::new();
    match &ui.wait {
        Some(wait) => out.push(line_row("workspace-move-wait", wait_level(wait), "", &say(&wait.words()), Vec::new())),
        None => out.push(muted(&t("azworkspace-move-wait-looking")).with_id("workspace-move-wait-looking")),
    }
    out.push(muted(&t("azworkspace-move-wait-note")).with_id("workspace-move-wait-note"));
    out.push(heading(&t("azworkspace-move-wait-servers")));
    out.extend(new_servers(ws, app));
    out.extend(key_box(ws, app));
    let idle = ws.running > 0;
    out.push(controls(vec![
        when(app, !idle, true, "azworkspace-move-look", "workspace-move-look", MoveAct::Look, "azworkspace-busy"),
        when(app, !idle, false, "azworkspace-move-back", "workspace-move-back", MoveAct::AskBack, "azworkspace-busy"),
        close(app),
    ]));
    out
}

// ---- the check ----

/// The level and the key of the word for what one line of the check found.
fn check_of(state: &State) -> (Level, &'static str) {
    match state {
        State::Found => (Level::Ok, "azworkspace-row-ok"),
        State::Missing => (Level::Fail, "azworkspace-row-missing"),
        State::Wrong(_) => (Level::Warn, "azworkspace-row-change"),
        State::CouldNotAsk | State::Waiting => (Level::Warn, "azworkspace-row-could-not-ask"),
    }
}

/// Every line asked at the new name servers.
fn verify(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let ui = &ws.mover;
    let mut out = vec![plain(&t("azworkspace-move-verify-lead")).with_id("workspace-move-verify-lead")];
    match &ui.verification {
        None => out.push(muted(&t("azworkspace-move-verifying")).with_id("workspace-move-verifying")),
        Some(verification) => {
            let rows: Vec<Dom> = verification
                .rows
                .iter()
                .take(ROWS_SHOWN)
                .enumerate()
                .map(|(index, row)| {
                    let (level, key) = check_of(&row.state);
                    line_row(&format!("workspace-move-check-{index}"), level, &format!("{}  {}", row.name, row.kind), &row.value, vec![muted(&t(key))])
                })
                .collect();
            out.push(pieces::column("gap: 6px; min-width: 0px;", rows).with_id("workspace-move-checks"));
            let more = verification.rows.len().saturating_sub(ROWS_SHOWN);
            if more > 0 {
                out.push(muted(&t_args("azworkspace-move-rows-more", &[("count", Arg::from(more))])).with_id("workspace-move-rows-more"));
            }
        }
    }
    out.extend(key_box(ws, app));
    let idle = ws.running > 0;
    out.push(controls(vec![
        when(app, !idle, true, "azworkspace-move-check", "workspace-move-verify", MoveAct::Verify, "azworkspace-busy"),
        when(app, !idle, false, "azworkspace-move-back", "workspace-move-back", MoveAct::AskBack, "azworkspace-busy"),
        close(app),
    ]));
    out
}

// ---- the end ----

/// Cloudflare looks after the DNS.
fn done(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let domain = ws.mover.domain.as_str();
    let with = |key: &str| t_args(key, &[("domain", arg(domain))]);
    let mut out = vec![line_row("workspace-move-done", Level::Ok, "", &with("azworkspace-move-done"), Vec::new())];
    for (index, key) in ["azworkspace-move-done-old", "azworkspace-move-done-zone", "azworkspace-move-done-lines"].into_iter().enumerate() {
        out.push(bullet(&format!("workspace-move-done-{index}"), &with(key)));
    }
    out.push(controls(vec![button(app, "azworkspace-move-back", "workspace-move-back", act(MoveAct::AskBack)), close(app)]));
    out
}

/// What "Go back" does.
fn confirm_back(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let ui = &ws.mover;
    let with = |key: &str| t_args(key, &[("domain", arg(&ui.domain))]);
    let mut out = vec![heading(&with("azworkspace-move-back-title"))];
    for (index, key) in ["azworkspace-move-back-what", "azworkspace-move-back-manual", "azworkspace-move-back-zone", "azworkspace-move-back-wait"].into_iter().enumerate() {
        out.push(bullet(&format!("workspace-move-back-{index}"), &with(key)));
    }
    let go = if ws.running > 0 {
        idle_button(app, "azworkspace-move-back-go", "workspace-move-back-go", act(MoveAct::Back), "azworkspace-busy")
    } else {
        ws_look::danger(app, "azworkspace-move-back-go", "workspace-move-back-go", act(MoveAct::Back))
    };
    out.push(controls(vec![go, button(app, "azworkspace-move-cancel", "workspace-move-cancel", act(MoveAct::CancelBack))]));
    out
}

/// The old name servers, to put back at the seller.
fn back(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let ui = &ws.mover;
    let mut out = vec![plain(&t_args("azworkspace-move-gone-lead", &[("domain", arg(&ui.domain))])).with_id("workspace-move-gone-lead")];
    let old = ui.old_servers();
    if old.is_empty() {
        out.push(muted(&t("azworkspace-move-gone-none")).with_id("workspace-move-gone-none"));
    }
    out.extend(old.iter().enumerate().map(|(index, host)| server_row(app, "old", index, host)));
    out.push(muted(&t("azworkspace-move-gone-note")));
    out.push(controls(vec![when(app, ws.running == 0, false, "azworkspace-move-again", "workspace-move-again", MoveAct::Again, "azworkspace-busy"), close(app)]));
    out
}

// ---- the card ----

/// What the card says about a move that is known.
fn state_key(step: CoreStep) -> &'static str {
    match step {
        CoreStep::Copy | CoreStep::Review => "azworkspace-move-card-lines",
        CoreStep::NameServers => "azworkspace-move-card-servers",
        CoreStep::Wait => "azworkspace-move-card-wait",
        CoreStep::Verify => "azworkspace-move-card-verify",
        CoreStep::Done => "azworkspace-move-card-done",
        CoreStep::GoneBack => "azworkspace-move-card-gone",
    }
}

/// The card on the names page of a domain whose names are not at Cloudflare: what the move is, and
/// the button that opens it. A move that is known says where it stands.
pub(crate) fn card_of(ws: &Ws, app: &RefAny, domain: &str) -> Option<Dom> {
    if !crate::ws_move_dns::offered(ws, domain) {
        return None;
    }
    let mut rows = vec![heading(&t("azworkspace-move-card-title")), plain(&t_args("azworkspace-move-card-lead", &[("domain", arg(domain))]))];
    let step = ws.mover.known.get(domain).copied();
    if let Some(step) = step {
        rows.push(muted(&t(state_key(step))).with_id("workspace-move-card-state"));
    }
    let open = Act::Move(MoveAct::Open(domain.to_string()));
    let label = if step.is_some() { "azworkspace-move-card-open" } else { "azworkspace-move-card-start" };
    let id = if step.is_some() { "workspace-move-card-open" } else { "workspace-move-card-start" };
    rows.push(controls(vec![if step.is_some() { button(app, label, id, open) } else { primary(app, label, id, open) }]));
    Some(card("workspace-move-card", rows))
}

#[cfg(test)]
#[path = "ws_move_dns_sheets_test.rs"]
mod tests;
