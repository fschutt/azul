//! Where somebody pays for storage in this cluster.
//!
//! An app shows the site before it opens it: "You pay at pay.example.com". The name stands in the signed map, so no server can say it. An
//! example of why: somebody takes one server over and answers the question "where do I pay?" with a page of his own. People would type
//! their card number there. An app that asks the map gets the site of the operator from every server, or no map at all.

use serde::{Deserialize, Serialize};

use crate::map::SignUp;
use crate::names::HostName;

/// Where an app sends somebody who wants to pay.
///
/// Written `"nobody"`, or `{"site":{"host":"pay.example.com"}}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum PayAt {
    /// Nobody takes money here. This is how every cluster begins.
    Nobody,
    /// The operator's site. An app opens it over https at the usual port and nowhere else, so the map has the name alone.
    Site { host: HostName },
}

/// An account costs money, and no app could say where.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("accounts are paid for in this cluster, and it does not say where")]
pub struct NowhereToPay;

impl PayAt {
    /// Whether this goes together with `sign_up`. A site is no fault where nobody has to pay: somebody who was invited may want more
    /// storage later.
    ///
    /// # Errors
    /// [`SignUp::Paid`] without a site.
    pub const fn fits(&self, sign_up: SignUp) -> Result<(), NowhereToPay> {
        match (self, sign_up) {
            (PayAt::Nobody, SignUp::Paid) => Err(NowhereToPay),
            (PayAt::Nobody, SignUp::Invited | SignUp::Free(_))
            | (PayAt::Site { .. }, SignUp::Paid | SignUp::Invited | SignUp::Free(_)) => Ok(()),
        }
    }
}

#[cfg(test)]
#[path = "pay_at_test.rs"]
mod tests;
