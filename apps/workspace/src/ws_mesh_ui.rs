//! The mesh of the runners as the Runners tab shows it: the machines that ask to join (with the code and the fingerprint to
//! compare), the machines that build together, and the sheets of a request and of taking a machine out.
//!
//! A request is answered by a person who has compared the code and the fingerprint with the other computer's screen: the
//! sheet shows both, and none of its buttons is the default one. What the program says about a machine is shown as it
//! comes, already made safe by the model (`mesh`). The commands of a terminal are under the buttons.

use azul::prelude::*;
use azul_appkit::{
    commands::{Command, Commands},
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::Workspace,
    checks::Level,
    mesh::{requests_command, JoinRequest, Machine, MachineKind, MachineState, UpdateState},
};

use crate::{
    screen::Facts,
    ws_actions::Act,
    ws_cli,
    ws_commands::{card_bar, with_menu},
    ws_group_sheets::said_words,
    ws_groups_ui::{gbutton, tag, YELLOW},
    ws_look::{self, button, card, code, controls, danger, dot, grey_dot, heading, muted, plain, pressable},
    ws_mesh::{request, MeshAct, MeshSheet, MeshUi, Named},
    ws_runners::RunnersAct,
    ws_runners_ui::switch,
};

/// A button of the mesh as an `Act`.
pub(crate) fn act(a: MeshAct) -> Act {
    Act::Mesh(a)
}

/// The switch that says whether a request to join is told as a notification of the system. On the Runners tab and in the
/// settings.
pub(crate) fn notify_switch(model: &Workspace, app: &RefAny) -> Dom {
    let on = model.networks.notify_requests;
    switch(app, "workspace-mesh-notify", &t("azworkspace-mesh-notify-setting"), on, act(MeshAct::Notify(!on)), true)
}

/// The minutes a request has left, from the last look.
pub(crate) fn minutes_left(st: &MeshUi, request: &JoinRequest) -> usize {
    (request.expires_at.saturating_sub(st.looked_at) / 60) as usize
}

/// How long ago a machine asked, in words; none when its azci does not say it.
fn asked_ago(st: &MeshUi, request: &JoinRequest) -> Option<String> {
    let minutes = st.looked_at.saturating_sub(request.asked_at) / 60;
    (request.asked_at != 0).then(|| t_args("azworkspace-mesh-asked-ago", &[("minutes", Arg::from(minutes as usize))]))
}

fn request_row(st: &MeshUi, app: &RefAny, request: &JoinRequest, index: usize) -> Dom {
    let facts = t_args("azworkspace-mesh-request-facts", &[("os", Arg::from(request.os.as_str())), ("arch", Arg::from(request.arch.as_str())), ("minutes", Arg::from(minutes_left(st, request)))]);
    let mut lines = vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(request.name.as_str())), muted(&facts)];
    lines.extend(asked_ago(st, request).map(|ago| muted(&ago)));
    let cells = vec![
        dot(Level::Warn),
        pieces::column("gap: 1px; flex-grow: 1; min-width: 150px;", lines),
        controls(vec![button(app, "azworkspace-mesh-review", &format!("workspace-mesh-review-{index}"), act(MeshAct::OpenRequest(request.id.clone())))]),
    ];
    pieces::flex_row("gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px;", cells).with_id(format!("workspace-mesh-request-{index}").as_str())
}

/// The card of the machines that want to join; none when there are none.
pub(crate) fn requests_card(st: &MeshUi, app: &RefAny) -> Option<Dom> {
    if st.requests.is_empty() {
        return None;
    }
    let mut rows = vec![heading(&t_args("azworkspace-mesh-requests-title", &[("count", Arg::from(st.requests.len()))])), muted(&t("azworkspace-mesh-requests-note"))];
    for (i, request) in st.requests.iter().enumerate() {
        rows.push(request_row(st, app, request, i));
    }
    rows.extend(ws_cli::command(app, "workspace-mesh-requests-command", &requests_command()));
    Some(card("workspace-mesh-requests", rows))
}

