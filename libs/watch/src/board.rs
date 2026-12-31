//! What a person sees: the one model behind `alert` on the command line and behind the windows of azci, azproxy and AzWorkspace. It is made from the
//! folder of the watch, and read from the JSON that `alert --json` of another computer prints.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    alert::{Ending, Weight},
    desk::{rings, Desk},
    lookout,
    numbers::{clock, Line},
    prompt::plain,
    room::{By, Room},
    silence::{Hearing, Silence},
};

/// The version of the JSON.
pub const FORM: u32 = 1;
const MOST_SENTENCE: usize = 300;

/// How a server is heard here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Life {
    ThisServer,
    /// No watch is switched on here.
    Off,
    NeverHeard,
    Heard { ms_ago: u64 },
    /// Also this server itself, when its watch ended and nobody asked it to: a server that is alone has no other one that says so.
    Silent { since_ms: u64 },
    #[serde(other)]
    NotKnown,
}

/// Whether the owner signed how the server is meant to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Approved {
    NotYet,
    Yes { serial: u64, at_ms: u64 },
    /// The server goes by another state than the owner signed last.
    Other,
    #[serde(other)]
    NotKnown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerRow {
    pub id: String,
    pub name: String,
    pub life: Life,
    pub approved: Approved,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertRow {
    pub id: String,
    /// The name of the server that saw it, and of the one it is about.
    pub server: String,
    pub about: String,
    pub at_ms: u64,
    pub came_ms: u64,
    pub weight: Weight,
    pub kind: String,
    pub room: Room,
    /// One line, made safe to show.
    pub sentence: String,
    pub times: u32,
    /// The alerts that this one stands for, when it is one of a line.
    pub line: Option<Line>,
    pub is_seen: bool,
    /// A person should look at it now.
    pub rings: bool,
}

impl AlertRow {
    /// How often it happened, to stand behind the sentence: ` (3x)`, or for a line ` (37x, 2026-12-28 02:14 UTC - 2026-12-29 08:00 UTC)`.
    #[must_use]
    pub fn often(&self) -> String {
        match &self.line {
            Some(line) if line.times > 1 => format!(" ({})", line.words()),
            None if self.times > 1 => format!(" ({}x)", self.times),
            Some(_) | None => String::new(),
        }
    }
}

/// Alerts of a server that were only counted, because its room was full. One row for each weight.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoreRow {
    /// The id of the server, and its name.
    pub id: String,
    pub server: String,
    pub count: u64,
    /// When the first one of them came.
    pub since_ms: u64,
    pub weight: Weight,
}

impl MoreRow {
    /// "312 more since 2026-12-28 02:14 UTC", with the words "more since" in the language of the program.
    #[must_use]
    pub fn sentence(&self, more_since: &str) -> String {
        format!("{} {more_since} {}", self.count, clock(self.since_ms))
    }
}

/// The alerts for a window that has not enough places for all.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page<'a> {
    pub shown: Vec<&'a AlertRow>,
    /// How many are not among them.
    pub left: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    pub v: u32,
    pub network: String,
    pub servers: Vec<ServerRow>,
    pub alerts: Vec<AlertRow>,
    pub more: Vec<MoreRow>,
    /// The names of the servers whose places for alerts about holes are taken. A hole that is found there now is told when a person has seen the others. The
    /// program of an older server does not say it.
    #[serde(default)]
    pub holes_wait: Vec<String>,
}

