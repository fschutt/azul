//! The readers of other people's crates, each behind a wall.
//!
//! A damaged file can make a reader panic: an index one past the end, a length that was never checked. The apps are shipped with
//! `panic = "abort"`, where `catch_unwind` holds nothing, so one bad file ended the whole program and what was typed in its other
//! windows. [`read`] runs the reader on a contained thread (`azlin_contain`): the panic becomes a [`Refusal`], and the program goes on.
//!
//! It holds a panic. A reader that asks for more memory than there is, or that never ends, has to be kept from it before it starts
//! (`biff_dims` and `ods_room` do that for old workbooks).

use azlin_contain::{Fault, Parts};

use crate::package::Refusal;

/// What the person reads when a reader gave up on the file.
pub(crate) const STOPPED: &str = "the reader stopped on this file";

/// Gives `reader` the bytes and returns what it made of them. `holds` is about how much memory it takes: a reader that panics keeps it
/// until the program ends, so that much is counted.
///
/// # Errors
/// [`Refusal::Unreadable`] when the reader panicked, when files before this one have stopped so many readers that their memory is
/// not to be spent again, or when the system starts no more threads.
pub(crate) fn read<T: Send + 'static>(bytes: Vec<u8>, holds: u64, reader: impl FnOnce(Vec<u8>) -> T + Send + 'static) -> Result<T, Refusal> {
    let work = move |_: &Parts<'_, ()>| if azlin_contain::will_hold(holds) { Ok(reader(bytes)) } else { Err(Fault::Full) };
    azlin_contain::run(work, |()| true).and_then(|made| made).map_err(|fault| match fault {
        Fault::Panicked(_) | Fault::Declined => Refusal::Unreadable(STOPPED.to_string()),
        Fault::Full | Fault::NoThread => Refusal::Unreadable(fault.to_string()),
    })
}

#[cfg(test)]
#[path = "foreign_test.rs"]
mod foreign_test;