/// What a machine does, in words.
pub(crate) fn state_words(state: &MachineState) -> String {
    match state {
        MachineState::Idle => t("azworkspace-mesh-state-idle"),
        MachineState::Running(jobs) => t_args("azworkspace-mesh-state-running", &[("jobs", Arg::from(*jobs as usize))]),
        MachineState::Silent(minutes) => t_args("azworkspace-mesh-state-silent", &[("minutes", Arg::from(*minutes as usize))]),
        MachineState::Unasked => t("azworkspace-mesh-state-unasked"),
        MachineState::Unconfirmed => t("azworkspace-mesh-state-unconfirmed"),
        MachineState::Refused(why) => ws_look::say(why),
    }
}

/// Whether a machine runs the newest program, in words; and whether the button that updates it is there.
pub(crate) fn update_words(update: &UpdateState) -> (String, bool) {
    match update {
        UpdateState::Current => (t("azworkspace-mesh-update-current"), false),
        UpdateState::Available(version) => (t_args("azworkspace-mesh-update-available", &[("version", Arg::from(version.as_str()))]), true),
        UpdateState::Other(version) => (t_args("azworkspace-mesh-update-other", &[("version", Arg::from(version.as_str()))]), false),
        UpdateState::Updating => (t("azworkspace-mesh-update-running"), false),
        UpdateState::Failed => (t("azworkspace-mesh-update-failed"), true),
        UpdateState::Unknown => (t("azworkspace-mesh-update-unknown"), false),
    }
}

/// What can be done with a machine: the next step is the button (its key is not confirmed, or there is a newer program). A sheet
/// asks before it is removed.
fn machine_commands(may: bool, machine: &Machine, index: usize, can_update: bool) -> Commands<Act> {
    let of = |name: &str, label: &str, icon: &'static str, what: MeshAct| Command::new(format!("workspace-mesh-{name}-{index}"), label, icon, act(what)).held_while(!may, "azworkspace-runners-not-allowed");
    let update = can_update.then(|| of("update", "azworkspace-mesh-update", "download", MeshAct::Update(Named::of(machine))));
    let list = Commands::of(format!("workspace-mesh-machine-{index}"), machine.name.as_str());
    let list = match (machine.state == MachineState::Unconfirmed, update) {
        (true, update) => list.main(of("trust", "azworkspace-mesh-trust", "verified_user", MeshAct::AskTrust(Named::of(machine)))).with_some(update),
        (false, Some(update)) => list.main(update),
        (false, None) => list,
    };
    list.danger(of("remove", "azworkspace-mesh-remove", "delete", MeshAct::AskRemove(Named::of(machine), machine.kind)))
}

fn machine_row(model: &Workspace, f: &Facts<'_>, app: &RefAny, machine: &Machine, index: usize, known: bool) -> Dom {
    let mark = match machine.state {
        MachineState::Silent(_) => dot(Level::Fail),
        MachineState::Unasked => grey_dot(),
        MachineState::Unconfirmed | MachineState::Refused(_) => dot(Level::Warn),
        MachineState::Idle | MachineState::Running(_) => dot(Level::Ok),
    };
    let (update, can_update) = update_words(&machine.update);
    let version = machine.version.as_deref().map(|v| t_args("azworkspace-pages-vm-version", &[("version", Arg::from(v))])).unwrap_or_default();
    let list = machine_commands(f.may_manage_servers(model), machine, index, can_update);
    // for a member the program says the English words `this network`
    let place = match machine.kind {
        MachineKind::Member => t("azworkspace-mesh-in-network"),
        MachineKind::Ssh => machine.login.clone(),
    };
    let says: Vec<String> = [state_words(&machine.state), update, version].into_iter().filter(|words| !words.is_empty()).collect();
    let lines = vec![
        pieces::block("font-weight: bold; font-size: 14px;", pieces::text(machine.name.as_str())),
        muted(&format!("{place} - {} {}", machine.os, machine.arch)),
        muted(&says.join(". ")),
    ];
    let mut facts = pieces::column("gap: 1px; flex-grow: 1; min-width: 150px;", lines);
    if known {
        facts = pressable(app, facts, &machine.name, Act::Runners(RunnersAct::OpenRunner(machine.id.clone()))).with_id(format!("workspace-mesh-open-{index}").as_str());
    }
    let row = pieces::flex_row(
        "gap: 12px; align-items: center; flex-wrap: wrap; padding: 8px 12px; border: 1px solid rgba(127, 127, 127, 0.35); border-radius: 8px; min-width: 0px;",
        vec![mark, facts, card_bar(app, &list)],
    );
    with_menu(row.with_id(format!("workspace-mesh-machine-{index}").as_str()), app, &list)
}

