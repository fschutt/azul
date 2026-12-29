//! What a calendar file that somebody opens does to the events that are there: it adds events, and it changes none.
//!
//! Such a file can come from anybody. Its `UID`, its `ORGANIZER` and its `SEQUENCE` are text that its writer chose, and everybody
//! who was invited knows the ones of the real appointment, so none of them shows that a file is from the organizer.
//!
//! Example: the boss invites Ann and a guest for 9 o'clock. The guest sends Ann a file with the same `UID`, for 11 o'clock and with
//! the link of another meeting room. The appointment at 9 stays as the boss made it, and the guest's stands beside it.
//!
//! The import from another service has the same rule (`azul_importer::plan`).

use crate::event::Event;

/// What becomes of one event of an opened file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opened {
    /// No event here has its `UID`: it is added.
    New(Event),
    /// The event is here already and says the same: there is nothing to save.
    There,
    /// An event here has its `UID` and says something else. That one stays, and this one is added beside it. It has no `UID` of the
    /// file any more: two events with one `UID` are one event to every calendar program.
    Beside(Event),
}

/// What becomes of `event`, read from a file and made with a new id ([`crate::ics::Imported::to_event`]), beside the events `there`.
#[must_use]
pub fn opened(mut event: Event, there: &[Event]) -> Opened {
    if event.uid.is_empty() || !there.iter().any(|e| e.ical_uid() == event.uid) {
        return Opened::New(event);
    }
    // all events, not only the one with this UID: the same file opened twice does not add its event beside twice
    if there.iter().any(|e| says_the_same(e, &event)) {
        return Opened::There;
    }
    event.uid = String::new();
    Opened::Beside(event)
}

/// Whether two events say the same to a person. The id, the `UID`, the calendar, and what only the meeting server says about a room
/// (its code, how long it is kept) do not count: a file has them not, or has others.
fn says_the_same(a: &Event, b: &Event) -> bool {
    fn room(e: &Event) -> Option<(&str, &str)> {
        e.meeting.as_ref().map(|m| (m.link.as_str(), m.server.as_str()))
    }
    room(a) == room(b)
        && *a
            == Event {
                id: a.id.clone(),
                uid: a.uid.clone(),
                calendar: a.calendar.clone(),
                meeting: a.meeting.clone(),
                ..b.clone()
            }
}

#[cfg(test)]
#[path = "opened_test.rs"]
mod opened_test;
