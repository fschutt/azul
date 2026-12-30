//! The advanced part of the Health page of a site: closed, one line; open, the mail server of its app (`ws_outside`).

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azproxy::outside::{hosts_command, outcome::Kind, settings::Previews};
use azworkspace_core::{admin_model::Workspace, checks::Level};

use crate::{
    screen::Facts,
    ws::Field,
    ws_actions::Act,
    ws_groups_ui::{advanced_toggle, gbutton},
    ws_look::{ago_seconds, button, card, controls, danger, dot, field, heading, muted, plain, say, secret_field},
    ws_outside::{Became, Held, KeptBack, Line, NotReached, OutAct, OutField, OutUi, Reach, Stand, Told, Tried, Trouble, Why},
    ws_runners_ui::switch,
    ws_site::{Site, SiteAct, SiteUi},
};

const FIELD: &str = "gap: 3px; min-width: 180px; flex-grow: 1;";

fn act(a: OutAct) -> Act {
    Act::Site(SiteAct::Out(a))
}

/// How good it is, and the key of its words.
fn became(became: Became) -> (Level, &'static str) {
    match became {
        Became::Known(Kind::Sent) => (Level::Ok, "azworkspace-outside-sent"),
        Became::Known(Kind::Held) => (Level::Warn, "azworkspace-outside-held"),
        Became::Known(Kind::Changing) => (Level::Warn, "azworkspace-outside-changing"),
        Became::Known(Kind::RefusedHere) => (Level::Fail, "azworkspace-outside-refused-here"),
        Became::Known(Kind::RefusedByServer) => (Level::Fail, "azworkspace-outside-refused"),
        Became::Known(Kind::Away) => (Level::Fail, "azworkspace-outside-away"),
        Became::Known(Kind::NotSetUp) => (Level::Fail, "azworkspace-outside-none"),
        Became::Known(Kind::Unreadable) => (Level::Fail, "azworkspace-outside-unreadable"),
        Became::Known(Kind::LimitHour) => (Level::Warn, "azworkspace-outside-limit-hour"),
        Became::Known(Kind::LimitRecipients) => (Level::Warn, "azworkspace-outside-limit-recipients"),
        Became::Known(Kind::LimitSize) => (Level::Warn, "azworkspace-outside-limit-size"),
        Became::Known(Kind::Unknown) => (Level::Warn, "azworkspace-outside-unknown"),
        Became::Known(Kind::GivenUp) => (Level::Warn, "azworkspace-outside-given-up"),
        Became::NotKnown => (Level::Warn, "azworkspace-outside-not-known"),
    }
}

/// `What it says: the words behind it`.
fn with_words(what: &str, words: &str) -> String {
    if words.is_empty() { what.to_string() } else { format!("{what}: {words}") }
}

fn trouble(why: &Trouble) -> String {
    match why {
        Trouble::Known(words) => say(words),
        Trouble::Unread => t("azworkspace-outside-not-known"),
    }
}

fn line(level: Level, text: &str) -> Dom {
    pieces::flex_row("gap: 8px; align-items: center; min-width: 0px;", vec![dot(level), pieces::block("font-size: 13px; flex-grow: 1; min-width: 0px; word-break: break-word;", pieces::text(text))])
}

fn stand(stand: &Stand) -> (Level, String) {
    match stand {
        Stand::NotSetUp => (Level::Warn, t("azworkspace-outside-none")),
        Stand::Set(server) => {
            let words = format!("{}:{}, {}", server.host, server.port, server.from);
            (Level::Ok, if is_on(server.previews) { format!("{words}, {}", t("azworkspace-outside-previews-too")) } else { words })
        }
        Stand::Unreadable => (Level::Fail, t("azworkspace-outside-unreadable")),
        Stand::NotKnown => (Level::Warn, t("azworkspace-outside-not-known")),
        Stand::Silent { why } => (Level::Fail, trouble(why)),
    }
}

/// How the servers stand: one line when they agree, one for each when they do not.
fn stands(held: &Held) -> Dom {
    let lines = match held.one() {
        Some(one) => {
            let (level, text) = stand(one);
            vec![line(level, &text)]
        }
        None => held
            .stands
            .iter()
            .map(|(server, one)| {
                let (level, text) = stand(one);
                line(level, &format!("{server}: {text}"))
            })
            .collect(),
    };
    pieces::column("gap: 4px; min-width: 0px;", lines).with_id("workspace-outside-stand")
}

fn told(told: &Told) -> Dom {
    let lines = match told {
        Told::Say(words) => vec![plain(&say(words))],
        Told::Tried(all) => all
            .iter()
            .map(|(server, tried)| match tried {
                Tried::Became(what, words) => {
                    let (level, key) = became(*what);
                    line(level, &format!("{server}: {}", with_words(&t(key), words)))
                }
                Tried::Lost(why) => line(Level::Warn, &format!("{server}: {}", with_words(&t("azworkspace-outside-unknown"), &say(why)))),
                Tried::NotAsked(why) => line(Level::Fail, &format!("{server}: {}", trouble(why))),
            })
            .collect(),
    };
    pieces::column("gap: 4px; min-width: 0px;", lines).with_id("workspace-outside-told")
}

