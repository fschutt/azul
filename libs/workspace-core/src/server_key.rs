//! What the workspace knows of the key with which the mail server signs in at the storage.
//!
//! The key itself goes to the server with an order ([`crate::server_orders::drive`]), and nothing on this computer keeps it. At the storage the server is a
//! program of the team. It puts sealed mail into its file request, and reads and deletes nothing.

use serde::{Deserialize, Serialize};

use crate::server_orders::drive::Key;

/// Which key the server has. Nothing of it opens anything.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyNote {
    /// The last four digits of the number under which the team has the server, to tell one sign-in from another.
    pub tail: String,
    /// The id of the server it is on.
    pub server: String,
    /// Unix seconds: when it was put on the server.
    pub since: u64,
}

impl KeyNote {
    #[must_use]
    pub fn of(key: &Key, server: &str, now: u64) -> KeyNote {
        // 32 digits, by the type
        let tail = key.member.as_str().chars().skip(28).collect();
        KeyNote { tail, server: server.to_string(), since: now }
    }
}

#[cfg(test)]
#[path = "server_key_test.rs"]
mod server_key_test;
