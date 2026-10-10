//! Pay with cash by post (CONTRACT cash v1): the customer posts the amount with a printed
//! activation code; the operator types the code into `azctl payments cash activate`, which marks
//! the checkout paid through the provider's path (a signed `paid` webhook event). Nobody tells the
//! customer anything: the app polls `GET /v1/checkout/{id}` (`awaiting_cash`, then `approved`,
//! `rejected` with the operator's reason, or `expired` after [`EXPIRES_SECS`]).
//!
//! The activation code: `AZC1-` + base32 (RFC 4648, uppercase, no padding) of
//! `checkout id bytes (16) || amount_cents (u32 BE) || currency (3 ASCII) || HMAC-SHA256(cash key,
//! the bytes before)[..10]`, in blocks of 4 characters joined by `-`. The checkout id bytes are
//! the 16 random bytes behind `ck_<26 base32>`.

use serde::{Deserialize, Serialize};

/// `POST /v1/checkout`'s `method`.
pub const METHOD: &str = "cash";
/// What every activation code starts with.
pub const CODE_PREFIX: &str = "AZC1-";
/// A cash checkout waits this long for the post (from its day).
pub const EXPIRES_SECS: i64 = 60 * 86_400;
/// The bytes of the MAC in a code.
pub const MAC_LEN: usize = 10;
/// The checkout's status while no cash has arrived.
pub const AWAITING: &str = "awaiting_cash";
/// The status of a checkout the operator rejected (`reason` with it).
pub const REJECTED: &str = "rejected";
/// The status of a cash checkout past [`EXPIRES_SECS`].
pub const EXPIRED: &str = "expired";
/// The `payment_events` kind of a rejection (its `reason` the operator's text).
pub const REJECTED_EVENT: &str = "cash_rejected";
/// The longest rejection reason, in characters.
pub const REASON_MAX_CHARS: usize = 300;

/// Where the customer posts the cash: the operator's postal address, from the server's
/// configuration (the Worker's `CASH_MAIL_TO`, `azctl token --cash-mail-to`), never built in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailTo {
    pub name: String,
    pub lines: Vec<String>,
}

/// A server's cash settings: both or none (then `method: "cash"` is refused).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CashConfig {
    /// The activation codes' MAC key (`token-cash-key`, the Worker's `CASH_KEY`).
    pub key: String,
    pub mail_to: MailTo,
}

impl CashConfig {
    /// From the key and the address's JSON (`{"name", "lines": [..]}`): `None` without either,
    /// an error for an address that is not one.
    pub fn from_parts(
        key: Option<String>,
        mail_to_json: Option<&str>,
    ) -> Result<Option<CashConfig>, String> {
        let _ = (key, mail_to_json);
        Ok(None)
    }
}

/// What an activation code says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activation {
    pub checkout_id: String,
    pub amount_cents: u32,
    pub currency: String,
    /// The code's MAC ([`Activation::mac_ok`] checks it).
    pub mac: [u8; MAC_LEN],
}

impl Activation {
    /// Whether the code's MAC is the one `key` makes.
    pub fn mac_ok(&self, key: &[u8]) -> bool {
        let _ = key;
        false
    }
}

/// Why a typed code does not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeError {
    /// It does not start with `AZC1`.
    Prefix,
    /// A character outside base32, or bits that do not belong.
    Encoding,
    /// Too short or too long: a block left out or typed twice.
    Length,
}

impl std::fmt::Display for CodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            CodeError::Prefix => "an activation code starts with AZC1-",
            CodeError::Encoding => "a character that is not in an activation code",
            CodeError::Length => "the code is too short or too long: a block missing or doubled?",
        })
    }
}

/// The activation code of checkout `checkout_id` (`ck_<26 base32>`) for `amount_cents` in
/// `currency` (3 letters); `None` for an id or currency of another form.
pub fn activation_code(
    key: &[u8],
    checkout_id: &str,
    amount_cents: u32,
    currency: &str,
) -> Option<String> {
    let _ = (key, checkout_id, amount_cents, currency);
    None
}

/// A code as typed: any case, `-` or spaces anywhere, `0` / `1` / `8` for `O` / `I` / `B`.
pub fn parse_code(code: &str) -> Result<Activation, CodeError> {
    let _ = code;
    Err(CodeError::Encoding)
}

#[cfg(test)]
#[path = "tests/cash_tests.rs"]
mod tests;
