//! How s3d uses the machine's memory. The node OS and s3d need little of it; the rest serves
//! reads. At start [`budget`] splits `MemTotal` into a reserve for the kernel and s3d's own work,
//! the page cache's headroom, the index caches of the data disks, and the object cache.
//!
//! The object cache ([`cache`]) keeps assembled object bytes: a hit skips the shard reads, their
//! checks and, on a degraded chunk, the parity decode. It only ever holds bytes that were read;
//! writes never go through it. [`pressure`] shrinks it when the machine runs short, so the cache
//! can never be why the node runs out of memory.

pub mod budget;
pub mod cache;
pub mod kernel;
pub mod pressure;
