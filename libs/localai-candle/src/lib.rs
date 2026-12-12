//! The runtime of the on-device AI layer: Qwen3 and Kev on candle, in pure Rust.
//!
//! * [`model`]: the Qwen3 forward pass over the quantized weights of a GGUF file. The token embedding stays quantized (a row is
//!   read and dequantized per token), the K and V caches are preallocated, prefill runs in chunks.
//! * [`kev_model`]: Kev, the decision model of the mail sorter: the same backbone over a block-causal mask, a pointer head, and
//!   [`kev_model::CandleKev`], an `azul_localai::ask::Classifier`.
//! * [`ffi`]: the C surface of the cdylib (create, generate or ask with a cancel flag and a text callback, free), which the apps
//!   load after the person turned the on-device AI on.
//! * [`generator`]: [`generator::CandleGenerator`], an `azul_localai::ask::Generator` (ChatML without thinking, greedy, cancel
//!   between tokens, text streamed to the caller).
//!
//! The crate has no global state: a model is a value, a cache is a value, and the caller says when to drop them. It is its own
//! workspace (see `Cargo.toml`) so that candle stays out of the lockfile of the repository's workspace.

pub mod ffi;
pub mod generator;
pub mod kev_model;
pub mod model;
pub mod pack;

#[cfg(test)]
#[path = "testmodel.rs"]
mod testmodel;
