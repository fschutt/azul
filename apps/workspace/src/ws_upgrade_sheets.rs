//! What the upgrade of the mail server looks like: the card on the Versions tab of a server, and
//! the sheet that lies over the tab. One content for both forms: a phone draws the sheet as a
//! bottom sheet, a desktop as a dialog.
//!
//! The sheet has one page for each step of `ws_upgrade::Step`: the look at the server, the list of
//! what was found with the check of the room, the page that says what changes (the one button that
//! starts the work is on it), the steps while the work runs, the way it ended, and the pages of
//! the cases that go wrong: a look that failed, a connection that broke, an upgrade that was begun
//! and not ended (continue it, or go back).

use azul::{prelude::*, str::String as AzString};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    checks::Level,
    mail_check::{Checked, Found},
    upgrade::{parse_version, UpgradeCard, UpgradeState},
    upgrade_run::{new_server_ran, release_of_dir, Finish, Marker, Stage, UpStep},
    words::Words,
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_group_sheets::said,
    ws_look::{self, button, controls, danger, grey_dot, heading, idle_button, line_row, muted, plain, primary, say},
    ws_runners_ui::switch,
    ws_domains,
    ws_upgrade::{act, Mark, Plan, Step, Tested, UpAct, UpUi},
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

/// The steps an upgrade goes through, in order. The way back comes after one that failed.
static UPGRADE_STEPS: [UpStep; 10] = [UpStep::Preflight, UpStep::MailBefore, UpStep::Hold, UpStep::Stop, UpStep::Backup, UpStep::Replace, UpStep::Start, UpStep::Health, UpStep::MailAfter, UpStep::Open];

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &UpSheet) -> (&'static str, Dom) {
    match sheet {
        UpSheet::Run => ("azworkspace-upgrade-title", body(ws, app)),
    }
}

/// The name of the release a folder name stands for, as the user knows it (`v1.2.4`).
fn release_name(dir: &str) -> String {
    release_of_dir(dir).map_or_else(|| dir.to_string(), |release| release.stalwart)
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
        Step::Confirm(plan) => children.extend(confirm(app, ws, up, *plan)),
        Step::Running(plan) => children.extend(running(app, up, *plan)),
        Step::Ended(plan) => children.extend(ended(app, up, *plan)),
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
    if let Some(marker) = up.marker() {
        return unfinished(app, marker);
    }
    let mut out = vec![plain(&t("azworkspace-upgrade-list-lead"))];
    for row in crate::ws_upgrade::rows(up) {
        out.push(line_row(&format!("workspace-upgrade-row-{}", row.id), row.level, "", &say(&row.words), Vec::new()));
    }
    let mut buttons = Vec::new();
    if crate::ws_upgrade::can_start(up) {
        buttons.push(primary(app, "azworkspace-upgrade-continue", "workspace-upgrade-continue", act(UpAct::Ask(Plan::Upgrade))));
    }
    buttons.push(close(app, "azworkspace-close"));
    out.push(controls(buttons));
    out
}

/// The words for how far an upgrade that was not ended got.
fn stage_words(marker: &Marker) -> Words {
    if marker.rolling_back {
        return Words::new("azworkspace-upgrade-stage-rolling-back");
    }
    Words::new(match marker.stage {
        Stage::Held => "azworkspace-upgrade-stage-held",
        Stage::Stopped => "azworkspace-upgrade-stage-stopped",
        Stage::BackedUp => "azworkspace-upgrade-stage-backed-up",
        Stage::Replaced => "azworkspace-upgrade-stage-replaced",
        Stage::Started => "azworkspace-upgrade-stage-started",
    })
}

