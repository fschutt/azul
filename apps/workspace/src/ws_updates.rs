//! Updates: the installed Azlin apps, a card each, with Check for updates and Update all over them (the Apps view),
//! and the update settings (a page of Settings): auto-update and the channel for every app and per app, the install
//! folder, the update source, the signature check, the rollout group and the background window. What the buttons do
//! is `apps` and `settings`; this file draws them in the frame's look.

use azul::{
    callbacks::ButtonOnClickCallbackType,
    file::DiskSpace,
    prelude::*,
    str::String as AzString,
    widgets::{Button, ButtonType},
};
use azul_appkit::{
    azlin_config::Channel,
    l10n::{date_text, t, t_args, Arg, DateStyle},
    look::{row, section},
    pieces,
    update::seen::{Hole, Weight},
};

use crate::{
    apps,
    model::{self, Installed, Owner, Status},
    settings,
    ws_look::{card, controls, frame_page, muted, plain},
    Manager,
};

fn s(text: &str) -> AzString {
    AzString::from(text)
}

/// A button of this page: its words (made), its id, its callback with `data`; held with `held` (made words) when
/// that is not empty.
fn button(label: &str, id: &str, data: RefAny, cb: ButtonOnClickCallbackType, kind: ButtonType, held: &str) -> Dom {
    let mut b = Button::create(s(label)).with_button_type(kind).with_on_click(data, cb);
    if !held.is_empty() {
        b = b.with_disabled(s(held));
    }
    b.dom().with_id(s(id))
}

/// Whether Install apps waits for other work. An install that is on its way holds nothing: the same button shows it again.
pub(crate) fn install_waits(m: &Manager) -> bool {
    m.busy && !crate::wizard::installs(&m.wizard)
}

/// The Apps view: the buttons for every app, then a card per installed app.
pub(crate) fn apps_page(m: &Manager, app: &RefAny) -> Dom {
    let pending = apps::updatable_count(m);
    let check_held = if m.busy {
        t("azworkspace-busy")
    } else if !model::has_source(&m.updates) && !m.sample_apps {
        t("azworkspace-source-unset-reason")
    } else {
        String::new()
    };
    let all_held = if m.busy || pending == 0 { t("azworkspace-nothing-to-update") } else { String::new() };
    let mut buttons = vec![
        button(&t("azworkspace-check"), "workspace-check", app.clone(), apps::on_check, ButtonType::Default, &check_held),
        button(
            &t_args("azworkspace-update-all", &[("count", Arg::from(pending))]),
            "workspace-update-all",
            app.clone(),
            apps::on_update_all,
            ButtonType::Primary,
            &all_held,
        ),
    ];
    // more apps can be installed at any time; an empty list has the button in its card
    let way = crate::install_way(m);
    let held = match way {
        crate::InstallWay::Blocked(why) => t(why),
        crate::InstallWay::Open if install_waits(m) => t("azworkspace-busy"),
        crate::InstallWay::Open | crate::InstallWay::NotHere => String::new(),
    };
    if way != crate::InstallWay::NotHere && !m.apps.is_empty() {
        buttons.push(button(&t("azworkspace-install-start"), "workspace-install-start", app.clone(), crate::ws_overview::on_install, ButtonType::Default, &held));
    }
    let mut children = vec![controls(buttons)];
    if !model::has_source(&m.updates) && !m.sample_apps {
        children.push(muted(&t("azworkspace-source-none")).with_id(s("workspace-no-source")));
    }
    if !m.notice.is_empty() {
        children.push(plain(&m.notice).with_id(s("workspace-updates-notice")));
    }
    if m.apps.is_empty() {
        let mut empty = vec![plain(&t("azworkspace-no-apps"))];
        if way != crate::InstallWay::NotHere {
            empty.push(controls(vec![crate::ws_overview::install_button(app, &held)]));
        }
        children.push(card("workspace-updates-empty", empty));
    }
    children.extend(m.apps.iter().map(|a| app_card(m, a, app)));
    frame_page("workspace-page-updates", children)
}

