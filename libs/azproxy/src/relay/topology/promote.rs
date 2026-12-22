//! Makes a replica the primary, without a moment in which two servers take writes of a site.
//!
//! 1. The primary is closed (`read_only`). Its position is read until it stands still.
//! 2. The replica gets there, and has nothing that the primary does not have. Else the primary is opened again and nothing has changed.
//! 3. The replica stops following, is opened, and forgets whom it followed: an old primary that comes back must not play its writes into it.
//! 4. The new topology has a higher epoch. A proxy that still has the old one finds its primary closed and writes nowhere.
//!
//! **Closing must bind the user of the site.** On MariaDB the right to close a server is also the right to write to a closed one. So an
//! administrator does the closing and opening ([`Hands::admin`]; the password is typed for the switch and kept nowhere), and a site whose
//! own user has that right is refused: nothing would stop its writes to the old primary. A user with no rights can switch too, when the
//! provider or a person has closed the one and opened the other.
//!
//! When the primary is gone for good (`lost`), there is nothing to close. Then it must really not answer: a refused password is an answer.
//! The replica first applies all it has received, and it must have at least what every other replica has. Writes that the primary took
//! and handed to nobody are lost; no program can bring them back.

use std::{
    cell::RefCell,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use super::{
    config::{Kind, Node, Role, Topology},
    position::Position,
    probe::{self, Applied, Flavor, Look},
    router::{mysql_code, Connect, Use},
};
use crate::relay::backend::{RelayError, SqlBackend};

/// How long the steps may take.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    /// The position of the closed primary must stand still this long.
    pub still: Duration,
    /// How long the primary may take to come to a stand, and the replica to get there.
    pub wait: Duration,
    pub step: Duration,
}

impl Default for Pace {
    fn default() -> Pace {
        Pace { still: Duration::from_secs(3), wait: Duration::from_secs(30), step: Duration::from_millis(200) }
    }
}

/// Who asks the servers, and who closes and opens them.
pub struct Hands<'a> {
    /// The user of the site.
    pub site: &'a Connect,
    /// An administrator of the database, for this one switch.
    pub admin: Option<&'a Connect>,
}

/// What the switch did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Promoted {
    pub topology: Topology,
    /// Sentences for the person: what is left to do.
    pub notes: Vec<String>,
}

type Server = Arc<dyn SqlBackend>;

fn run(server: &Server, sql: &str) -> Result<(), RelayError> {
    server.execute(sql, &[], 1).map(|_| ())
}

fn set_read_only(server: &Server, flavor: Flavor, closed: bool) -> Result<(), RelayError> {
    if flavor == Flavor::MySql {
        // MySQL goes on waiting for a lock after its client has left, and would close the server long after the switch was given up.
        // This connection ends the waiting before the client does.
        run(server, "SET SESSION lock_wait_timeout = 10")?;
    }
    match (flavor, closed) {
        (Flavor::LibSql, _) => Err(RelayError::Backend("a libSQL server cannot be switched from here".to_string())),
        (Flavor::TiDb, _) => Err(RelayError::Backend("TiDB has no replica to switch to: it moves its data by itself".to_string())),
        (Flavor::MariaDb, true) => run(server, "SET GLOBAL read_only = ON"),
        (Flavor::MariaDb, false) => run(server, "SET GLOBAL read_only = OFF"),
        // super_read_only closes the server for its administrators too, and sets read_only. PERSIST keeps it over a restart.
        (Flavor::MySql, true) => run(server, "SET PERSIST super_read_only = ON").or_else(|_| run(server, "SET GLOBAL super_read_only = ON")),
        (Flavor::MySql, false) => run(server, "SET PERSIST super_read_only = OFF").and_then(|()| run(server, "SET PERSIST read_only = OFF")).or_else(|_| run(server, "SET GLOBAL super_read_only = OFF").and_then(|()| run(server, "SET GLOBAL read_only = OFF"))),
    }
}

/// Whether the server says that the user lacks a right, so that nothing was done.
fn is_denied(error: &RelayError) -> bool {
    matches!(error, RelayError::Auth(_)) || matches!(mysql_code(error), Some(1044 | 1045 | 1142 | 1227))
}

/// Whether nobody answers there. A server that refuses a password or has too many connections is not gone.
fn is_gone(error: &RelayError) -> bool {
    matches!(error, RelayError::Io(_) | RelayError::Timeout(_))
}

