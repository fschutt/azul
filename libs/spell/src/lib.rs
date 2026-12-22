//! Spell checking for the Azlin apps, on the device, without azul types.
//!
//! * [`aff`]: reads a Hunspell `.aff` file (affixes, compounds, tables of suggestions).
//! * [`build`]: reads the `.dic` file and compiles both into one compact file, once.
//! * [`dict`]: a loaded [`Dictionary`]: is this word right? Affixes, compounds, capital letters, sharp s.
//! * [`suggest`]: at most a few corrections, best first, within a limit of time.
//! * [`words`]: the words of a text, and what is no word (numbers, addresses, code).
//! * [`personal`]: the words a person added: a text file two apps can change at once.
//! * [`session`]: what an editor uses: a paragraph in, the marks out, and only what changed is checked again.
//! * [`catalog`]: which dictionaries there are, at their publishers, with sizes, digests and licences.
//! * [`store`]: the dictionaries on this computer: downloaded, checked by their pins, compiled, removed.
//! * [`sample`]: two tiny word lists for pictures and scenario files.
//! * [`background`]: loads a dictionary beside the window.
//! * [`limits`]: every cap.
//!
//! The crate ships no dictionary: it knows where the published ones are. It speaks no words to a
//! person: an error has a `key()`, the app has the sentence in English and German. It holds no global state.
//!
//! Scripts: Latin only. A word with a letter of another script is left alone.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unreachable, clippy::todo, clippy::unimplemented))]

pub mod aff;
pub mod background;
pub mod build;
pub mod catalog;
pub mod dict;
pub mod error;
pub mod limits;
pub mod personal;
pub mod sample;
pub mod session;
pub mod store;
pub mod suggest;
pub mod words;

mod affix;
mod case;
mod compound;
mod file;
mod hash;
#[cfg(test)]
mod testkit;

pub use build::{compile, Report};
pub use dict::{Dictionary, Verdict};
pub use error::SpellError;
pub use personal::{PersonalFile, PersonalWords};
pub use session::{Mark, MarkId, Paragraph, Session};
pub use suggest::SuggestLimits;
