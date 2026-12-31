//! The place where the signed list of a shared workspace lies, for the work in [`crate::ws_team_work`]. There are two:
//!
//! | place | what keeps it |
//! |---|---|
//! | a folder of a file server, a bucket of one's own | [`azlin_space_kit::Space`]: the list is a row of files |
//! | an Azlin storage | [`AzlinList`]: the servers keep the list, and this computer checks each line |
//!
//! Reading, writing and judging the list is the same for both, so it goes over [`ListSpace`] and [`ListLog`].

use azlin_space_kit::{
    azlin::{AzlinLog, AzlinSpace, By, HeldUp, Then},
    Log, Space, Written,
};
use azul_storage::DriveError;

/// A line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ListLine {
    /// The numbers go up, and leave some out.
    pub(crate) number: u64,
    /// The id of the member who signed it.
    pub(crate) member: String,
    pub(crate) device: String,
    /// In seconds since 1970. On an Azlin storage it is the time of the servers. In a folder it is the clock of whoever wrote the line.
    pub(crate) at: u64,
    /// Whoever keeps the number and the mark of the last line sees when the list is not the same any more.
    pub(crate) mark: String,
    pub(crate) text: String,
}

/// Whether somebody who lost a right could still sign a line as of before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OldRights {
    /// Nobody can. The list has a line from after the last loss, or the place itself ends the right at once.
    Ended,
    /// Until the next line of somebody else.
    MayStillSign,
}

/// A log of the space: the list, or the shared log of rights.
pub(crate) trait ListLog {
    /// The lines from the number `from` on. Fewer than `most` only when nothing comes after them.
    ///
    /// # Errors
    ///
    /// The place was not reached, or a line cannot be read yet ([`DriveError::Locked`]). What lies behind that line can depend on it, so it is
    /// never taken for the end: whoever wrote on from there would pass over what the line says.
    fn lines(&self, from: u64, most: usize) -> Result<Vec<ListLine>, DriveError>;
    /// The mark of the line `number`. `None`: there is no such line any more.
    fn mark_of(&self, number: u64) -> Result<Option<String>, DriveError>;
    /// The number behind which the next line goes.
    fn last(&self) -> Result<u64, DriveError>;
    /// Writes a line behind the number `after`, and nothing when somebody else was faster. `None`: behind whatever is there.
    fn put(&self, text: &str, after: Option<u64>) -> Written;
    fn old_rights(&self) -> Result<OldRights, DriveError>;
}

/// The space of a shared workspace.
pub(crate) trait ListSpace {
    fn list_log(&self, name: &str) -> Result<Box<dyn ListLog + '_>, DriveError>;
    /// The id of the member who made the space. He is the owner until the list names one.
    fn made_by(&self) -> Result<String, DriveError>;
}

impl ListSpace for Space {
    fn list_log(&self, name: &str) -> Result<Box<dyn ListLog + '_>, DriveError> {
        Ok(Box::new(self.log(name)?))
    }

    fn made_by(&self) -> Result<String, DriveError> {
        self.maker()
    }
}

impl ListLog for Log<'_> {
    fn lines(&self, from: u64, most: usize) -> Result<Vec<ListLine>, DriveError> {
        let line = |line: azlin_space_kit::Line| ListLine { number: line.number, member: line.member, device: line.device, at: line.at, mark: line.mark, text: line.text };
        Ok(self.read(from, most)?.into_iter().map(line).collect())
    }

    fn mark_of(&self, number: u64) -> Result<Option<String>, DriveError> {
        self.mark(number)
    }

    fn last(&self) -> Result<u64, DriveError> {
        self.end()
    }

    fn put(&self, text: &str, after: Option<u64>) -> Written {
        self.add(text, after)
    }

    fn old_rights(&self) -> Result<OldRights, DriveError> {
        Ok(if self.is_settled()? { OldRights::Ended } else { OldRights::MayStillSign })
    }
}

/// The space of a shared workspace on an Azlin storage.
pub(crate) struct AzlinList {
    pub(crate) space: AzlinSpace,
    pub(crate) maker: String,
}

impl ListSpace for AzlinList {
    fn list_log(&self, name: &str) -> Result<Box<dyn ListLog + '_>, DriveError> {
        Ok(Box::new(OnAzlin(self.space.log(name)?)))
    }

    fn made_by(&self) -> Result<String, DriveError> {
        Ok(self.maker.clone())
    }
}

struct OnAzlin(std::sync::Arc<AzlinLog>);

impl ListLog for OnAzlin {
    fn lines(&self, from: u64, most: usize) -> Result<Vec<ListLine>, DriveError> {
        collect(from, most, |from, most| {
            let part = self.0.read(from, most)?;
            let lines = part.lines.into_iter().filter_map(|said| match said.by {
                By::Device { member, device } => {
                    Some(ListLine { number: said.number, member: member.to_string(), device: device.to_string(), at: said.taken, mark: said.mark, text: said.text })
                }
                // Neither of the two is a member, so neither says anything about the list.
                By::Visitor | By::Servers => None,
            });
            Ok((lines.collect(), part.then))
        })
    }

    fn mark_of(&self, number: u64) -> Result<Option<String>, DriveError> {
        Ok(self.lines(number, 1)?.into_iter().find(|line| line.number == number).map(|line| line.mark))
    }

    fn last(&self) -> Result<u64, DriveError> {
        self.0.read(self.0.end().saturating_add(1), 1)?;
        Ok(self.0.end())
    }

    fn put(&self, text: &str, after: Option<u64>) -> Written {
        match after {
            Some(after) => self.0.add(text, after),
            None => self.0.append(text),
        }
    }

    /// The servers refuse a line of somebody whom the signed lists have taken out, and each computer judges a line by the lists as they were at the
    /// moment in which the servers took it.
    fn old_rights(&self) -> Result<OldRights, DriveError> {
        Ok(OldRights::Ended)
    }
}

/// Asks part after part until there are `most` lines or nothing comes any more. A part can have fewer lines than were asked for, although there are more
/// behind it, and whoever reads a list takes a short answer for its end.
fn collect(from: u64, most: usize, mut part: impl FnMut(u64, usize) -> Result<(Vec<ListLine>, Then), DriveError>) -> Result<Vec<ListLine>, DriveError> {
    let mut all: Vec<ListLine> = Vec::new();
    let mut next = from;
    while all.len() < most {
        let (lines, then) = part(next, most - all.len())?;
        all.extend(lines);
        next = match then {
            Then::End => break,
            Then::From(number) if number > next => number,
            // It would ask the same for ever.
            Then::From(number) => return Err(DriveError::Protocol(format!("the log goes on at line {number}, and line {next} was asked for"))),
            Then::HeldUp { number, why } => return Err(held_up(number, why)),
        };
    }
    Ok(all)
}

fn held_up(number: u64, why: HeldUp) -> DriveError {
    match why {
        HeldUp::KeyOnItsWay { .. } | HeldUp::KeyNeverHere { .. } => DriveError::Locked { drive: format!("line {number} of the list: {why}") },
        HeldUp::NotYet(_) => DriveError::Transport(format!("line {number} of the list: {why}")),
    }
}

#[cfg(test)]
#[path = "ws_list_test.rs"]
mod ws_list_test;
