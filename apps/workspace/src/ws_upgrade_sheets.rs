//! What the upgrade of the mail server looks like: the card on the Versions tab of a server, and
//! the sheet that lies over the tab. One content for both forms: a phone draws the sheet as a
//! bottom sheet, a desktop as a dialog.
//!
//! The sheet has one page for each step of `ws_upgrade::Step`: the look at the server, the list of
//! what was found, the page that says what changes (the one button that starts the work is on it),
//! the steps while the server is at it, the way it ended, and the pages of the cases that go wrong:
//! a look that failed, and a server that is no longer watched.

use azul::{prelude::*, str::String as AzString};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    checks::Level,
    mail_upgrade::{Finish, Mark, UpStep, WELL},
    server_orders::program::Program,
    upgrade::{UpgradeCard, UpgradeState},
    words::Words,
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_group_sheets::said,
    ws_look::{self, button, controls, danger, grey_dot, heading, idle_button, line_row, muted, plain, primary, say},
    ws_runners_ui::switch,
    ws_upgrade::{act, Step, UpAct, UpUi, COPIES},
};

/// The sheets of the upgrade.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpSheet {
    /// The look, the list, the page that says what changes, the steps, the end.
    Run,
}

/// The name of a sheet for the state op.
pub(crate) fn name(sheet: &UpSheet) -> &'static str {
    match sheet {
        UpSheet::Run => "upgrade",
    }
}

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &UpSheet) -> (&'static str, Dom) {
    match sheet {
        UpSheet::Run => ("azworkspace-upgrade-title", body(ws, app)),
    }
}

/// The server of the sheet, with its address.
fn server_line(ws: &Ws, up: &UpUi) -> String {
    ws.workspace.server(&up.server).map_or_else(String::new, |server| format!("{}  ({})", server.name, server.host))
}

fn body(ws: &Ws, app: &RefAny) -> Dom {
    let up = &ws.upgrade;
    let mut children = vec![muted(&server_line(ws, up)).with_id("workspace-upgrade-server")];
    children.extend(said(ws));
    match &up.step {
        Step::Idle => {}
        Step::Looking => children.push(muted(&t("azworkspace-upgrade-looking")).with_id("workspace-upgrade-looking")),
        Step::Listed => children.extend(listed(app, up)),
        Step::Confirm => children.extend(confirm(app, ws, up)),
        Step::MayDelete => children.extend(may_delete(app)),
        Step::Running => children.extend(running(app, up)),
        Step::Ended => children.extend(ended(app, up)),
        Step::Failed(words) => children.extend(failed(app, words)),
        Step::Lost(words) => children.extend(lost(app, up, words)),
    }
    pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", children).with_id("workspace-upgrade-sheet")
}

/// The button that shuts the sheet.
fn close(app: &RefAny, label: &str) -> Dom {
    button(app, label, "workspace-upgrade-close", act(UpAct::Close))
}

// ---- the list ----

/// What the look found, as lines, and the button to go on.
fn listed(app: &RefAny, up: &UpUi) -> Vec<Dom> {
    let mut out = vec![plain(&t("azworkspace-upgrade-list-lead"))];
    for row in crate::ws_upgrade::rows(up) {
        let end = match row.id {
            "old-data" => vec![button(app, "azworkspace-groups-delete", "workspace-upgrade-delete-old", act(UpAct::AskDelete))],
            _ => Vec::new(),
        };
        out.push(line_row(&format!("workspace-upgrade-row-{}", row.id), row.level, "", &say(&row.words), end));
    }
    let mut buttons = Vec::new();
    if crate::ws_upgrade::can_start(up) {
        buttons.push(primary(app, "azworkspace-upgrade-continue", "workspace-upgrade-continue", act(UpAct::Ask)));
    }
    buttons.push(close(app, "azworkspace-close"));
    out.push(controls(buttons));
    out
}

// ---- what changes ----

/// A line of "what changes".
fn change(index: usize, words: &Words) -> Dom {
    pieces::flex_row(
        "gap: 8px; align-items: flex-start; min-width: 0px;",
        vec![pieces::block("font-size: 13px;", pieces::text("•")), pieces::block("font-size: 13px; flex-grow: 1; min-width: 0px;", pieces::text(say(words)))],
    )
    .with_id(format!("workspace-upgrade-change-{index}").as_str())
}