/// The version line of an app: the installed one, and the newer one or where the check stands.
fn versions(a: &Installed) -> String {
    let installed = a.registration.version.as_str();
    let arg = |key: &str, other: &str| t_args(key, &[("installed", Arg::from(installed)), ("available", Arg::from(other))]);
    if a.entry.is_retired() && !matches!(a.status, Status::Working | Status::Failed(_)) {
        return arg("azworkspace-app-retired", "");
    }
    match &a.status {
        Status::Unchecked => installed.to_string(),
        Status::Checking => arg("azworkspace-app-checking", ""),
        Status::Working => arg("azworkspace-app-working", ""),
        Status::UpToDate => arg("azworkspace-app-up-to-date", ""),
        Status::Available(r) => arg("azworkspace-app-available", &r.version),
        Status::Staged(r) => arg("azworkspace-app-staged", &r.version),
        Status::Skipped(v) => arg("azworkspace-app-skipped", v),
        Status::Failed(_) => arg("azworkspace-app-failed", ""),
    }
}

/// The small facts of an app: its channel, its size, when it was last updated.
fn facts(a: &Installed) -> String {
    let r = &a.registration;
    let mut parts = vec![t(match a.channel {
        Channel::Stable => "azworkspace-channel-stable",
        Channel::Beta => "azworkspace-channel-beta",
    })];
    if r.size_bytes > 0 {
        parts.push(DiskSpace::format_bytes(r.size_bytes).as_str().to_string());
    }
    if r.updated_unix > 0 {
        let (year, month, day, weekday) = model::civil_date(r.updated_unix);
        parts.push(date_text(DateStyle::Date, year, month, day, weekday));
    }
    parts.join(" · ")
}

/// Who brings an app its new version, or takes it away: the sentence `word` with the name of a package manager, or where the copy lies.
fn through(owner: Owner, word: &str) -> String {
    match owner.name() {
        Some(manager) => t_args(word, &[("manager", Arg::from(manager))]),
        None if owner == Owner::Elsewhere => t("azworkspace-owner-elsewhere"),
        None => t("azworkspace-owner-readonly"),
    }
}

/// One installed app: its icon and name, its versions and facts, and its buttons.
fn app_card(m: &Manager, a: &Installed, app: &RefAny) -> Dom {
    let key = a.entry.key;
    let name = if a.entry.is_runtime() { t("azworkspace-component-runtime") } else { a.entry.name.to_string() };
    let busy = m.busy || matches!(a.status, Status::Working | Status::Checking);
    let held = if busy { t("azworkspace-busy") } else { String::new() };
    let mut buttons = Vec::new();
    let mut lines = vec![plain(&versions(a)), muted(&facts(a))];
    if let Status::Available(release) | Status::Staged(release) = &a.status {
        match release.weight(key, &a.registration.version) {
            Weight::Security => lines.push(plain(&t_args("azworkspace-closes-hole", &[("version", Arg::from(release.version.as_str()))]))),
            Weight::Ordinary => {}
        }
    }
    match &a.owner {
        Owner::Manager => {
            if !a.autoupdate && !a.entry.is_retired() {
                lines.push(muted(&t("azworkspace-autoupdate-off")));
            }
            if matches!(a.status, Status::Available(_) | Status::Staged(_) | Status::Skipped(_)) {
                buttons.push(button(&t("azworkspace-update"), &format!("workspace-update-{key}"), apps::row_ref(app, key), apps::on_update, ButtonType::Primary, &held));
            }
            let previous = a.previous.as_ref().filter(|_| !a.entry.is_retired());
            let unopened = m.did_not_open.iter().find(|(other, line)| other == key && line.version == a.registration.version);
            if let Some((_, line)) = unopened.filter(|_| previous.is_some()) {
                let of = |word: &str, version: &str| t_args(word, &[("version", Arg::from(version))]);
                lines.push(plain(&of("azworkspace-did-not-open", &line.version)));
                match line.hole {
                    Hole::Known => lines.push(plain(&of("azworkspace-back-has-hole", &line.back))),
                    Hole::NotKnown => lines.push(plain(&of("azworkspace-back-hole-not-known", &line.back))),
                    Hole::NoneKnown => {}
                }
                let label = of("azworkspace-go-back-to", &line.back);
                buttons.push(button(&label, &format!("workspace-go-back-{key}"), apps::row_ref(app, key), apps::on_go_back, ButtonType::Default, &held));
            } else if let Some(previous) = previous {
                let label = t_args("azworkspace-revert-to", &[("version", Arg::from(previous.as_str()))]);
                buttons.push(button(&label, &format!("workspace-revert-{key}"), apps::row_ref(app, key), apps::on_revert, ButtonType::Default, &held));
            }
            if !a.entry.is_runtime() {
                buttons.push(button(&t("azworkspace-uninstall"), &format!("workspace-uninstall-{key}"), apps::row_ref(app, key), apps::on_ask_uninstall, ButtonType::Default, &held));
            }
        }
        // nobody updates it any more, so there is no command to copy: it is removed where it came from
        owner if a.entry.is_retired() => lines.push(muted(&through(*owner, "azworkspace-uninstall-through"))),
        owner => {
            lines.push(muted(&through(*owner, "azworkspace-update-through")));
            if !owner.update_command(&a.entry.packages()).is_empty() {
                buttons.push(button(&t("azworkspace-copy"), &format!("workspace-copy-{key}"), apps::row_ref(app, key), apps::on_copy_update_command, ButtonType::Default, ""));
            }
        }
    }
    let head = pieces::flex_row(
        "gap: 10px; align-items: center; min-width: 0px;",
        vec![
            Dom::create_icon(s(a.entry.icon)),
            pieces::column(
                "flex-grow: 1; min-width: 0px; gap: 2px;",
                {
                    let mut words = vec![pieces::block("font-weight: bold;", pieces::text(name))];
                    words.extend(lines);
                    words
                },
            ),
            controls(buttons),
        ],
    );
    card(&format!("workspace-row-{key}"), vec![head])
}

