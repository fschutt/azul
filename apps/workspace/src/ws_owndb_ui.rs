//! How "On my servers" of the Databases page looks: the databases with their backups, and the sheets of a set-up, a restore and a removal.

use azproxy::database::{
    look::{Kind, Last, Look, Note, Own},
    owner::{Ask, Leave},
    time_of, CHANGES_ROWS,
};
use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{admin_model::Workspace, checks::Level};

use crate::{
    screen::Facts,
    ws::Field,
    ws_actions::Act,
    ws_databases::{DatabaseSheet, DatabasesAct},
    ws_group_sheets::said_words,
    ws_groups_ui::{chip, gbutton},
    ws_look::{ago_seconds, button, card, controls, danger, dot, field, grey_dot, heading, muted, plain, primary, say},
    ws_owndb::{has_servers, sites, End, OwnDbAct, OwnDbSheet, OwnDbUi, Run},
    ws_owndb_backend::Seen,
};

const NOT_ALLOWED: &str = "azworkspace-databases-not-allowed";
/// A backup that is older than two nights is late.
const LATE_SECONDS: u64 = 2 * 86_400;

fn act(a: OwnDbAct) -> Act {
    Act::OwnDb(a)
}

fn size(bytes: u64) -> String {
    match bytes {
        0..=1_048_575 => format!("{} KB", bytes.div_ceil(1 << 10)),
        1_048_576..=1_073_741_823 => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
        _ => format!("{:.1} GB", bytes as f64 / 1_073_741_824.0),
    }
}

/// The version without the name of its package and what the system puts around it: `10.11.14`.
fn version(have: &str) -> &str {
    let version = have.rsplit(' ').next().unwrap_or(have);
    let version = version.split_once(':').map_or(version, |(_, version)| version);
    version.split(['-', '+', '~']).next().unwrap_or(version)
}

fn backup_line(last: Option<&Last>, now: u64) -> Dom {
    let (level, text) = match last {
        None => (Level::Warn, t("azworkspace-owndb-backup-none")),
        Some(last) if !last.ok => {
            let why = match last.why.as_str() {
                "disk" => "azworkspace-owndb-why-disk",
                "names" => "azworkspace-owndb-why-names",
                "test" => "azworkspace-owndb-why-test",
                _ => "azworkspace-owndb-why-other",
            };
            (Level::Fail, t(why))
        }
        Some(last) => {
            let age = now.saturating_sub(last.at);
            let args = [("ago", Arg::from(ago_seconds(age))), ("size", Arg::from(size(last.bytes)))];
            if age > LATE_SECONDS {
                (Level::Warn, t_args("azworkspace-owndb-backup-late", &args))
            } else {
                (Level::Ok, t_args("azworkspace-owndb-backup-good", &args))
            }
        }
    };
    pieces::flex_row("gap: 6px; align-items: center;", vec![dot(level), muted(&text)])
}

fn row(st: &OwnDbUi, f: &Facts<'_>, app: &RefAny, (seen, look, own): (&Seen, &Look, &Own), index: usize, may: bool) -> Dom {
    let ask = Ask { site: own.site.clone(), server: seen.server.clone(), network: seen.network.clone() };
    let mut facts = vec![seen.server.clone()];
    facts.extend(look.have.as_deref().map(|have| format!("MariaDB {}", version(have))));
    facts.extend(own.kilobytes.map(|kilobytes| size(kilobytes * 1024)));
    let mut left = vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(own.site.as_str())), muted(&facts.join(" \u{00b7} ")), backup_line(own.last.as_ref(), f.now)];
    if own.live.is_none() {
        left.push(pieces::flex_row("gap: 6px; align-items: center;", vec![dot(Level::Warn), muted(&t("azworkspace-owndb-unused"))]));
    }
    let can = may && !st.is_busy();
    let why = if may { "azworkspace-owndb-busy" } else { NOT_ALLOWED };
    let id = |what: &str| format!("workspace-owndb-{what}-{index}");
    let press = |label: &str, what: &str, a: OwnDbAct| gbutton(app, label, &id(what), act(a), can, why);
    let list = |sheet: DatabaseSheet| Act::Databases(DatabasesAct::Sheet(sheet));
    let mut buttons = vec![press("azworkspace-owndb-back-up", "back-up", OwnDbAct::BackUp(ask.clone()))];
    if CHANGES_ROWS && own.live.is_some() {
        buttons.push(button(app, "azworkspace-owndb-restore", &id("restore"), act(OwnDbAct::Backups(ask.clone()))));
    }
    buttons.extend([
        button(app, "azworkspace-databases-statements", &id("statements"), list(DatabaseSheet::Statements { id: String::new(), host: own.site.clone() })),
        button(app, "azworkspace-databases-audit", &id("audit"), list(DatabaseSheet::Audit { id: String::new(), host: own.site.clone() })),
    ]);
    // Offered when the system has a newer one; before its lists were ever read nothing is known.
    if CHANGES_ROWS && look.have.as_deref().zip(look.candidate.as_deref()).is_some_and(|(have, newest)| !have.ends_with(newest)) {
        buttons.push(press("azworkspace-owndb-update", "update", OwnDbAct::Update(seen.server.clone())));
    }
    if CHANGES_ROWS {
        buttons.push(press("azworkspace-owndb-remove", "remove", OwnDbAct::Remove(ask)));
    }
    pieces::flex_row(
        "gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid system:separator; border-radius: 8px; min-width: 0px;",
        vec![pieces::column("gap: 2px; flex-grow: 1; min-width: 180px;", left), controls(buttons)],
    )
    .with_id(id("row").as_str())
}

