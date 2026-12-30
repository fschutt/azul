//! What the people screens show about access: what a removal takes away where, before it is done; the
//! list of what is still open, until nothing is; whose a key is; a lost device.
//!
//! Short on purpose: a place, what is there, how it stands. The words of the steps are the engine's.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    access::{
        audit::Act as LogAct,
        model::{EndsBy, Entry, Kept, Reading, StepState, Stopped, StoppedState},
        plan::{is_server_gone, needs_successor, plan_change, plan_hours, plan_removal, successors, Plan},
        Account, AccountUse, Ends, Hand, Job, Names, Phase, Place, Ref, RefKind, Sessions, Step, Stops, Work,
    },
    admin_model::Workspace,
    checks::Level,
    groups::GroupAction,
};

use crate::{
    ws::{Field, Ws},
    ws_access::{all_places, asked_day, open_steps, open_ways, strangers_here, unassigned, undecided, AccessAct},
    ws_actions::Act,
    ws_group_sheets::{matches, said},
    ws_groups::{date_words, date_year_words, group_name, person_name, GroupSheet, PeopleAct},
    ws_groups_ui::{act, chip, gbutton, tag, GREEN, GREY, YELLOW},
    ws_look::{self, button, card, controls, danger, dot, field, grey_dot, heading, muted, plain, primary},
};

fn go(a: AccessAct) -> Act {
    Act::Access(a)
}

/// The name of a place: the server, the host of the site, the drive.
pub(crate) fn place_name(ws: &Ws, place: &Place) -> String {
    match place {
        Place::Mail { server } | Place::MailAdmin { server } | Place::Shell { server } => ws.workspace.server(server).map_or_else(|| server.clone(), |s| s.name.clone()),
        Place::Site { host, .. } | Place::Previews { host, .. } | Place::DeployKeys { host, .. } => host.clone(),
        Place::Mesh | Place::Pages => String::new(),
        Place::Drive { id } => id.clone(),
    }
}

fn place_words(ws: &Ws, place: &Place) -> String {
    let (kind, name) = (t(place.label()), place_name(ws, place));
    if name.is_empty() {
        kind
    } else {
        format!("{kind}: {name}")
    }
}

/// The text of a thing: what a person knows it by.
fn item_words(item: &Ref) -> String {
    match item.kind {
        RefKind::Mailbox => item.id.clone(),
        RefKind::AdminPassword => t("azworkspace-access-item-admin"),
        RefKind::PreviewLinks => t("azworkspace-access-item-previews"),
        RefKind::ServerAccount => t_args("azworkspace-access-ends-all", &[("name", Arg::from(item.id.clone()))]),
        RefKind::OrderKey => t_args("azworkspace-access-item-order-key", &[("name", Arg::from(if item.label.trim().is_empty() { item.id.clone() } else { item.label.clone() }))]),
        _ if item.label.trim().is_empty() => item.id.clone(),
        _ => item.label.clone(),
    }
}

/// The line about ssh sessions on the sheet, for example "Ends 2 sessions".
fn sessions_words(ws: &Ws, work: &Work) -> Option<String> {
    let Work::Take { place: place @ Place::Shell { .. }, items, .. } = work else { return None };
    let Some(Ok(seen)) = ws.access_ui.looks.get(place) else { return None };
    Some(match &seen.sessions {
        Sessions::Of(open) => {
            let count = open.iter().filter(|key| items.iter().any(|i| i.kind == RefKind::SshKey && i.id == **key)).count();
            t_args("azworkspace-access-ends-sessions", &[("count", Arg::from(count as u64))])
        }
        Sessions::NotKnown => t("azworkspace-access-ends-its-sessions"),
    })
}

/// The account of that name in the last look at the server.
fn account_at<'a>(ws: &'a Ws, place: &Place, name: &str) -> Option<&'a Account> {
    ws.access_ui.looks.get(place)?.as_ref().ok()?.accounts.iter().find(|a| a.name == name)
}

/// The lines that name what stops with an account, for example "Websites that stop: example.org". A list that could not be read has a line too.
fn stops_words(name: &str, stops: &Stops) -> Vec<String> {
    let lists = [
        (&stops.services, "azworkspace-access-stops-services", "azworkspace-access-stops-services-unread"),
        (&stops.jobs, "azworkspace-access-stops-jobs", "azworkspace-access-stops-jobs-unread"),
        (&stops.sites, "azworkspace-access-stops-sites", "azworkspace-access-stops-sites-unread"),
    ];
    let mut lines: Vec<String> = lists
        .into_iter()
        .filter_map(|(names, stop, unread)| match names {
            Names::NotKnown => Some(t_args(unread, &[("name", Arg::from(name.to_string()))])),
            Names::Of(names) if names.is_empty() => None,
            Names::Of(names) => Some(t_args(stop, &[("names", Arg::from(names.join(", ")))])),
        })
        .collect();
    if lines.is_empty() {
        lines.push(t_args("azworkspace-access-stops-none", &[("name", Arg::from(name.to_string()))]));
    }
    match &stops.root_jobs {
        Names::Of(names) if !names.is_empty() => lines.push(t_args("azworkspace-access-stops-root-jobs", &[("names", Arg::from(names.join(", ")))])),
        // the line about the jobs of the account says it already
        Names::Of(_) | Names::NotKnown => {}
    }
    lines
}

/// What stops with the accounts that end in this step because only one person uses them. A shared account has a row of its own.
fn accounts_words(ws: &Ws, work: &Work) -> Vec<String> {
    let Work::Take { place, items, .. } = work else { return Vec::new() };
    let ended = items.iter().filter(|i| i.kind == RefKind::ServerAccount).filter_map(|i| account_at(ws, place, &i.id));
    ended.filter(|a| a.usage == AccountUse::OnePerson).flat_map(|a| stops_words(&a.name, &a.stops)).collect()
}

