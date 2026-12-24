//! What the upgrade of the mail server looks like: the card on the Versions tab of a server, and the
//! pages of the flow, in the frame that every flow has (`ws_flow`).
//!
//! There is one page for each step of `ws_upgrade::Step`: the look at the server, the list of
//! what was found with the check of the room, the page that says what changes (its main button is the
//! one that starts the work), the steps while the work runs, the way it ended, and the pages of
//! the cases that go wrong: a look that failed, a connection that broke, an upgrade that was begun
//! and not ended (continue it, or go back).

use azul::{prelude::*, str::String as AzString};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    checks::Level,
    upgrade::{parse_version, UpgradeCard, UpgradeState},
    upgrade_run::{new_server_ran, release_of_dir, Finish, Marker, Stage, UpStep},
    words::Words,
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_flow::{self, Flow, FlowPage, Main, Press},
    ws_group_sheets::said,
    ws_look::{self, button, controls, grey_dot, heading, line_row, muted, plain, primary, say},
    ws_runners_ui::switch,
    ws_upgrade::{act, Mark, Plan, Step, UpAct, UpUi},
};

/// The steps of the flow, by the keys of their names.
static STEPS: [&str; 4] = ["azworkspace-upgrade-look-server", "azworkspace-upgrade-page-changes", "azworkspace-upgrade-page-work", "azworkspace-upgrade-page-result"];

/// The step of the flow that a page belongs to.
const fn step_of(step: &Step) -> usize {
    match step {
        Step::Idle | Step::Looking | Step::Listed | Step::Failed(_) => 0,
        Step::Confirm(_) => 1,
        Step::Running(_) => 2,
        Step::Ended(_) | Step::Lost(_) => 3,
    }
}

/// The steps an upgrade goes through, in order. The way back comes after one that failed.
static UPGRADE_STEPS: [UpStep; 8] = [UpStep::Preflight, UpStep::Hold, UpStep::Stop, UpStep::Backup, UpStep::Replace, UpStep::Start, UpStep::Health, UpStep::Open];

fn press(a: UpAct) -> Press {
    Press::Act(Box::new(act(a)))
}

/// The open page for the frame.
pub(crate) fn flow_page(ws: &Ws, app: &RefAny) -> FlowPage {
    let up = &ws.upgrade;
    let back = match up.step {
        Step::Confirm(_) => Some(press(UpAct::BackToList)),
        Step::Idle | Step::Looking | Step::Listed | Step::Running(_) | Step::Ended(_) | Step::Failed(_) | Step::Lost(_) => None,
    };
    let cancel = match up.step {
        // nothing was changed on the server, and nothing was typed
        Step::Idle | Step::Looking | Step::Listed | Step::Confirm(_) | Step::Failed(_) => Some(ws_flow::cancel(Flow::Upgrade, false)),
        // the card on the Versions tab says that an upgrade was begun
        Step::Lost(_) => Some(ws_flow::cancel(Flow::Upgrade, false)),
        // the work goes on, whatever the window shows
        Step::Running(_) | Step::Ended(_) => None,
    };
    FlowPage { flow: Flow::Upgrade, steps: STEPS.iter().map(|key| t(key)).collect(), step: step_of(&up.step), page: content(ws, app), back, main: main(ws), cancel }
}

/// The main button of a page, or why it waits.
fn main(ws: &Ws) -> Main {
    const NEXT: &str = "azworkspace-button-next";
    let up = &ws.upgrade;
    let go = |label: &str, a: UpAct| Main::Go { label: t(label), press: press(a) };
    let held = |label: &str, why: &str| Main::Held { label: t(label), why: t(why) };
    match up.step {
        Step::Idle | Step::Looking | Step::Running(_) => held(NEXT, "azworkspace-busy"),
        Step::Listed if up.marker().is_some() => go("azworkspace-upgrade-resume", UpAct::Ask(Plan::Resume)),
        Step::Listed if crate::ws_upgrade::can_start(up) => go(NEXT, UpAct::Ask(Plan::Upgrade)),
        // a line is red: after it was mended the server is looked at again
        Step::Listed | Step::Failed(_) => go("azworkspace-upgrade-look-again", UpAct::Look),
        Step::Confirm(Plan::Upgrade) if up.notes_first && !up.ticked => held("azworkspace-upgrade-go", "azworkspace-upgrade-tick-first"),
        Step::Confirm(Plan::Upgrade) => go("azworkspace-upgrade-go", UpAct::Go),
        Step::Confirm(Plan::Resume) => go("azworkspace-upgrade-resume-go", UpAct::Go),
        Step::Confirm(Plan::Back) => go("azworkspace-upgrade-back-go", UpAct::Go),
        Step::Ended(_) => go("azworkspace-step-finish", UpAct::Close),
        Step::Lost(_) => go("azworkspace-upgrade-look-server", UpAct::Look),
    }
}

/// The name of the release a folder name stands for, as the user knows it (`v1.2.4`).
fn release_name(dir: &str) -> String {
    release_of_dir(dir).map_or_else(|| dir.to_string(), |release| release.stalwart)
}

/// The server that is upgraded, with its address.
fn server_line(ws: &Ws, up: &UpUi) -> String {
    ws.workspace.server(&up.server).map_or_else(String::new, |server| format!("{}  ({})", server.name, server.host))
}