impl Board {
    /// The board of this computer now.
    ///
    /// # Errors
    ///
    /// Why the list of the network cannot be read.
    pub fn of(desk: &Desk, now_ms: u64) -> Result<Board, String> {
        let members = desk.members()?;
        let servers = members.iter().map(|(id, name)| ServerRow { id: id.clone(), name: plain(name, 64), life: life(desk, id, now_ms), approved: approved(desk, id) }).collect();
        let named = |id: &str| members.get(id).map_or_else(|| plain(crate::cut(id, 12), 64), |name| plain(name, 64));
        let alerts = desk.alerts().into_iter().map(|kept| {
            let about = kept.alert.what.about().unwrap_or(&kept.alert.server);
            let sentence = names_for_ids(&kept.alert.what.sentence(), &members);
            AlertRow {
                server: named(&kept.alert.server),
                about: named(about),
                at_ms: kept.alert.at_ms,
                came_ms: kept.came_ms,
                weight: kept.alert.weight(),
                kind: kept.alert.what.code().to_string(),
                room: Room::of(&kept.alert.what),
                sentence: plain(&sentence, MOST_SENTENCE),
                times: kept.alert.times,
                line: kept.line.clone(),
                is_seen: kept.is_seen,
                rings: rings(&kept),
                id: kept.id,
            }
        });
        let has_no_room = |id: &str| desk.free_of(id, Room::Hole, now_ms) < lookout::ONE_BY_ONE;
        let holes_wait = members.iter().filter(|(id, _)| has_no_room(id)).map(|(_, name)| plain(name, 64)).collect();
        let more = desk.more().into_iter().map(|(id, more)| MoreRow { server: named(&id), id, count: more.count, since_ms: more.since_ms, weight: more.weight }).collect();
        Ok(Board { v: FORM, network: plain(desk.network(), 64), alerts: alerts.collect(), servers, more, holes_wait })
    }

    /// One board of the ones that several servers of a network printed. What a server says about itself counts before what another one heard.
    #[must_use]
    pub fn merged(boards: Vec<Board>) -> Board {
        let (mut servers, mut alerts): (BTreeMap<String, ServerRow>, BTreeMap<String, AlertRow>) = (BTreeMap::new(), BTreeMap::new());
        let mut more: BTreeMap<(String, std::cmp::Reverse<Weight>), MoreRow> = BTreeMap::new();
        let network = boards.first().map(|board| board.network.clone()).unwrap_or_default();
        let holes_wait: BTreeSet<String> = boards.iter().flat_map(|board| board.holes_wait.iter().cloned()).collect();
        let rank = |life: &Life| match life {
            Life::ThisServer => 0,
            Life::Off => 1,
            Life::Silent { .. } => 2,
            Life::Heard { .. } => 3,
            Life::NeverHeard => 4,
            Life::NotKnown => 5,
        };
        for board in boards {
            for row in board.servers {
                match servers.get(&row.id) {
                    Some(held) if rank(&held.life) <= rank(&row.life) => {}
                    Some(_) | None => {
                        servers.insert(row.id.clone(), row);
                    }
                }
            }
            // each server counts the same alerts for itself: the highest count is the nearest one
            for row in board.more {
                let key = (row.id.clone(), std::cmp::Reverse(row.weight));
                match more.get(&key) {
                    Some(held) if held.count >= row.count => {}
                    Some(_) | None => {
                        more.insert(key, row);
                    }
                }
            }
            for row in board.alerts {
                match alerts.get_mut(&row.id) {
                    // one that a person has seen on one server is seen
                    Some(held) => {
                        held.rings &= row.rings;
                        held.is_seen |= row.is_seen;
                        held.came_ms = held.came_ms.min(row.came_ms);
                    }
                    None => {
                        alerts.insert(row.id.clone(), row);
                    }
                }
            }
        }
        let mut alerts = one_of_each_line(alerts.into_values());
        alerts.sort_by_key(|alert| std::cmp::Reverse(alert.came_ms));
        Board { v: FORM, network, servers: servers.into_values().collect(), alerts, more: more.into_values().collect(), holes_wait: holes_wait.into_iter().collect() }
    }