/// An upgrade that was begun and not ended: where it stands, and the two ways on.
fn unfinished(app: &RefAny, marker: &Marker) -> Vec<Dom> {
    let found = Words::new("azworkspace-upgrade-found").arg("from", release_name(&marker.from)).arg("to", release_name(&marker.to));
    let mut out = vec![line_row("workspace-upgrade-unfinished", Level::Warn, "", &say(&found), Vec::new()), plain(&say(&stage_words(marker)))];
    if let Some(backup) = &marker.backup {
        out.push(muted(&say(&Words::new("azworkspace-upgrade-backup-kept").arg("backup", backup))).with_id("workspace-upgrade-backup"));
    }
    out.push(controls(vec![
        primary(app, "azworkspace-upgrade-resume", "workspace-upgrade-resume", act(UpAct::Ask(Plan::Resume))),
        button(app, "azworkspace-upgrade-back", "workspace-upgrade-back", act(UpAct::Ask(Plan::Back))),
        close(app, "azworkspace-close"),
    ]));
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
fn confirm(app: &RefAny, ws: &Ws, up: &UpUi, plan: Plan) -> Vec<Dom> {
    let mut out = Vec::new();
    let mut lines: Vec<Words> = Vec::new();
    let go: Dom = match plan {
        Plan::Upgrade => {
            let from = up.pre.as_ref().map(|pre| release_name(&pre.current)).unwrap_or_default();
            let to = up.target.as_ref().map(|target| target.stalwart.clone()).unwrap_or_default();
            let path = up.pre.as_ref().map(|pre| format!("{}/{}", azworkspace_core::upgrade_run::BACKUP_ROOT, pre.current)).unwrap_or_default();
            out.push(heading(&say(&Words::new("azworkspace-upgrade-confirm-title").arg("from", &from).arg("to", &to))));
            lines.push(Words::new("azworkspace-upgrade-change-version").arg("from", &from).arg("to", &to));
            lines.push(Words::new("azworkspace-upgrade-change-test"));
            lines.push(Words::new("azworkspace-upgrade-change-pause"));
            lines.push(Words::new("azworkspace-upgrade-change-backup").arg("path", &path));
            lines.push(Words::new("azworkspace-upgrade-change-rollback").arg("from", &from));
            lines.push(Words::new("azworkspace-upgrade-change-once"));
            if up.notes_first && !up.ticked {
                idle_button(app, "azworkspace-upgrade-go", "workspace-upgrade-go", act(UpAct::Go), "azworkspace-upgrade-tick-first")
            } else {
                primary(app, "azworkspace-upgrade-go", "workspace-upgrade-go", act(UpAct::Go))
            }
        }
        Plan::Resume => {
            let marker = up.marker();
            let from = marker.map(|m| release_name(&m.from)).unwrap_or_default();
            let to = marker.map(|m| release_name(&m.to)).unwrap_or_default();
            out.push(heading(&say(&Words::new("azworkspace-upgrade-resume-title").arg("to", &to))));
            if let Some(marker) = marker {
                lines.push(stage_words(marker));
            }
            lines.push(Words::new(if marker.is_some_and(|m| m.rolling_back) { "azworkspace-upgrade-change-resume-back" } else { "azworkspace-upgrade-change-resume" }).arg("from", &from));
            // a server that ran the new version is not taken back by itself (`upgrade_run`)
            let ran = marker.zip(up.pre.as_ref()).is_some_and(|(m, pre)| new_server_ran(m, pre));
            if ran && !marker.is_some_and(|m| m.rolling_back) {
                lines.push(Words::new("azworkspace-upgrade-change-stays"));
            } else {
                lines.push(Words::new("azworkspace-upgrade-change-rollback").arg("from", &from));
            }
            lines.push(Words::new("azworkspace-upgrade-change-once"));
            primary(app, "azworkspace-upgrade-resume-go", "workspace-upgrade-go", act(UpAct::Go))
        }
        Plan::Back => {
            let marker = up.marker();
            let from = marker.map(|m| release_name(&m.from)).unwrap_or_default();
            out.push(heading(&say(&Words::new("azworkspace-upgrade-back-title").arg("from", &from))));
            if let Some(marker) = marker {
                lines.push(stage_words(marker));
            }
            lines.push(Words::new("azworkspace-upgrade-change-back").arg("from", &from));
            lines.push(Words::new("azworkspace-upgrade-change-back-data"));
            lines.push(Words::new("azworkspace-upgrade-change-back-open"));
            lines.push(Words::new("azworkspace-upgrade-change-once"));
            danger(app, "azworkspace-upgrade-back-go", "workspace-upgrade-go", act(UpAct::Go))
        }
    };
    for (index, words) in lines.iter().enumerate() {
        out.push(change(index, words));
    }
    if plan == Plan::Upgrade {
        if let Some(url) = notes_url(ws, &up.server) {
            out.push(controls(vec![button(app, "azworkspace-versions-changed", "workspace-upgrade-notes", Act::OpenUrl(url))]));
        }
        if up.notes_first {
            out.push(plain(&t("azworkspace-upgrade-notes-first")).with_id("workspace-upgrade-notes-first"));
            out.push(switch(app, "workspace-upgrade-tick", &t("azworkspace-upgrade-tick"), up.ticked, act(UpAct::Tick), true));
        }
    }
    out.push(controls(vec![button(app, "azworkspace-upgrade-cancel", "workspace-upgrade-cancel", act(UpAct::BackToList)), go]));
    out
}

/// The page of the release notes of the new version, when it is a page on GitHub.
fn notes_url(ws: &Ws, server: &str) -> Option<String> {
    crate::ws_upgrade::card_of(ws, server).and_then(|card| card.notes_url).filter(|url| url.starts_with("https://"))
}

// ---- the steps ----

/// One step of the work: not yet, running, done, or failed.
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
        Some(Mark::Done) => line_row(&id, Level::Ok, "", &text, Vec::new()),
        Some(Mark::Failed(words)) => line_row(&id, Level::Fail, &text, &say(words), Vec::new()),
    }
}