/// The words of a step: the place and what is there, or what a person has to do.
fn work_words(ws: &Ws, work: &Work) -> (String, String) {
    match work {
        Work::Take { place, items, .. } => (place_words(ws, place), items.iter().map(item_words).collect::<Vec<_>>().join(", ")),
        Work::Look { place, items } => (place_words(ws, place), if items.is_empty() { t("azworkspace-access-not-asked") } else { items.iter().map(item_words).collect::<Vec<_>>().join(", ") }),
        Work::Hours { place, hours } => (place_words(ws, place), t_args("azworkspace-access-hours", &[("count", Arg::from(u64::from(*hours)))])),
        Work::Hand(hand) => {
            let at = match hand {
                Hand::Unassigned { place, .. } | Hand::Foreign { place, .. } | Hand::Back { place, .. } | Hand::LeftBehind { place, .. } => place_words(ws, place),
                Hand::MailForwarding { server, .. } => place_words(ws, &Place::Mail { server: server.clone() }),
                Hand::ServerWays { server, .. } | Hand::ServerPassword { server } | Hand::ServerSettings { server } | Hand::ServerPartial { server } => place_name(ws, &Place::Shell { server: server.clone() }),
                _ => String::new(),
            };
            let mut said = ws_look::say(&hand.words());
            if let Hand::MailForwarding { found, .. } | Hand::ServerWays { found, .. } = hand {
                if !found.is_empty() {
                    said = format!("{said}: {}", found.join("; "));
                }
            }
            if let Hand::Foreign { items, .. } | Hand::Back { items, .. } = hand {
                said = format!("{said} {}", items.iter().take(20).map(item_words).collect::<Vec<_>>().join(", "));
            }
            if let Hand::FileLinks { until } = hand {
                said = t_args("azworkspace-access-links-until", &[("day", Arg::from(date_words(azworkspace_core::groups::day_of(*until))))]);
            }
            if at.is_empty() {
                (said, String::new())
            } else {
                (at, said)
            }
        }
    }
}

fn row(id: &str, mark: Dom, title: &str, below: &[String], end: Vec<Dom>) -> Dom {
    let mut lines = vec![pieces::block("font-size: 13px;", pieces::text(title))];
    lines.extend(below.iter().filter(|b| !b.is_empty()).map(|b| pieces::block("font-size: 12px; opacity: 0.72; word-break: break-word;", pieces::text(b.as_str()))));
    // buttons that do not fit beside the words go under them
    let mut inside = vec![mark, pieces::column("gap: 1px; flex-grow: 1; flex-basis: 0px; min-width: 150px;", lines)];
    if !end.is_empty() {
        inside.push(pieces::flex_row("gap: 8px; align-items: center; flex-shrink: 0;", end));
    }
    pieces::flex_row("gap: 10px; align-items: center; flex-wrap: wrap; padding: 6px 0px; border-top: 1px solid rgba(127, 127, 127, 0.2); min-width: 0px;", inside).with_id(id)
}

// ---- before: the plan ----

/// The rows of a plan: what goes by itself, then what a person has to do.
fn plan_rows(ws: &Ws, app: &RefAny, plan: &Plan) -> Vec<Dom> {
    let mut rows = Vec::new();
    // the deploy keys have their question below: a row up here would say that it is decided
    let asked = |w: &&Work| matches!(w, Work::Take { place: Place::DeployKeys { .. }, .. });
    let (hand, own): (Vec<&Work>, Vec<&Work>) = plan.steps.iter().filter(|w| !asked(w)).partition(|w| matches!(w, Work::Hand(_)));
    if !own.is_empty() {
        rows.push(heading(&t("azworkspace-access-plan-goes")));
    }
    for (i, work) in own.into_iter().enumerate() {
        let (title, items) = work_words(ws, work);
        let off = work.place().and_then(|p| plan.off.iter().find(|(o, _)| o == p));
        let (mark, below) = match off {
            Some((_, why)) => (dot(Level::Warn), vec![items, format!("{} {}", ws_look::say(why), t("azworkspace-access-plan-later"))]),
            None => (dot(Level::Ok), std::iter::once(items).chain(sessions_words(ws, work)).chain(accounts_words(ws, work)).collect()),
        };
        rows.push(row(&format!("workspace-access-plan-{i}"), mark, &title, &below, Vec::new()));
    }
    rows.extend(plan.shared.iter().enumerate().map(|(i, (place, account))| shared_row(ws, app, i, place, account)));
    let (keys, foreign): (Vec<_>, Vec<_>) = plan.foreign.iter().partition(|(place, _)| matches!(place, Place::DeployKeys { .. }));
    rows.extend(key_question(ws, app, &keys));
    if !foreign.is_empty() {
        rows.push(heading(&t("azworkspace-access-plan-foreign")));
        rows.push(muted(&t("azworkspace-access-foreign-effect")));
        let count = |stays: bool| foreign.iter().filter(|(_, e)| ws.access_ui.decided.iter().any(|d| d.same(&e.item)) && ws.access_ui.choice.spare.iter().any(|s| s.same(&e.item)) == stays).count();
        let items: Vec<Ref> = foreign.iter().map(|(_, e)| e.item.clone()).collect();
        rows.push(controls(vec![
            chip(app, &t("azworkspace-access-foreign-all-go"), "workspace-access-foreign-all-go", go(AccessAct::Choose { items: items.clone(), stay: false }), count(false) == foreign.len()),
            chip(app, &t("azworkspace-access-foreign-all-stay"), "workspace-access-foreign-all-stay", go(AccessAct::Choose { items, stay: true }), count(true) == foreign.len()),
        ]));
        rows.extend(foreign.iter().enumerate().map(|(i, (_, entry))| foreign_row(ws, app, i, entry)));
    }
    if !hand.is_empty() {
        rows.push(heading(&t("azworkspace-access-plan-hand")));
    }
    for (i, work) in hand.into_iter().enumerate() {
        let (title, below) = work_words(ws, work);
        rows.push(row(&format!("workspace-access-hand-{i}"), grey_dot(), &title, &[below], Vec::new()));
    }
    rows
}

