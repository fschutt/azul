//! The sessions of a server, as systemd has written them down: who signed in, from where, and through which service.
//!
//! The watch knows a sign-in by the words of the processes of ssh ([`crate::proc::Proc::door`]). A new version of ssh may choose other words, and somebody
//! may come in through another program. Then no sign-in would be told, and that looks the same as a day on which nobody came. So the two are compared.
//! Example: systemd has a session of `felix` from 203.0.113.5, its first process runs, and after a minute no process has said that `felix` is in. That is an
//! alert of its own.
//!
//! A sign-in for one order, `ssh server true`, is over after a tenth of a second. No look sees its processes, and only the record tells it.
//!
//! Where `/proc` shows an account only its own processes, no process of ssh can be read. There the record of systemd tells the sign-in.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use crate::{alert::Origin, cut};

/// systemd itself keeps at most 8192 sessions.
const MOST: usize = 16_384;
/// How long a process of ssh has to say who is in. Systemd has the session first, then the scripts run that write the greeting, and only after them the process
/// gets its new words. On a slow server that takes some seconds.
const WAIT_SSH_MS: u64 = 60_000;
/// The same for the other services: the watch knows no words of theirs, so this only leaves out what is over at once.
const WAIT_MS: u64 = 10_000;

/// A session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    /// The process that opened it.
    pub leader: u32,
    pub account: u32,
    pub user: String,
    pub from: Origin,
    /// The service that let the person in, for example `sshd`.
    pub by: String,
    /// It came over the network, or through ssh. The others began at the server itself, or are jobs of cron.
    is_from_outside: bool,
}

/// Whether the processes of a session say who is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Says {
    Yes,
    NotYet,
    /// The process with the number of the first one is not in the session. Either it is on its way there, or the first one has ended and another process got
    /// its number.
    Elsewhere,
    /// The first process of the session has ended.
    Ended,
    /// This account does not see the processes of others, so the record of systemd is all there is.
    Hidden,
}

enum Known {
    /// Somebody told it, or there is no need.
    Through,
    Waits { session: Session, since_ms: u64 },
}

/// The sessions that were here in the last look, by their number.
#[derive(Default)]
pub struct Sessions(BTreeMap<String, Known>);

/// The folder with the records. Systemd puts each new one there at once, so the kernel can say that somebody came.
#[must_use]
pub fn folder(root: &Path) -> PathBuf {
    root.join("run/systemd/sessions")
}

/// The number of a session. The other files beside them have a dot in their name.
fn is_number(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// The numbers of the sessions that are here.
fn numbers(root: &Path) -> BTreeSet<String> {
    // drop: a server without systemd has no such folder
    let files = fs::read_dir(folder(root)).into_iter().flatten().flatten();
    files.filter_map(|file| file.file_name().into_string().ok()).filter(|name| is_number(name)).take(MOST).collect()
}

/// The session with this number. Everybody can read it, and only root can write it.
#[must_use]
pub fn read(root: &Path, number: &str) -> Option<Session> {
    let file = is_number(number).then(|| fs::File::open(folder(root).join(number)).ok())??;
    let mut bytes = Vec::new();
    file.take(4_096).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let field = |name: &str| text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix('='));
    let is_address = |text: &&str| (1..=255).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_alphanumeric() || b".:-_%".contains(&byte));
    let account = field("UID")?.parse().ok()?;
    let by = cut(field("SERVICE").unwrap_or_default(), 64).to_string();
    Some(Session {
        leader: field("LEADER")?.parse().ok()?,
        account,
        user: field("USER").map_or_else(|| format!("account {account}"), |user| cut(user, 255).to_string()),
        from: field("REMOTE_HOST").filter(is_address).map_or(Origin::NotKnown, |address| Origin::Address { address: address.to_string() }),
        is_from_outside: field("REMOTE") == Some("1") || is_ssh(&by),
        by,
    })
}