    /// The board that another computer printed.
    ///
    /// # Errors
    ///
    /// The text is not a board, or has another version.
    pub fn parse(text: &str) -> Result<Board, String> {
        let board: Board = serde_json::from_str(text).map_err(|error| format!("the alerts cannot be read: {error}"))?;
        if board.v != FORM {
            return Err(format!("the alerts have form {}, this program reads form {FORM}", board.v));
        }
        Ok(board)
    }

    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// The alerts for a window with `most` places: the critical ones, then the new sign-ins, then the rest. The sign-ins have a quarter of the places for sure
    /// and the critical ones what is left, so neither pushes the other out of the window. Behind them come the other warnings, the notes, and last what a
    /// person has seen.
    ///
    /// Example: an app causes 200 critical alerts, and somebody had signed in just before. The window with 100 places shows 99 of them and the sign-in.
    #[must_use]
    pub fn page(&self, most: usize) -> Page<'_> {
        let (mut critical, mut sign_ins, mut rest) = (Vec::new(), Vec::new(), Vec::new());
        for alert in self.by_turns() {
            if alert.rings && alert.weight == Weight::Critical {
                critical.push(alert);
            } else if !alert.is_seen && alert.room == Room::SignIn {
                sign_ins.push(alert);
            } else {
                rest.push(alert);
            }
        }
        sign_ins.truncate(most.saturating_sub(critical.len()).max(most / 4));
        critical.truncate(most - sign_ins.len());
        rest.sort_by_key(|alert| !alert.rings);
        rest.truncate(most - sign_ins.len() - critical.len());
        let shown: Vec<&AlertRow> = critical.into_iter().chain(sign_ins).chain(rest).collect();
        Page { left: self.alerts.len() - shown.len(), shown }
    }

    /// All alerts, the ones that a person has seen last. Of the others, each room of each server gives its newest one, then each gives a second one, and so
    /// on: first the sign-ins, then the rooms that need more rights, then those that any program can fill. So a flood in one room hides no other room.
    fn by_turns(&self) -> Vec<&AlertRow> {
        let mut rows: Vec<(usize, &AlertRow)> = self.alerts.iter().enumerate().collect();
        // the ones that ring come first in their room, the list itself has the newest first
        rows.sort_by_key(|(place, alert)| (!alert.rings, *place));
        let mut taken: BTreeMap<(bool, &str, Room), usize> = BTreeMap::new();
        let mut ranked: Vec<_> = rows
            .into_iter()
            .map(|(place, alert)| {
                let round = taken.entry((alert.is_seen, alert.server.as_str(), alert.room)).or_default();
                *round += 1;
                let is_of_any = match alert.room.by() {
                    By::AnyProgram => true,
                    By::Rights => false,
                };
                ((alert.is_seen, *round, alert.room != Room::SignIn, is_of_any, !alert.rings, place), alert)
            })
            .collect();
        ranked.sort_by_key(|(turn, _)| *turn);
        ranked.into_iter().map(|(_, alert)| alert).collect()
    }

    /// The most that waits for a person.
    #[must_use]
    pub fn worst(&self) -> Option<Weight> {
        let open = self.alerts.iter().filter(|alert| alert.rings).map(|alert| alert.weight);
        open.chain(self.more.iter().map(|more| more.weight).filter(|weight| *weight > Weight::Note)).max()
    }

    /// The lines of the command line.
    #[must_use]
    pub fn lines(&self, now_ms: u64) -> Vec<String> {
        let mut out: Vec<String> = self
            .servers
            .iter()
            .map(|server| {
                let life = match server.life {
                    Life::ThisServer => "watched here".to_string(),
                    Life::Off => "not watched: alert on".to_string(),
                    Life::NeverHeard => "never heard".to_string(),
                    Life::Heard { ms_ago } => format!("heard {} s ago", ms_ago / 1_000),
                    Life::Silent { since_ms } => format!("SILENT for {}", time(now_ms.saturating_sub(since_ms))),
                    Life::NotKnown => "not known".to_string(),
                };
                let approved = match server.approved {
                    Approved::NotYet => "state not approved",
                    Approved::Yes { .. } => "state approved",
                    Approved::Other => "OTHER STATE THAN APPROVED",
                    Approved::NotKnown => "not known",
                };
                format!("{:<20} {life}, {approved}", server.name)
            })
            .collect();
        if self.alerts.is_empty() {
            out.push("no alerts".to_string());
        }
        let mark = |rings: bool| if rings { "*" } else { " " };
        out.extend(self.more.iter().map(|more| format!("{} {:<8} {}: and {}", mark(more.weight > Weight::Note), more.weight.word(), more.server, more.sentence("more since"))));
        out.extend(self.holes_wait.iter().map(|server| format!("* {:<8} {server}: more holes are told when the ones here are seen", Weight::Warning.word())));
        for alert in &self.alerts {
            out.push(format!("{} {:<8} {:<28} {} ago  {}: {}{}", mark(alert.rings), alert.weight.word(), alert.id, time(now_ms.saturating_sub(alert.came_ms)), alert.server, alert.sentence, alert.often()));
        }
        out
    }
}

