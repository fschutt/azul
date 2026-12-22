//! Go-live > Restore drill: a backup nobody has restored is a hypothesis. Before the first real
//! customer, this wizard proves both halves on a stand-in server, the object copy and the control
//! database's backup, step by step: each step a button and the condition it must meet, its
//! result kept, so the drill can be left and taken up again. Its steps follow the runbook of the
//! first server: test data, the off-site copy caught up, the control database backed up and
//! tested, a stand-in server in the server's place, the restore from the copy (announced to the
//! customers' devices), the read-back, the real server back and the same again, the clean-up.

use azctl::api::{DrillDoc, DrillMark, DrillState, DrillStep};
use azul::prelude::*;

use crate::forms::Field;
use crate::golive::{self, pick, Call, GAct, GField, Plan, StepStatus};
use crate::l10n::{t, t_args, tr, Arg};
use crate::pages::{place, Page};
use crate::ui::{badge, card_help, form_row, hrow, info, note, quiet, unable, vcol, Tone};
use crate::{Act, AzCtl};

/// The rows of the wizard: a step and the round it belongs to (0: the stand-in, 1: the real
/// server back), in order.
pub const ROWS: [(DrillStep, usize); 10] = [
    (DrillStep::Seed, 0),
    (DrillStep::Copy, 0),
    (DrillStep::Turso, 0),
    (DrillStep::Replace, 0),
    (DrillStep::Restore, 0),
    (DrillStep::ReadBack, 0),
    (DrillStep::Back, 1),
    (DrillStep::Restore, 1),
    (DrillStep::ReadBack, 1),
    (DrillStep::Cleanup, 1),
];

/// The server a round's restore and read-back run on: the one the objects came back on, else
/// (for the round under way) the one the server's name stands for now.
#[must_use]
pub fn round_id(st: &DrillState, round: usize) -> Option<i64> {
    let rounds = st.rounds();
    if let Some(id) = rounds.get(round) {
        return Some(*id);
    }
    let now = st.current_id();
    (round == rounds.len() && now != st.node_id && !rounds.contains(&now)).then_some(now)
}

/// Where a row stands: its newest result (for a restore or read-back, on its round's server).
#[must_use]
pub fn row_mark(st: &DrillState, step: DrillStep, round: usize) -> (DrillMark, Option<String>) {
    let found = match step {
        DrillStep::Restore | DrillStep::ReadBack => {
            round_id(st, round).and_then(|id| st.results.iter().rev().find(|r| r.step == step && r.server_id == Some(id)))
        }
        _ => st.last(step),
    };
    match found {
        None => (DrillMark::Open, None),
        Some(r) if r.ok => (DrillMark::Passed, Some(r.detail.clone())),
        Some(r) => (DrillMark::Failed, Some(r.detail.clone())),
    }
}

/// Whether row `(step, round)` is the one whose button the wizard offers now.
#[must_use]
pub fn is_next(st: &DrillState, step: DrillStep, round: usize) -> bool {
    let next = st.next();
    if next != step {
        return false;
    }
    match step {
        DrillStep::Restore | DrillStep::ReadBack => round == st.rounds().len(),
        _ => true,
    }
}

/// The drill's status: passed (the last one, or the one under way), under way, or never run.
#[must_use]
pub fn status(doc: Option<&DrillDoc>, env: &str) -> StepStatus {
    if azctl::api::Env::of(env).is_dev() {
        return StepStatus::not_needed(t("azctl-golive-drill-status-local"));
    }
    let Some(d) = doc else {
        return golive::unread();
    };
    if let Some(c) = &d.current {
        if c.passed() {
            return StepStatus::done(t("azctl-golive-drill-status-passed-now"));
        }
        return StepStatus::to_do(t_args("azctl-golive-drill-status-under-way", &[("step", Arg::from(t(step_title(c.next()))))]));
    }
    match &d.last {
        Some(l) if l.passed() => StepStatus::done(t_args(
            "azctl-golive-drill-status-passed",
            &[("date", Arg::from(crate::format::utc_date(l.finished_at.unwrap_or(l.started_at))))],
        )),
        Some(_) => StepStatus::to_do(t("azctl-golive-drill-status-last-failed")),
        None => StepStatus::to_do(t("azctl-golive-drill-status-never")),
    }
}