/// The row of a shared account such as `deploy`, with two choices: "Sessions of the key only" (preselected) and "Ends all programs of deploy".
fn shared_row(ws: &Ws, app: &RefAny, i: usize, place: &Place, account: &Ref) -> Dom {
    let all = ws.access_ui.choice.everything.iter().any(|(at, one)| at == place && one.same(account));
    let choose = |ends: Ends| go(AccessAct::EndsAt { place: place.clone(), account: account.clone(), ends });
    let id = format!("workspace-access-shared-{i}");
    let end = vec![
        chip(app, &t("azworkspace-access-ends-only-sessions"), &format!("{id}-sessions"), choose(Ends::SessionsOfKey), !all),
        chip(app, &item_words(account), &format!("{id}-all"), choose(Ends::EverythingOf(account.id.clone())), all),
    ];
    let mut below = vec![place_name(ws, place)];
    if !all {
        below.push(t_args("azworkspace-access-shared-started", &[("name", Arg::from(account.id.clone()))]));
    }
    below.extend(stops_words(&account.id, &account_at(ws, place, &account.id).map(|a| a.stops.clone()).unwrap_or_default()));
    row(&id, dot(if all { Level::Warn } else { Level::Ok }), &t_args("azworkspace-access-shared", &[("name", Arg::from(account.id.clone()))]), &below, end)
}

/// "Replace these keys?" for the deploy keys that the person made: one answer for all, or one for each. Nothing is chosen beforehand.
fn key_question(ws: &Ws, app: &RefAny, keys: &[&(Place, Entry)]) -> Vec<Dom> {
    if keys.is_empty() {
        return Vec::new();
    }
    let answer = |item: &Ref| ws.access_ui.decided.iter().any(|d| d.same(item)).then(|| ws.access_ui.choice.spare.iter().any(|s| s.same(item)));
    let chips = |id: &str, items: Vec<Ref>| {
        let all = |stay: bool| items.iter().all(|item| answer(item) == Some(stay));
        let (yes, no) = (all(false), all(true));
        vec![
            chip(app, &t("azworkspace-access-keys-yes"), &format!("{id}-yes"), go(AccessAct::Choose { items: items.clone(), stay: false }), yes),
            chip(app, &t("azworkspace-access-keys-no"), &format!("{id}-no"), go(AccessAct::Choose { items, stay: true }), no),
        ]
    };
    let mut rows = vec![heading(&t("azworkspace-access-keys-ask")), controls(chips("workspace-access-keys-all", keys.iter().map(|(_, entry)| entry.item.clone()).collect()))];
    rows.extend(keys.iter().enumerate().map(|(i, (place, entry))| {
        let id = format!("workspace-access-key-{i}");
        let mark = if answer(&entry.item) == Some(false) { dot(Level::Ok) } else { grey_dot() };
        row(&id, mark, &item_words(&entry.item), &[place_name(ws, place)], if keys.len() > 1 { chips(&id, vec![entry.item.clone()]) } else { Vec::new() })
    }));
    rows
}

fn foreign_row(ws: &Ws, app: &RefAny, i: usize, entry: &Entry) -> Dom {
    let stays = ws.access_ui.choice.spare.iter().any(|s| s.same(&entry.item));
    let decided = ws.access_ui.decided.iter().any(|s| s.same(&entry.item));
    let choose = |stay: bool| go(AccessAct::Choose { items: vec![entry.item.clone()], stay });
    let kind = t(match entry.item.kind {
        RefKind::ApiKey => "azworkspace-access-item-api-key",
        RefKind::MailApp => "azworkspace-access-item-mail-app",
        RefKind::MailGrant => "azworkspace-access-item-mail-grant",
        _ => "azworkspace-access-item-app-password",
    });
    let made = entry.made_at.map_or_else(String::new, |at| date_words(azworkspace_core::groups::day_of(at)));
    let end = vec![
        chip(app, &t("azworkspace-access-foreign-goes"), &format!("workspace-access-foreign-{i}-goes"), choose(false), decided && !stays),
        chip(app, &t("azworkspace-access-foreign-stays"), &format!("workspace-access-foreign-{i}-stays"), choose(true), decided && stays),
    ];
    row(&format!("workspace-access-foreign-{i}"), if stays || !decided { grey_dot() } else { dot(Level::Ok) }, &item_words(&entry.item), &[format!("{kind} {made}")], end)
}

fn looking(ws: &Ws) -> Option<Dom> {
    (ws.access_ui.looking > 0).then(|| muted(&t_args("azworkspace-access-looking", &[("count", Arg::from(ws.access_ui.looking as u64))])).with_id("workspace-access-looking"))
}

