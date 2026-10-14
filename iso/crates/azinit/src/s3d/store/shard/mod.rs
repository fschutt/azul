//! The shard store: the shards the cluster map places on this server's disks. Each disk keeps its
//! shards as needles in append-only, preallocated volume files ([`volume`]).

pub mod index;
pub mod reader;
pub mod volume;
