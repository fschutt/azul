//! The lines between the programs that init starts (`util::line`).
//!
//! init makes a line when the first of its two programs starts, and keeps both ends for as long as it runs. Each start of a program gets a copy of
//! its end. So the door goes on when the store ends and starts again, and no program has to look for the other one.
//!
//! ```text
//!  door ══ connections ══► s3d ══ rows ═══► rows
//!   ║                          ══ copies ═► copy
//!   ║                          ══ keys ═══► keys
//!   ╚════════════ proofs ═════════════════► keys
//! ```

use std::collections::btree_map::Entry;
use std::collections::BTreeMap;
use std::io;
use std::os::fd::OwnedFd;
use std::sync::{Mutex, PoisonError};

use azlin_proto::node_toml::NodeToml;
use rustix::event::{poll, PollFd, PollFlags, Timespec};

use crate::contract::started::{LineName, Lines, Side};
use crate::initwarn;
use crate::s3d::node_rows::RowsSettings;
use crate::s3d::offsite::program::CopySettings;
use crate::util::line::Line;

/// The lines of the store of a server with this node.toml: one for each program beside it.
///
/// No program is started for work that node.toml does not name. Example: without `[offsite]` there is no `copy`. Every server has keys.
#[must_use]
pub fn lines_of(node: &NodeToml) -> Vec<LineName> {
    let mut lines = Vec::new();
    if node.native.is_some() {
        lines.push(LineName::Connections);
    }
    if RowsSettings::of(node).address(crate::s3d::BUILD).is_some() {
        lines.push(LineName::Rows);
    }
    if CopySettings::of(node).is_some() {
        lines.push(LineName::Copies);
    }
    lines.push(LineName::Keys);
    lines
}

#[derive(Debug)]
struct Ends {
    asks: OwnedFd,
    answers: OwnedFd,
}

impl Ends {
    fn made() -> io::Result<Ends> {
        let (asks, answers) = Line::pair()?;
        Ok(Ends { asks, answers })
    }

    /// Whether a program has shut the line: that holds for every copy of its end, and for good. The filters of the door, of `keys` and of the
    /// disks refuse that call, and those of the store, `rows` and `copy` cannot, because TLS makes it for its connections.
    fn are_shut(&self) -> io::Result<bool> {
        // a call that shuts one direction shows at one of the two ends
        let shut = PollFlags::RDHUP | PollFlags::HUP;
        let mut both = [
            PollFd::new(&self.asks, PollFlags::RDHUP),
            PollFd::new(&self.answers, PollFlags::RDHUP),
        ];
        let now = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        rustix::io::retry_on_intr(|| poll(&mut both, Some(&now)))?;
        Ok(both.iter().any(|end| end.revents().intersects(shut)))
    }

    fn copy(&self, side: Side) -> io::Result<OwnedFd> {
        match side {
            Side::Asks => &self.asks,
            Side::Answers => &self.answers,
        }
        .try_clone()
    }
}

/// init's ends of all lines.
#[derive(Debug, Default)]
pub struct Between(Mutex<BTreeMap<LineName, Ends>>);

impl Between {
    /// A copy of the end that a program on this side of `name` works with.
    ///
    /// A line that was shut is made anew. The program at its other end still has the old one, and gets this one with its next start.
    ///
    /// # Errors
    /// The system gives no more handles.
    pub fn end(&self, name: LineName, side: Side) -> io::Result<OwnedFd> {
        let mut lines = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let ends = match lines.entry(name) {
            Entry::Vacant(empty) => empty.insert(Ends::made()?),
            Entry::Occupied(there) => {
                let ends = there.into_mut();
                if ends.are_shut()? {
                    initwarn!(
                        "line-shut: a program shut the line `{}` for good, which none of ours does: it may have been taken over. There is a new \
                         line from now on, and the program at the other end gets it with its next start",
                        name.word()
                    );
                    *ends = Ends::made()?;
                }
                ends
            }
        };
        ends.copy(side)
    }

    /// The ends of all of these.
    ///
    /// # Errors
    /// As [`Between::end`].
    pub fn ends(&self, lines: &[(LineName, Side)]) -> io::Result<Lines> {
        let mut ends = Lines::default();
        for (name, side) in lines {
            ends.put(*name, self.end(*name, *side)?);
        }
        Ok(ends)
    }
}

#[cfg(test)]
#[path = "between_programs_test.rs"]
mod tests;