/// The sheet before a person is removed: who takes over, what goes where, what cannot be taken back.
pub(crate) fn offboard(ws: &Ws, app: &RefAny, person: &str) -> Vec<Dom> {
    let mut rows = vec![heading(&t_args("azworkspace-groups-offboard-title", &[("name", Arg::from(person_name(ws, person)))]))];
    rows.extend(said(ws));
    let close = || controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)]);
    let actor = ws.actor();
    let c = azworkspace_core::groups::GroupCtx { actor: &actor, today: ws.today(), limits: &ws.limits };
    let plan = ws.workspace.check_removal(&c, person).and_then(|()| {
        plan_removal(&ws.workspace, &ws.workspace.access, &ws.access_ui.looks, &all_places(ws), person, &ws.access_ui.choice, ws.clock())
    });
    let plan = match plan {
        Ok(plan) => plan,
        Err(words) => {
            rows.push(plain(&ws_look::say(&words)).with_id("workspace-offboard-refused"));
            rows.push(close());
            return rows;
        }
    };
    let needed = needs_successor(&ws.workspace, person, ws.today());
    let there = successors(&ws.workspace, person);
    // the one who made the workspace and stands in no list yet takes over once their address is there
    let alone = needed && there.is_empty() && crate::ws_people::is_unlisted(ws);
    if alone {
        rows.push(plain(&t("azworkspace-access-successor-you")).with_id("workspace-access-successor-you"));
        rows.push(controls(vec![button(app, "azworkspace-people-your-address", "workspace-access-your-address", Act::AddMyself)]));
    } else if needed {
        rows.push(heading(&t("azworkspace-access-successor")));
        let picked = ws.access_ui.successor.as_deref();
        let chips = there
            .into_iter()
            .enumerate()
            .map(|(i, p)| chip(app, &person_name(ws, &p.id), &format!("workspace-access-successor-{i}"), go(AccessAct::Successor(p.id.clone())), picked == Some(p.id.as_str())))
            .collect();
        rows.push(pieces::flex_row("gap: 6px; flex-wrap: wrap;", chips).with_id("workspace-access-successors"));
    }
    rows.extend(looking(ws));
    rows.extend(plan_rows(ws, app, &plan));
    if let Ok(lists) = ws.workspace.offboard_plan(person, ws.today()) {
        let names: Vec<String> = lists.left.iter().filter_map(|id| ws.workspace.groups.get(id)).map(group_name).collect();
        if !names.is_empty() {
            // a group with an owner above it goes to that owner, the others to the one who was chosen
            let mut below = vec![names.join(", ")];
            for (id, to) in &lists.handed_over {
                let (Some(group), Some(to)) = (ws.workspace.groups.get(id), to.as_deref().or(ws.access_ui.successor.as_deref())) else { continue };
                below.push(t_args("azworkspace-groups-handover-to", &[("group", Arg::from(group_name(group))), ("person", Arg::from(person_name(ws, to)))]));
            }
            rows.push(row("workspace-offboard-groups", dot(Level::Ok), &t("azworkspace-people-groups"), &below, Vec::new()));
        }
    }
    rows.push(muted(&t("azworkspace-access-cannot")).with_id("workspace-offboard-warning"));
    // the list may still grow while places are asked: the button waits for them
    let heir = !needed || ws.access_ui.successor.is_some();
    let decided = !undecided(ws, &plan);
    let ready = ws.access_ui.looking == 0 && heir && decided;
    let reason = if ws.access_ui.looking > 0 {
        "azworkspace-access-wait"
    } else if alone {
        "azworkspace-access-successor-you"
    } else if !heir {
        "azworkspace-access-successor-needed"
    } else {
        "azworkspace-access-foreign-decide"
    };
    let remove = act(PeopleAct::Offboard(person.to_string()));
    let last = if ready { danger(app, "azworkspace-groups-offboard-go", "workspace-offboard-go", remove) } else { ws_look::idle_button(app, "azworkspace-groups-offboard-go", "workspace-offboard-go", remove, reason) };
    rows.push(controls(vec![button(app, "azworkspace-groups-cancel", "workspace-sheet-cancel", Act::CloseSheet), last]));
    rows
}

/// The sheet of a change of a group, a role or a rule that takes access away.
pub(crate) fn change(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said(ws).into_iter().collect();
    let Some(after) = ws.access_ui.after.as_deref() else {
        rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)]));
        return rows;
    };
    let (today, places) = (ws.today(), all_places(ws));
    for (person, plan) in plan_change((&ws.workspace, today), (after, today), &ws.access_ui.looks, &places) {
        rows.push(pieces::block("font-size: 14px; font-weight: bold;", pieces::text(person_name(ws, &person))));
        rows.extend(plan_rows(ws, app, &plan));
    }
    rows.extend(hours_rows(ws, after));
    rows.push(controls(vec![button(app, "azworkspace-groups-cancel", "workspace-sheet-cancel", Act::CloseSheet), danger(app, "azworkspace-access-go-on", "workspace-access-go-on", go(AccessAct::GoOn))]));
    rows
}

fn hours_rows(ws: &Ws, after: &Workspace) -> Vec<Dom> {
    plan_hours(after, &after.access, &ws.access_ui.looks, ws.today())
        .into_iter()
        .enumerate()
        .map(|(i, (place, hours))| {
            let (title, below) = work_words(ws, &Work::Hours { place, hours });
            row(&format!("workspace-access-hours-{i}"), dot(Level::Ok), &title, &[below], Vec::new())
        })
        .collect()
}

// ---- after: what is still open ----