/// Whether the service is ssh. The watch knows the words of its processes, so it should have told the sign-in.
#[must_use]
pub fn is_ssh(by: &str) -> bool {
    by.starts_with("ssh")
}

/// A sign-in that no process has told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Late {
    pub session: Session,
    pub why: Why,
}

/// Why none did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// There was no process to ask: it had ended before a look, or this account does not see it. The record of systemd is as good as its words.
    NoProcess,
    /// The processes are there, and their words do not say it.
    NotSaid,
}

impl Sessions {
    /// The first look. Who is signed in already is no news.
    pub fn begin(&mut self, root: &Path, now_ms: u64, says: &dyn Fn(&str, u32) -> Says) {
        self.look(root, now_ms, says);
        for (number, known) in &mut self.0 {
            let is_through = match known {
                Known::Through => true,
                Known::Waits { session, .. } => match says(number, session.leader) {
                    Says::Yes | Says::Ended | Says::Hidden => true,
                    Says::NotYet | Says::Elsewhere => false,
                },
            };
            if is_through {
                *known = Known::Through;
            }
        }
    }

    /// Writes down the new sessions, and nothing else: the kernel said that there may be one. A sign-in for one short order is over before the next look, and
    /// that one tells it.
    pub fn hear(&mut self, root: &Path, now_ms: u64) {
        for number in numbers(root) {
            self.0.entry(number).or_insert_with_key(|number| Known::of(root, number, now_ms));
        }
    }

    /// One look. It gives the sign-ins from outside that no process has told, each one once. `says`: what the processes say of the session with this number
    /// and this first process.
    pub fn look(&mut self, root: &Path, now_ms: u64, says: &dyn Fn(&str, u32) -> Says) -> Vec<Late> {
        let numbers = numbers(root);
        let mut late = Vec::new();
        let tell = |session: &Session, why: Why| Late { session: session.clone(), why };
        self.0.retain(|number, known| {
            let is_here = numbers.contains(number);
            match known {
                // it began and ended between two looks
                Known::Waits { session, .. } if !is_here && is_ssh(&session.by) && says(number, session.leader) != Says::Yes => late.push(tell(session, Why::NoProcess)),
                Known::Waits { .. } | Known::Through => {}
            }
            is_here
        });
        for (number, known) in &mut self.0 {
            let is_through = match known {
                Known::Through => true,
                Known::Waits { session, since_ms } => {
                    let is_late = now_ms.saturating_sub(*since_ms) >= if is_ssh(&session.by) { WAIT_SSH_MS } else { WAIT_MS };
                    match says(number, session.leader) {
                        Says::Yes => true,
                        // systemd writes the record when ssh has let somebody in
                        Says::Ended | Says::Hidden if is_ssh(&session.by) => {
                            late.push(tell(session, Why::NoProcess));
                            true
                        }
                        // what is over at once
                        Says::Ended => true,
                        Says::Elsewhere => is_late,
                        Says::NotYet | Says::Hidden => {
                            late.extend(is_late.then(|| tell(session, Why::NotSaid)));
                            is_late
                        }
                    }
                }
            };
            if is_through {
                *known = Known::Through;
            }
        }
        for number in numbers {
            self.0.entry(number).or_insert_with_key(|number| match Known::of(root, number, now_ms) {
                // told in this look already. Otherwise the processes were read before the sessions, so the ones of a new session may be missing
                Known::Waits { session, .. } if says(number, session.leader) == Says::Yes => Known::Through,
                known @ (Known::Waits { .. } | Known::Through) => known,
            });
        }
        late
    }
}

impl Known {
    fn of(root: &Path, number: &str, now_ms: u64) -> Known {
        match read(root, number).filter(|session| session.is_from_outside) {
            Some(session) => Known::Waits { session, since_ms: now_ms },
            None => Known::Through,
        }
    }
}

#[cfg(test)]
#[path = "sessions_test.rs"]
mod tests;
