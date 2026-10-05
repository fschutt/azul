//! Object metadata: the SQLite state machine and openraft's log store (§4.4).

pub mod db;
pub mod logstore;
pub mod sm;

pub use logstore::LogStore;
pub use sm::StateMachine;
