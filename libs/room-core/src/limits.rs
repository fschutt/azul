//! The sizes the client and the meeting service agree on. The service takes the same numbers as
//! the defaults of its settings (`cf-workers/meet/src/handler.js`, `DEFAULTS`), and a room's view
//! tells a device the service's numbers when they differ (`limits` in the answer). A device never
//! builds a request the service would refuse, and its notice names the number.
//!
//! The arithmetic, for suite 3 (CRYPTO.md section 12):
//!
//! - A sealed copy of a room key is an envelope of 1,817 bytes: 2,424 characters of base64. It
//!   holds the key and an invite secret of 52 characters (one of 26 makes it 26 bytes shorter).
//!   The limit of a sealed field is 4,096 characters, which holds it with room.
//! - A member record carries a KEM bundle (1,665 bytes, 2,220 characters), a signature key bundle
//!   (2,624 bytes, 3,500 characters) and a composite signature (about 4,750 bytes of set, 6,400
//!   characters). With the other fields it is about 16.5 KB at the most (the sealed name counted
//!   at its limit), so the body of a request may be 32 KiB.
//! - A key upload holds one sealed copy for each member: about 2,600 bytes for each, so 100
//!   members are about 260 KB. The body of a key upload may be 1 MiB, which holds about 400.
//! - A message is at most 8,192 characters of sealed body and a signature of 6,400, about 15.1
//!   KB, so the body of a message request may be 32 KiB.

/// The characters of a sealed field (a sealed name, a sealed copy of a room key).
pub const SEALED_CHARS: usize = 4096;
/// How far ahead of this device's clock a record may be dated (ms): five minutes, as far as two honest clocks are apart. The writer
/// chooses the date. One that says the year 2100 would stay the newest message for ever, and all that others write later would stand
/// above it and count as read.
pub const AHEAD_MS: u64 = 5 * 60 * 1000;
/// The members a room has at the most.
pub const MEMBERS: usize = 100;
/// The bytes of a request body: a member record, an admission, an announcement.
pub const BODY_BYTES: usize = 32 * 1024;
/// The bytes of the body of a room key upload.
pub const KEY_BODY_BYTES: usize = 1024 * 1024;
/// The bytes of the body of a message request.
pub const MESSAGE_BODY_BYTES: usize = 32 * 1024;
/// The characters of a sealed message body.
pub const MESSAGE_CHARS: usize = 8192;

/// The bytes a key upload for `members` members takes: one sealed copy of `copy_chars` characters
/// and the recipient's id for each, the member list, and `fixed` for the rest (the key's id, the
/// epoch, the composite signature).
#[must_use]
pub fn key_body_bytes(members: usize, copy_chars: usize) -> usize {
    const RECIPIENT_OVERHEAD: usize = 64 + 40;
    const MEMBER_LISTED: usize = 64 + 3;
    const FIXED: usize = 7 * 1024;
    FIXED.saturating_add(members.saturating_mul(copy_chars + RECIPIENT_OVERHEAD + MEMBER_LISTED))
}

/// The most members a key upload of the body limit `body_bytes` holds, with sealed copies of
/// `copy_chars` characters.
#[must_use]
pub fn members_in(body_bytes: usize, copy_chars: usize) -> usize {
    body_bytes.saturating_sub(key_body_bytes(0, copy_chars)) / (copy_chars + 64 + 40 + 64 + 3)
}

/// The limits one service has: the defaults, or what its room view says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ServiceLimits {
    /// The most members a room has.
    pub members: usize,
    /// The bytes of the body of a room key upload.
    pub key_body_bytes: usize,
    /// The bytes of the body of a member record, an admission or an announcement.
    pub body_bytes: usize,
    /// The bytes of the body of a message request.
    pub message_body_bytes: usize,
}

impl Default for ServiceLimits {
    fn default() -> Self {
        ServiceLimits {
            members: MEMBERS,
            key_body_bytes: KEY_BODY_BYTES,
            body_bytes: BODY_BYTES,
            message_body_bytes: MESSAGE_BODY_BYTES,
        }
    }
}

impl ServiceLimits {
    /// The limits a room view lists (`{"members": 100, "key_body_bytes": ..., ...}`); a number the
    /// view leaves out stays this one's. A number of 0 or past a million times the default is no
    /// limit and is not taken.
    #[must_use]
    pub fn with_view(self, view: &serde_json::Value) -> ServiceLimits {
        let take = |name: &str, now: usize| -> usize {
            view.get(name)
                .and_then(serde_json::Value::as_u64)
                .and_then(|n| usize::try_from(n).ok())
                .filter(|n| *n > 0 && *n <= now.saturating_mul(1_000_000))
                .unwrap_or(now)
        };
        ServiceLimits {
            members: take("members", self.members),
            key_body_bytes: take("key_body_bytes", self.key_body_bytes),
            body_bytes: take("body_bytes", self.body_bytes),
            message_body_bytes: take("message_body_bytes", self.message_body_bytes),
        }
    }
}

/// How long so many bytes may travel on a slow line, 32 KB a second (seconds): what a record gets on top of its usual time.
#[must_use]
pub fn travel_secs(bytes: usize) -> u64 {
    bytes as u64 / 32_000
}

#[cfg(test)]
#[path = "limits_test.rs"]
mod limits_test;