/// The card of the machines of the mesh, with the look button and the notification switch; none while nothing was looked at.
pub(crate) fn machines_card(ui: &MeshUi, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Option<Dom> {
    if ui.machines.is_empty() && ui.error.is_none() && ui.looked_at == 0 {
        return None;
    }
    let mut rows = vec![heading(&t("azworkspace-mesh-machines-title"))];
    if ui.machines.is_empty() && ui.error.is_none() {
        rows.push(muted(&t("azworkspace-mesh-machines-none")).with_id("workspace-mesh-machines-none"));
    }
    if let Some(words) = &ui.error {
        rows.push(muted(&ws_look::say(words)).with_id("workspace-mesh-error"));
    }
    for (i, machine) in ui.machines.iter().enumerate() {
        // a machine of the network opens the card with its settings
        let known = machine.kind == MachineKind::Member && ui.rules.as_ref().is_some_and(|rules| rules.get(&machine.id).is_some());
        rows.push(machine_row(model, f, app, machine, i, known));
    }
    let look = if f.running > 0 { gbutton(app, "azworkspace-mesh-look", "workspace-mesh-look", act(MeshAct::Check), false, "azworkspace-busy") } else { button(app, "azworkspace-mesh-look", "workspace-mesh-look", act(MeshAct::Check)) };
    rows.push(controls(vec![look]));
    rows.push(notify_switch(model, app));
    if f.backends.mesh.is_sample() {
        rows.push(muted(&t("azworkspace-backend-sample")).with_id("workspace-mesh-sample"));
    }
    Some(card("workspace-mesh-machines", rows))
}

/// The search for servers of the local network in the form that adds one: the button, and what answered. No phone of Apple lets an
/// app ask the whole network, so it is not there.
pub(crate) fn find_part(st: &MeshUi, running: usize, app: &RefAny) -> Option<Dom> {
    if cfg!(target_os = "ios") {
        return None;
    }
    let look = gbutton(app, "azworkspace-server-find", "workspace-server-find", act(MeshAct::Find), running == 0, "azworkspace-busy");
    let mut rows = vec![controls(vec![look])];
    match st.found.as_deref() {
        None => {}
        Some([]) => rows.push(muted(&t("azworkspace-server-find-none")).with_id("workspace-server-find-none")),
        Some(list) => rows.extend(list.iter().enumerate().map(|(index, found)| {
            let words = vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(found.name.as_str())), muted(&format!("{}, {}", found.address, found.program))];
            pieces::flex_row(
                "gap: 12px; align-items: center; flex-wrap: wrap; min-width: 0px;",
                vec![pieces::column("gap: 1px; flex-grow: 1; min-width: 150px;", words), controls(vec![button(app, "azworkspace-server-find-take", &format!("workspace-server-find-take-{index}"), act(MeshAct::Take(index)))])],
            )
        })),
    }
    Some(pieces::column("gap: 6px; min-width: 0px;", rows))
}

// ---- the sheets ----

