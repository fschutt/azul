//! Closing a drive: everything of it is erased after 14 days, unless somebody calls it off
//! ([`azlin_contract::ClosingWire`]). The recovery code signs it, not a device: a stolen laptop must not erase
//! a drive.

use azlin_contract::{close_cancel_message, close_message, ClosingWire};

use super::recovery::lockdown_nonce;
use super::*;

/// A monthly plan that pays for a drive: its checkout and the key that ends it. The token server cannot know
/// which plan pays for which drive, so the app names them.
#[derive(Clone, Copy)]
pub struct RunningPlan<'a> {
    pub checkout_id: &'a str,
    pub issue_key: &'a str,
}

impl fmt::Debug for RunningPlan<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunningPlan")
            .field("checkout_id", &self.checkout_id)
            .field("issue_key", &"<hidden>")
            .finish()
    }
}

fn closing_of(value: Value) -> Result<ClosingWire, TokenError> {
    serde_json::from_value(value)
        .map_err(|e| TokenError::Protocol(format!("the closing does not read as one: {e}")))
}

impl TokenServer<'_> {
    /// Closes the drive (`POST /v1/drives/{id}/close {"nonce", "signature"}`): `sign` signs
    /// [`close_message`] with the drive's recovery key. No drive token is sent. The `plans` that pay for the
    /// drive are ended first ([`TokenServer::cancel_plan`]): when one cannot be ended, the drive is not
    /// closed, because its months would be charged for nothing. Closed again, it answers the closing that runs.
    ///
    /// Keep [`ClosingWire::receipt`]: after the end only it says how far the closing is.
    ///
    /// # Errors
    ///
    /// [`TokenError::Config`] when `sign` cannot sign; a plan that does not end; the token server's refusals
    /// (`no_recovery_key`, a wrong signature, `nonce_used`).
    pub fn close_drive(
        &self,
        drive_id: &str,
        plans: &[RunningPlan<'_>],
        sign: impl FnOnce(&[u8]) -> Result<String, String>,
    ) -> Result<ClosingWire, TokenError> {
        let id = check_id(drive_id)?;
        let nonce = lockdown_nonce()?;
        // signed before a plan is ended: a wrong code ends none
        let signature = sign(close_message(id, &nonce).as_bytes())
            .map_err(|e| TokenError::Config(format!("The closing is not signed: {e}")))?;
        for plan in plans {
            self.cancel_plan(plan.checkout_id, plan.issue_key)?;
        }
        let body = json!({ "nonce": nonce, "signature": signature });
        closing_of(self.call(Method::Post, &format!("/v1/drives/{id}/close"), None, Some(&body))?)
    }

    /// Calls the closing off while it cools off (`POST /v1/drives/{id}/close/cancel`), from any device of the
    /// drive: it only keeps what is there. A plan that was ended stays ended.
    ///
    /// # Errors
    ///
    /// The token server's refusals (409 `not_closing`: none runs, or it is too late).
    pub fn close_cancel(&self, drive_id: &str, drive_token: &str) -> Result<ClosingWire, TokenError> {
        let path = format!("/v1/drives/{}/close/cancel", check_id(drive_id)?);
        closing_of(self.call(Method::Post, &path, Some(self.token_of(drive_token)?), Some(&json!({})))?)
    }

    /// [`Self::close_cancel`] without a device: `sign` signs [`close_cancel_message`] with the drive's recovery
    /// key.
    ///
    /// # Errors
    ///
    /// As [`Self::close_cancel`], and [`TokenError::Config`] when `sign` cannot sign.
    pub fn close_cancel_signed(
        &self,
        drive_id: &str,
        sign: impl FnOnce(&[u8]) -> Result<String, String>,
    ) -> Result<ClosingWire, TokenError> {
        let id = check_id(drive_id)?;
        let nonce = lockdown_nonce()?;
        let signature = sign(close_cancel_message(id, &nonce).as_bytes())
            .map_err(|e| TokenError::Config(format!("The request is not signed: {e}")))?;
        let body = json!({ "nonce": nonce, "signature": signature });
        closing_of(self.call(Method::Post, &format!("/v1/drives/{id}/close/cancel"), None, Some(&body))?)
    }

    /// How far the closing with this receipt is (`GET /v1/closings/{receipt}`), also when the drive and its
    /// tokens are gone.
    ///
    /// # Errors
    ///
    /// The token server's refusal (404 `no_such_closing`) or no answer.
    pub fn closing(&self, receipt: &str) -> Result<ClosingWire, TokenError> {
        let path = format!("/v1/closings/{}", check_id(receipt.trim())?);
        closing_of(self.call(Method::Get, &path, None, None)?)
    }
}

#[cfg(test)]
#[path = "close_test.rs"]
mod close_test;
