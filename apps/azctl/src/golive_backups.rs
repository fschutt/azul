//! Go-live > Backups: the control database's own copy, independent of the database's company:
//! every table, encrypted to the secrets store's keys, kept on this computer and in the off-site
//! copy. The screen lists the backups (when, how large, where), makes one now, sets the daily
//! backup (when it runs, how many days are kept) and starts it on this computer, and opens the
//! newest backup to prove it restores, table by table.

use azctl::api::{BackupsDoc, DrillReport, ExportDoc, OldMaster};
use azul::prelude::*;

use crate::golive::{self, field, Call, GAct, GField, Plan, Reply, StepStatus};
use crate::l10n::{t, t_args, tr, Arg};
use crate::ui::{badge, card_help, facts_words, form_row, hrow, info, note, quiet, vcol, Tone};
use crate::AzCtl;

/// How old the newest backup may be before the step needs action again: a daily backup missed
/// once is late, twice is broken.
pub const STALE_DAYS: i64 = 2;

/// The most days a backup may be kept.
pub const MAX_KEEP_DAYS: u32 = 3650;

/// How much older than the newest backup the export a test restore opened may be and still prove
/// the backups restore: a monthly drill. An older one proves an older format and key, not the
/// newest (TESTREVIEW27: a default record with no file and no time proved "the newest restores").
pub const DRILL_MAX_AGE_DAYS: i64 = 31;

/// The backups' status: scheduled here, the newest recent, and proven to restore.
#[must_use]
pub fn status(doc: Option<&BackupsDoc>, now: i64) -> StepStatus {
    let Some(d) = doc else {
        return golive::unread();
    };
    if azctl::api::Env::of(&d.env).is_dev() {
        return StepStatus::not_needed(t("azctl-golive-backups-status-local"));
    }
    if !d.schedule.installed {
        return StepStatus::to_do(t("azctl-golive-backups-status-no-schedule"));
    }
    let Some(newest) = d.files.first() else {
        return StepStatus::to_do(t("azctl-golive-backups-status-none"));
    };
    if now - newest.day > STALE_DAYS * 86_400 {
        return StepStatus::to_do(t_args(
            "azctl-golive-backups-status-old",
            &[("date", Arg::from(crate::format::utc_date(newest.day)))],
        ));
    }
    match &d.last_drill {
        None => StepStatus::to_do(t("azctl-golive-backups-status-no-drill")),
        Some(r) if !r.ok => StepStatus::to_do(t("azctl-golive-backups-status-drill-failed")),
        // a drill names the export it opened and when that was made: one of no export, or of
        // one much older than the newest, proves nothing about the newest
        Some(r) if r.file.is_empty() || r.made_at <= 0 => {
            StepStatus::to_do(t("azctl-golive-backups-status-no-drill"))
        }
        Some(r) if newest.day - r.made_at > DRILL_MAX_AGE_DAYS * 86_400 => StepStatus::to_do(t_args(
            "azctl-golive-backups-status-drill-old",
            &[("date", Arg::from(crate::format::utc_date(r.made_at)))],
        )),
        Some(_) => StepStatus::done(t_args(
            "azctl-golive-backups-status-done",
            &[
                ("at", Arg::from(d.schedule.at.as_str())),
                ("date", Arg::from(crate::format::utc_date(newest.day))),
            ],
        )),
    }
}

/// The schedule's fields as the library takes them: `HH:MM` and a number of days; a blank field
/// keeps what the environment has (`at`, `keep`).
///
/// # Errors
/// A time that is none, a number of days out of range.
pub fn schedule_input(at: &str, keep: &str, current_at: &str, current_keep: u32) -> Result<(String, u32), String> {
    let at = if at.trim().is_empty() { current_at.trim() } else { at.trim() };
    let ok = at.split_once(':').is_some_and(|(h, m)| {
        h.len() == 2
            && m.len() == 2
            && h.parse::<u8>().is_ok_and(|h| h < 24)
            && m.parse::<u8>().is_ok_and(|m| m < 60)
    });
    if !ok {
        return Err(t_args("azctl-golive-backups-err-time", &[("time", Arg::from(at))]));
    }
    let days = if keep.trim().is_empty() {
        current_keep
    } else {
        match keep.trim().parse::<u32>() {
            Ok(n) if (1..=MAX_KEEP_DAYS).contains(&n) => n,
            _ => {
                return Err(t_args(
                    "azctl-golive-backups-err-days",
                    &[("days", Arg::from(keep.trim())), ("max", Arg::from(MAX_KEEP_DAYS))],
                ))
            }
        }
    };
    Ok((at.to_string(), days))
}