/// The title (a key) and the content of a sheet of the mesh.
pub(crate) fn sheet(st: &MeshUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, sheet: &MeshSheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        MeshSheet::Request { id } => ("azworkspace-mesh-sheet-request", review(st, model, f, app, id)),
        MeshSheet::Remove { machine, kind } => ("azworkspace-mesh-sheet-remove", remove(f, app, machine, *kind)),
        MeshSheet::HostKey { machine, host, fingerprint, update } => ("azworkspace-mesh-sheet-host-key", host_key(model, f, app, machine, host, fingerprint, *update)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

/// One labelled value in a box of fixed-width characters.
fn labelled(label: &str, value: &str, id: &str) -> Dom {
    pieces::column("gap: 2px; min-width: 0px;", vec![muted(&t(label)), code(value).with_id(id)])
}

fn review(st: &MeshUi, model: &Workspace, f: &Facts<'_>, app: &RefAny, id: &str) -> Vec<Dom> {
    let close = button(app, "azworkspace-close", "workspace-sheet-close", act(MeshAct::Close));
    let Some(found) = request(st, id) else {
        return vec![muted(&t("azworkspace-mesh-gone")), controls(vec![close])];
    };
    let facts = t_args("azworkspace-mesh-request-facts", &[("os", Arg::from(found.os.as_str())), ("arch", Arg::from(found.arch.as_str())), ("minutes", Arg::from(minutes_left(st, found)))]);
    let mut rows = vec![
        pieces::block("font-weight: bold; font-size: 16px;", pieces::text(found.name.as_str())),
        muted(&facts),
        plain(&t("azworkspace-mesh-compare")),
        labelled("azworkspace-mesh-code", &found.code, "workspace-mesh-code"),
        labelled("azworkspace-mesh-fingerprint", &found.fingerprint, "workspace-mesh-fingerprint"),
    ];
    rows.extend(said_words(f.notice));
    let may = f.may_manage_servers(model);
    let mut buttons = vec![close, gbutton(app, "azworkspace-mesh-refuse", "workspace-mesh-refuse", act(MeshAct::Refuse(id.to_string())), may, "azworkspace-runners-not-allowed")];
    if found.can_accept {
        buttons.push(gbutton(app, "azworkspace-mesh-accept", "workspace-mesh-accept", act(MeshAct::Accept(id.to_string())), may, "azworkspace-runners-not-allowed"));
        rows.extend(ws_cli::command(app, "workspace-mesh-accept-command", &found.accept_command()));
    } else {
        rows.push(muted(&t("azworkspace-mesh-founder-only")));
        if found.asked {
            rows.push(tag(&t("azworkspace-mesh-asked"), YELLOW).with_id("workspace-mesh-asked"));
        } else {
            buttons.push(gbutton(app, "azworkspace-mesh-ask", "workspace-mesh-ask", act(MeshAct::Ask(id.to_string())), may, "azworkspace-runners-not-allowed"));
        }
        rows.extend(ws_cli::command(app, "workspace-mesh-ask-command", &found.ask_command()));
    }
    rows.extend(ws_cli::command(app, "workspace-mesh-refuse-command", &found.refuse_command()));
    rows.push(controls(buttons));
    rows
}

/// The fingerprint of a machine whose host key nobody confirmed yet. The button that goes on is not the default one.
fn host_key(model: &Workspace, f: &Facts<'_>, app: &RefAny, machine: &Named, host: &str, fingerprint: &str, update: bool) -> Vec<Dom> {
    let mut rows = vec![plain(&t_args("azworkspace-mesh-host-key-ask", &[("host", Arg::from(host))])), labelled("azworkspace-mesh-fingerprint", fingerprint, "workspace-mesh-host-key")];
    rows.extend(said_words(f.notice));
    let (label, go) = if update {
        ("azworkspace-mesh-host-key-go", act(MeshAct::UpdateTrusted(machine.clone(), fingerprint.to_string())))
    } else {
        ("azworkspace-mesh-trust-go", act(MeshAct::Trust(machine.clone(), fingerprint.to_string())))
    };
    rows.push(controls(vec![
        button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(MeshAct::Close)),
        gbutton(app, label, "workspace-mesh-host-key-go", go, f.may_manage_servers(model), "azworkspace-runners-not-allowed"),
    ]));
    rows
}

fn remove(f: &Facts<'_>, app: &RefAny, machine: &Named, kind: MachineKind) -> Vec<Dom> {
    let mut rows = vec![plain(&t_args("azworkspace-mesh-remove-ask", &[("name", Arg::from(machine.name.as_str()))])), muted(&t("azworkspace-mesh-remove-note"))];
    rows.extend(said_words(f.notice));
    rows.push(controls(vec![button(app, "azworkspace-cancel", "workspace-sheet-cancel", act(MeshAct::Close)), danger(app, "azworkspace-mesh-remove-go", "workspace-mesh-remove-go", act(MeshAct::Remove(machine.clone(), kind)))]));
    rows
}

/// A grey tag with the version of a machine, for the rows that need one.
#[cfg(test)]
pub(crate) fn version_tag(version: &str) -> Dom {
    tag(version, crate::ws_groups_ui::GREY)
}
