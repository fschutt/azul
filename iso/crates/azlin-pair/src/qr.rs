//! The pairing code the computer shows and the phone scans.
//!
//! ```text
//! azlin-pair:2:<endpoint id, 64 hex>:<secret, 32 bytes base64url>:<expires, unix seconds>:<addresses>[|<relay url>]
//! ```
//!
//! The addresses are the computer's direct ones (comma-separated `ip:port`, `[ipv6]:port`), so
//! a phone in the same room dials it without a relay. A relay URL is optional; `|` cannot occur
//! in an address or a URL, so it separates them.

use std::net::SocketAddr;

use crate::transport::{id_hex, EndpointId, PeerAddr};
use crate::{PairError, Secret32};

/// The scheme and version every pairing code starts with.
pub const PREFIX: &str = "azlin-pair:2:";
/// The longest pairing code read.
pub const MAX_LEN: usize = 2048;

/// What a pairing code holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrPayload {
    /// The computer's endpoint id: the phone dials it, and the connection proves it.
    pub endpoint_id: EndpointId,
    /// The one-time secret both sides prove they know.
    pub secret: Secret32,
    /// When the code stops working (unix seconds).
    pub expires: i64,
    /// The computer's direct addresses.
    pub addrs: Vec<SocketAddr>,
    /// A relay the computer is reachable through, if any.
    pub relay: Option<String>,
}

impl QrPayload {
    /// The code's text.
    #[must_use]
    pub fn text(&self) -> String {
        let addrs: Vec<String> = self.addrs.iter().map(|a| a.to_string()).collect();
        let mut s = format!(
            "{PREFIX}{}:{}:{}:{}",
            id_hex(&self.endpoint_id),
            self.secret.to_b64url(),
            self.expires,
            addrs.join(",")
        );
        if let Some(r) = &self.relay {
            s.push('|');
            s.push_str(r);
        }
        s
    }

    /// The code's text in at most `max` bytes, for an encoder with a limit: the last addresses are left
    /// out until it fits, the relay stays. `None` when no address would be left that the full code has.
    #[must_use]
    pub fn text_within(&self, max: usize) -> Option<String> {
        let mut short = self.clone();
        loop {
            let text = short.text();
            if text.len() <= max {
                return Some(text);
            }
            short.addrs.pop()?;
            if short.addrs.is_empty() && short.relay.is_none() {
                return None;
            }
        }
    }

    /// Reads a scanned code. Only the exact text [`QrPayload::text`] writes reads: a code with
    /// any one character changed reads as another code or not at all, never as this one. A code of
    /// another version is refused.
    ///
    /// # Errors
    ///
    /// [`PairError::BadQr`] with the part that is wrong.
    pub fn parse(text: &str) -> Result<QrPayload, PairError> {
        let bad = |why: &str| PairError::BadQr(why.to_string());
        if text.len() > MAX_LEN {
            return Err(bad("too long"));
        }
        let rest = text
            .strip_prefix(PREFIX)
            .ok_or_else(|| bad("not a code of this version"))?;
        let mut parts = rest.splitn(4, ':');
        let (Some(id), Some(secret), Some(expires), Some(tail)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(bad("a part is missing"));
        };
        let endpoint_id =
            crate::transport::id_from_hex(id).ok_or_else(|| bad("the endpoint id"))?;
        let secret = Secret32::from_b64url(secret).ok_or_else(|| bad("the secret"))?;
        let expires: i64 = expires
            .parse()
            .ok()
            .filter(|e| *e > 0)
            .ok_or_else(|| bad("the expiry"))?;
        let (addrs, relay) = match tail.split_once('|') {
            Some((a, r)) => (a, Some(r)),
            None => (tail, None),
        };
        let addrs = if addrs.is_empty() {
            Vec::new()
        } else {
            addrs
                .split(',')
                .map(|a| a.parse::<SocketAddr>())
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| bad("an address"))?
        };
        if let Some(r) = relay {
            let scheme_ok = r.starts_with("https://") || r.starts_with("http://");
            if !scheme_ok
                || r.len() <= "https://".len()
                || r.chars().any(|c| c.is_whitespace() || c.is_control())
            {
                return Err(bad("the relay"));
            }
        }
        let qr = QrPayload {
            endpoint_id,
            secret,
            expires,
            addrs,
            relay: relay.map(str::to_string),
        };
        if qr.text() != text {
            return Err(bad("not in the form a computer writes"));
        }
        Ok(qr)
    }

    /// Refuses a code past its expiry at `now`.
    ///
    /// # Errors
    ///
    /// [`PairError::Expired`].
    pub fn check_fresh(&self, now: i64) -> Result<(), PairError> {
        if now >= self.expires {
            return Err(PairError::Expired);
        }
        Ok(())
    }

    /// Where the phone dials.
    #[must_use]
    pub fn peer(&self) -> PeerAddr {
        PeerAddr {
            id: self.endpoint_id,
            addrs: self.addrs.clone(),
            relay: self.relay.clone(),
        }
    }
}
