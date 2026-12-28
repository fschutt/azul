//! The versions on a server, a part of the tab "Programs" of its page, read only: which version of the mail program is installed and
//! which one Azlin approved, whether the installed one has known holes ("Security update"), what the operating system waits for, how long the certificate lasts. The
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
    installs::{Program, ProgramRecord},
    mesh::UpdateState,
    upgrade::{self, CardLine, Freshness, Refresh, RefreshState, UpgradeCard, UpgradeState},
    words::Words,
};

use crate::{
    ws::{Releases, Ws},
    ws_actions::Act,
    ws_domains,
    ws_lines::{Line, Place},
    ws_look::{self, button, card, code, controls, dot, grey_dot, heading, line_row, muted, plain},
    ws_notify::{is_wanted, About, Outgoing},
};

/// The command that updates the system by hand (the app copies it and runs nothing).
pub(crate) const OS_COMMAND: &str = "sudo apt update && sudo apt upgrade";

/// The keys of the words of the certificate lines hold this; the lines of the system card are the
/// others. (Only the part after the name of the app: a whole key would be read as a key of words.)
const CERT_MARK: &str = "-upgrade-cert-";

/// Whether the programs on a server are the newest ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Newest {
    /// Nobody looked, or the server has no program.
    Unknown,
    Yes,
    No,
}

impl Newest {
    /// Of two programs on one server: an older one counts.
    #[must_use]
    pub(crate) const fn and(self, other: Newest) -> Newest {
        match (self, other) {
            (Newest::No, _) | (_, Newest::No) => Newest::No,
            (Newest::Yes, _) | (_, Newest::Yes) => Newest::Yes,
            (Newest::Unknown, Newest::Unknown) => Newest::Unknown,
        }
    }
}

/// Whether the mail server on `server` is the newest one, as far as somebody looked.
fn mail_is_newest(ws: &Ws, server: &Server) -> Newest {
    if security_of(ws, server).is_some() {
        return Newest::No;
    }
    let Some(facts) = ws.versions.iter().find(|look| look.server == server.id).and_then(|look| look.facts.as_ref().ok()) else { return Newest::Unknown };
    if !server.roles.contains(&ServerRole::Mail) {
        return Newest::Unknown;
    }
    match upgrade::card(&refresh_of(&ws.releases), &ws.services.approved, Some(facts), now(), false).state {
        UpgradeState::Unknown => Newest::Unknown,
        UpgradeState::Available => Newest::No,
        UpgradeState::Current | UpgradeState::Ahead => Newest::Yes,
    }
}

/// Whether every program on `server` is the newest one: the mail server, azproxy and azci.
pub(crate) fn newest(ws: &Ws, server: &Server) -> Newest {
    let of = |record: &ProgramRecord| match record.program {
        Program::Azproxy => match ws.fleet_ui.seen.get(&record.name) {
            Some(Ok(seen)) if seen.outdated() => Newest::No,
            Some(Ok(_)) => Newest::Yes,
            Some(Err(_)) | None => Newest::Unknown,
        },
        Program::Azci => match ws.mesh_ui.machines.iter().find(|machine| machine.name == record.name).map(|machine| &machine.update) {
            Some(UpdateState::Available(_) | UpdateState::Failed) => Newest::No,
            Some(UpdateState::Current) => Newest::Yes,
            Some(UpdateState::Other(_) | UpdateState::Updating | UpdateState::Unknown) | None => Newest::Unknown,
        },
    };
    server.programs.iter().map(of).fold(mail_is_newest(ws, server), Newest::and)
}

fn now() -> i64 {
    i64::try_from(azul_appkit::update::unix_now()).unwrap_or(i64::MAX)
}

/// The line of a server whose mail program has known holes, from the last look or from the version that is saved.
pub(crate) fn security_of(ws: &Ws, server: &Server) -> Option<CardLine> {
    let looked = ws.versions.iter().find(|look| look.server == server.id).and_then(|look| look.facts.as_ref().ok()).and_then(|facts| facts.stalwart);
    let saved = || server.install.version.as_deref().filter(|_| server.roles.contains(&ServerRole::Mail)).and_then(upgrade::parse_version);
    let installed = looked.or_else(saved)?;
    upgrade::security_line(&ws.services.approved, installed)
}

/// The lines of the Overview: a security update of the mail server waits.
pub(crate) fn lines(ws: &Ws) -> Vec<Line> {
    let line = |server: &Server| {
        let found = security_of(ws, server)?;
        Some(Line { id: format!("server:{}:security-update", server.id), level: found.level, source: server.name.clone(), words: found.words, fix: None, place: Place::Programs(server.id.clone()) })
    };
    ws.workspace.servers.iter().filter_map(line).collect()
}

/// Tells the system of the person when a mail server has a serious hole that an update closes, once for each version in one run of the app.
pub(crate) fn tell(ws: &mut Ws) {
    let news: Vec<(String, Outgoing)> = ws
        .workspace
        .servers
        .iter()
        .filter_map(|server| {
            let line = security_of(ws, server).filter(|line| line.level == Level::Fail)?;
            let key = format!("{}:{}:{}", server.id, line.words.get("installed")?, line.words.get("newest")?);
            let notice = Outgoing {
                about: About::Trouble,
                id: format!("mail-update-{}", server.id),
                title: Words::new("azworkspace-mail-needs-update"),
                body: Words::new("azworkspace-mail-needs-update-body").arg("server", &server.name),
            };
            (!ws.told_holes.contains(&key)).then_some((key, notice))
        })
        .collect();
    let wanted = is_wanted(&ws.workspace, About::Trouble);
    for (key, notice) in news {
        ws.told_holes.insert(key);
        if wanted {
            ws.outbox.push(notice);
        }
    }
}

/// What the app holds of the newest version, as the core crate's card wants it. A try that was not
/// made yet reads as offline (and says nothing: the page only names a reason after a real try).
pub(crate) fn refresh_of(releases: &Releases) -> Refresh {
    Refresh {
        cache: releases.cache.clone().unwrap_or_default(),
        state: releases.last.clone().unwrap_or_else(|| RefreshState::Offline(Words::new("azworkspace-upgrade-offline"))),
    }
}

/// The cards of one server: its mail server with the way to a newer one, the program that keeps the copies, the system and the certificate.
pub(crate) fn parts(ws: &Ws, app: &RefAny, server: &Server) -> Vec<Dom> {
    let id = server.id.as_str();
    let look = ws.versions.iter().find(|look| look.server == server.id);
    let mut parts: Vec<Dom> = look.map(|look| muted(&t_args("azworkspace-health-looked", &[("ago", Arg::from(ws_domains::ago(look.at)))]))).into_iter().collect();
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
                // "It renews by itself" is said only when the app knows the server asked for its
                // certificate; it keeps no record of that request yet
                let full = upgrade::card(&refresh_of(&ws.releases), &ws.services.approved, Some(facts), now(), false);
                if server.roles.contains(&ServerRole::Mail) {
                    parts.push(mail_card(app, id, &full, ws.releases.last.as_ref()));
                    parts.push(crate::ws_upgrade_sheets::card(ws, app, id, &full));
                    parts.push(crate::ws_upgrade_sheets::test_card(ws, app, id));
                }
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
    parts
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