/// Waits until the position of a closed server stands still, and gives it.
fn standing(server: &Server, flavor: Flavor, pace: Pace) -> Result<Option<Position>, String> {
    let look = || -> Result<Option<Position>, String> {
        let (position, open) = probe::state(&**server, flavor).map_err(|_| "the primary went away while it was being closed".to_string())?;
        if open { Err("somebody opened the primary again while it was being closed".to_string()) } else { Ok(position) }
    };
    let deadline = Instant::now() + pace.wait;
    let mut last = look()?;
    let mut since = Instant::now();
    loop {
        thread::sleep(pace.step);
        let now = look()?;
        if now != last {
            (last, since) = (now, Instant::now());
        } else if since.elapsed() >= pace.still {
            return Ok(last);
        }
        if Instant::now() >= deadline {
            return Err("the primary still takes writes after it was closed: a user with the right to write to a closed server is at work".to_string());
        }
    }
}

/// The topology in which `name` is the primary of its shard and the old primary a replica.
fn swapped(topology: &Topology, name: &str, old: &str) -> Topology {
    let mut next = topology.clone();
    next.epoch = next.epoch.saturating_add(1);
    for node in &mut next.nodes {
        if node.name == name {
            (node.role, node.former) = (Role::Primary, 0);
        } else if node.name == old {
            (node.role, node.former) = (Role::Replica, next.epoch);
        }
    }
    next
}

/// The switch of one shard, with everything it was asked for.
struct Switch<'a> {
    topology: &'a Topology,
    node: &'a Node,
    old: &'a Node,
    hands: &'a Hands<'a>,
    pace: Pace,
    notes: RefCell<Vec<String>>,
}

/// Makes the replica `name` the primary of its shard. Gives the new topology; the caller writes it to every proxy of the site.
///
/// # Errors
///
/// A sentence that says why nothing was switched, or what is half done when a step failed.
pub fn promote(topology: &Topology, name: &str, lost: bool, hands: &Hands<'_>, pace: Pace) -> Result<Promoted, String> {
    if !matches!(topology.kind, Kind::Replicas | Kind::Sharded) {
        return Err(format!("a {} topology has no replica to promote", topology.kind.word()));
    }
    let node = topology.node(name).filter(|node| node.role == Role::Replica).ok_or_else(|| format!("{name} is no replica of this site"))?;
    let old = topology.nodes.iter().find(|one| one.role == Role::Primary && one.shard == node.shard).ok_or("this shard has no primary")?;
    let switch = Switch { topology, node, old, hands, pace, notes: RefCell::new(Vec::new()) };
    let (candidate, found) = switch.look_at(node).map_err(|error| format!("{name} does not answer ({error})"))?;
    if found.flavor == Flavor::LibSql {
        return Err("a libSQL server cannot be switched from here: switch it at the provider and change its address".to_string());
    }
    if found.flavor == Flavor::TiDb {
        return Err("TiDB has no replica to switch to: it moves its data by itself".to_string());
    }
    match (switch.look_at(old), lost) {
        (Ok(_), true) => return Err(format!("{} answers: switch without --lost, so that no write is lost", old.name)),
        (Err(error), _) if !is_gone(&error) => return Err(format!("{} answers with an error ({error}): it is not gone, and nobody can close it like this", old.name)),
        (Err(_), false) => return Err(format!("{} does not answer. If it is gone for good, switch with --lost: writes that only it had are lost", old.name)),
        (Err(_), true) if !switch.is_away() => return Err(format!("{} answers now and then: it is not gone", old.name)),
        (Err(_), true) => switch.without_the_primary(&found)?,
        (Ok((primary, state)), false) => switch.with_the_primary(&primary, &state, &candidate, &found)?,
    }
    for other in topology.nodes.iter().filter(|one| one.role == Role::Replica && one.shard == node.shard && one.name != name) {
        switch.note(format!("let {} follow {name}: until then it is not read", other.name));
    }
    switch.note(format!("in the configuration files, set read_only = 1 for {} and take it out for {name}: a restart can forget this switch", old.name));
    Ok(Promoted { topology: swapped(topology, name, &old.name), notes: switch.notes.into_inner() })
}