/// A step's title: a key of the resources.
#[must_use]
pub fn step_title(step: DrillStep) -> &'static str {
    match step {
        DrillStep::Seed => "azctl-golive-drill-seed",
        DrillStep::Copy => "azctl-golive-drill-copy",
        DrillStep::Turso => "azctl-golive-drill-turso",
        DrillStep::Replace => "azctl-golive-drill-replace",
        DrillStep::Restore => "azctl-golive-drill-restore",
        DrillStep::ReadBack => "azctl-golive-drill-read-back",
        DrillStep::Back => "azctl-golive-drill-back",
        DrillStep::Cleanup => "azctl-golive-drill-cleanup",
    }
}

/// What a step must find to pass: a key of the resources.
#[must_use]
pub fn step_pass(step: DrillStep) -> &'static str {
    match step {
        DrillStep::Seed => "azctl-golive-drill-seed-pass",
        DrillStep::Copy => "azctl-golive-drill-copy-pass",
        DrillStep::Turso => "azctl-golive-drill-turso-pass",
        DrillStep::Replace => "azctl-golive-drill-replace-pass",
        DrillStep::Restore => "azctl-golive-drill-restore-pass",
        DrillStep::ReadBack => "azctl-golive-drill-read-back-pass",
        DrillStep::Back => "azctl-golive-drill-back-pass",
        DrillStep::Cleanup => "azctl-golive-drill-cleanup-pass",
    }
}

/// The steps confirmed first: they write into the server or delete.
#[must_use]
pub fn confirmed(step: DrillStep) -> Option<Plan> {
    match step {
        DrillStep::Restore => Some(Plan::DrillRestore),
        DrillStep::Cleanup => Some(Plan::DrillCleanup),
        _ => None,
    }
}

pub(crate) fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: &GAct) {
    match a {
        GAct::DrillStep(step) => {
            let node = if *step == DrillStep::Seed {
                let nodes = node_choices(golive::drill_doc(s));
                let n = golive::picked(s, GField::DrillNode, &nodes);
                if n.is_empty() {
                    golive::refuse(s, &t("azctl-golive-drill-err-node"));
                    return;
                }
                Some(n)
            } else {
                None
            };
            match confirmed(*step) {
                Some(plan) => golive::plan(app, s, info, plan, &Call::DrillStep { step: *step, node, dry_run: true }),
                None => {
                    golive::submit(app, s, info, &Call::DrillStep { step: *step, node, dry_run: false }, Vec::new());
                }
            }
        }
        GAct::DrillReplaceWizard => {
            // the wizard, filled in: the stand-in takes the drill's server's name and place
            if let Some(node) = golive::drill_doc(s).and_then(|d| d.current.as_ref()).map(|c| c.node.clone()) {
                s.forms.set(Field::SrvName, &node);
                s.forms.set(Field::SrvReplace, &node);
            }
            crate::act_on(app, s, info, Act::Section(Page::Servers, place::SERVERS_ADD));
        }
        _ => {}
    }
}

/// The servers a drill can start on.
#[must_use]
pub fn node_choices(doc: Option<&DrillDoc>) -> Vec<(String, String)> {
    doc.map(|d| d.nodes.iter().map(|n| (n.clone(), n.clone())).collect()).unwrap_or_default()
}

/// A row's mark as a badge.
fn mark_badge(m: DrillMark) -> Dom {
    match m {
        DrillMark::Passed => badge(t("azctl-golive-drill-passed"), Tone::Ok),
        DrillMark::Failed => badge(t("azctl-golive-drill-failed"), Tone::Bad),
        DrillMark::Open => badge(t("azctl-golive-drill-open"), Tone::Muted),
    }
}