/// The part of the Databases page; none while no server of the workspace runs azproxy.
pub(crate) fn part(st: &OwnDbUi, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Option<Dom> {
    if !has_servers(model) {
        return None;
    }
    let may = f.may_manage_servers(model);
    let mut head = vec![heading(&t("azworkspace-owndb-title"))];
    let mut buttons = Vec::new();
    if st.is_busy() {
        buttons.push(button(app, "azworkspace-owndb-show", "workspace-owndb-show", act(OwnDbAct::Close)));
    }
    let free = sites(model).into_iter().any(|site| !st.rows().iter().any(|(_, _, own)| own.site == site));
    buttons.push(gbutton(app, "azworkspace-owndb-new", "workspace-owndb-new", act(OwnDbAct::New), may && free && !st.is_busy(), if !may { NOT_ALLOWED } else if st.is_busy() { "azworkspace-owndb-busy" } else { "azworkspace-owndb-no-page" }));
    buttons.push(button(app, "azworkspace-databases-refresh", "workspace-owndb-look", act(OwnDbAct::Look)));
    head.push(controls(buttons));
    let mut children = vec![pieces::flex_row("gap: 12px; align-items: center; flex-wrap: wrap;", head)];
    children.extend(st.rows().into_iter().enumerate().map(|(index, one)| row(st, f, app, one, index, may)));
    for seen in &st.seen {
        if let Err(words) = &seen.look {
            children.push(pieces::flex_row("gap: 6px; align-items: center;", vec![dot(Level::Warn), muted(&format!("{}: {}", seen.server, say(words)))]));
        }
    }
    if st.looking {
        children.push(muted(&t("azworkspace-owndb-looking")));
    }
    Some(pieces::column("gap: 8px; min-width: 0px;", children).with_id("workspace-owndb"))
}

// ---- the sheets ----

fn cancel(app: &RefAny) -> Dom {
    button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(OwnDbAct::Close))
}

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(st: &OwnDbUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &OwnDbSheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        OwnDbSheet::Choose => ("azworkspace-owndb-new", choose(st, model, f, app)),
        OwnDbSheet::Plan => ("azworkspace-owndb-new", plan(st, f, app)),
        OwnDbSheet::Run => ("azworkspace-owndb-title", st.run.as_ref().map_or_else(Vec::new, |run| steps(run, app))),
        OwnDbSheet::Restore(ask) => ("azworkspace-owndb-restore", backups(st, f, app, ask)),
        OwnDbSheet::Remove(ask) => ("azworkspace-owndb-remove", remove(st, f, app, ask)),
        OwnDbSheet::RemoveSure(ask) => ("azworkspace-owndb-remove", remove_sure(st, f, app, ask)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

fn chips(app: &RefAny, id: &str, names: &[String], picked: &str, press: impl Fn(String) -> OwnDbAct) -> Dom {
    let chips = names.iter().enumerate().map(|(at, name)| chip(app, name, &format!("workspace-owndb-{id}-{at}"), act(press(name.clone())), name == picked)).collect();
    pieces::flex_row("gap: 6px; flex-wrap: wrap;", chips)
}

fn choose(st: &OwnDbUi, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Vec<Dom> {
    let taken: Vec<&str> = st.rows().iter().map(|(_, _, own)| own.site.as_str()).collect();
    let free: Vec<String> = sites(model).into_iter().filter(|site| !taken.contains(&site.as_str())).collect();
    let mut rows = vec![heading(&t("azworkspace-owndb-page")), chips(app, "site", &free, &st.site, OwnDbAct::Site)];
    if let Some(place) = &st.place {
        let picked = if st.server.is_empty() { place.servers.first().cloned().unwrap_or_default() } else { st.server.clone() };
        rows.push(heading(&t("azworkspace-owndb-server")));
        rows.push(chips(app, "server", &place.servers, &picked, OwnDbAct::Server));
        if place.servers.len() > 1 {
            rows.push(muted(&t("azworkspace-owndb-server-one")));
        }
    }
    rows.extend(said_words(f.notice));
    let next = act(OwnDbAct::Plan);
    rows.push(controls(vec![
        cancel(app),
        gbutton(app, "azworkspace-owndb-next", "workspace-owndb-next", next, st.place.is_some() && f.running == 0, "azworkspace-owndb-pick"),
    ]));
    rows
}

fn kind_key(kind: Kind) -> &'static str {
    match kind {
        Kind::Package => "azworkspace-owndb-kind-package",
        Kind::File => "azworkspace-owndb-kind-file",
        Kind::Service => "azworkspace-owndb-kind-service",
        Kind::Timer => "azworkspace-owndb-kind-timer",
        Kind::Database => "azworkspace-owndb-kind-database",
        Kind::User => "azworkspace-owndb-kind-user",
        Kind::Secret => "azworkspace-owndb-kind-secret",
        Kind::Site => "azworkspace-owndb-kind-site",
    }
}

fn note_text(note: &Note) -> String {
    match note {
        Note::Empty => t("azworkspace-owndb-note-empty"),
        Note::Rows { tables, newest } => t_args("azworkspace-owndb-note-rows", &[("tables", Arg::from(*tables)), ("time", Arg::from(newest.as_deref().map_or_else(|| "?".to_string(), time_of)))]),
        Note::Copies(held) => held.iter().map(|one| t_args("azworkspace-owndb-note-copies", &[("server", Arg::from(one.server.as_str())), ("count", Arg::from(one.count)), ("time", Arg::from(time_of(&one.newest)))])).collect::<Vec<_>>().join(" "),
        Note::Alone => t("azworkspace-owndb-note-alone"),
        Note::Leaves(address) => t_args("azworkspace-owndb-note-leaves", &[("address", Arg::from(address.as_str()))]),
        Note::Memory(mb) => t_args("azworkspace-owndb-note-memory", &[("mb", Arg::from(*mb))]),
        Note::Silent(names) => t_args("azworkspace-owndb-note-silent", &[("servers", Arg::from(names.join(", ")))]),
    }
}

/// Everything the set-up changes, server by server, before the yes.
fn plan(st: &OwnDbUi, f: &Facts<'_>, app: &RefAny) -> Vec<Dom> {
    let Some(plan) = &st.plan else { return vec![controls(vec![cancel(app)])] };
    let mut rows = Vec::new();
    for note in &plan.notes {
        rows.push(pieces::flex_row("gap: 6px; align-items: center;", vec![dot(Level::Warn), plain(&note_text(note))]));
    }
    for server in &plan.servers {
        let items: Vec<Dom> = plan
            .items
            .iter()
            .filter(|item| item.server == *server)
            .map(|item| {
                let text = if item.detail.is_empty() { item.name.clone() } else { format!("{}  {}", item.name, item.detail) };
                pieces::flex_row("gap: 8px; min-width: 0px;", vec![pieces::block("width: 92px; flex-shrink: 0; font-size: 12px; opacity: 0.7;", pieces::text(t(kind_key(item.kind)))), pieces::block("font-size: 12px; min-width: 0px; flex-grow: 1;", pieces::text(text))])
            })
            .collect();
        if !items.is_empty() {
            rows.push(card(&format!("workspace-owndb-plan-{server}"), std::iter::once(heading(server)).chain(items).collect()));
        }
    }
    let blocked = plan.blocked.as_deref().map(|word| say(&crate::ws_owndb_backend::words_of(&azproxy::database::owner::blocked(word, &plan.server), &plan.server)));
    let mut foot = vec![cancel(app)];
    match blocked {
        Some(why) => rows.push(pieces::flex_row("gap: 6px; align-items: center;", vec![dot(Level::Fail), plain(&why)]).with_id("workspace-owndb-blocked")),
        None => foot.push(primary(app, "azworkspace-owndb-set-up", "workspace-owndb-set-up", act(OwnDbAct::SetUp))),
    }
    rows.extend(said_words(f.notice));
    rows.push(controls(foot));
    rows
}

fn step_key(word: &str) -> &'static str {
    match word {
        "look" => "azworkspace-owndb-step-look",
        "packages" => "azworkspace-owndb-step-packages",
        "database" => "azworkspace-owndb-step-database",
        "connect" => "azworkspace-owndb-step-connect",
        "backup" => "azworkspace-owndb-step-backup",
        "load" => "azworkspace-owndb-step-load",
        "remove" => "azworkspace-owndb-step-remove",
        _ => "azworkspace-owndb-step-check",
    }
}

/// The step that runs, and how the call ended.
fn steps(run: &Run, app: &RefAny) -> Vec<Dom> {
    let mut rows = vec![heading(&t_args(run.head, &[("name", Arg::from(run.name.as_str()))]))];
    let step = run.step.map(|step| t_args("azworkspace-owndb-step", &[("at", Arg::from(usize::from(step.at))), ("of", Arg::from(usize::from(step.of))), ("what", Arg::from(t(step_key(step.word))))]));
    let mut buttons = vec![button(app, "azworkspace-close", "workspace-sheet-close", act(OwnDbAct::Close))];
    match &run.ended {
        None => rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&step.unwrap_or_else(|| t("azworkspace-owndb-looking")))]).with_id("workspace-owndb-step")),
        Some(Ok(End::Updated(before, now))) => {
            let text = if before == now { t_args("azworkspace-owndb-newest", &[("version", Arg::from(version(now)))]) } else { t_args("azworkspace-owndb-updated", &[("before", Arg::from(version(before))), ("version", Arg::from(version(now)))]) };
            rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Ok), plain(&text)]).with_id("workspace-owndb-done"));
        }
        Some(Ok(End::Done(done))) => {
            let level = if done.missed.is_empty() { Level::Ok } else { Level::Warn };
            let text = if done.servers.is_empty() { t("azworkspace-owndb-done") } else { t_args("azworkspace-owndb-done-on", &[("servers", Arg::from(done.servers.join(", ")))]) };
            rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(level), plain(&text)]).with_id("workspace-owndb-done"));
            if done.unsaved.is_some() {
                rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&t("azworkspace-owndb-unsaved"))]).with_id("workspace-owndb-unsaved"));
            }
            rows.extend(done.left.iter().map(|one| muted(&t_args("azworkspace-owndb-left", &[("server", Arg::from(one.server.as_str())), ("count", Arg::from(one.count)), ("time", Arg::from(time_of(&one.newest)))]))));
            for (server, why) in &done.missed {
                rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Fail), plain(&format!("{server}: {why}"))]));
            }
            if let Some(kept) = &done.kept {
                rows.push(muted(&t_args("azworkspace-owndb-kept", &[("folder", Arg::from(kept.as_str()))])));
            }
            if !done.missed.is_empty() {
                buttons.extend(run.again.clone().map(|again| primary(app, "azworkspace-owndb-again", "workspace-owndb-again", act(again))));
            }
        }
        Some(Err(words)) => {
            if let Some(step) = step {
                rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![grey_dot(), muted(&step)]));
            }
            rows.push(pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Fail), plain(&say(words))]).with_id("workspace-owndb-failed"));
            // A restore that failed left the page where it was: there is nothing to connect.
            buttons.extend(run.again.clone().filter(|again| run.head == "azworkspace-owndb-head-set-up" || !matches!(again, OwnDbAct::Connect(_))).map(|again| primary(app, "azworkspace-owndb-again", "workspace-owndb-again", act(again))));
        }
    }
    rows.push(controls(buttons));
    rows
}

