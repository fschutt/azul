//! Closing a drive: its owner wants everything erased.
//!
//! The owner signs with one of the drive's recovery keys, because a drive token alone sits on every device
//! and a stolen laptop must not erase a drive. Then the drive cools off for [`CLOSE_COOL_OFF_SECS`]: it can be
//! read and not written, and every device sees it and can call it off. After that nothing brings it back: no
//! credential works, the servers erase the files with all their versions, and the drive's rows go. What was paid
//! stays in the books, as the law asks; it names no drive.
//!
//! Not paying closes nothing: an unpaid drive waits in offline storage until its owner comes back
//! ([`crate::ArchiveWire`]).

use serde::{Deserialize, Serialize};

use crate::time::Rfc3339;

/// How long a closing can be called off: 14 days.
pub const CLOSE_COOL_OFF_SECS: i64 = 14 * 86_400;

/// How long after the cooling-off the servers have erased the files: 3 days.
pub const CLOSE_ERASE_SECS: i64 = 3 * 86_400;

/// What a recovery key signs to close `drive_id`: `close:<drive>:<nonce>`. The nonce is new for each request
/// and counts once.
#[must_use]
pub fn close_message(drive_id: &str, nonce: &str) -> String {
    format!("close:{drive_id}:{nonce}")
}

/// What a recovery key signs to call it off without a device of the drive: `close-cancel:<drive>:<nonce>`.
#[must_use]
pub fn close_cancel_message(drive_id: &str, nonce: &str) -> String {
    format!("close-cancel:{drive_id}:{nonce}")
}

/// How far a closing is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClosingState {
    /// It can be called off until [`ClosingWire::erase_at`].
    CoolingOff,
    /// It was called off; the drive is as it was.
    Cancelled,
    /// The servers erase the files.
    Erasing,
    /// Everything is erased but a copy in offline storage, which somebody has to take in hand.
    OfflineCopyLeft,
    /// Everything is erased.
    Erased,
    /// A state this build does not know.
    #[serde(other)]
    Unknown,
}

impl ClosingState {
    /// The state as the wire and the database write it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            ClosingState::CoolingOff => "cooling_off",
            ClosingState::Cancelled => "cancelled",
            ClosingState::Erasing => "erasing",
            ClosingState::OfflineCopyLeft => "offline_copy_left",
            ClosingState::Erased => "erased",
            ClosingState::Unknown => "unknown",
        }
    }

    /// The state that `text` names.
    #[must_use]
    pub fn from_wire(text: &str) -> ClosingState {
        [
            ClosingState::CoolingOff,
            ClosingState::Cancelled,
            ClosingState::Erasing,
            ClosingState::OfflineCopyLeft,
            ClosingState::Erased,
        ]
        .into_iter()
        .find(|state| state.as_str() == text)
        .unwrap_or(ClosingState::Unknown)
    }
}

/// The answer to `POST /v1/drives/{id}/close`, to `POST .../close/cancel`, and to `GET /v1/closings/{receipt}`, which asks
/// for nothing but the receipt: after the end there is no drive any more that could ask.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosingWire {
    /// A random name of the closing. Whoever keeps it can look how far it is; it opens nothing.
    pub receipt: String,
    pub state: ClosingState,
    /// When the cooling-off ends.
    pub erase_at: Rfc3339,
    /// The day everything was erased.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub erased_at: Option<Rfc3339>,
}