/// What the open page holds.
fn content(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let up = &ws.upgrade;
    let mut children = vec![muted(&server_line(ws, up)).with_id("workspace-upgrade-server")];
    children.extend(said(ws));
    match &up.step {
        Step::Idle => {}
        Step::Looking => children.push(muted(&t("azworkspace-upgrade-looking")).with_id("workspace-upgrade-looking")),
        Step::Listed => children.extend(listed(app, up)),
        Step::Confirm(plan) => children.extend(confirm(app, ws, up, *plan)),
        Step::Running(plan) => children.extend(running(up, *plan)),
        Step::Ended(plan) => children.extend(ended(up, *plan)),
        Step::Failed(words) => children.extend(failed(words)),
        Step::Lost(words) => children.extend(lost(up, words)),
    }
    children
}

// ---- the list ----

/// What the look found, as lines.
fn listed(app: &RefAny, up: &UpUi) -> Vec<Dom> {
    if let Some(marker) = up.marker() {
        return unfinished(app, marker);
    }
    let mut out = vec![plain(&t("azworkspace-upgrade-list-lead"))];
    for row in crate::ws_upgrade::rows(up) {
        out.push(line_row(&format!("workspace-upgrade-row-{}", row.id), row.level, "", &say(&row.words), Vec::new()));
    }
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

/// An upgrade that was begun and not ended: where it stands, and the way back. The way on is the main button.
fn unfinished(app: &RefAny, marker: &Marker) -> Vec<Dom> {
    let found = Words::new("azworkspace-upgrade-found").arg("from", release_name(&marker.from)).arg("to", release_name(&marker.to));
    let mut out = vec![line_row("workspace-upgrade-unfinished", Level::Warn, "", &say(&found), Vec::new()), plain(&say(&stage_words(marker)))];
    if let Some(backup) = &marker.backup {
        out.push(muted(&say(&Words::new("azworkspace-upgrade-backup-kept").arg("backup", backup))).with_id("workspace-upgrade-backup"));
    }
    out.push(controls(vec![button(app, "azworkspace-upgrade-back", "workspace-upgrade-back", act(UpAct::Ask(Plan::Back)))]));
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

/// The page that says what changes. The main button starts the work.
fn confirm(app: &RefAny, ws: &Ws, up: &UpUi, plan: Plan) -> Vec<Dom> {
    let mut out = Vec::new();
    let mut lines: Vec<Words> = Vec::new();
    match plan {
        Plan::Upgrade => {
            let from = up.pre.as_ref().map(|pre| release_name(&pre.current)).unwrap_or_default();
            let to = up.target.as_ref().map(|target| target.stalwart.clone()).unwrap_or_default();
            let path = up.pre.as_ref().map(|pre| format!("{}/{}", azworkspace_core::upgrade_run::BACKUP_ROOT, pre.current)).unwrap_or_default();
            out.push(heading(&say(&Words::new("azworkspace-upgrade-confirm-title").arg("from", &from).arg("to", &to))));
            lines.push(Words::new("azworkspace-upgrade-change-version").arg("from", &from).arg("to", &to));
            lines.push(Words::new("azworkspace-upgrade-change-pause"));
            lines.push(Words::new("azworkspace-upgrade-change-backup").arg("path", &path));
            lines.push(Words::new("azworkspace-upgrade-change-rollback").arg("from", &from));
            lines.push(Words::new("azworkspace-upgrade-change-once"));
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
        }
    }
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

fn running(up: &UpUi, plan: Plan) -> Vec<Dom> {
    let mut out = vec![plain(&t("azworkspace-upgrade-running-note")).with_id("workspace-upgrade-running")];
    out.extend(steps(up, plan, true));
    out
}

// ---- the end ----

/// The sentences of the end. The core's say "The upgrade did not work" for a rollback; when the
/// user chose to go back, the sentence says that the old version runs again.
fn finish_lines(finish: &Finish, plan: Plan) -> Vec<Words> {
    match (plan, finish) {
        (Plan::Back, Finish::RolledBack { back_at, kept, .. }) => {
            let version = parse_version(back_at).map_or_else(|| back_at.clone(), |version| format!("v{version}"));
            let mut lines = vec![Words::new("azworkspace-upgrade-went-back").arg("version", version)];
            if !kept.is_empty() {
                lines.push(Words::new("azworkspace-upgrade-kept-data").arg("kept", kept));
            }
            lines
        }
        _ => finish.lines(),
    }
}

/// How the work ended, in lines, and the steps under them.
fn ended(up: &UpUi, plan: Plan) -> Vec<Dom> {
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
    }
    out.extend(steps(up, plan, false));
    out
}

/// The look, or the first step, said no. Nothing was changed.
fn failed(words: &Words) -> Vec<Dom> {
    vec![line_row("workspace-upgrade-failed", Level::Fail, "", &say(words), Vec::new()), muted(&t("azworkspace-upgrade-nothing-changed"))]
}

/// The connection broke after the first change.
fn lost(up: &UpUi, words: &Words) -> Vec<Dom> {
    let mut out = vec![line_row("workspace-upgrade-lost", Level::Fail, "", &say(words), Vec::new()), plain(&t("azworkspace-upgrade-lost-note"))];
    out.extend(steps(up, Plan::Upgrade, false));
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
#[path = "ws_upgrade_ui_test.rs"]
mod ws_upgrade_ui_test;
