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

use data_encoding::BASE32_NOPAD;
use serde::{Deserialize, Serialize};

/// `POST /v1/checkout`'s `method`.
pub const METHOD: &str = "cash";
/// What every activation code starts with.
pub const CODE_PREFIX: &str = "AZC1-";
/// A cash checkout waits this long for the post (from its day).
pub const EXPIRES_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(60 * 86_400);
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
/// The currency of every price (`tiers`).
pub const CURRENCY: &str = "EUR";
/// The bytes behind a code: checkout id (16), amount (4), currency (3), MAC.
const CODE_BYTES: usize = 16 + 4 + 3 + MAC_LEN;
/// The base32 characters of [`CODE_BYTES`] without padding.
const CODE_CHARS: usize = 53;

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
    /// The activation codes' MAC key (`token-cash-key`, the Worker's `CASH_KEY`): a [`Secret`],
    /// never in a `Debug` (ARCH27 RF10).
    ///
    /// [`Secret`]: azlin_proto::Secret
    #[serde(serialize_with = "azlin_proto::secret::exposed")]
    pub key: azlin_proto::Secret<String>,
    pub mail_to: MailTo,
}

impl CashConfig {
    /// From the key and the address's JSON (`{"name", "lines": [..]}`): `None` without either,
    /// an error for an address that is not one.
    pub fn from_parts(
        key: Option<String>,
        mail_to_json: Option<&str>,
    ) -> Result<Option<CashConfig>, String> {
        let key = key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
        let json = mail_to_json.map(str::trim).filter(|j| !j.is_empty());
        let (Some(key), Some(json)) = (key, json) else {
            return Ok(None);
        };
        // serde's message without the values it quotes: the operator's address (ARCH27 RF10)
        let given: MailTo = serde_json::from_str(json).map_err(|e| {
            format!(
                "not a postal address: {}",
                azlin_proto::scrub::serde_message(&e.to_string())
            )
        })?;
        let name = given.name.trim().to_string();
        let lines: Vec<String> = given
            .lines
            .iter()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        if name.is_empty() || lines.is_empty() {
            return Err("a postal address needs a name and at least one line".into());
        }
        let mail_to = MailTo { name, lines };
        Ok(Some(CashConfig {
            key: key.into(),
            mail_to,
        }))
    }

    /// The activation code of checkout `checkout_id` for `amount_cents` in [`CURRENCY`].
    pub fn code_for(&self, checkout_id: &str, amount_cents: i64) -> Option<String> {
        let amount = u32::try_from(amount_cents).ok()?;
        activation_code(self.key.expose().as_bytes(), checkout_id, amount, CURRENCY)
    }
}

/// The 16 random bytes behind `ck_<26 base32>`.
pub(crate) fn id_bytes(checkout_id: &str) -> Option<[u8; 16]> {
    let text = checkout_id.strip_prefix("ck_")?.to_ascii_uppercase();
    let raw = BASE32_NOPAD.decode(text.as_bytes()).ok()?;
    raw.try_into().ok()
}

/// Three uppercase ASCII letters.
fn currency_bytes(currency: &str) -> Option<[u8; 3]> {
    let b: [u8; 3] = currency.as_bytes().try_into().ok()?;
    b.iter().all(u8::is_ascii_uppercase).then_some(b)
}

/// What the MAC covers: the id's bytes, the amount (big endian), the currency.
fn payload(id: &[u8; 16], amount_cents: u32, currency: &[u8; 3]) -> Vec<u8> {
    let mut v = id.to_vec();
    v.extend_from_slice(&amount_cents.to_be_bytes());
    v.extend_from_slice(currency);
    v
}

fn mac_of(key: &[u8], payload: &[u8]) -> [u8; MAC_LEN] {
    let full = azlin_proto::hmac_sha256(key, payload);
    let mut mac = [0u8; MAC_LEN];
    mac.copy_from_slice(&full[..MAC_LEN]);
    mac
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
        let id = id_bytes(&self.checkout_id);
        let currency = currency_bytes(&self.currency);
        let (Some(id), Some(currency)) = (id, currency) else {
            return false;
        };
        let want = mac_of(key, &payload(&id, self.amount_cents, &currency));
        azlin_proto::ct_eq(&want, &self.mac)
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
    let id = id_bytes(checkout_id)?;
    let currency = currency_bytes(currency)?;
    let mut bytes = payload(&id, amount_cents, &currency);
    let mac = mac_of(key, &bytes);
    bytes.extend_from_slice(&mac);
    let text = BASE32_NOPAD.encode(&bytes);
    // base32 is ASCII, so the lossy form is the text itself
    let blocks: Vec<String> = text
        .as_bytes()
        .chunks(4)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect();
    Some(format!("{CODE_PREFIX}{}", blocks.join("-")))
}

/// A code as typed: any case, `-` or spaces anywhere, `0` / `1` / `8` for `O` / `I` / `B`.
pub fn parse_code(code: &str) -> Result<Activation, CodeError> {
    let squeezed: String = code
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .collect::<String>()
        .to_ascii_uppercase();
    let rest = squeezed.strip_prefix("AZC1").ok_or(CodeError::Prefix)?;
    let fixed: String = rest
        .chars()
        .map(|c| match c {
            '0' => 'O',
            '1' => 'I',
            '8' => 'B',
            c => c,
        })
        .collect();
    if fixed.len() != CODE_CHARS {
        return Err(CodeError::Length);
    }
    let raw = BASE32_NOPAD
        .decode(fixed.as_bytes())
        .map_err(|_| CodeError::Encoding)?;
    if raw.len() != CODE_BYTES {
        return Err(CodeError::Length);
    }
    let mut id = [0u8; 16];
    id.copy_from_slice(&raw[..16]);
    let mut amount = [0u8; 4];
    amount.copy_from_slice(&raw[16..20]);
    let currency = std::str::from_utf8(&raw[20..23])
        .ok()
        .filter(|c| currency_bytes(c).is_some())
        .ok_or(CodeError::Encoding)?
        .to_string();
    let mut mac = [0u8; MAC_LEN];
    mac.copy_from_slice(&raw[23..]);
    Ok(Activation {
        checkout_id: format!("ck_{}", azlin_proto::b32(&id)),
        amount_cents: u32::from_be_bytes(amount),
        currency,
        mac,
    })
}

#[cfg(test)]
#[path = "tests/cash_tests.rs"]
mod tests;