impl Switch<'_> {
    fn note(&self, text: String) {
        self.notes.borrow_mut().push(text);
    }

    /// Whether the primary is away for some seconds and not for one look: a server under load misses one now and then.
    fn is_away(&self) -> bool {
        (0..3u8).all(|_| {
            thread::sleep(self.pace.step);
            self.look_at(self.old).is_err_and(|error| is_gone(&error))
        })
    }

    fn look_at(&self, node: &Node) -> Result<(Server, Look), RelayError> {
        let server = (self.hands.site)(node, Use::Probe)?;
        let look = probe::look(&*server, self.topology.kind)?;
        Ok((server, look))
    }

    /// The connection that closes and opens: the administrator's, or the one of the site when none was given.
    fn admin(&self, node: &Node) -> Result<Server, RelayError> {
        self.hands.admin.unwrap_or(self.hands.site)(node, Use::Switch)
    }

    fn with_the_primary(&self, primary: &Server, state: &Look, candidate: &Server, found: &Look) -> Result<(), String> {
        let (old, name) = (self.old.name.as_str(), self.node.name.as_str());
        // MySQL has super_read_only, which binds everybody. On MariaDB a user with the right to close is not bound by it.
        if state.flavor == Flavor::MariaDb && !probe::is_bound(&**primary).map_err(|error| format!("the rights of the user of the site cannot be read on {old} ({error})"))? {
            return Err(format!("the user of this site may write to a server that is closed, so closing {old} would stop nothing. Take SUPER and READ_ONLY ADMIN away from it, and switch with the name of an administrator (--admin USER)"));
        }
        let closed_here = state.writable;
        let admin = self.admin(self.old).map_err(|error| format!("{old} does not take the administrator ({error})"))?;
        if closed_here {
            match set_read_only(&admin, state.flavor, true) {
                Ok(()) => {}
                Err(error) if is_denied(&error) => return Err(format!("this user may not close {old} for writes: switch with the name of an administrator (--admin USER), or set it to read only at the provider and promote again")),
                // The order may have been carried out all the same: it is taken back.
                Err(error) => return Err(self.undo(&admin, state.flavor, true, format!("{old} did not close ({error})"))),
            }
        }
        let undo = |why: String| self.undo(&admin, state.flavor, closed_here, why);
        let end = standing(primary, state.flavor, self.pace).map_err(undo)?;
        let Some(end) = end else { return Err(undo(format!("{old} writes no binary log, so nobody can say whether {name} has everything"))) };
        let deadline = Instant::now() + self.pace.wait;
        let there = loop {
            let (have, _) = probe::state(&**candidate, found.flavor).map_err(|error| undo(format!("{name} went away ({error})")))?;
            if let Some(have) = have.filter(|have| have.covers(&end)) {
                break have;
            }
            if Instant::now() >= deadline {
                return Err(undo(format!("{name} did not get the last writes of {old} in {} seconds", self.pace.wait.as_secs())));
            }
            thread::sleep(self.pace.step);
        };
        // At a provider that has switched already, the replica is the primary and may have written since: it has everything, and that is the question.
        let switched_before = !closed_here && found.writable;
        if !switched_before && there.has_more_than(&end) {
            return Err(undo(format!("{name} has writes that {old} does not have, so they went different ways: set {name} up again as a replica of {old}")));
        }
        if let Err(why) = self.open_up(found) {
            // The old primary opens again only when the replica is known to be closed: never two.
            return Err(match self.shut_again(found.flavor) {
                Ok(()) => undo(why),
                Err(()) => format!("{why}. Nobody knows whether {name} is open, so {old} stays closed: set read_only = ON on {name}, then read_only = OFF on {old}"),
            });
        }
        self.note(format!("{old} is closed for writes now. Let it follow {name} to use it as a replica"));
        Ok(())
    }

    /// Opens the old primary again, when this switch closed it, and gives the sentence for the person.
    fn undo(&self, admin: &Server, flavor: Flavor, closed_here: bool, why: String) -> String {
        let old = &self.old.name;
        let opened = || set_read_only(admin, flavor, false).is_ok() && probe::state(&**admin, flavor).is_ok_and(|(_, open)| open);
        if closed_here && !opened() && !opened() {
            return format!("{why}. {old} could not be opened again and no server takes writes: set read_only = OFF on it");
        }
        if !closed_here {
            return format!("{why}. Nothing was switched. {old} was closed for writes before: while no other server is open, nobody takes writes (read_only = OFF opens it)");
        }
        format!("{why}. Nothing was switched")
    }

    fn without_the_primary(&self, found: &Look) -> Result<(), String> {
        let (old, name) = (self.old.name.clone(), self.node.name.clone());
        // First what the replica has on its disk and has not applied: these writes were confirmed to visitors.
        self.drain(self.node, found.flavor)?;
        let (_, now) = self.look_at(self.node).map_err(|error| format!("{name} went away ({error})"))?;
        if now.position.is_none() {
            self.note(format!("{name} tells no position (GTIDs are off), so nobody could compare it with the other replicas"));
        }
        for other in self.topology.nodes.iter().filter(|one| one.role == Role::Replica && one.shard == self.node.shard && one.name != name) {
            let seen = self.look_at(other).map_err(|error| error.to_string()).and_then(|(_, look)| self.drain(other, look.flavor).and_then(|()| self.look_at(other).map_err(|error| error.to_string())));
            let (_, state) = match seen {
                Ok(seen) => seen,
                Err(why) => {
                    self.note(format!("nobody knows whether {} had more writes ({})", other.name, why.trim_end_matches(". Nothing was switched")));
                    continue;
                }
            };
            if let (Some(theirs), Some(mine)) = (&state.position, &now.position) {
                // Not "has more": a server that was the primary once can have writes of its own in its list that everybody has applied, and
                // servers that log only their own writes know nothing of each other's.
                if !mine.covers(theirs) {
                    return Err(format!("{} has writes that {name} does not have: promote {}. Nothing was switched", other.name, other.name));
                }
            }
        }
        // The draining took a while, and a database that crashed is often started again by its service. It must still be gone.
        if !self.look_at(self.old).is_err_and(|error| is_gone(&error)) {
            return Err(format!("{old} answers again: switch without --lost. Nothing was switched"));
        }
        if let Err(why) = self.open_up(found) {
            return Err(match self.shut_again(found.flavor) {
                Ok(()) => format!("{why}. Nothing was switched"),
                Err(()) => format!("{why}. Nobody knows whether {name} is open: look at its read_only before you try again"),
            });
        }
        self.note(format!("keep {old} switched off until it is set up again as a replica of {name}: it does not know that it is no primary any more, and it may have writes that {name} never got"));
        Ok(())
    }

    /// Waits until a replica has applied what it received. A note when the user may not see that.
    fn drain(&self, node: &Node, flavor: Flavor) -> Result<(), String> {
        let name = &node.name;
        let server = self.admin(node).or_else(|_| (self.hands.site)(node, Use::Probe)).map_err(|error| format!("{name} went away ({error})"))?;
        let deadline = Instant::now() + self.pace.wait;
        // The place that a replica without GTIDs has reached, and since when it stands there.
        let mut stood: Option<(String, Instant)> = None;
        loop {
            match probe::applied(&*server, flavor) {
                Ok(Applied::All) => return Ok(()),
                Ok(Applied::Unknown(place)) => {
                    let since = match stood.take() {
                        Some((before, since)) if before == place => since,
                        _ => Instant::now(),
                    };
                    stood = Some((place, since));
                    // As long as it may take: a thread that waits for a lock moves nothing.
                    if since.elapsed() + self.pace.step >= self.pace.wait {
                        self.note(format!("{name} tells no GTIDs, or too many, so nobody could compare what it received with what it applied. It stood still for {} seconds", since.elapsed().as_secs()));
                        return Ok(());
                    }
                    if Instant::now() >= deadline {
                        return Err(format!("{name} still applies writes that it received: promote again in a while. Nothing was switched"));
                    }
                    thread::sleep(self.pace.step);
                }
                Ok(Applied::NoSource) => {
                    self.note(format!("{name} followed nobody when it was asked, so nobody knows since when it lacks writes"));
                    return Ok(());
                }
                Ok(Applied::Stopped) => return Err(format!("the replication of {name} has stopped with writes left to apply: start it (START SLAVE SQL_THREAD), then promote again. Nothing was switched")),
                Ok(Applied::NotYet) if Instant::now() >= deadline => return Err(format!("{name} still applies writes that it received: promote again in a while. Nothing was switched")),
                Ok(Applied::NotYet) => thread::sleep(self.pace.step),
                // At a provider that has opened the replica already, its replication is over and cannot be seen.
                Err(error) if is_denied(&error) && self.look_at(node).is_ok_and(|(_, look)| look.writable) => {
                    self.note(format!("this user may not see the replication of {name}: nobody checked whether all it received was applied"));
                    return Ok(());
                }
                Err(error) if is_denied(&error) => return Err(format!("this user may not see the replication of {name}, so nobody can say whether it applied all it received: switch with the name of an administrator (--admin USER). Nothing was switched")),
                Err(error) => return Err(format!("the replication of {name} could not be read ({error}). Nothing was switched")),
            }
        }
    }

    /// Stops the replication of the new primary, opens it, and lets it forget its source.
    fn open_up(&self, found: &Look) -> Result<(), String> {
        let name = self.node.name.clone();
        let admin = self.admin(self.node).map_err(|error| format!("{name} does not take the administrator ({error})"))?;
        // The names are read before the connections are stopped; one with an odd name is not put into an order.
        let read = if found.flavor == Flavor::MariaDb { probe::source_names(&*admin).ok() } else { Some(Vec::new()) };
        let is_known = read.is_some();
        // With no list, the usual connection is the best guess, and the person is told.
        let names = read.unwrap_or_else(|| vec![String::new()]);
        let is_plain = |name: &String| name.len() <= 64 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b));
        let forget: Vec<String> = if found.flavor == Flavor::MariaDb {
            names.iter().filter(|name| is_plain(name)).map(|name| if name.is_empty() { "RESET SLAVE ALL".to_string() } else { format!("RESET SLAVE '{name}' ALL") }).collect()
        } else {
            vec!["RESET REPLICA ALL".to_string()]
        };
        let is_open = || probe::state(&*admin, found.flavor).is_ok_and(|(_, open)| open);
        let stopped = if found.flavor == Flavor::MariaDb { run(&admin, "STOP ALL SLAVES") } else { run(&admin, "STOP REPLICA").or_else(|error| run(&admin, "STOP SLAVE").map_err(|_| error)) };
        match stopped {
            Ok(()) => {}
            // The provider has opened it: there the replication is not ours to stop, and it cannot be seen.
            Err(error) if is_denied(&error) && found.writable => {
                self.note(format!("this user may not stop the replication of {name}: make sure at the provider that it follows nobody"));
                return Ok(());
            }
            Err(error) if is_denied(&error) => return Err(format!("this user may not open {name} for writes: switch with the name of an administrator (--admin USER), or promote it at the provider first")),
            Err(error) => return Err(format!("the replication of {name} did not stop ({error})")),
        }
        if !is_open() {
            set_read_only(&admin, found.flavor, false).map_err(|error| format!("{name} did not open for writes ({error})"))?;
            if !is_open() {
                return Err(format!("{name} is still closed for writes"));
            }
        }
        if names.len() > 1 || names.iter().any(|source| !source.is_empty()) {
            let shown: Vec<&str> = names.iter().map(|source| if source.is_empty() { "(no name)" } else { source.as_str() }).collect();
            self.note(format!("{name} follows none of its sources any more ({}): one that has nothing to do with this site has to be set up again", shown.join(", ").chars().take(300).collect::<String>()));
        }
        // Every one is tried, whatever happened to the one before it.
        let failed = forget.iter().filter(|order| run(&admin, order).or_else(|error| run(&admin, &order.replace("REPLICA", "SLAVE")).map_err(|_| error)).is_err()).count();
        if !is_known || failed > 0 || !names.iter().all(is_plain) {
            self.note(format!("{name} still knows whom it followed: run RESET SLAVE ALL (RESET REPLICA ALL) on it for each source, or a restart may make it follow again"));
        }
        Ok(())
    }

    /// After a step that failed: the replica is closed and follows again. `Err` when it is not known to be closed.
    fn shut_again(&self, flavor: Flavor) -> Result<(), ()> {
        let admin = self.admin(self.node).map_err(|_| ())?;
        let shut = |_: u8| set_read_only(&admin, flavor, true).is_ok() || probe::state(&*admin, flavor).is_ok_and(|(_, open)| !open);
        if !(0..2u8).any(shut) || !probe::state(&*admin, flavor).is_ok_and(|(_, open)| !open) {
            return Err(());
        }
        let _ = run(&admin, if flavor == Flavor::MariaDb { "START ALL SLAVES" } else { "START REPLICA" });
        Ok(())
    }
}

#[cfg(test)]
#[path = "promote_test.rs"]
mod tests;