/// The steps: while the work runs the ones that are still to come are in the list, grey; when it
/// ended only the ones that were reported.
fn steps(up: &UpUi, plan: Plan, running: bool) -> Vec<Dom> {
    let mut order: Vec<UpStep> = if running && plan == Plan::Upgrade { UPGRADE_STEPS.to_vec() } else { Vec::new() };
    for (step, _) in &up.steps {
        if !order.contains(step) {
            order.push(*step);
        }
    }
    order.into_iter().map(|step| step_row(step, up.steps.iter().find(|(known, _)| *known == step).map(|(_, mark)| mark))).collect()
}

fn running(app: &RefAny, up: &UpUi, plan: Plan) -> Vec<Dom> {
    let mut out = vec![plain(&t("azworkspace-upgrade-running-note")).with_id("workspace-upgrade-running")];
    out.extend(steps(up, plan, true));
    out.push(controls(vec![close(app, "azworkspace-upgrade-hide")]));
    out
}

// ---- the end ----

/// The sentences of the end. The core's say "The upgrade did not work" for a rollback; when the
/// user chose to go back, the sentence says that the old version runs again.
fn finish_lines(finish: &Finish, plan: Plan) -> Vec<Words> {
    match (plan, finish) {
        (Plan::Back, Finish::RolledBack { back_at, backup, kept, .. }) => {
            let version = parse_version(back_at).map_or_else(|| back_at.clone(), |version| format!("v{version}"));
            let mut lines = vec![Words::new("azworkspace-upgrade-went-back").arg("version", version)];
            if !backup.is_empty() {
                lines.push(Words::new("azworkspace-upgrade-backup-kept").arg("backup", backup));
            }
            if !kept.is_empty() {
                lines.push(Words::new("azworkspace-upgrade-kept-data").arg("kept", kept));
            }
            lines
        }
        _ => finish.lines(),
    }
}

/// How the work ended, in lines, and the steps under them.
fn ended(app: &RefAny, up: &UpUi, plan: Plan) -> Vec<Dom> {
    let mut out = Vec::new();
    if let Some(finish) = &up.finish {
        let (first, why): (Level, Vec<&Words>) = match finish {
            Finish::Upgraded { .. } => (Level::Ok, Vec::new()),
            Finish::RolledBack { .. } if plan == Plan::Back => (Level::Ok, Vec::new()),
            Finish::RolledBack { why, .. } => (Level::Warn, vec![why]),
            Finish::RollbackFailed { why, rollback, .. } => (Level::Fail, vec![why, rollback]),
            Finish::Undecided { why, .. } => (Level::Warn, vec![why]),
        };
        for (index, words) in why.into_iter().enumerate() {
            out.push(line_row(&format!("workspace-upgrade-why-{index}"), first, "", &say(words), Vec::new()));
        }
        for (index, words) in finish_lines(finish, plan).iter().enumerate() {
            let level = if index == 0 { first } else { Level::Ok };
            out.push(line_row(&format!("workspace-upgrade-finish-{index}"), level, "", &say(words), Vec::new()));
        }
        // the server runs, and something is not as it was before
        for (index, words) in finish.differences().iter().enumerate() {
            out.push(line_row(&format!("workspace-upgrade-differs-{index}"), Level::Warn, "", &say(words), Vec::new()));
        }
        if let Some(mail) = finish.mail() {
            if let Some(silent) = mail.silent {
                let minutes = silent.as_secs().div_ceil(60);
                out.push(line_row("workspace-upgrade-silent", Level::Ok, "", &say(&Words::new("azworkspace-mailcheck-silent").arg("minutes", minutes)), Vec::new()));
            }
            if let Some(words) = &mail.left {
                out.push(line_row("workspace-upgrade-left", Level::Warn, "", &say(words), Vec::new()));
            }
            if let Some(checked) = mail.after.as_ref().or(mail.before.as_ref()) {
                out.extend(checked_rows("workspace-upgrade-mail", checked));
            }
        }
    }
    out.extend(steps(up, plan, false));
    out.push(controls(vec![primary(app, "azworkspace-close", "workspace-upgrade-close", act(UpAct::Close))]));
    out
}

