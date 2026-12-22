//! Who runs what where, signed by the entry.
//!
//! The token server's ticket says what a job may cost and until when, and names nobody. This says whose job it is: the hold,
//! the digest of the job, the machine that sends it and the server that takes it. A server that sees both runs this one job
//! for this one client, so a ticket that was seen on the way is worth nothing to anybody else.

use azlin_credits::server::request::is_device_id;

use crate::{
    is_spec_digest,
    keys::{Key, Public},
};

/// The domain of the signature.
pub const DOMAIN: &str = "azci-hosted-placement-v1";
/// How long a server takes a placement, in seconds: the time to connect and to send the job.
pub const VALID_S: u64 = 300;

const FIRST_LINE: &str = "azci-hosted-placement 1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub hold: String,
    /// The digest of the job ([`is_spec_digest`]).
    pub spec: String,
    /// The id of the machine that sends it.
    pub device: String,
    /// The id of the server.
    pub node: String,
    pub expires_at: u64,
}

impl Placement {
    #[must_use]
    pub fn text(&self) -> String {
        format!(
            "{FIRST_LINE}\nhold={}\nspec={}\ndevice={}\nnode={}\nexpires={}\n",
            self.hold, self.spec, self.device, self.node, self.expires_at
        )
    }

    /// The text and its signature, hex.
    ///
    /// # Errors
    /// The key or the randomness failed.
    pub fn sign(&self, key: &Key, now_s: u64) -> Result<(String, String), String> {
        let text = self.text();
        let signature = key.sign(DOMAIN, text.as_bytes(), now_s)?;
        Ok((text, signature))
    }

    /// Reads a placement the entry signed; `None` for any other text, and after its end.
    #[must_use]
    pub fn open(text: &str, signature: &str, entry: &Public, now_s: u64) -> Option<Placement> {
        if text.len() > 1024 || !entry.signed(DOMAIN, text.as_bytes(), signature, now_s) {
            return None;
        }
        let mut lines = text.strip_suffix('\n')?.split('\n');
        (lines.next()? == FIRST_LINE).then_some(())?;
        let mut field = |name: &str| lines.next()?.strip_prefix(name)?.strip_prefix('=').map(str::to_string);
        let placement = Placement {
            hold: field("hold")?,
            spec: field("spec").filter(|spec| is_spec_digest(spec))?,
            device: field("device").filter(|id| is_device_id(id))?,
            node: field("node").filter(|id| is_device_id(id))?,
            expires_at: field("expires")?.parse().ok()?,
        };
        (placement.text() == text && now_s <= placement.expires_at).then_some(placement)
    }
}

#[cfg(test)]
#[path = "placement_test.rs"]
mod tests;
