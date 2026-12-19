//! The SQL gate (DESIGN 4): what the relay of a site checks before a query reaches the site's database.
//!
//! - [`normalize`]: one statement in the MySQL dialect becomes a template and its values (a tokenizer, not a parser).
//! - [`allowlist`]: the approved statements of a site, keyed by template and by handle, and the check of one query with the token's
//!   claims; the manifest the packager writes and the text store that only the proxies read.
//! - [`resultcache`]: the client's cache of keyed reads, emptied by its own writes of the same tables, with a TTL and caps.
//! - [`burst`]: the bounded queue of a site's relay: a burst waits up to a deadline, then gets 503 with Retry-After.
//!
//! Nothing here opens a connection or keeps state between calls: the caller owns the list and the cache.

pub mod allowlist;
pub mod burst;
pub mod normalize;
pub mod resultcache;

#[cfg(test)]
#[path = "bench_test.rs"]
mod bench;