fn backups(st: &OwnDbUi, f: &Facts<'_>, app: &RefAny, ask: &Ask) -> Vec<Dom> {
    let mut rows = vec![plain(&t("azworkspace-owndb-restore-what"))];
    rows.extend(said_words(f.notice));
    let free = !st.is_busy() && f.running == 0;
    let line = |index: usize, name: &str, bytes: u64, copy: bool| {
        let time = if name.contains("-before") { t_args("azworkspace-owndb-from-before", &[("time", Arg::from(time_of(name)))]) } else { time_of(name) };
        let mut text = vec![pieces::block("font-size: 13px;", pieces::text(time))];
        text.push(muted(&if copy { t_args("azworkspace-owndb-copy", &[("size", Arg::from(size(bytes)))]) } else { size(bytes) }));
        let press = act(OwnDbAct::Restore { ask: ask.clone(), from: name.to_string(), copy });
        pieces::flex_row(
            "gap: 8px; align-items: center; padding: 6px 8px; border: 1px solid rgba(127, 127, 127, 0.3); border-radius: 6px; min-width: 0px;",
            vec![pieces::column("gap: 1px; flex-grow: 1; min-width: 0px;", text), gbutton(app, "azworkspace-owndb-restore-go", &format!("workspace-owndb-from-{index}"), press, free, "azworkspace-owndb-busy")],
        )
    };
    match &st.backups {
        None => rows.push(muted(&t("azworkspace-owndb-looking"))),
        Some(kept) => {
            let own = kept.own.iter().map(|one| (one.name.as_str(), one.bytes, false));
            let lines: Vec<Dom> = own.chain(kept.copies.iter().map(|(name, bytes)| (name.as_str(), *bytes, true))).enumerate().map(|(index, (name, bytes, copy))| line(index, name, bytes, copy)).collect();
            if lines.is_empty() {
                rows.push(muted(&t("azworkspace-owndb-backup-none")));
            }
            rows.extend(lines);
            rows.extend(kept.elsewhere.iter().map(|one| muted(&t_args("azworkspace-owndb-elsewhere", &[("server", Arg::from(one.server.as_str())), ("count", Arg::from(one.count)), ("time", Arg::from(time_of(&one.newest)))]))));
        }
    }
    let mut foot = vec![button(app, "azworkspace-close", "workspace-sheet-cancel", act(OwnDbAct::Close))];
    if st.rows().iter().any(|(seen, _, own)| seen.server == ask.server && own.site == ask.site && own.before.is_some()) {
        foot.push(gbutton(app, "azworkspace-owndb-go-back", "workspace-owndb-go-back", act(OwnDbAct::GoBack(ask.clone())), free, "azworkspace-owndb-busy"));
    }
    rows.push(controls(foot));
    rows
}

