//! A monthly plan whose renewal waits for its payer: the question the app asks the token server
//! (`POST /v1/checkout/{id}/action`) and what it does with the answer.
//!
//! A renewal is paid without the payer. The card issuer may still ask the payer to confirm it
//! (3-D Secure, PSD2 strong customer authentication). The token server hears of it from the payment
//! provider and keeps one open action for the plan. The app that holds the plan's issue key asks
//! for it and shows a banner with a button that opens the provider's own page. No e-mail is
//! involved (D37).
//!
//! The words of the answer are the contract's ([`ActionAnswer`], [`ActionRefusal`]).

use azlin_contract::ActionAnswer;

use super::*;

/// The longest issue key taken. A real one is 43 characters (base64url of 32 bytes); a longer text
/// is not one, and is not sent.
pub const MAX_ISSUE_KEY: usize = 128;

impl TokenServer<'_> {
    /// Whether the monthly plan of `checkout_id` waits for its payer (`POST
    /// /v1/checkout/{id}/action {"issue_key"}`), with the issue key the drive's vaults keep for it.
    /// The answer's page link is a secret of the payer: show it to the payer, never print it
    /// ([`azlin_contract::PageUrl`] hides it from `Debug`).
    ///
    /// Asking is safe to repeat: it changes nothing at the token server.
    ///
    /// # Errors
    ///
    /// An id or a key that cannot be one ([`TokenError::Config`], nothing is sent), no answer,
    /// the token server's refusal (`issue_key_wrong`, `not_recurring`, `no_such_checkout`, or
    /// `provider_unavailable` as [`TokenError::Busy`]), an answer that does not read as an
    /// [`ActionAnswer`].
    pub fn plan_action(
        &self,
        checkout_id: &str,
        issue_key: &str,
    ) -> Result<ActionAnswer, TokenError> {
        let path = format!("/v1/checkout/{}/action", check_id(checkout_id.trim())?);
        let key = issue_key.trim();
        if key.is_empty() || key.len() > MAX_ISSUE_KEY {
            return Err(TokenError::Config(format!(
                "an issue key is 1 to {MAX_ISSUE_KEY} characters, not {}",
                key.len()
            )));
        }
        let body = json!({ "issue_key": key });
        let value = self.call_or_null(Method::Post, &path, None, Some(&body))?;
        serde_json::from_value(value).map_err(|e| {
            TokenError::Protocol(format!("the plan's answer does not read as one: {e}"))
        })
    }
}