fn step_row(ws: &Ws, app: &RefAny, job: &Job, step: &Step) -> Dom {
    let (title, items) = work_words(ws, &step.work);
    let id = format!("workspace-access-step-{}", step.id);
    // what ends a step of a person; None for the ones that a worker does
    let ends = if let Work::Hand(hand) = &step.work { Some(hand.ends()) } else { None };
    let shown_at = if let Work::Hand(hand) = &step.work { hand.shown_at() } else { step.work.place().cloned() };
    let is_gone = shown_at.is_some_and(|place| is_server_gone(&ws.workspace, &place));
    let (mark, state, mut below) = match &step.state {
        StepState::Done { proven: true, .. } => (dot(Level::Ok), tag(&t("azworkspace-access-state-done"), GREEN), vec![items]),
        // nobody could ask it: this one is no success
        StepState::Done { .. } if is_gone => (dot(Level::Warn), tag(&t("azworkspace-access-state-open"), YELLOW), vec![items, t("azworkspace-access-server-gone")]),
        StepState::Done { .. } => {
            let state = if ends == Some(EndsBy::Answer) { "azworkspace-access-log-spared" } else { "azworkspace-access-state-said" };
            (dot(Level::Ok), tag(&t(state), GREY), vec![items])
        }
        StepState::Running => (grey_dot(), tag(&t("azworkspace-access-state-running"), GREY), vec![items]),
        StepState::Waiting => {
            let (state, color) = match ends {
                None => ("azworkspace-access-state-waiting", YELLOW),
                Some(EndsBy::Day) => ("azworkspace-access-state-ends", GREY),
                Some(EndsBy::System) => ("azworkspace-access-state-open", YELLOW),
                Some(EndsBy::Answer | EndsBy::Task) => ("azworkspace-access-state-hand", YELLOW),
            };
            (grey_dot(), tag(&t(state), color), vec![items])
        }
        StepState::Open { why, also, .. } => {
            let below = std::iter::once(items).chain(std::iter::once(why).chain(also).map(ws_look::say)).collect();
            (dot(Level::Warn), tag(&t("azworkspace-access-state-open"), YELLOW), below)
        }
    };
    below.extend(ws.workspace.access.stopped_words(step.work.place(), &job.person).as_ref().map(ws_look::say));
    let mut end = vec![state];
    // a program puts the key back: all programs of the account can be ended
    if let StepState::Open { back, .. } = &step.state {
        let accounts: Vec<(&Account, Ref)> = back.iter().filter_map(|account| Some((account, account.everything()?))).collect();
        below.extend(accounts.iter().flat_map(|(account, _)| stops_words(&account.name, &account.stops)));
        if !accounts.is_empty() {
            let label = accounts.iter().map(|(_, all)| item_words(all)).collect::<Vec<_>>().join(", ");
            end.push(ws_look::danger_text(app, &label, &format!("{id}-take"), go(AccessAct::TakeForeign { job: job.id.clone(), step: step.id })));
        }
    }
    let back = matches!(step.work, Work::Hand(Hand::Back { .. }));
    // "Replace these keys?" of a place that answered later
    if matches!(step.work, Work::Hand(Hand::Foreign { place: Place::DeployKeys { .. }, .. })) && !step.is_done() {
        end.push(button(app, "azworkspace-access-keys-yes", &format!("{id}-take"), go(AccessAct::TakeForeign { job: job.id.clone(), step: step.id })));
        end.push(button(app, "azworkspace-access-keys-no", &format!("{id}-done"), go(AccessAct::Confirm { job: job.id.clone(), step: step.id })));
        return row(&id, mark, &title, &below, end);
    }
    if (back || matches!(step.work, Work::Hand(Hand::Foreign { .. }))) && !step.is_done() {
        end.push(danger(app, "azworkspace-access-foreign-goes", &format!("{id}-take"), go(AccessAct::TakeForeign { job: job.id.clone(), step: step.id })));
    }
    // whether a way in is closed says the system that has it: there is no button for that
    let answer = match ends {
        _ if step.is_done() => None,
        Some(EndsBy::Answer) if back => Some("azworkspace-access-allow"),
        Some(EndsBy::Answer) => Some("azworkspace-access-foreign-stays"),
        Some(EndsBy::Task) => Some("azworkspace-access-task-done"),
        Some(EndsBy::System | EndsBy::Day) | None => None,
    };
    if let Some(answer) = answer {
        end.push(button(app, answer, &format!("{id}-done"), go(AccessAct::Confirm { job: job.id.clone(), step: step.id })));
    }
    row(&id, mark, &title, &below, end)
}

/// The line over the steps of a job: how much is open, or since when the person is out.
fn job_line(job: &Job) -> String {
    match (&job.reading, open_ways(job)) {
        (Reading::Clean { at }, 0) if job.takes() => t_args("azworkspace-access-out", &[("day", Arg::from(date_words(azworkspace_core::groups::day_of(*at))))]),
        (_, 0) => t("azworkspace-access-all-done"),
        (_, open) => t_args("azworkspace-access-line", &[("count", Arg::from(open as u64))]),
    }
}

/// The reading at the end of a job: that it runs, or the places that did not say who gets in.
fn reading_rows(ws: &Ws, job: &Job) -> Vec<Dom> {
    match &job.reading {
        Reading::Runs { .. } => vec![muted(&t("azworkspace-access-reading")).with_id("workspace-access-reading")],
        Reading::Open { unread, .. } => {
            let one = |(i, unread): (usize, &azworkspace_core::access::model::Unread)| {
                let state = tag(&t("azworkspace-access-state-open"), YELLOW);
                row(&format!("workspace-access-unread-{i}"), dot(Level::Warn), &place_words(ws, &unread.place), &[ws_look::say(&unread.why)], vec![state])
            };
            unread.iter().enumerate().map(one).collect()
        }
        Reading::Due | Reading::Clean { .. } => Vec::new(),
    }
}

/// The sheet of one job: every step and how it stands.
pub(crate) fn job(ws: &Ws, app: &RefAny, id: &str) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said(ws).into_iter().collect();
    let Some(job) = ws.workspace.access.job(id) else {
        rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)]));
        return rows;
    };
    let name = if job.name.is_empty() { job.person.clone() } else { job.name.clone() };
    rows.push(heading(&name));
    rows.push(muted(&ws_look::say(&azworkspace_core::access::plan::cause_words(&job.cause))));
    rows.push(pieces::block("font-size: 14px; font-weight: bold;", pieces::text(job_line(job))).with_id("workspace-access-open"));
    let phases = [Phase::Administration, Phase::Sessions, Phase::Keys, Phase::Memberships, Phase::Rekey, Phase::ByHand];
    let in_order: Vec<&Step> = phases.iter().flat_map(|phase| job.steps.iter().filter(move |step| step.work.phase() == *phase)).collect();
    let (tasks, ways): (Vec<&Step>, Vec<&Step>) = in_order.into_iter().partition(|step| step.is_task());
    rows.extend(ways.into_iter().map(|step| step_row(ws, app, job, step)));
    rows.extend(reading_rows(ws, job));
    // no system of the workspace shows these
    let tasks: Vec<Dom> = tasks.into_iter().map(|step| step_row(ws, app, job, step)).collect();
    if !tasks.is_empty() {
        rows.push(heading(&t("azworkspace-access-tasks-title")).with_id("workspace-access-tasks"));
        rows.extend(tasks);
    }
    rows.push(muted(&t("azworkspace-access-cannot")));
    let mut end = vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)];
    // it went by itself: somebody may have given it back on purpose
    if job.cause == azworkspace_core::access::Cause::CameBack && job.steps.iter().any(|s| matches!(s.work, Work::Take { .. })) {
        end.push(button(app, "azworkspace-access-allow", "workspace-access-allow", go(AccessAct::Allow(job.id.clone()))));
    }
    if matches!(job.reading, Reading::Open { .. }) || job.steps.iter().any(|s| matches!(s.state, StepState::Open { .. })) {
        end.push(primary(app, "azworkspace-access-again", "workspace-access-again", go(AccessAct::Again(job.id.clone()))));
    }
    rows.push(controls(end));
    rows
}

