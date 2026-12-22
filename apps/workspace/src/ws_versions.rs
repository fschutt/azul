//! The Versions tab of the servers, read only: which version of the mail program is installed and
//! which one Azlin approved, whether the installed one has known holes (that server stands first, with "Security update"), what the operating system waits for, how long the certificate lasts. The
//! card is the core crate's (`upgrade::card`); this file reads what the window holds into it and
//! draws it. Nothing here upgrades anything: the notes say how to do it by hand.
//!
//! An answer that is old is grey and says "last checked 3 days ago". Being offline is never an
//! error: the last answer stays on the page.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    admin_model::{Server, ServerRole},
    checks::Level,
    upgrade::{self, CardLine, Freshness, Refresh, RefreshState, UpgradeCard, UpgradeState},
    words::Words,
};

use crate::{
    ws::{Releases, Ws},
    ws_actions::Act,
    ws_domains,
    ws_lines::{Line, Place},
    ws_look::{self, button, card, code, controls, dot, frame_page, grey_dot, heading, idle_button, line_row, muted, plain},
    Manager,
};

/// The command that updates the system by hand (the app copies it and runs nothing).
pub(crate) const OS_COMMAND: &str = "sudo apt update && sudo apt upgrade";

/// The keys of the words of the certificate lines hold this; the lines of the system card are the
/// others. (Only the part after the name of the app: a whole key would be read as a key of words.)
const CERT_MARK: &str = "-upgrade-cert-";

/// The page: a look at every server.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let check = if ws.running > 0 {
        idle_button(app, "azworkspace-check-now", "workspace-versions-check", Act::LookVersions, "azworkspace-busy")
    } else {
        button(app, "azworkspace-check-now", "workspace-versions-check", Act::LookVersions)
    };
    let mut children = vec![controls(vec![check])];
    if ws.workspace.servers.is_empty() {
        children.push(card("workspace-versions-none", vec![plain(&t("azworkspace-servers-none"))]));
    }
    for server in in_order(ws) {
        children.push(server_part(ws, app, server));
    }
    frame_page("workspace-page-versions", children)
}

/// The line of a server whose mail program has known holes, from the last look or from the version that is saved.
pub(crate) fn security_of(ws: &Ws, server: &Server) -> Option<CardLine> {
    let looked = ws.versions.iter().find(|look| look.server == server.id).and_then(|look| look.facts.as_ref().ok()).and_then(|facts| facts.stalwart);
    let saved = || server.install.version.as_deref().filter(|_| server.roles.contains(&ServerRole::Mail)).and_then(upgrade::parse_version);
    let installed = looked.or_else(saved)?;
    upgrade::security_line(&ws.services.approved, installed)
}

/// The servers of the page: the ones with a security update first, the serious ones before the others, else as they are kept.
fn in_order(ws: &Ws) -> Vec<&Server> {
    let mut servers: Vec<&Server> = ws.workspace.servers.iter().collect();
    servers.sort_by_key(|server| std::cmp::Reverse(security_of(ws, server).map(|line| line.level)));
    servers
}

/// The lines of the Overview: a security update of the mail server waits.
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    let line = |server: &Server| {
        let found = security_of(ws, server)?;
        Some(Line { id: format!("server:{}:security-update", server.id), level: found.level, source: server.name.clone(), words: found.words, fix: None, place: Place::Versions })
    };
    ws.workspace.servers.iter().filter_map(line).collect()
}

/// What the app holds of the newest version, as the core crate's card wants it. A try that was not
/// made yet reads as offline (and says nothing: the page only names a reason after a real try).
pub(crate) fn refresh_of(releases: &Releases) -> Refresh {
    Refresh {
        cache: releases.cache.clone().unwrap_or_default(),
        state: releases.last.clone().unwrap_or_else(|| RefreshState::Offline(Words::new("azworkspace-upgrade-offline"))),
    }
}

/// The cards of one server, under its name.
fn server_part(ws: &Ws, app: &RefAny, server: &Server) -> Dom {
    let id = server.id.as_str();
    let look = ws.versions.iter().find(|look| look.server == server.id);
    let mut head = vec![
        pieces::block("font-weight: bold; font-size: 16px;", pieces::text(server.name.as_str())),
        muted(&format!("{}  ({})", server.host, server.user)),
    ];
    if let Some(look) = look {
        head.push(muted(&t_args("azworkspace-health-looked", &[("ago", Arg::from(ws_domains::ago(look.at)))])));
    }
    let mut parts = vec![pieces::flex_row("gap: 10px; align-items: baseline; flex-wrap: wrap;", head)];
    match look {
        None => {
            let words = if server.key.is_none() || server.host_key.is_none() { "azworkspace-versions-no-key" } else { "azworkspace-versions-not-looked" };
            parts.push(card(&format!("workspace-versions-wait-{id}"), vec![muted(&t(words))]));
        }
        Some(look) => match &look.facts {
            Err(words) => parts.push(card(
                &format!("workspace-versions-failed-{id}"),
                vec![
                    pieces::flex_row("gap: 8px; align-items: center;", vec![dot(Level::Warn), plain(&t("azworkspace-versions-facts-failed"))]),
                    muted(&ws_look::say(words)),
                ],
            )),
            Ok(facts) => {
                let now = i64::try_from(azul_appkit::update::unix_now()).unwrap_or(i64::MAX);
                // "It renews by itself" is said only when the app knows the server asked for its
                // certificate; it keeps no record of that request yet
                let full = upgrade::card(&refresh_of(&ws.releases), &ws.services.approved, Some(facts), now, false);
                parts.push(mail_card(app, id, &full, ws.releases.last.as_ref()));
                parts.push(crate::ws_upgrade_sheets::card(ws, app, id, &full));
                if !full.programs.is_empty() {
                    parts.push(lines_card(id, "sync", "azworkspace-versions-sync", &full.programs, None));
                }
                let (cert, system): (Vec<CardLine>, Vec<CardLine>) = full.system.iter().cloned().partition(is_cert);
                if !system.is_empty() {
                    let command = (facts.updates.unwrap_or(0) > 0 || facts.restart_needed).then(|| command_row(app, id));
                    parts.push(lines_card(id, "system", "azworkspace-versions-system", &system, command));
                }
                if !cert.is_empty() {
                    parts.push(lines_card(id, "cert", "azworkspace-versions-cert", &cert, None));
                }
            }
        },
    }
    pieces::column("gap: 10px;", parts)
}

