//! What a new device shows, and what the device that lets it in reads (planning/architecture.md section 7.5, "the usual way").
//!
//! *Example:* Anna has a new laptop. It makes its keys and shows its code in a few squares. Her phone reads them, both screens
//! show the same six words, and Anna says yes on the phone. The phone signs the entry of the team log that lets the laptop in.
//!
//! | what | module |
//! |---|---|
//! | the code: the number of the device and its public keys, as bytes, as text and as squares | [`join_code`] |
//! | the squares: long bytes cut into parts that a camera reads in any order | [`squares`] |
//! | the six words over the whole code | [`phrase`] |
//!
//! Who may let a device in, how long it waits and who can stop it, is no question of this crate. That stands in the team log,
//! and `libs/teamlog` decides it. This crate reads no clock, no disk and no network, and draws no keys.
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use azlin_enroll::{join_code::JoinCode, phrase_of};
//! use azlin_regbase::{bundle_lens, StrongColumns, SuiteId};
//! use azlin_seams::DeviceId;
//!
//! # let suite = SuiteId(3);
//! # let (seal, sign) = bundle_lens(suite).ok_or("a suite of today")?;
//! let laptop = JoinCode {
//!     device: DeviceId::from_bytes([7; 16]),
//!     keys: StrongColumns::new(suite, vec![1; seal], vec![2; sign])?,
//!     chip: None,
//! };
//! let lines = laptop.squares()?.join("\n");
//!
//! let seen_by_the_phone = JoinCode::from_text(&lines)?;
//! assert_eq!(seen_by_the_phone, laptop);
//! assert_eq!(phrase_of(&seen_by_the_phone).to_string(), phrase_of(&laptop).to_string());
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented,
        clippy::indexing_slicing
    )
)]
#![warn(missing_docs)]

pub mod join_code;
pub mod phrase;
pub mod squares;

pub use join_code::OWN_DEVICE_LIFE;
pub use phrase::{phrase_of, phrase_of_answer, Phrase};
