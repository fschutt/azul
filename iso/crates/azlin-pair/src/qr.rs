//! The pairing code the computer shows and the phone scans.
//!
//! ```text
//! azkv-pair:1:<endpoint id, 64 hex>:<secret, 32 bytes base64url>:<expires, unix seconds>:<addresses>[|<relay url>]
//! ```
//!
//! The addresses are the computer's direct ones (comma-separated `ip:port`, `[ipv6]:port`), so
//! a phone in the same room dials it without a relay. A relay URL is optional; `|` cannot occur
//! in an address or a URL, so it separates them.

use std::net::SocketAddr;

use azlin_proto::units::UnixSecs;

use crate::transport::{id_hex, EndpointId, PeerAddr};
use crate::{PairError, Secret32};

/// The scheme and version every pairing code starts with.
pub const PREFIX: &str = "azkv-pair:1:";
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

    /// Reads a scanned code. Only the exact text [`QrPayload::text`] writes reads: a code with
    /// any one character changed reads as another code or not at all, never as this one.
    pub fn parse(text: &str) -> Result<QrPayload, PairError> {
        let bad = |why: &str| PairError::BadQr(why.to_string());
        if text.len() > MAX_LEN {
            return Err(bad("too long"));
        }
        let rest = text
            .strip_prefix(PREFIX)
            .ok_or_else(|| bad("not an azkv-pair:1 code"))?;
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
    pub fn check_fresh(&self, now: UnixSecs) -> Result<(), PairError> {
        if now.get() >= self.expires {
            return Err(PairError::Expired);
        }
        Ok(())
    }

    /// Where the phone dials.
    pub fn peer(&self) -> PeerAddr {
        PeerAddr {
            id: self.endpoint_id,
            addrs: self.addrs.clone(),
            relay: self.relay.clone(),
        }
    }
}

/// A QR code's modules, row by row: what a screen draws.
#[cfg(feature = "qr")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrModules {
    /// Modules per row and rows.
    pub width: usize,
    /// `width * width` modules, row by row; true is dark.
    pub dark: Vec<bool>,
}

#[cfg(feature = "qr")]
impl QrModules {
    /// The code of `text` at error-correction level M (still reads with a smudge or a glare);
    /// `None` when the text is too long for any QR code.
    pub fn of(text: &str) -> Option<QrModules> {
        let qr = qrcode::QrCode::with_error_correction_level(text.as_bytes(), qrcode::EcLevel::M)
            .ok()?;
        let width = qr.width();
        let dark = qr
            .to_colors()
            .into_iter()
            .map(|c| c == qrcode::Color::Dark)
            .collect();
        Some(QrModules { width, dark })
    }

    pub fn is_dark(&self, x: usize, y: usize) -> bool {
        x < self.width
            && y < self.width
            && self.dark.get(y * self.width + x).copied().unwrap_or(false)
    }

    /// The code for a terminal: two module rows per text line, as half blocks.
    pub fn half_blocks(&self) -> Vec<String> {
        (0..self.width)
            .step_by(2)
            .map(|y| {
                (0..self.width)
                    .map(|x| match (self.is_dark(x, y), self.is_dark(x, y + 1)) {
                        (true, true) => '█',
                        (true, false) => '▀',
                        (false, true) => '▄',
                        (false, false) => ' ',
                    })
                    .collect()
            })
            .collect()
    }
}