/// A line of the certificate.
fn is_cert(line: &CardLine) -> bool {
    line.words.key.contains(CERT_MARK)
}

/// The worst level of some lines.
fn worst(lines: &[CardLine]) -> Level {
    lines.iter().map(|line| line.level).max().unwrap_or(Level::Ok)
}

/// The title of a card with its mark.
fn title(level: Option<Level>, key: &str) -> Dom {
    pieces::flex_row("gap: 8px; align-items: center;", vec![level.map_or_else(grey_dot, dot), heading(&t(key))])
}

/// The tag that asks to read the notes first.
fn tag(id: &str, text: &str) -> Dom {
    pieces::block("font-size: 12px; padding: 2px 10px; border-radius: 10px; background: rgba(217, 164, 0, 0.22);", pieces::text(text)).with_id(id)
}

/// The mark of the mail program: yellow when a newer version waits or the notes ask to be read,
/// green when it is the newest, grey when it is not known.
fn mail_level(card: &UpgradeCard) -> Option<Level> {
    if let Some(line) = &card.security {
        return Some(line.level);
    }
    match card.state {
        UpgradeState::Unknown => None,
        UpgradeState::Available => Some(Level::Warn),
        UpgradeState::Current | UpgradeState::Ahead => Some(if card.notes_first { Level::Warn } else { Level::Ok }),
    }
}

/// The card of the mail program: installed and newest, the date, the notes, the tag.
fn mail_card(app: &RefAny, id: &str, card_: &UpgradeCard, last: Option<&RefreshState>) -> Dom {
    let mut rows = vec![title(mail_level(card_), "azworkspace-versions-mail")];
    if let Some(line) = &card_.security {
        rows.push(line_row(&format!("workspace-versions-security-{id}"), line.level, "", &ws_look::say(&line.words), Vec::new()));
    }
    rows.push(plain(&ws_look::say(&card_.headline)));
    if let Some(date) = &card_.released {
        rows.push(muted(&t_args("azworkspace-versions-released", &[("date", Arg::from(date.as_str()))])));
    }
    if let Some(url) = card_.notes_url.as_ref().filter(|url| url.starts_with("https://")) {
        rows.push(controls(vec![
            button(app, "azworkspace-versions-changed", &format!("workspace-versions-notes-{id}"), Act::OpenUrl(url.clone())),
        ]));
    }
    if card_.notes_first {
        rows.push(tag(&format!("workspace-versions-read-first-{id}"), &t("azworkspace-versions-read-first")));
    }
    if let Some(words) = &card_.untested {
        rows.push(muted(&ws_look::say(words)));
    }
    let reason = match last {
        Some(RefreshState::Offline(words)) => Some(ws_look::say(words)),
        _ => None,
    };
    match card_.freshness {
        Freshness::Current => {}
        Freshness::LastChecked { seconds_ago } => {
            if let Some(reason) = reason {
                rows.push(muted(&reason));
            }
            let ago = ws_look::ago_seconds(u64::try_from(seconds_ago).unwrap_or(0));
            rows.push(muted(&t_args("azworkspace-versions-last-checked", &[("ago", Arg::from(ago))])).with_id(format!("workspace-versions-checked-{id}").as_str()));
        }
        Freshness::Never => rows.push(muted(&reason.unwrap_or_else(|| t("azworkspace-versions-never")))),
    }
    card(&format!("workspace-versions-mail-{id}"), rows)
}

/// A card of lines, each with its mark; `extra` stands under them.
fn lines_card(id: &str, which: &str, key: &str, lines: &[CardLine], extra: Option<Dom>) -> Dom {
    let mut rows = vec![title(Some(worst(lines)), key)];
    for (i, line) in lines.iter().enumerate() {
        rows.push(line_row(&format!("workspace-versions-{which}-{id}-{i}"), line.level, "", &ws_look::say(&line.words), Vec::new()));
    }
    rows.extend(extra);
    card(&format!("workspace-versions-{which}-{id}"), rows)
}

/// The command to update the system, with the button that copies it.
fn command_row(app: &RefAny, id: &str) -> Dom {
    pieces::column(
        "gap: 6px;",
        vec![
            muted(&t("azworkspace-versions-command")),
            controls(vec![code(OS_COMMAND), button(app, "azworkspace-copy", &format!("workspace-versions-copy-{id}"), Act::CopyText(OS_COMMAND.to_string()))]),
        ],
    )
}

#[cfg(test)]
#[path = "ws_versions_test.rs"]
mod ws_versions_test;
