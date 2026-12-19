//! The SQL gate (DESIGN 4): what the relay of a site checks before a query reaches the site's database.
//!
//! - [`normalize`]: one statement in the MySQL dialect becomes a template and its values (a tokenizer, not a parser).
//! - [`allowlist`]: the approved statements of a site, keyed by template and by handle, and the check of one query with the token's
//!   claims; the manifest the packager writes and the text store that only the proxies read.
//!
//! Nothing here opens a connection or keeps state between calls: the caller owns the list and the cache.

pub mod allowlist;
pub mod normalize;

#[cfg(test)]
#[path = "bench_test.rs"]
mod bench;