fn last(lines: &[Line], now: u64) -> Dom {
    let rows = lines
        .iter()
        .map(|one| {
            let (level, key) = became(one.became);
            let what = if one.to.is_empty() { t(key) } else { t_args("azworkspace-outside-line", &[("what", Arg::from(t(key))), ("to", Arg::from(one.to.as_str()))]) };
            let what = if one.refused == 0 { what } else { format!("{what}, {}", t_args("azworkspace-outside-line-refused", &[("count", Arg::from(one.refused.to_string()))])) };
            line(level, &format!("{what}, {}", ago_seconds(now.saturating_sub(one.at))))
        })
        .collect();
    pieces::column("gap: 4px; min-width: 0px;", rows).with_id("workspace-outside-last")
}

/// Whether the address of a mail is shown to whoever looks at the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Address {
    Shown,
    Hidden,
}

impl Address {
    /// It is the one of a customer: only somebody who may change the mail server sees it. The others see how many mails there are.
    const fn for_whom(may_change: bool) -> Address {
        if may_change {
            Address::Shown
        } else {
            Address::Hidden
        }
    }
}

/// How many mails of previews went to nobody, and the last address.
fn kept_back_words(back: &KeptBack, now: u64, address: Address) -> Option<String> {
    Some(match (back, address) {
        (KeptBack::None, _) => return None,
        (KeptBack::Mails { mails, at, .. }, Address::Hidden) => format!("{}, {}", t_args("azworkspace-outside-kept-back-count", &[("count", Arg::from(*mails))]), ago_seconds(now.saturating_sub(*at))),
        (KeptBack::Mails { mails, at, to }, Address::Shown) => format!("{}, {}", t_args("azworkspace-outside-kept-back", &[("count", Arg::from(*mails)), ("to", Arg::from(to.as_str()))]), ago_seconds(now.saturating_sub(*at))),
        (KeptBack::NotKnown, _) => t("azworkspace-outside-kept-back-unknown"),
    })
}

/// Whether the switch for the mails of the previews is on.
const fn is_on(previews: Previews) -> bool {
    match previews {
        Previews::Hold => false,
        Previews::Send => true,
    }
}

/// The words for a host that the app did not get to.
fn why_not_reached(why: Why) -> &'static str {
    match why {
        Why::Known(hosts_command::Kind::NotListed) => "azworkspace-outside-hosts-not-listed",
        Why::Known(hosts_command::Kind::NotPublic) => "azworkspace-outside-hosts-not-public",
        Why::Known(hosts_command::Kind::Here) => "azworkspace-outside-hosts-here",
        Why::Known(hosts_command::Kind::NoAddress) => "azworkspace-outside-hosts-no-address",
        Why::Known(hosts_command::Kind::Silent) => "azworkspace-outside-hosts-silent",
        Why::Known(hosts_command::Kind::Port) => "azworkspace-outside-hosts-port",
        Why::Known(hosts_command::Kind::NotConnect) => "azworkspace-outside-hosts-not-https",
        Why::Known(hosts_command::Kind::NotUnderstood) => "azworkspace-outside-hosts-not-understood",
        Why::Known(hosts_command::Kind::OldVersion) => "azworkspace-outside-hosts-old-version",
        Why::Known(hosts_command::Kind::SignIn) => "azworkspace-outside-hosts-sign-in",
        Why::Known(hosts_command::Kind::NotTls) => "azworkspace-outside-hosts-not-tls",
        Why::Known(hosts_command::Kind::OtherName) => "azworkspace-outside-hosts-other-name",
        Why::NotKnown => "azworkspace-outside-not-known",
    }
}

/// The hosts that the app reaches, and the last ones that it did not get to.
fn reach(reach: &Reach, now: u64) -> Dom {
    let missing = |silent: &[(String, Trouble)]| silent.iter().map(|(server, why)| line(Level::Fail, &format!("{server}: {}", trouble(why)))).collect::<Vec<_>>();
    // A request that was no question for a host has none.
    let refusal = |one: &NotReached| if one.host.is_empty() { t(why_not_reached(one.why)) } else { with_words(&one.host, &t(why_not_reached(one.why))) };
    let lines = match reach {
        Reach::NotKnown => vec![muted(&t("azworkspace-advdb-unknown"))],
        Reach::Silent(silent) => missing(silent),
        Reach::Known { names, refused, silent } => {
            let mut lines: Vec<Dom> = names.iter().map(|name| line(Level::Ok, name)).collect();
            if lines.is_empty() {
                lines.push(muted(&t("azworkspace-outside-hosts-none")));
            }
            lines.extend(missing(silent));
            lines.extend(refused.iter().map(|one| line(Level::Warn, &format!("{}, {}", refusal(one), ago_seconds(now.saturating_sub(one.at))))));
            lines
        }
    };
    pieces::column("gap: 4px; min-width: 0px;", lines).with_id("workspace-outside-hosts")
}

