//! Changes: what was changed on the servers of a site, by whom and when. Read only; the file has every change that was read.

use azul::{prelude::*, str::String as AzString};
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::checks::Level;

use crate::{
    screen::Facts,
    ws_actions::Act,
    ws_changes::{rows, ChangesAct, ChangesUi, Row},
    ws_graphs::offset_at,
    ws_groups_ui::chip,
    ws_look::{self, card, dot, heading, muted, plain},
    ws_site::SiteAct,
};

fn act(a: ChangesAct) -> Act {
    Act::Site(SiteAct::Changes(a))
}

/// The day and the clock of a moment in the time of this computer.
pub(crate) fn day_and_clock(at: u64) -> (String, String) {
    let local = i64::try_from(at).unwrap_or(0).saturating_add(offset_at(at));
    let (year, month, day, hour, minute, _) = azworkspace_core::metrics::export::civil(local);
    (format!("{year:04}-{month:02}-{day:02}"), format!("{hour:02}:{minute:02}"))
}

/// One change: the clock, what, and below it who and where.
fn line(row: &Row, clock: &str, all: bool) -> Dom {
    let mut small = Vec::new();
    if all && !row.site.is_empty() {
        small.push(row.site.clone());
    }
    small.push(ws_look::say(&row.who));
    small.push(row.servers.join(", "));
    pieces::flex_row(
        "gap: 12px; align-items: flex-start; min-width: 0px; padding: 6px 0px;",
        vec![
            pieces::block("font-size: 13px; width: 44px; flex-shrink: 0;", pieces::text(clock)),
            pieces::column("gap: 2px; min-width: 0px; flex-grow: 1; flex-basis: 0px;", vec![pieces::block("font-size: 13px;", pieces::text(ws_look::say(&row.text))), muted(&small.join("  \u{b7}  "))]),
        ],
    )
}

fn sign(level: Level, text: &str, id: &str) -> Dom {
    pieces::flex_row("gap: 8px; align-items: center;", vec![dot(level), plain(text)]).with_id(AzString::from(id.to_string()))
}

/// The body of the page, under the chips of the sites.
pub(crate) fn part(st: &ChangesUi, networks: &[String], host: &str, f: &Facts<'_>, app: &RefAny) -> Vec<Dom> {
    let scope = st.scope(networks, host);
    let mut head = vec![
        chip(app, &t("azworkspace-changes-site"), "workspace-changes-site", act(ChangesAct::All(false)), !st.all),
        chip(app, &t("azworkspace-changes-all"), "workspace-changes-all", act(ChangesAct::All(true)), st.all),
    ];
    let seen = st.shown(&scope);
    if seen.is_some() {
        head.push(ws_look::button(app, "azworkspace-numbers-export", "workspace-changes-export", act(ChangesAct::Export)));
    }
    let mut out = vec![pieces::flex_row("gap: 8px; align-items: center; flex-wrap: wrap;", head)];
    if let Some(words) = st.problem.get(&scope) {
        out.push(sign(Level::Fail, &ws_look::say(words), "workspace-changes-problem"));
    }
    let Some(seen) = seen else {
        if f.calm && !st.problem.contains_key(&scope) {
            out.push(muted(&t("azworkspace-site-no-numbers")).with_id("workspace-changes-empty"));
        }
        return out;
    };
    for log in seen.logs.iter().filter(|log| log.broken.is_some()) {
        out.push(sign(Level::Fail, &t_args("azworkspace-changes-broken", &[("server", Arg::from(log.server.as_str()))]), "workspace-changes-broken"));
    }
    if !seen.missed.is_empty() {
        out.push(sign(Level::Fail, &t_args("azworkspace-changes-no-answer", &[("servers", Arg::from(seen.missed.join(", ")))]), "workspace-changes-no-answer"));
    }
    let all = rows(&seen.logs);
    if all.is_empty() {
        out.push(muted(&t("azworkspace-changes-none")).with_id("workspace-changes-none"));
        return out;
    }
    let mut days: Vec<(String, Vec<Dom>)> = Vec::new();
    for row in all.iter().take(st.rows) {
        let (day, clock) = day_and_clock(row.at);
        if days.last().is_none_or(|(last, _)| *last != day) {
            days.push((day.clone(), vec![heading(&day)]));
        }
        if let Some((_, lines)) = days.last_mut() {
            lines.push(line(row, &clock, st.all));
        }
    }
    let cards = days.into_iter().map(|(day, lines)| card(&format!("workspace-changes-{day}"), lines)).collect();
    out.push(pieces::column("gap: 12px; min-width: 0px;", cards).with_id("workspace-changes-list"));
    if all.len() > st.rows {
        out.push(pieces::flex_row("", vec![ws_look::button(app, "azworkspace-changes-more", "workspace-changes-more", act(ChangesAct::More))]));
    }
    out
}