fn remove(st: &OwnDbUi, f: &Facts<'_>, app: &RefAny, ask: &Ask) -> Vec<Dom> {
    let mut rows = vec![plain(&t_args("azworkspace-owndb-remove-what", &[("site", Arg::from(ask.site.as_str())), ("server", Arg::from(ask.server.as_str()))]))];
    let choices = [(Leave::WithLast, "last", "azworkspace-owndb-leave-last"), (Leave::AsTheyAre, "as-they-are", "azworkspace-owndb-leave-as-they-are"), (Leave::Nothing, "nothing", "azworkspace-owndb-with-backups")];
    let chips = choices.iter().map(|(leave, id, label)| chip(app, &t(label), &format!("workspace-owndb-leave-{id}"), act(OwnDbAct::Leave(*leave)), st.leave == *leave)).collect();
    rows.push(pieces::flex_row("gap: 6px; flex-wrap: wrap;", chips));
    if st.leave == Leave::AsTheyAre {
        rows.push(muted(&t("azworkspace-owndb-leave-lost")));
    }
    rows.extend(said_words(f.notice));
    rows.push(controls(vec![cancel(app), danger(app, "azworkspace-owndb-next", "workspace-owndb-sure", act(OwnDbAct::Sure))]));
    rows
}

fn remove_sure(st: &OwnDbUi, f: &Facts<'_>, app: &RefAny, ask: &Ask) -> Vec<Dom> {
    let mut rows = vec![plain(&t_args("azworkspace-owndb-remove-type", &[("site", Arg::from(ask.site.as_str()))]))];
    rows.push(field(app, Field::OwnDb, &st.typed, "azworkspace-owndb-page", "azworkspace-databases-bind-host-ph", "workspace-owndb-typed", "gap: 3px;"));
    rows.extend(said_words(f.notice));
    rows.push(controls(vec![cancel(app), danger(app, "azworkspace-owndb-remove", "workspace-owndb-remove-go", act(OwnDbAct::RemoveNow))]));
    rows
}

#[cfg(test)]
#[path = "ws_owndb_ui_test.rs"]
mod ws_owndb_ui_test;
