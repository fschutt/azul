//! The text of the word, and who may sign it.
//!
//! ```text
//! azlin-key-revoke-v1
//! role=payments
//! key=<the name of the key: 96 hex digits>
//! from=<unix seconds: the first second from which it signs nothing that counts>
//! voucher=<the name of the map key that signs: 96 hex digits>
//! sig=<its signatures over everything above, base64>
//! ```
//!
//! Every line ends in a line feed, and each word has one text only: a text that does not come out again as it went in is refused.

use azlin_proto::placement::names::MapKeyId;
use azlin_proto::placement::sign::{MapKey, MapTrust, Order, RestoreSigRefusal};
use azlin_proto::units::{AnyClock, ByteSize, UnixSecs};
use azlin_proto::{b64, b64_decode, hex, hex_decode};
use azlin_regbase::SignerId;

/// The first line of the text, and the domain of its signature.
pub const FORMAT: &str = "azlin-key-revoke-v1";
/// The most bytes of a text. Two signatures of suite 3 have about 6,400 characters.
pub const MAX_TEXT: ByteSize = ByteSize::kib(16);

const KEYS: [&str; 5] = ["role", "key", "from", "voucher", "sig"];

/// What a key is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Role {
    /// Signs what somebody has paid for.
    Payments,
    /// The identity key of a metadata group, or one of the keys that it certifies, which sign the credentials of the devices.
    Group,
}

impl Role {
    pub const ALL: [Role; 2] = [Role::Payments, Role::Group];

    /// The word in the text.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Role::Payments => "payments",
            Role::Group => "group",
        }
    }

    /// The role of a word. None: any other text.
    #[must_use]
    pub fn parse(text: &str) -> Option<Role> {
        Role::ALL.into_iter().find(|role| role.as_str() == text)
    }
}

impl std::fmt::Display for Role {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Why a text is no such word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TextError {
    #[error("the text is longer than 16 KiB")]
    TooLong,
    /// Another first line: another kind of text, or a later form of this one.
    #[error("the first line is not {FORMAT}")]
    WrongFormat,
    /// A line that is missing, stands twice or in another place, or has another name.
    #[error("the lines are not role, key, from, voucher and sig, each once and in this order")]
    Lines,
    #[error("the role is not payments or group")]
    Role,
    #[error("key= is not the name of a key (96 hex digits in lower case)")]
    Key,
    #[error("from= is no time in unix seconds")]
    From,
    #[error("voucher= is not the name of a map key (96 hex digits in lower case)")]
    Voucher,
    #[error("sig= is not base64")]
    Signature,
}

/// Why no word was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NotIssued {
    /// A time before 1970.
    #[error("the time from which the key ends is no time in unix seconds")]
    From,
    #[error("the map key did not sign")]
    Sign,
}

/// "The `role` key with this name signs nothing that counts since `from`."
///
/// `from` may lie in the past, and usually does: it is the first second in which somebody else may have had the key. What the key signed
/// before still counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignerRevocation {
    pub role: Role,
    pub key: SignerId,
    pub from: UnixSecs<AnyClock>,
    /// The map key that signed.
    pub voucher: MapKeyId,
    /// Both signatures of suite 3 over the text up to `sig=`.
    sig: Vec<u8>,
}

impl SignerRevocation {
    /// The word, signed by `by`.
    ///
    /// # Errors
    /// Why there is none.
    pub fn issue(
        role: Role,
        key: SignerId,
        from: UnixSecs<AnyClock>,
        by: &MapKey,
    ) -> Result<SignerRevocation, NotIssued> {
        if from.get() < 0 {
            return Err(NotIssued::From);
        }
        let voucher = by.public().map_key_id();
        let text = signed_text(role, &key, from, &voucher);
        let sig = by.sign_order(Order::KeyRevoke, text.as_bytes());
        Ok(SignerRevocation {
            role,
            key,
            from,
            voucher,
            sig: sig.map_err(|_| NotIssued::Sign)?,
        })
    }

    /// Whether a map key signed it that the root key vouches for, that may sign orders, and that is good at `now`. Without this a word
    /// is a text that anybody can write.
    ///
    /// # Errors
    /// Why it does not count.
    pub fn check(&self, trust: &MapTrust, now: i64) -> Result<(), RestoreSigRefusal> {
        let text = signed_text(self.role, &self.key, self.from, &self.voucher);
        trust.check_order(
            Order::KeyRevoke,
            &self.voucher,
            text.as_bytes(),
            &self.sig,
            now,
        )
    }

    /// The whole text.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = signed_text(self.role, &self.key, self.from, &self.voucher);
        text.push_str("sig=");
        text.push_str(&b64(&self.sig));
        text.push('\n');
        text
    }

    /// Reads a text. Nobody has checked its signature yet: [`SignerRevocation::check`].
    ///
    /// # Errors
    /// Why it is no such word.
    pub fn parse(text: &str) -> Result<SignerRevocation, TextError> {
        if ByteSize::of_len(text.len()) > MAX_TEXT {
            return Err(TextError::TooLong);
        }
        let mut lines = text.split('\n');
        if lines.next() != Some(FORMAT) {
            return Err(TextError::WrongFormat);
        }
        let mut value = |name: &str| {
            let line = lines.next().and_then(|line| line.strip_prefix(name));
            line.and_then(|rest| rest.strip_prefix('='))
                .ok_or(TextError::Lines)
        };
        let [role, key, from, voucher, sig] = KEYS;
        let (role, key, from) = (value(role)?, value(key)?, value(from)?);
        let (voucher, sig) = (value(voucher)?, value(sig)?);
        let read = SignerRevocation {
            role: Role::parse(role).ok_or(TextError::Role)?,
            key: key_id(key).ok_or(TextError::Key)?,
            from: from
                .parse()
                .ok()
                .filter(|from| *from >= 0)
                .map(UnixSecs::new)
                .ok_or(TextError::From)?,
            voucher: MapKeyId::parse(voucher).map_err(|_| TextError::Voucher)?,
            sig: b64_decode(sig).ok_or(TextError::Signature)?,
        };
        // each word has one text: `from=+5`, capitals in the name of the key and a line behind the last one are none
        if read.to_text() == text {
            Ok(read)
        } else {
            Err(TextError::Lines)
        }
    }
}

/// The name of a key in its 96 digits. None: any other text.
fn key_id(text: &str) -> Option<SignerId> {
    let bytes = hex_decode(text)?;
    <[u8; SignerId::LEN]>::try_from(bytes.as_slice())
        .ok()
        .map(SignerId::from_bytes)
}

/// The text up to `sig=`.
fn signed_text(role: Role, key: &SignerId, from: UnixSecs<AnyClock>, voucher: &MapKeyId) -> String {
    format!(
        "{FORMAT}\nrole={role}\nkey={}\nfrom={}\nvoucher={voucher}\n",
        hex(key.as_bytes()),
        from.get(),
    )
}

#[cfg(test)]
#[path = "revocation_test.rs"]
mod tests;