/// The page that says what changes, and the one button that starts the work.
fn confirm(app: &RefAny, ws: &Ws, up: &UpUi) -> Vec<Dom> {
    let from = match up.stand.as_ref().map(|stand| stand.program) {
        Some(Program::Is(version)) => version.to_string(),
        Some(Program::None | Program::Other | Program::NotKnown) | None => String::new(),
    };
    let to = up.target.map(|version| version.to_string()).unwrap_or_default();
    let mut out = vec![heading(&say(&Words::new("azworkspace-upgrade-confirm-title").arg("from", &from).arg("to", &to)))];
    let lines = [
        Words::new("azworkspace-upgrade-change-version").arg("from", &from).arg("to", &to),
        Words::new("azworkspace-upgrade-change-pause"),
        Words::new("azworkspace-upgrade-change-backup").arg("path", COPIES),
        Words::new("azworkspace-upgrade-change-rollback").arg("from", &from),
        Words::new("azworkspace-upgrade-change-once"),
    ];
    out.extend(lines.iter().enumerate().map(|(index, words)| change(index, words)));
    if let Some(url) = notes_url(ws, &up.server) {
        out.push(controls(vec![button(app, "azworkspace-versions-changed", "workspace-upgrade-notes", Act::OpenUrl(url))]));
    }
    if up.notes_first {
        out.push(plain(&t("azworkspace-upgrade-notes-first")).with_id("workspace-upgrade-notes-first"));
        out.push(switch(app, "workspace-upgrade-tick", &t("azworkspace-upgrade-tick"), up.ticked, act(UpAct::Tick), true));
    }
    let go = if up.notes_first && !up.ticked {
        idle_button(app, "azworkspace-upgrade-go", "workspace-upgrade-go", act(UpAct::Go), "azworkspace-upgrade-tick-first")
    } else {
        primary(app, "azworkspace-upgrade-go", "workspace-upgrade-go", act(UpAct::Go))
    };
    out.push(controls(vec![button(app, "azworkspace-upgrade-cancel", "workspace-upgrade-cancel", act(UpAct::BackToList)), go]));
    out
}

/// The question before the data of earlier upgrades go.
fn may_delete(app: &RefAny) -> Vec<Dom> {
    vec![
        plain(&t("azworkspace-upgrade-may-delete")),
        controls(vec![
            button(app, "azworkspace-upgrade-cancel", "workspace-upgrade-cancel", act(UpAct::BackToList)),
            danger(app, "azworkspace-groups-delete", "workspace-upgrade-delete-old-yes", act(UpAct::Delete)),
        ]),
    ]
}

/// The page of the release notes of the new version, when it is a page on GitHub.
fn notes_url(ws: &Ws, server: &str) -> Option<String> {
    crate::ws_upgrade::card_of(ws, server).and_then(|card| card.notes_url).filter(|url| url.starts_with("https://"))
}

// ---- the steps ----

/// One step of the work.
fn step_row(step: UpStep, mark: Option<&Mark>) -> Dom {
    let id = format!("workspace-upgrade-step-{}", step.name());
    let text = say(&step.words());
    match mark {
        None => pieces::flex_row("gap: 10px; align-items: center; padding: 8px 10px; opacity: 0.55; min-width: 0px;", vec![grey_dot(), plain(&text)]).with_id(id.as_str()),
        Some(Mark::Running) => pieces::flex_row(
            "gap: 10px; align-items: center; padding: 8px 10px; border: 1px solid rgba(127, 127, 127, 0.3); border-radius: 6px; min-width: 0px;",
            vec![
                Dom::create_icon(AzString::from("hourglass_empty")).with_css("font-size: 16px; flex-shrink: 0; width: 16px;"),
                pieces::block("font-size: 13px; font-weight: bold;", pieces::text(text)),
            ],
        )
        .with_id(id.as_str()),
        Some(Mark::Again(words)) => line_row(&id, Level::Warn, &text, &say(words), Vec::new()),
        Some(Mark::Done) => line_row(&id, Level::Ok, "", &text, Vec::new()),
        Some(Mark::Failed(words)) => line_row(&id, Level::Fail, &text, &say(words), Vec::new()),
    }
}

/// Which steps are shown.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown {
    /// Also those that are still to come, in grey.
    All,
    Reported,
}

fn steps(up: &UpUi, shown: Shown) -> Vec<Dom> {
    // after a step that failed the server goes back, and the steps after that one do not come
    let goes_back = up.steps.iter().any(|(step, _)| *step == UpStep::GoesBack);
    let mut order: Vec<UpStep> = if shown == Shown::All && !goes_back { WELL.to_vec() } else { Vec::new() };
    for (step, _) in &up.steps {
        if !order.contains(step) {
            order.push(*step);
        }
    }
    order.into_iter().map(|step| step_row(step, up.steps.iter().find(|(known, _)| *known == step).map(|(_, mark)| mark))).collect()
}

fn running(app: &RefAny, up: &UpUi) -> Vec<Dom> {
    let mut out = vec![plain(&t("azworkspace-upgrade-running-note")).with_id("workspace-upgrade-running")];
    out.extend(steps(up, Shown::All));
    out.push(controls(vec![close(app, "azworkspace-upgrade-hide")]));
    out
}