/// The cards above the list of the people: what is still open, the mailboxes that are kept, the things
/// that belong to nobody.
pub(crate) fn cards(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let mut out = Vec::new();
    if let Some(jump) = asked_day(ws) {
        let said = [("before", Arg::from(date_year_words(jump.before))), ("count", Arg::from(jump.people as u64))];
        out.push(card(
            "workspace-access-day-card",
            vec![
                heading(&t_args("azworkspace-access-day-title", &[("day", Arg::from(date_year_words(jump.today)))])),
                plain(&t_args("azworkspace-access-day-text", &said)),
                controls(vec![button(app, "azworkspace-access-day-yes", "workspace-access-day-yes", go(AccessAct::DayIsRight))]),
            ],
        ));
    }
    let book = &ws.workspace.access;
    let open: Vec<&Job> = book.open_jobs().into_iter().filter(|j| open_steps(j) > 0).collect();
    if !open.is_empty() {
        let mut rows = vec![heading(&t("azworkspace-access-open-title"))];
        for job in open {
            let name = if job.name.is_empty() { job.person.clone() } else { job.name.clone() };
            let unread = job.unread().iter().map(|one| place_words(ws, &one.place));
            let first = job.open().into_iter().map(|s| work_words(ws, &s.work).0).chain(unread).take(3).collect::<Vec<_>>().join(", ");
            let show = button(app, "azworkspace-access-show", &format!("workspace-access-job-{}", job.id), act(PeopleAct::Sheet(GroupSheet::Access { job: job.id.clone() })));
            let count = tag(&open_steps(job).to_string(), YELLOW);
            rows.push(row(&format!("workspace-access-row-{}", job.id), dot(Level::Warn), &name, &[first], vec![count, show]));
        }
        out.push(card("workspace-access-open-card", rows));
    }
    if !book.kept.is_empty() {
        let mut rows = vec![heading(&t("azworkspace-access-kept-title"))];
        rows.extend(book.kept.iter().enumerate().map(|(i, kept)| kept_row(ws, app, i, kept)));
        out.push(card("workspace-access-kept-card", rows));
    }
    let stopped: Vec<&Stopped> = book.may_start().into_iter().filter(|one| ws.workspace.server(&one.server).is_some()).collect();
    if !stopped.is_empty() {
        let mut rows = vec![heading(&t("azworkspace-access-stopped-title"))];
        rows.extend(stopped.into_iter().enumerate().map(|(i, one)| stopped_row(ws, app, i, one)));
        out.push(card("workspace-access-stopped-card", rows));
    }
    let strangers = strangers_here(ws);
    if !strangers.is_empty() {
        let mut rows = vec![heading(&t("azworkspace-access-strangers-title"))];
        rows.extend(strangers.iter().take(50).enumerate().map(|(i, (person, place))| {
            let group = ws.workspace.access.group_of(place).and_then(|g| ws.workspace.groups.get(g)).map(group_name).unwrap_or_default();
            let below = format!("{}, {}", place_words(ws, place), t_args("azworkspace-access-strangers-group", &[("group", Arg::from(group))]));
            let take = danger(app, "azworkspace-access-foreign-goes", &format!("workspace-access-stranger-{i}-take"), go(AccessAct::TakeStranger { person: person.clone(), place: place.clone() }));
            row(&format!("workspace-access-stranger-{i}"), dot(Level::Warn), &person_name(ws, person), &[below], vec![take])
        }));
        out.push(card("workspace-access-strangers-card", rows));
    }
    let nobody = unassigned(ws);
    if !nobody.is_empty() {
        let mut rows = vec![heading(&t("azworkspace-access-nobody-title"))];
        rows.extend(nobody.iter().take(50).enumerate().map(|(i, (place, item))| {
            let pick = button(app, "azworkspace-access-assign", &format!("workspace-access-assign-{i}"), go(AccessAct::AskOwner { place: place.clone(), item: item.clone() }));
            row(&format!("workspace-access-nobody-{i}"), grey_dot(), &item_words(item), &[place_words(ws, place)], vec![pick])
        }));
        out.push(card("workspace-access-nobody-card", rows));
    }
    out
}

fn stopped_row(ws: &Ws, app: &RefAny, i: usize, one: &Stopped) -> Dom {
    let end = match one.state {
        StoppedState::Rests => button(app, "azworkspace-access-start-again", &format!("workspace-access-stopped-{i}-start"), go(AccessAct::StartAgain { server: one.server.clone(), account: one.account.clone() })),
        StoppedState::Starts => tag(&t("azworkspace-access-state-running"), GREY),
    };
    let programs = match &one.programs {
        Names::Of(names) => names.join(", "),
        Names::NotKnown => String::new(),
    };
    let place = place_words(ws, &Place::Shell { server: one.server.clone() });
    row(&format!("workspace-access-stopped-{i}"), grey_dot(), &one.account, &[place, programs], vec![end])
}

