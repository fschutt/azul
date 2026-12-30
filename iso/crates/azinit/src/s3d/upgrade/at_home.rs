//! Whether every piece of every saved file lies at home, on ALL servers. A server goes down for its update only then.
//!
//! Example: three servers hold two pieces of each chunk. Server C is away for ten minutes, and in this time a file is
//! saved whose six pieces lie three and three on A and B. C comes back. A has nothing to do for the groups it acts for,
//! because this group is B's, and B has not brought the pieces home yet. If A went down now, three of six pieces would be
//! left, and nobody could read the file. So A asks the others what their last look at their groups and disks has found.
//!
//! That a look found everything at home is not enough, it must also be a look from after C was back: one that ended before
//! C went away knows no such file. And the servers do not hear of C's return in the same moment. A writes around C until
//! its own copy of the metadata says that C is back. So a look counts only if it began after the last of the servers knew
//! it, and [`YOUNG_SECS`] later, when what was being written then has ended.
//!
//! Every answer names times as "so long ago", so the clocks of the servers need not agree.

use azlin_proto::pghealth::AwayMark;
use azlin_proto::placement::mark::MapMark;
use azlin_proto::units::{NodeClock, Secs, UnixSecs};
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use super::placed_gate;
use crate::s3d::pg::heal::YOUNG_SECS;
use crate::s3d::pg::LastLook;
use crate::s3d::Node;

/// What a server says about its own pieces, at `GET /rpc/at-home`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtHome {
    /// The map that it uses.
    pub map: MapMark,
    pub knows: Knows,
    pub look: Look,
}

/// Which change of "who is away" the writers of this server go by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Knows {
    /// It has not read the metadata since it started.
    NotYet,
    /// For at least so long they have gone by this one, or by none that is newer.
    Change { mark: AwayMark, since: Secs },
}

/// The last look of the repair at the groups that this server acts for, and at its disks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Look {
    /// None has ended since the server started.
    NotYet,
    Ended {
        /// The newest change of "who is away" that it knew when it began.
        mark: AwayMark,
        /// It began at most so long ago.
        began: Secs,
        found: Found,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Found {
    AllAtHome,
    /// The reason is for a person.
    NotAll(String),
}

/// Why no server may go down now. Each names the server that has to do something first.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotAtHome {
    #[error("server {server} uses map {its}, and another one uses {other}")]
    OtherMap {
        server: String,
        its: MapMark,
        other: MapMark,
    },
    #[error("server {server} does not know yet who is away")]
    KnowsNothing { server: String },
    #[error("server {server} has not heard yet who came back or went away last")]
    KnowsAnOlderOne { server: String },
    #[error("the repair on server {server} has not looked at its pieces yet")]
    NoLook { server: String },
    #[error("the repair on server {server} has not looked at its pieces since somebody came back or went away")]
    LookedTooEarly { server: String },
    #[error("server {server}: {why}")]
    Pieces { server: String, why: String },
}

/// So many seconds, and a second more when they are not whole.
fn rounded_up(ago: std::time::Duration) -> Secs {
    Secs::new(
        ago.as_secs()
            .saturating_add(u64::from(ago.subsec_nanos() > 0)),
    )
}

impl AtHome {
    /// What this server says about itself at `now`; `seen` is [`crate::s3d::placed::MapCache::away_known`].
    pub(crate) fn of(
        map: MapMark,
        seen: Option<(AwayMark, Instant)>,
        look: &LastLook,
        now: UnixSecs<NodeClock>,
    ) -> AtHome {
        let knows = match seen {
            None => Knows::NotYet,
            Some((mark, since)) => Knows::Change {
                mark,
                since: Secs::new(since.elapsed().as_secs()),
            },
        };
        let look = match (look.began, look.health.away) {
            (Some(began), Some(mark)) => Look::Ended {
                mark,
                began: rounded_up(began.elapsed()),
                // that there are other servers is why somebody asks, so this one is not alone
                found: match placed_gate(&look.health, map.number().get(), false, now) {
                    Ok(()) => Found::AllAtHome,
                    Err(why) => Found::NotAll(why),
                },
            },
            (None, _) | (_, None) => Look::NotYet,
        };
        AtHome { map, knows, look }
    }