/// The look, or the first step, said no. Nothing was changed.
fn failed(app: &RefAny, words: &Words) -> Vec<Dom> {
    vec![
        line_row("workspace-upgrade-failed", Level::Fail, "", &say(words), Vec::new()),
        muted(&t("azworkspace-upgrade-nothing-changed")),
        controls(vec![primary(app, "azworkspace-upgrade-look-again", "workspace-upgrade-look", act(UpAct::Look)), close(app, "azworkspace-close")]),
    ]
}

/// The connection broke after the first change.
fn lost(app: &RefAny, up: &UpUi, words: &Words) -> Vec<Dom> {
    let mut out = vec![line_row("workspace-upgrade-lost", Level::Fail, "", &say(words), Vec::new()), plain(&t("azworkspace-upgrade-lost-note"))];
    out.extend(steps(up, Plan::Upgrade, false));
    out.push(controls(vec![primary(app, "azworkspace-upgrade-look-server", "workspace-upgrade-look", act(UpAct::Look)), close(app, "azworkspace-close")]));
    out
}

// ---- the test of the mail ----

/// The lines of a test: what is broken, then what works, then what was not tested.
fn checked_rows(id: &str, checked: &Checked) -> Vec<Dom> {
    let order = |found: &Found| match found {
        Found::Bad => 0,
        Found::Good => 1,
        Found::NotTested => 2,
    };
    let mut lines: Vec<_> = checked.lines.iter().collect();
    lines.sort_by_key(|line| order(&line.found));
    lines
        .into_iter()
        .enumerate()
        .map(|(index, line)| {
            let text = say(&line.words);
            match line.found {
                Found::NotTested => pieces::flex_row("gap: 10px; align-items: center; padding: 8px 10px; min-width: 0px;", vec![grey_dot(), muted(&text)]).with_id(format!("{id}-{index}").as_str()),
                Found::Good | Found::Bad => line_row(&format!("{id}-{index}"), line.level(), "", &text, Vec::new()),
            }
        })
        .collect()
}

/// "Test mail" of a server, with what the last test found.
pub(crate) fn test_card(ws: &Ws, app: &RefAny, server: &str) -> Dom {
    let id = format!("workspace-mailcheck-{server}");
    let press = act(UpAct::Test(server.to_string()));
    let mut rows = vec![heading(&t("azworkspace-mailcheck-title"))];
    match ws.upgrade.check_of(server) {
        None => rows.push(controls(vec![button(app, "azworkspace-mailcheck-go", &format!("{id}-go"), press)])),
        Some(Tested::Running) => rows.push(muted(&t("azworkspace-mailcheck-busy")).with_id(format!("{id}-running").as_str())),
        Some(Tested::Done { at, result }) => {
            rows.push(muted(&t_args("azworkspace-health-looked", &[("ago", Arg::from(ws_domains::ago(*at)))])));
            match result {
                Ok(checked) => rows.extend(checked_rows(&id, checked)),
                Err(words) => rows.push(line_row(&format!("{id}-failed"), Level::Fail, "", &say(words), Vec::new())),
            }
            rows.push(controls(vec![button(app, "azworkspace-mailcheck-again", &format!("{id}-go"), press)]));
        }
    }
    ws_look::card(&id, rows)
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
