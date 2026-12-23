//! The on-device AI layer of the Azlin apps, without azul types.
//!
//! * [`catalog`]: which models exist, pinned to a commit, with sizes and a SHA-384 pin per file.
//! * [`digest`]: the one place that names a hash algorithm (a number from the registry of the crypto audit).
//! * [`store`]: where the files are, the download (only on the user's request), the check, the delete.
//! * [`fetch`]: how bytes arrive (a seam); [`transport_fetch`] is the real one, windows of `Range` requests through azlin-storage's transport.
//! * [`limits`]: what is capped, and the note that says so.
//! * [`page`]: the model of the "On-device AI" settings page (rows, buttons, sizes, the two settings).
//! * [`remote`], [`remote_settings`]: providers the person brings a key for (OpenAI-compatible, Anthropic, Gemini) behind the same traits, and the settings that pick one per use.
//! * [`sample`]: fake model files (holes of the right size) for pictures and scenario runs, what an app's `--sample` puts in its models folder.
//! * [`kev`]: the layout of a yes/no question for the Kev classifier and how its answer is read.
//! * [`ask`]: the traits a runtime implements ([`ask::Classifier`], [`ask::Generator`]) and [`ask::Resident`], a model that is
//!   unloaded after a while.
//! * [`keep`]: the one place of an app for such a model, between a thread that works and a timer that looks at the clock.
//! * [`sorter`]: the mail sorter's rules, the deterministic stage, the cascade and the cache of verdicts.
//! * [`summary`]: a meeting transcript in, notes and a summary out.
//! * `loader` (feature `loader`): opens the runtime, a cdylib, at run time and wraps it as a classifier and a generator.
//! * `local` (feature `loader`): finds the runtime, picks the model the device has, and gives the apps a classifier and a writer that load at the first question.
//! * [`measured`]: the load time, the memory and the speed of a model on this device, one line in the log per piece of work.
//! * [`tokenizer`]: the byte-level BPE tokenizer of the Qwen3 models, read from a `tokenizer.json` (with [`unicode`]: letters and NFC).
//! * [`words`]: every key the crate speaks, so an app can check that its English and German files have them all.
//!
//! The crate holds no global state: a [`store::ModelStore`] is a folder, a [`sorter::VerdictCache`] is a value the caller owns.
//! It speaks no words: what it says to a person is a key (`key()`), the app puts the words in English and German.

pub mod ask;
pub mod catalog;
pub mod digest;
pub mod fetch;
pub mod keep;
pub mod kev;
pub mod limits;
#[cfg(feature = "loader")]
pub mod loader;
#[cfg(feature = "loader")]
pub mod local;
pub mod measured;
pub mod page;
pub mod remote;
pub mod remote_settings;
pub mod sample;
pub mod sorter;
pub mod store;
pub mod summary;
pub mod tokenizer;
pub mod transport_fetch;
pub mod unicode;
pub mod words;

#[rustfmt::skip]
mod unicode_data;

#[cfg(test)]
#[path = "testdir.rs"]
mod testdir;