pub(crate) fn act(app: &RefAny, s: &mut AzCtl, info: &mut CallbackInfo, a: &GAct) {
    match a {
        GAct::BackupNow => golive::read(app, s, info, golive::EXPORT_KEY, &Call::BackupNow, true),
        GAct::BackupDrill => golive::read(app, s, info, golive::BACKUP_DRILL_KEY, &Call::BackupDrill, true),
        GAct::PlanBackupSchedule => {
            let (cur_at, cur_keep) = golive::backups_doc(s).map_or_else(
                || (String::new(), 0),
                |d| (d.schedule.at.clone(), d.schedule.keep.get()),
            );
            match schedule_input(s.golive.get(GField::BackupAt), s.golive.get(GField::BackupKeep), &cur_at, cur_keep) {
                Ok((at, keep_days)) => golive::plan(
                    app,
                    s,
                    info,
                    Plan::BackupSchedule,
                    &Call::BackupSchedule { at, keep_days, dry_run: true },
                ),
                Err(why) => golive::refuse(s, &why),
            }
        }
        GAct::PlanBackupRestore => golive::plan(
            app,
            s,
            info,
            Plan::BackupRestore,
            &Call::BackupRestore {
                file: None,
                sha256: None,
                maker: None,
                old_master: OldMaster::Needed,
                dry_run: true,
            },
        ),
        _ => {}
    }
}

/// A mark of where a backup is.
fn place(v: bool) -> Dom {
    if v {
        badge(t("azctl-golive-yes"), Tone::Ok)
    } else {
        badge(t("azctl-golive-no"), Tone::Muted)
    }
}

/// The backups and Back up now.
fn list_card(s: &AzCtl, app: &RefAny, d: Option<&BackupsDoc>) -> Dom {
    let mut body = vcol("gap: 6px; min-width: 0px;", Vec::new());
    if let Some(d) = d {
        if !d.offsite_target {
            body.add_child(note(tr("azctl-golive-backups-no-offsite"), Tone::Warn));
        }
        if let Some(p) = &d.offsite_problem {
            body.add_child(note(t_args("azctl-golive-backups-offsite-problem", &[("why", Arg::from(p.as_str()))]), Tone::Warn));
        }
        if d.files.is_empty() {
            body.add_child(quiet(tr("azctl-golive-backups-status-none")));
        } else {
            body.add_child(hrow(
                "gap: 12px;",
                vec![
                    quiet(t("azctl-golive-backups-col-date")),
                    quiet(t("azctl-golive-backups-col-size")),
                    quiet(t("azctl-golive-backups-col-here")),
                    quiet(t("azctl-golive-backups-col-offsite")),
                ],
            ));
            for f in d.files.iter().take(30) {
                body.add_child(hrow(
                    "gap: 12px; min-width: 0px;",
                    vec![
                        crate::ui::text(crate::format::utc_date(f.day)),
                        crate::ui::text(f.size.map_or_else(|| "-".to_string(), |b| crate::format::bytes(b.to_i64()))),
                        place(f.here),
                        place(f.offsite),
                    ],
                ));
            }
        }
    }
    body.add_child(form_row(vec![
        golive::primary("azctl-golive-backups-now", "golive-backup-now", app, GAct::BackupNow),
        info("azctl-golive-backups-now-help"),
    ]));
    let _ = golive::slot(s, app, golive::EXPORT_KEY, "azctl-golive-backups-now", &mut body);
    if let Some(Reply::Export(e)) = golive::reply(s, golive::EXPORT_KEY) {
        body.add_child(export_facts(e));
    }
    card_help("azctl-golive-backups-list", "azctl-golive-backups-list-tip", Vec::new(), body)
}

fn export_facts(e: &ExportDoc) -> Dom {
    let mut rows = vec![
        (t("azctl-golive-backups-saved-at"), e.file.clone()),
        (
            t("azctl-golive-backups-holds"),
            t_args(
                "azctl-golive-backups-holds-words",
                &[
                    ("tables", Arg::from(t_args("azctl-golive-backups-count-tables", &[("n", Arg::from(e.tables))]))),
                    ("rows", Arg::from(t_args("azctl-golive-backups-count-rows", &[("n", Arg::from(e.rows))]))),
                ],
            ),
        ),
    ];
    rows.push((
        t("azctl-golive-backups-col-offsite"),
        e.offsite.clone().unwrap_or_else(|| t("azctl-golive-no")),
    ));
    facts_words(rows)
}

