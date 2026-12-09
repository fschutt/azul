//! The signing service as a [`UrlSigner`] in the same process: for the tests and for a local stack
//! that has no need for a socket. It goes through the same [`SignerService::sign`] as the HTTP
//! route, so it has the same allow-list, the same rate limit and the same counts.

use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use azworkspace_core::{
    domain_connect::{Signed, UrlSigner},
    signer_client::error_words,
    words::{Outcome, Words},
};

use crate::service::{SignError, SignerService};

/// A [`UrlSigner`] that asks a [`SignerService`] of this process.
pub struct InProcessSigner {
    service: Arc<SignerService>,
    client: String,
}

impl InProcessSigner {
    /// A signer that is counted as `client` by the rate limit.
    #[must_use]
    pub fn new(service: Arc<SignerService>, client: &str) -> InProcessSigner {
        InProcessSigner { service, client: client.to_string() }
    }
}

impl UrlSigner for InProcessSigner {
    fn sign(&self, query: &str) -> Outcome<Vec<Signed>> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        match self.service.sign(&self.client, query, now) {
            Ok(list) => Ok(list.into_iter().map(|s| Signed { algorithm: s.algorithm.wire_id().to_string(), signature: s.sig, key: s.key }).collect()),
            Err(SignError::Refused(refusal)) => Err(error_words("refused", refusal.reason, None)),
            Err(SignError::RateLimited(seconds)) => Err(error_words("rate-limited", "", Some(seconds))),
            Err(SignError::Internal) => Err(Words::new("azworkspace-dc-signer-failed")),
        }
    }
}