    /// What `node` says about itself. The error is for whoever asks.
    pub(crate) fn of_node(node: &Node) -> Result<AtHome, String> {
        let map = node
            .control
            .map()
            .and_then(|m| m.current())
            .ok_or("this server has no map")?;
        let map = map.memory.mark().map_err(|e| e.to_string())?;
        // read first: a change that is heard of between the two makes the look too early, and never too late
        let look = node.pg.last_look();
        let seen = node.maps.away_known();
        let now = UnixSecs::new(crate::util::now());
        Ok(AtHome::of(map, seen, &look, now))
    }
}

/// Whether every piece is at home on all of these `servers`, by what each says about itself. Between the first question
/// and the last answer at most `asking` went by.
///
/// # Errors
/// The first server for which it cannot be said. Then none of them goes down.
pub fn all_at_home(servers: &[(String, AtHome)], asking: Secs) -> Result<(), NotAtHome> {
    // the leader is among them, and it has applied every change that it answered for: nothing newer is known to anybody
    let mut newest = AwayMark::NEVER;
    // so long the last one of them has known it
    let mut all_know = Secs::new(u64::MAX);
    for (server, said) in servers {
        let Knows::Change { mark, .. } = said.knows else {
            return Err(NotAtHome::KnowsNothing {
                server: server.clone(),
            });
        };
        newest = newest.max(mark);
    }
    for (server, said) in servers {
        match said.knows {
            Knows::Change { mark, since } if mark == newest => all_know = all_know.min(since),
            Knows::Change { .. } | Knows::NotYet => {
                return Err(NotAtHome::KnowsAnOlderOne {
                    server: server.clone(),
                })
            }
        }
    }
    for (server, said) in servers {
        let server = || server.clone();
        if let Some((_, other)) = servers.iter().find(|(_, other)| other.map != said.map) {
            return Err(NotAtHome::OtherMap {
                server: server(),
                its: said.map,
                other: other.map,
            });
        }
        let (mark, began, found) = match &said.look {
            Look::NotYet => return Err(NotAtHome::NoLook { server: server() }),
            Look::Ended { mark, began, found } => (*mark, *began, found),
        };
        let must_be_known_for = began
            .get()
            .saturating_add(YOUNG_SECS.get())
            .saturating_add(asking.get());
        if mark != newest || must_be_known_for > all_know.get() {
            return Err(NotAtHome::LookedTooEarly { server: server() });
        }
        match found {
            Found::AllAtHome => {}
            Found::NotAll(why) => {
                return Err(NotAtHome::Pieces {
                    server: server(),
                    why: why.clone(),
                })
            }
        }
    }
    Ok(())
}

/// Asks all other servers of the map, `others` with their names, and judges what they and `node` itself, called `me`, say.
///
/// # Errors
/// A server does not answer, or [`NotAtHome`].
pub(crate) async fn everywhere(
    node: &Node,
    me: String,
    others: &[(u32, String)],
) -> Result<(), String> {
    let asked = Instant::now();
    let answers = others.iter().map(|(id, name)| async move {
        match node.cluster.at_home(u64::from(*id)).await {
            Ok(said) => Ok((name.clone(), said)),
            Err(e) => Err(format!(
                "server {name} does not say whether its pieces are at home: {e}"
            )),
        }
    });
    let answers = futures::future::join_all(answers).await;
    let mut servers = answers.into_iter().collect::<Result<Vec<_>, String>>()?;
    servers.push((me, AtHome::of_node(node)?));
    all_at_home(&servers, rounded_up(asked.elapsed())).map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "at_home_test.rs"]
mod tests;