/// The drill under way: every row with its condition, its result, and the next one's button.
fn steps_card(app: &RefAny, st: &DrillState) -> Dom {
    let mut body = vcol("gap: 10px; min-width: 0px;", Vec::new());
    body.add_child(quiet(t_args(
        "azctl-golive-drill-under-way",
        &[
            ("server", Arg::from(st.node.as_str())),
            ("bucket", Arg::from(st.bucket.as_str())),
            ("rounds", Arg::from(st.rounds().len())),
        ],
    )));
    for (i, (step, round)) in ROWS.iter().enumerate() {
        let (mark, detail) = row_mark(st, *step, *round);
        let stem = format!("golive-drill-{i}");
        let mut head = vec![
            mark_badge(mark),
            crate::ui::text(t_args("azctl-golive-drill-row", &[("n", Arg::from(i + 1)), ("title", Arg::from(t(step_title(*step))))])),
            info(step_pass(*step)),
        ];
        if is_next(st, *step, *round) {
            let label = if confirmed(*step).is_some() { "azctl-golive-drill-run-planned" } else { "azctl-golive-drill-run" };
            head.push(golive::primary(label, &stem, app, GAct::DrillStep(*step)));
        } else if mark == DrillMark::Open {
            head.push(unable("azctl-golive-drill-run", "azctl-golive-drill-run-why", &stem));
        }
        if matches!(step, DrillStep::Replace | DrillStep::Back) && is_next(st, *step, *round) {
            head.push(golive::button("azctl-golive-drill-open-wizard", &format!("{stem}-wizard"), app, GAct::DrillReplaceWizard));
        }
        let mut row = vcol("gap: 2px; min-width: 0px;", vec![hrow("gap: 8px; min-width: 0px;", head)]);
        if let Some(d) = detail {
            row.add_child(quiet(d));
        }
        body.add_child(row);
    }
    if st.passed() {
        body.add_child(note(tr("azctl-golive-drill-status-passed-now"), Tone::Ok));
    }
    // a drill can be ended at any step: its test bucket goes
    body.add_child(form_row(vec![golive::button(
        "azctl-golive-drill-end",
        "golive-drill-end",
        app,
        GAct::DrillStep(DrillStep::Cleanup),
    )]));
    card_help("azctl-golive-drill-steps", "azctl-golive-drill-steps-tip", Vec::new(), body)
}

/// No drill under way: the last one, and the start.
fn start_card(s: &AzCtl, app: &RefAny, doc: Option<&DrillDoc>) -> Dom {
    let mut body = vcol("gap: 8px; min-width: 0px;", Vec::new());
    match doc.and_then(|d| d.last.as_ref()) {
        Some(l) if l.passed() => body.add_child(note(
            t_args(
                "azctl-golive-drill-status-passed",
                &[("date", Arg::from(crate::format::utc_date(l.finished_at.unwrap_or(l.started_at))))],
            ),
            Tone::Ok,
        )),
        Some(_) => body.add_child(note(tr("azctl-golive-drill-status-last-failed"), Tone::Warn)),
        None => body.add_child(quiet(tr("azctl-golive-drill-status-never"))),
    }
    let nodes = node_choices(doc);
    if nodes.is_empty() {
        body.add_child(quiet(tr("azctl-golive-drill-no-server")));
    } else {
        body.add_child(form_row(vec![
            pick("azctl-golive-drill-node", GField::DrillNode, &nodes, s, app, "golive-drill-node", 220.0),
            info("azctl-golive-drill-node-tip"),
            golive::primary("azctl-golive-drill-start", "golive-drill-start", app, GAct::DrillStep(DrillStep::Seed)),
        ]));
    }
    card_help("azctl-golive-drill-start-title", "azctl-golive-drill-start-help", Vec::new(), body)
}

/// The screen: the drill under way, else the start.
pub fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    if s.env_kind().is_dev() {
        col.add_child(note(tr("azctl-golive-drill-status-local"), Tone::Muted));
    }
    let _ = golive::slot(s, app, golive::DRILL_KEY, "azctl-golive-section-drill", col);
    let doc = golive::drill_doc(s);
    match doc.and_then(|d| d.current.as_ref()) {
        Some(st) => col.add_child(steps_card(app, st)),
        None => col.add_child(start_card(s, app, doc)),
    }
}

#[cfg(test)]
#[path = "tests/golive_drill_tests.rs"]
mod tests;
