//! The prepaid credits of AzCI and the Azlin storage on the wire: what the token server answers
//! about an account's balance and limits, and what a client sends to top up, to redeem and to
//! change a limit. Amounts are millionths of the account's currency (`*_micros`); the ledger
//! itself is `azlin-credits`.
//!
//! Routes (token server): `GET /v1/credits/status?account=NET`, `POST /v1/credits/limit`,
//! `POST /v1/credits/topup`, `GET /v1/credits/topup/{id}`, `POST /v1/credits/redeem`. A request
//! that changes something carries the device's signature in the headers [`DEVICE_HEADER`],
//! [`TIME_HEADER`] and [`SIGNATURE_HEADER`] over [`signed_message`].

use serde::{Deserialize, Serialize};

/// The device id (hex) of the machine that signs the request.
pub const DEVICE_HEADER: &str = "azlin-device";
/// Unix seconds of the request; the server takes 300 seconds of skew.
pub const TIME_HEADER: &str = "azlin-time";
/// The signature set (hex) of [`signed_message`] in [`SIGN_DOMAIN`].
pub const SIGNATURE_HEADER: &str = "azlin-signature";
/// The signature domain of a credits request.
pub const SIGN_DOMAIN: &str = "azlin-credits-request-v1";

/// What a device signs: method, path with query, time and body, one per line, the body last.
#[must_use]
pub fn signed_message(method: &str, path: &str, unix_s: u64, body: &[u8]) -> Vec<u8> {
    let mut out = format!("{method}\n{path}\n{unix_s}\n").into_bytes();
    out.extend_from_slice(body);
    out
}

/// One monthly limit and what the month used of it (spent plus open holds).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitWire {
    pub monthly_micros: u64,
    pub on: bool,
    pub used_micros: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectLimitWire {
    pub name: String,
    #[serde(flatten)]
    pub limit: LimitWire,
}

/// The cost of one charged run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunCostWire {
    pub job: String,
    pub project: String,
    pub cost_micros: u64,
    /// `YYYY-MM-DD`, UTC.
    pub day: String,
}

/// `GET /v1/credits/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreditsStatus {
    /// ISO 4217, fixed for the account's life.
    pub currency: String,
    /// `YYYY-MM`, UTC.
    pub month: String,
    pub balance_micros: u64,
    pub held_micros: u64,
    #[serde(default)]
    pub owed_micros: u64,
    pub available_micros: u64,
    pub account: LimitWire,
    #[serde(default)]
    pub projects: Vec<ProjectLimitWire>,
    pub storage_writable: bool,
    /// The latest charged runs, newest first, at most 20.
    #[serde(default)]
    pub last_runs: Vec<RunCostWire>,
}

/// `POST /v1/credits/limit`. `project` absent = the account's limit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LimitRequest {
    pub account: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub monthly_micros: u64,
    pub on: bool,
}

/// `POST /v1/credits/topup`: one pack of the signed price table, paid by `method` (a method id
/// of the methods registry: `card`, `sepa`, `paypal`, `usdc`, ...).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopupRequest {
    pub account: String,
    pub amount_micros: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
}

/// The answer to a top-up and to `GET /v1/credits/topup/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TopupAnswer {
    pub id: String,
    /// The provider's hosted page, for the system browser.
    pub url: String,
    /// `open`, `paid`, `expired` or `failed`.
    pub state: String,
    /// When paid: the redeem code of the credit tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// `POST /v1/credits/redeem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedeemRequest {
    pub account: String,
    pub code: String,
}

/// A refusal of the credits routes: a code and the one line for a person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreditsRefusal {
    pub code: String,
    pub message: String,
}

#[cfg(test)]
#[path = "credits_test.rs"]
mod tests;