/// Two servers can have another alert for the same line, when one of them got the newest one and the other did not yet. The newer one stands for the line, with
/// the earliest time and the highest number: each server counts the same alerts for itself.
fn one_of_each_line(rows: impl Iterator<Item = AlertRow>) -> Vec<AlertRow> {
    let (mut out, mut lines): (Vec<AlertRow>, BTreeMap<String, AlertRow>) = (Vec::new(), BTreeMap::new());
    for row in rows {
        let Some(line) = row.line.clone() else {
            out.push(row);
            continue;
        };
        let Some(held) = lines.remove(&line.name) else {
            lines.insert(line.name, row);
            continue;
        };
        let of_held = held.line.clone().unwrap_or_else(|| line.clone());
        let joined = Line { name: line.name.clone(), first_ms: line.first_ms.min(of_held.first_ms), last_ms: line.last_ms.max(of_held.last_ms), times: line.times.max(of_held.times) };
        let newer = if row.at_ms > held.at_ms { row } else { held };
        lines.insert(line.name, AlertRow { line: Some(joined), ..newer });
    }
    out.extend(lines.into_values());
    out
}

pub(crate) fn time(ms: u64) -> String {
    match ms / 1_000 {
        seconds @ 0..=119 => format!("{seconds} s"),
        seconds @ 120..=7_199 => format!("{} min", seconds / 60),
        seconds @ 7_200..=172_799 => format!("{} h", seconds / 3_600),
        seconds => format!("{} days", seconds / 86_400),
    }
}

/// A sentence names a server by its id.
fn names_for_ids(sentence: &str, members: &BTreeMap<String, String>) -> String {
    members.iter().fold(sentence.to_string(), |text, (id, name)| if text.contains(id.as_str()) { text.replace(id.as_str(), name) } else { text })
}

fn life(desk: &Desk, id: &str, now_ms: u64) -> Life {
    if id == desk.own() {
        // the watch writes its state all the time
        let Some(state) = desk.state() else { return Life::Off };
        if now_ms.saturating_sub(state.at_ms) < 60_000 {
            return Life::ThisServer;
        }
        return match crate::watch::last_end(desk) {
            Some(Ending::Killed | Ending::NotKnown) => Life::Silent { since_ms: state.at_ms },
            Some(Ending::Asked) | None => Life::Off,
        };
    }
    match Silence::default().hearing(desk.last_beat(id).map(|(came, _)| came), now_ms) {
        Hearing::Never => Life::NeverHeard,
        Hearing::Heard { ms_ago } => Life::Heard { ms_ago },
        Hearing::Silent { since_ms } => Life::Silent { since_ms },
    }
}

fn approved(desk: &Desk, id: &str) -> Approved {
    match desk.baseline(id) {
        None => Approved::NotYet,
        Some(_) if goes_by_another(desk, id) => Approved::Other,
        Some(held) => Approved::Yes { serial: held.serial, at_ms: held.at_ms },
    }
}

/// Whether what a server says about its baseline fits the one that the owner signed. A server that has a newer one than this one is no alert.
#[must_use]
pub fn goes_by_another(desk: &Desk, id: &str) -> bool {
    let Some(held) = desk.baseline(id) else { return false };
    match desk.last_beat(id) {
        Some((_, beat)) => match beat.baseline {
            Some((serial, digest)) => serial < held.serial || serial == held.serial && digest != held.items.digest(),
            None => true,
        },
        None => false,
    }
}

#[cfg(test)]
#[path = "board_test.rs"]
mod tests;