fn kept_row(ws: &Ws, app: &RefAny, i: usize, kept: &Kept) -> Dom {
    let asked = ws.access_ui.release.as_deref() == Some(kept.address.as_str());
    let end = if asked {
        vec![
            button(app, "azworkspace-groups-cancel", &format!("workspace-access-kept-{i}-cancel"), go(AccessAct::AskRelease(None))),
            danger(app, "azworkspace-access-release", &format!("workspace-access-kept-{i}-release-yes"), go(AccessAct::Release(kept.address.clone()))),
        ]
    } else {
        vec![
            button(app, "azworkspace-access-new-password", &format!("workspace-access-kept-{i}-password"), go(AccessAct::NewPassword(kept.address.clone()))),
            button(app, "azworkspace-access-release", &format!("workspace-access-kept-{i}-release"), go(AccessAct::AskRelease(Some(kept.address.clone())))),
        ]
    };
    let to = t_args("azworkspace-access-kept-for", &[("name", Arg::from(person_name(ws, &kept.successor)))]);
    let below = if asked { t("azworkspace-access-release-ask") } else { to };
    row(&format!("workspace-access-kept-{i}"), dot(if asked { Level::Warn } else { Level::Ok }), &kept.address, &[below], end)
}

// ---- whose it is, and lost devices ----

/// How many people "Whose is it?" shows at once. The search finds the others.
const PEOPLE_SHOWN: usize = 40;

/// The devices a thing can be on, for a click.
const DEVICES: [&str; 4] = ["azworkspace-access-device-laptop", "azworkspace-access-device-desktop", "azworkspace-access-device-phone", "azworkspace-access-device-tablet"];

/// The sheet that says whose a key, a machine or a device is.
pub(crate) fn owner(ws: &Ws, app: &RefAny, place: &Place, item: &Ref) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said(ws).into_iter().collect();
    rows.push(plain(&item_words(item)));
    rows.push(muted(&place_words(ws, place)));
    rows.push(heading(&t("azworkspace-access-owner")));
    let picked = ws.access_ui.owner.as_deref().unwrap_or("");
    // somebody who left may still be the one: then it is taken away with the rest
    let left = ws.workspace.access.jobs.iter().filter(|j| j.cause == azworkspace_core::access::Cause::Removed && ws.workspace.person(&j.person).is_none()).map(|j| (j.person.clone(), j.name.clone()));
    let query = ws.drafts.group_query.trim().to_lowercase();
    rows.push(field(app, Field::GroupQuery, &ws.drafts.group_query, "azworkspace-groups-add-search", "azworkspace-groups-add-search-placeholder", "workspace-access-owner-query", "gap: 3px;"));
    // those who left come first: it is mostly theirs
    let left = left.filter(|(person, name)| query.is_empty() || name.to_lowercase().contains(&query) || picked == person);
    let there = ws.workspace.people.iter().filter(|p| matches(p, &query) || p.is(picked)).map(|p| (p.id.clone(), person_name(ws, &p.id)));
    let is_picked = |id: &str| picked == id || ws.workspace.person(picked).is_some_and(|p| p.id == id);
    let chips = left.chain(there).take(PEOPLE_SHOWN).enumerate().map(|(i, (person, name))| chip(app, &name, &format!("workspace-access-owner-{i}"), go(AccessAct::PickOwner(person.clone())), is_picked(&person))).collect();
    rows.push(pieces::flex_row("gap: 6px; flex-wrap: wrap;", chips));
    rows.push(heading(&t("azworkspace-access-device")));
    let chips = DEVICES.iter().enumerate().map(|(i, key)| chip(app, &t(key), &format!("workspace-access-device-{i}"), go(AccessAct::PickDevice(t(key))), ws.access_ui.device == t(key))).collect();
    rows.push(pieces::flex_row("gap: 6px; flex-wrap: wrap;", chips));
    rows.push(controls(vec![button(app, "azworkspace-groups-cancel", "workspace-sheet-cancel", Act::CloseSheet), primary(app, "azworkspace-access-save", "workspace-access-owner-save", go(AccessAct::SaveOwner))]));
    rows
}

/// What a person holds, on their card: the things and the devices they are on, each with "Lost".
pub(crate) fn holds(ws: &Ws, app: &RefAny, person: &str) -> Vec<Dom> {
    let book = &ws.workspace.access;
    let may = ws.allowed(None).contains(&GroupAction::SetMemberRole);
    let held: Vec<_> = book.held_by(person).collect();
    let mail = ws.workspace.person(person).is_some_and(azworkspace_core::admin_model::Person::may_have_mailbox);
    let mut rows = Vec::new();
    if !held.is_empty() {
        rows.push(muted(&t("azworkspace-access-holds")));
    }
    for (i, h) in held.iter().enumerate().take(50) {
        let change = gbutton(app, "azworkspace-access-change", &format!("workspace-person-holds-{i}-change"), go(AccessAct::AskOwner { place: h.place.clone(), item: h.item.clone() }), may, "azworkspace-groups-not-allowed");
        rows.push(row(&format!("workspace-person-holds-{i}"), grey_dot(), &place_words(ws, &h.place), &[item_words(&h.item), h.device.clone()], vec![change]));
    }
    let mut devices = book.devices_of(person);
    // the mail program can be on a device nobody noted
    if mail {
        devices.push(String::new());
    }
    for (i, device) in devices.into_iter().enumerate() {
        let ask = act(PeopleAct::Sheet(GroupSheet::Lost { person: person.to_string(), device: device.clone() }));
        let label = if device.is_empty() { t("azworkspace-access-lost-any") } else { t_args("azworkspace-access-lost", &[("device", Arg::from(device))]) };
        rows.push(controls(vec![if may { ws_look::button_text(app, &label, &format!("workspace-person-lost-{i}"), ask) } else { muted(&label) }]));
    }
    rows
}