/// A fact and what it says beside it: its name, and its control.
pub(crate) fn setting(label: &str, control: Dom) -> Dom {
    pieces::flex_row(
        "gap: 12px; align-items: center; flex-wrap: wrap; min-width: 0px;",
        vec![pieces::block("width: 220px; flex-shrink: 0; font-size: 13px;", pieces::text(label)), control],
    )
}

/// What a row of the update settings says: a path breaks where the page ends.
fn said(text: &str) -> Dom {
    pieces::block("flex-grow: 1; min-width: 0px; font-size: 13px; overflow-wrap: anywhere;", pieces::text(text))
}

/// The update settings: a page of Settings, in the look of the kit's settings page.
pub(crate) fn settings_page(m: &Manager, app: &RefAny) -> Dom {
    let shared = m.updates.policy_for("");
    let mut children = vec![section(
        "azworkspace-settings-every-app",
        pieces::column("", vec![
            row("azworkspace-autoupdate", settings::autoupdate_control(app, None, shared.autoupdate, "workspace-autoupdate-all".into())),
            row("azworkspace-settings-channel", settings::channel_control(app, None, shared.channel, "workspace-channel-all".into())),
        ]),
    )];
    let each: Vec<Dom> = m
        .apps
        .iter()
        .filter(|a| !a.entry.is_runtime() && !a.entry.is_retired())
        .map(|a| {
            let key = a.entry.key;
            row(
                a.entry.name,
                controls(vec![
                    settings::channel_control(app, Some(key), a.channel, format!("workspace-channel-{key}")),
                    settings::autoupdate_control(app, Some(key), a.autoupdate, format!("workspace-autoupdate-{key}")),
                ]),
            )
        })
        .collect();
    if !each.is_empty() {
        children.push(section("azworkspace-settings-each-app", pieces::column("", each)).with_id("workspace-settings-each-app"));
    }
    let window = m
        .updates
        .maintenance_window
        .clone()
        .filter(|w| !w.trim().is_empty())
        .unwrap_or_else(|| t("azworkspace-settings-any-time"));
    children.push(
        section(
            "azworkspace-settings-this-computer",
            pieces::column("", vec![
                row("azworkspace-settings-folder", said(&m.places.install_dir.display().to_string())),
                settings::source_section(m, app),
                row("azworkspace-settings-signatures", said(&t(model::Proof::of(m.keys, &m.updates).settings_key()))),
                row("azworkspace-settings-window", said(&window)),
            ]),
        )
        .with_id("workspace-settings-this-computer"),
    );
    if !m.notice.is_empty() {
        children.push(plain(&m.notice).with_id(s("workspace-updates-notice")));
    }
    frame_page("workspace-settings", children)
}

#[cfg(test)]
#[path = "ws_updates_test.rs"]
mod ws_updates_test;
