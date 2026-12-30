//! Object metadata, replicated with Raft. `db` is the SQLite database that holds it, `sm` is
//! openraft's state machine on top of it, and `logstore` is openraft's log store.

pub mod db;
pub mod logstore;
pub mod registry;
pub mod sm;

pub use logstore::LogStore;
pub use sm::StateMachine;