// ---- the end ----

/// How the work ended, in lines, and the steps under them.
fn ended(app: &RefAny, up: &UpUi) -> Vec<Dom> {
    let mut out = Vec::new();
    if let Some(finish) = &up.finish {
        let worse = finish.worse();
        let first = match finish {
            Finish::Upgraded { .. } => Level::Ok,
            Finish::WentBack { .. } if worse.is_empty() => Level::Warn,
            Finish::WentBack { .. } => Level::Fail,
        };
        for (index, words) in finish.why().iter().enumerate() {
            out.push(line_row(&format!("workspace-upgrade-why-{index}"), first, "", &say(words), Vec::new()));
        }
        for (index, words) in finish.lines().iter().enumerate() {
            let level = if index == 0 { first } else { Level::Ok };
            out.push(line_row(&format!("workspace-upgrade-finish-{index}"), level, "", &say(words), Vec::new()));
        }
        // the old version runs, and something is not as it was before
        for (index, words) in worse.iter().enumerate() {
            out.push(line_row(&format!("workspace-upgrade-differs-{index}"), Level::Fail, "", &say(words), Vec::new()));
        }
    }
    out.extend(steps(up, Shown::Reported));
    out.push(controls(vec![primary(app, "azworkspace-close", "workspace-upgrade-close", act(UpAct::Close))]));
    out
}

/// The look said no, or the upgrade did not begin. The mail server is as it was.
fn failed(app: &RefAny, words: &Words) -> Vec<Dom> {
    vec![
        line_row("workspace-upgrade-failed", Level::Fail, "", &say(words), Vec::new()),
        muted(&t("azworkspace-upgrade-nothing-changed")),
        controls(vec![primary(app, "azworkspace-upgrade-look-again", "workspace-upgrade-look", act(UpAct::Look)), close(app, "azworkspace-close")]),
    ]
}

/// The server is no longer watched, and goes on by itself.
fn lost(app: &RefAny, up: &UpUi, words: &Words) -> Vec<Dom> {
    let mut out = vec![line_row("workspace-upgrade-lost", Level::Warn, "", &say(words), Vec::new()), plain(&t("azworkspace-upgrade-lost-note"))];
    out.extend(steps(up, Shown::Reported));
    out.push(controls(vec![primary(app, "azworkspace-upgrade-look-server", "workspace-upgrade-look", act(UpAct::Look)), close(app, "azworkspace-close")]));
    out
}

// ---- the card ----

/// The card on the Versions tab of a server: the way into the upgrade.
pub(crate) fn card(ws: &Ws, app: &RefAny, server: &str, full: &UpgradeCard) -> Dom {
    let up = &ws.upgrade;
    let mut rows = vec![heading(&t("azworkspace-upgrade-card-title"))];
    if up.runs_on(server) {
        rows.push(line_row(&format!("workspace-upgrade-card-running-{server}"), Level::Warn, "", &t("azworkspace-upgrade-card-running"), Vec::new()));
        rows.push(controls(vec![primary(app, "azworkspace-upgrade-card-show", &format!("workspace-upgrade-show-{server}"), act(UpAct::Show))]));
    } else if up.pending.iter().any(|id| id == server) {
        rows.push(line_row(&format!("workspace-upgrade-card-pending-{server}"), Level::Warn, "", &t("azworkspace-upgrade-card-pending"), Vec::new()));
        rows.push(controls(vec![primary(app, "azworkspace-upgrade-card-look", &format!("workspace-upgrade-open-{server}"), act(UpAct::Open(server.to_string())))]));
    } else {
        let id = format!("workspace-upgrade-open-{server}");
        let open = act(UpAct::Open(server.to_string()));
        match full.state {
            UpgradeState::Available => {
                let newest = full.newest.as_ref().map(|newest| newest.tag.clone()).unwrap_or_default();
                rows.push(plain(&t_args("azworkspace-upgrade-card-available", &[("newest", Arg::from(newest.as_str()))])));
                rows.push(controls(vec![primary(app, "azworkspace-upgrade-card-open", &id, open)]));
            }
            UpgradeState::Current | UpgradeState::Ahead => {
                rows.push(muted(&t("azworkspace-upgrade-card-none")));
                rows.push(controls(vec![button(app, "azworkspace-upgrade-card-look", &id, open)]));
            }
            UpgradeState::Unknown => {
                rows.push(plain(&t("azworkspace-upgrade-card-unknown")));
                rows.push(controls(vec![button(app, "azworkspace-upgrade-card-look", &id, open)]));
            }
        }
    }
    ws_look::card(&format!("workspace-upgrade-card-{server}"), rows)
}

#[cfg(test)]
#[path = "ws_upgrade_sheets_test.rs"]
mod ws_upgrade_sheets_test;