/// The form of the mail server, the test, and the last mails.
fn mail(st: &OutUi, held: &Held, f: &Facts<'_>, app: &RefAny, may: bool, why_not: &'static str, address: Address) -> Vec<Dom> {
    let text = |which: OutField, label: &str, placeholder: &str, id: &str| field(app, Field::Out(which), st.text(which), label, placeholder, id, FIELD);
    let kept = held.server().is_some_and(|server| !server.user.is_empty());
    let mut buttons = vec![gbutton(app, "azworkspace-outside-save", "workspace-outside-save", act(OutAct::Save), may, why_not)];
    if may && held.has_any() {
        buttons.push(danger(app, "azworkspace-outside-off", "workspace-outside-off", Act::Ask(Box::new(act(OutAct::Off)))));
    }
    let mut rows = vec![
        stands(held),
        pieces::flex_row(
            "gap: 10px; flex-wrap: wrap; min-width: 0px;",
            vec![
                text(OutField::Host, "azworkspace-outside-host", "azworkspace-outside-host-ph", "workspace-outside-host"),
                text(OutField::Port, "azworkspace-outside-port", "azworkspace-outside-port-ph", "workspace-outside-port"),
                text(OutField::User, "azworkspace-outside-user", "azworkspace-outside-user-ph", "workspace-outside-user"),
                secret_field(app, Field::Out(OutField::Password), st.text(OutField::Password), "azworkspace-outside-password", if kept { "azworkspace-outside-password-kept" } else { "azworkspace-outside-password-ph" }, "workspace-outside-password", FIELD),
                text(OutField::From, "azworkspace-outside-from", "azworkspace-outside-from-ph", "workspace-outside-from"),
                text(OutField::PerHour, "azworkspace-outside-per-hour", "azworkspace-outside-per-hour-ph", "workspace-outside-per-hour"),
            ],
        )
        .with_id("workspace-outside-form"),
        switch(app, "workspace-outside-previews", &t("azworkspace-outside-previews"), is_on(st.previews()), act(OutAct::Previews), may),
        controls(buttons),
    ];
    rows.extend(kept_back_words(&held.kept_back, f.now, address).map(|text| line(Level::Warn, &text).with_id("workspace-outside-kept-back")));
    if held.server().is_some() {
        rows.push(pieces::flex_row(
            "gap: 10px; flex-wrap: wrap; align-items: flex-end; min-width: 0px;",
            vec![text(OutField::To, "azworkspace-outside-to", "azworkspace-outside-to-ph", "workspace-outside-to"), gbutton(app, "azworkspace-outside-test", "workspace-outside-test", act(OutAct::Test), may, why_not)],
        ));
    }
    if !held.last.is_empty() {
        rows.extend([heading(&t("azworkspace-outside-last")), last(&held.last, f.now)]);
    }
    rows
}

/// The part of the Health page.
pub(crate) fn part(ui: &SiteUi, shown: &Site, model: &Workspace, f: &Facts<'_>, app: &RefAny) -> Dom {
    let is_open = ui.out.open;
    let toggle = advanced_toggle(app, "workspace-outside-toggle", is_open, 0, act(OutAct::Toggle));
    if !is_open {
        return toggle.with_id("workspace-outside");
    }
    let running = ui.out.running.contains(&shown.host);
    let may_change = f.may_manage_servers(model);
    let may = may_change && !running;
    let mut rows = vec![controls(vec![toggle, button(app, "azworkspace-site-look", "workspace-outside-look", act(OutAct::Look))]), heading(&t("azworkspace-outside-mail"))];
    if running {
        rows.push(muted(&t("azworkspace-outside-running")).with_id("workspace-outside-running"));
    }
    rows.extend(ui.out.told.get(&shown.host).map(told));
    // What was looked at for another site is not drawn for this one.
    match ui.out.held.as_ref().filter(|_| ui.out.host.as_deref() == Some(shown.host.as_str())) {
        None => rows.push(muted(&t("azworkspace-advdb-unknown")).with_id("workspace-outside-unknown")),
        Some(held) => {
            rows.extend(mail(&ui.out, held, f, app, may, if running { "azworkspace-outside-running" } else { "azworkspace-pages-not-allowed" }, Address::for_whom(may_change)));
            rows.extend([heading(&t("azworkspace-outside-hosts")), reach(&held.reach, f.now)]);
        }
    }
    card("workspace-outside", rows)
}

#[cfg(test)]
#[path = "ws_outside_ui_test.rs"]
mod ws_outside_ui_test;