/// The daily backup: when, how long kept, whether it is set up here.
fn schedule_card(s: &AzCtl, app: &RefAny, d: Option<&BackupsDoc>) -> Dom {
    let mut body = vcol("gap: 8px; min-width: 0px;", Vec::new());
    let (at, keep) = d.map_or_else(|| (String::new(), String::new()), |d| (d.schedule.at.clone(), d.schedule.keep.get().to_string()));
    if let Some(d) = d {
        body.add_child(if d.schedule.installed {
            badge(t_args("azctl-golive-backups-scheduled", &[("at", Arg::from(at.as_str()))]), Tone::Ok)
        } else {
            badge(t("azctl-golive-backups-not-scheduled"), Tone::Warn)
        });
    }
    body.add_child(form_row(vec![
        field("azctl-golive-backups-at", GField::BackupAt, s, app, "golive-backup-at", &at, 100.0),
        info("azctl-golive-backups-at-tip"),
        field("azctl-golive-backups-keep", GField::BackupKeep, s, app, "golive-backup-keep", &keep, 100.0),
        info("azctl-golive-backups-keep-tip"),
    ]));
    body.add_child(form_row(vec![golive::button(
        "azctl-golive-backups-schedule",
        "golive-backup-schedule",
        app,
        GAct::PlanBackupSchedule,
    )]));
    card_help("azctl-golive-backups-schedule-title", "azctl-golive-backups-schedule-help", Vec::new(), body)
}

/// The test restore: the last result and the button.
fn drill_card(s: &AzCtl, app: &RefAny, d: Option<&BackupsDoc>) -> Dom {
    let mut body = vcol("gap: 6px; min-width: 0px;", Vec::new());
    match d.and_then(|d| d.last_drill.as_ref()) {
        None => body.add_child(quiet(tr("azctl-golive-backups-status-no-drill"))),
        Some(r) => body.add_child(note(
            t_args(
                if r.ok { "azctl-golive-backups-drill-ok" } else { "azctl-golive-backups-drill-bad" },
                &[
                    ("when", Arg::from(golive::when(r.at))),
                    ("made", Arg::from(crate::format::utc_date(r.made_at))),
                    ("tables", Arg::from(r.tables)),
                ],
            ),
            if r.ok { Tone::Ok } else { Tone::Bad },
        )),
    }
    body.add_child(form_row(vec![
        golive::button("azctl-golive-backups-drill", "golive-backup-drill", app, GAct::BackupDrill),
        info("azctl-golive-backups-drill-why"),
    ]));
    let _ = golive::slot(s, app, golive::BACKUP_DRILL_KEY, "azctl-golive-backups-drill", &mut body);
    if let Some(Reply::BackupDrill(rep)) = golive::reply(s, golive::BACKUP_DRILL_KEY) {
        body.add_child(drill_tables(rep));
    }
    // the real restore, after a lost control database: planned (opened, proven, the target
    // checked empty) and confirmed
    body.add_child(form_row(vec![
        golive::button("azctl-golive-backups-restore", "golive-backup-restore", app, GAct::PlanBackupRestore),
        info("azctl-golive-backups-restore-why"),
    ]));
    card_help("azctl-golive-backups-drill-title", "azctl-golive-backups-drill-help", Vec::new(), body)
}

/// Every table of a drill and whether it matched.
fn drill_tables(rep: &DrillReport) -> Dom {
    let mut col = vcol("gap: 2px; min-width: 0px;", Vec::new());
    for tb in &rep.tables {
        col.add_child(hrow(
            "gap: 8px; min-width: 0px;",
            vec![
                if tb.matches {
                    badge(t("azctl-golive-backups-table-ok"), Tone::Ok)
                } else {
                    badge(t("azctl-golive-backups-table-bad"), Tone::Bad)
                },
                crate::ui::para(tb.name.clone(), crate::look::MONO),
                quiet(golive::count("azctl-golive-backups-rows", tb.rows)),
            ],
        ));
    }
    col
}

/// The screen: the backups, the daily one, the test restore.
pub fn view(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let _ = golive::slot(s, app, golive::BACKUPS_KEY, "azctl-golive-section-backups", col);
    let d = golive::backups_doc(s);
    col.add_child(list_card(s, app, d));
    col.add_child(schedule_card(s, app, d));
    col.add_child(drill_card(s, app, d));
}

#[cfg(test)]
#[path = "tests/golive_backups_tests.rs"]
mod tests;
