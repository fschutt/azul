//! The body of a request while it comes: how slowly it may come, and how many one address may be sending at the same moment. Each of them holds a
//! thread and a place of `busy-requests`, so a body without an end, or many slow ones from one address, would keep out everybody else.

use std::{
    io,
    net::IpAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use crate::{
    http,
    limits::Limits,
    server::{AddressCounts, AddressSlot, Wire},
};

/// The bytes that earn a visitor one more second of waiting: 8 KiB a second (64 kbit/s) is the slowest upload that comes to its end, whatever its
/// size is.
pub const BYTES_PER_SECOND: u64 = 8 * 1024;

/// How long the proxy goes on waiting for a body. It begins with `read-seconds`, each byte adds the time that it may take at the slowest pace, and it is
/// never more than `read-seconds`: so a body of N bytes is waited for at most `read-seconds` and N / [`BYTES_PER_SECOND`] seconds in all, no
/// single pause is longer than `read-seconds`, and what came fast does not pay for a trickle behind it. Only the time in which the
/// proxy waits for the visitor counts, not the time that the app takes to read.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    most: Duration,
    left: Duration,
}

impl Pace {
    #[must_use]
    pub fn new(read_seconds: u64) -> Pace {
        let most = Duration::from_secs(read_seconds);
        Pace { most, left: most }
    }

    /// The time that is left to wait for the next bytes.
    #[must_use]
    pub fn left(&self) -> Duration {
        self.left
    }

    /// `bytes` came after a wait of `waited`.
    pub fn came(&mut self, waited: Duration, bytes: usize) {
        let earned = Duration::from_nanos((bytes as u64).saturating_mul(1_000_000_000 / BYTES_PER_SECOND));
        self.left = self.left.saturating_sub(waited).saturating_add(earned).min(self.most);
    }
}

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
        Ok(Coming { pace: Pace::new(limits.read_seconds), missing, place })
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