/// The question before a lost device is closed.
pub(crate) fn lost(ws: &Ws, app: &RefAny, person: &str, device: &str) -> Vec<Dom> {
    let mut rows = vec![heading(&if device.is_empty() { person_name(ws, person) } else { format!("{}: {device}", person_name(ws, person)) })];
    rows.extend(said(ws));
    let places = all_places(ws);
    let sites = azworkspace_core::access::plan::Sites { looks: &ws.access_ui.looks, places: &places, choice: &ws.access_ui.choice };
    let plan = azworkspace_core::access::plan::plan_lost(&ws.workspace, person, device, sites);
    rows.extend(plan_rows(ws, app, &plan));
    rows.push(muted(&t("azworkspace-access-lost-rest")));
    let lost = go(AccessAct::Lost { person: person.to_string(), device: device.to_string() });
    rows.push(controls(vec![button(app, "azworkspace-groups-cancel", "workspace-sheet-cancel", Act::CloseSheet), if ws.access_ui.looking > 0 { ws_look::idle_button(app, "azworkspace-access-lost-go", "workspace-access-lost-go", lost, "azworkspace-access-wait") } else if undecided(ws, &plan) { ws_look::idle_button(app, "azworkspace-access-lost-go", "workspace-access-lost-go", lost, "azworkspace-access-keys-decide") } else { danger(app, "azworkspace-access-lost-go", "workspace-access-lost-go", lost) }]));
    rows
}

/// What an entry of the log says.
fn act_words(act: LogAct) -> String {
    t(match act {
        LogAct::Started => "azworkspace-access-log-started",
        LogAct::TakenAway => "azworkspace-access-state-done",
        LogAct::StillOpen => "azworkspace-access-state-open",
        LogAct::SaidDone => "azworkspace-access-state-said",
        LogAct::Out => "azworkspace-access-log-out",
        LogAct::RanOut => "azworkspace-access-log-ran-out",
        LogAct::CameBack => "azworkspace-access-cause-back",
        LogAct::Assigned => "azworkspace-access-log-assigned",
        LogAct::BecameOwner => "azworkspace-access-log-owner",
        LogAct::LostAccount => "azworkspace-access-log-not-owner",
        LogAct::HandedOver => "azworkspace-access-log-handed-over",
        LogAct::Released => "azworkspace-access-log-released",
        LogAct::StartedAgain => "azworkspace-access-log-started-again",
        LogAct::Spared => "azworkspace-access-log-spared",
    })
}

/// The newest entries of the log, and whether every line of it fits.
pub(crate) fn log(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said(ws).into_iter().collect();
    match &ws.access_ui.log {
        None => rows.push(muted(&t("azworkspace-busy-access"))),
        Some(Err(words)) => rows.push(plain(&ws_look::say(words))),
        Some(Ok(page)) => {
            let (level, words) = match page.broken_at {
                None => (Level::Ok, t_args("azworkspace-access-log-whole", &[("count", Arg::from(page.count as u64))])),
                Some(line) => (Level::Fail, t_args("azworkspace-access-log-broken", &[("line", Arg::from(line as u64))])),
            };
            rows.push(row("workspace-access-log-check", dot(level), &words, &[], Vec::new()));
            for (i, event) in page.events.iter().enumerate() {
                let place = event.place.as_ref().map(|p| place_words(ws, p)).unwrap_or_default();
                let items = event.items.iter().map(item_words).collect::<Vec<_>>().join(", ");
                let why = event.why.as_ref().map(ws_look::say).unwrap_or_default();
                let by = if event.by.is_empty() { String::new() } else { t_args("azworkspace-access-log-by", &[("name", Arg::from(person_name(ws, &event.by)))]) };
                let title = format!("{}, {}: {}", date_words(azworkspace_core::groups::day_of(event.at)), person_name(ws, &event.person), act_words(event.act));
                rows.push(row(&format!("workspace-access-log-{i}"), grey_dot(), &title, &[place, items, why, by], Vec::new()));
            }
        }
    }
    rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)]));
    rows
}

/// Which places are for one group only.
pub(crate) fn places_of_group(ws: &Ws, app: &RefAny, group: &str) -> Vec<Dom> {
    let mut rows: Vec<Dom> = said(ws).into_iter().collect();
    rows.push(heading(&ws.workspace.groups.get(group).map_or_else(|| group.to_string(), group_name)));
    rows.extend(looking(ws));
    let places: Vec<Place> = all_places(ws).into_iter().filter(|p| matches!(p, Place::Site { .. } | Place::Shell { .. } | Place::Drive { .. })).collect();
    if places.is_empty() {
        rows.push(muted(&t("azworkspace-access-places-none")));
    }
    // a place that was not asked yet cannot say who would lose it: the choice waits
    let places = if ws.access_ui.looking > 0 { Vec::new() } else { places };
    for (i, place) in places.into_iter().enumerate() {
        let of = ws.workspace.access.group_of(&place).map(str::to_string);
        let mine = of.as_deref() == Some(group);
        let other = of.filter(|_| !mine).and_then(|g| ws.workspace.groups.get(&g).map(group_name)).unwrap_or_default();
        let asked = ws.access_ui.looks.get(&place).is_some_and(Result::is_ok);
        let other = if asked { other } else { format!("{other} {}", t("azworkspace-access-not-asked")).trim().to_string() };
        let press = |on: bool| act(PeopleAct::PlaceOfGroup { place: place.clone(), group: group.to_string(), on });
        let end = vec![
            chip(app, &t("azworkspace-access-places-all"), &format!("workspace-access-place-{i}-all"), press(false), !mine && other.is_empty()),
            chip(app, &t("azworkspace-access-places-group"), &format!("workspace-access-place-{i}-group"), press(true), mine),
        ];
        rows.push(row(&format!("workspace-access-place-{i}"), if mine { dot(Level::Ok) } else { grey_dot() }, &place_words(ws, &place), &[other], end));
    }
    rows.push(controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::CloseSheet)]));
    rows
}

#[cfg(test)]
#[path = "ws_access_ui_test.rs"]
mod ws_access_ui_test;
