//! The body of a request (a form, an upload) while it arrives. Reading it takes a thread and one of the `busy-requests` places, so it has two limits:
//!
//! - its speed: with `read-seconds` at 10, an upload of 80 KiB has 20 seconds in all, 10 and one more for each 8 KiB ([`Pace`]);
//! - how many bodies one address sends at the same moment: `bodies-each`, or an eighth of `busy-requests`. One more gets a 503.
//!
//! The request takes its time along ([`Coming::pause`]): azrun, and another server that runs the app, wait as long as this one.

use std::{
    io,
    net::IpAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use azrun::http::Pace;

use crate::{
    http,
    limits::Limits,
    server::{AddressCounts, AddressSlot, Wire},
};

/// What a head says of the body behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Said {
    Nothing,
    /// So many bytes.
    Length(u64),
    /// It comes in chunks, or its length cannot be read.
    Open,
}

fn said(head: &[u8]) -> Said {
    let mut found = Said::Nothing;
    for line in head.split(|byte| *byte == b'\n').skip(1) {
        let Some(colon) = line.iter().position(|byte| *byte == b':') else { continue };
        let (name, value) = (&line[..colon], line[colon + 1..].trim_ascii());
        if name.eq_ignore_ascii_case(b"transfer-encoding") {
            return Said::Open;
        }
        if name.eq_ignore_ascii_case(b"content-length") {
            found = std::str::from_utf8(value).ok().and_then(|text| text.parse().ok()).map_or(Said::Open, Said::Length);
        }
    }
    found
}

/// The part of a body that has not come yet.
#[derive(Debug)]
pub struct Coming {
    /// It begins with `read-seconds`. Only the time in which the proxy waits for the visitor counts, not the time that the app takes to read.
    pace: Pace,
    /// The bytes that are missing, when the request says how long its body is.
    missing: Option<u64>,
    /// The place among the bodies of the address; free again when the body is whole.
    place: Option<AddressSlot>,
}

/// Why a body is not waited for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TooMany {
    /// The address sends as many as it may.
    OfThisAddress,
}

impl Coming {
    /// The body behind `head`, of which the first `here` bytes came with it. One that is whole, and none at all, takes no place.
    ///
    /// # Errors
    ///
    /// The address has as many bodies on the way as `bodies-each` lets it.
    pub fn begin(counts: &Arc<AddressCounts>, head: &[u8], here: usize, address: Option<IpAddr>, limits: &Limits) -> Result<Coming, TooMany> {
        let missing = match said(head) {
            Said::Nothing => Some(0),
            Said::Length(length) => Some(length.saturating_sub(here as u64)),
            Said::Open => None,
        };
        let place = match address {
            Some(ip) if missing != Some(0) => Some(AddressCounts::enter(counts, ip, limits.bodies_of_one()).ok_or(TooMany::OfThisAddress)?),
            _ => None,
        };
        Ok(Coming { pace: Pace::new(Duration::from_secs(limits.read_seconds)), missing, place })
    }

    /// The longest pause that the body may make: `read-seconds`. The runner gets it with the request.
    #[must_use]
    pub fn pause(&self) -> Duration {
        self.pace.first()
    }

    /// Reads the next bytes of the body from its connection.
    ///
    /// # Errors
    ///
    /// The connection fails, or the body comes too slowly ([`Pace`]).
    pub(crate) fn read(&mut self, wire: &mut Wire, buf: &mut [u8]) -> io::Result<usize> {
        let began = Instant::now();
        let count = wire.read_by(buf, began + self.pace.left())?;
        self.pace.came(began.elapsed(), count);
        if let Some(missing) = &mut self.missing {
            *missing = missing.saturating_sub(count as u64);
            if *missing == 0 {
                self.place = None;
            }
        }
        Ok(count)
    }
}

/// The answer for one body too many.
#[must_use]
pub fn refusal(why: TooMany, limits: &Limits, now: u64) -> http::Response {
    let text = match why {
        TooMany::OfThisAddress => limits.bodies_sentence(),
    };
    let mut response = http::plain(503, &text, now);
    response.headers.push(("Retry-After", "1".to_string()));
    response
}

#[cfg(test)]
#[path = "coming_test.rs"]
mod tests;
