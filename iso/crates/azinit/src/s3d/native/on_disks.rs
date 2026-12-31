//! A body that lies on the disks of the servers and has no name yet.
//!
//! ```text
//!  "open an upload" ──► the pieces go to the disks ──► "these bytes are the pack x"      the group does each of the two in one step
//!          └──────────────── the session ─────────────────┘
//! ```
//!
//! The metadata group knows the session. When an answer gets lost, somebody ends the session and then looks for the object. After the end nothing can
//! count any more, so what he finds is true for good.

use crate::s3d::placed::BodyWritten;

/// A body with its session. A server without shard disks of its own writes without one, so what it wrote is none of these, and it takes no files
/// over this door ([`super::store::Store::turn`]).
#[derive(Debug)]
pub struct OnDisks {
    body: BodyWritten,
    session: [u8; 16],
}

impl OnDisks {
    /// # Errors
    /// It has no session. The body comes back, because somebody has to give it up.
    pub fn of(body: BodyWritten) -> Result<OnDisks, Box<BodyWritten>> {
        match body.session {
            Some(session) => Ok(OnDisks { body, session }),
            None => Err(Box::new(body)),
        }
    }

    #[must_use]
    pub const fn body(&self) -> &BodyWritten {
        &self.body
    }

    #[must_use]
    pub const fn session(&self) -> [u8; 16] {
        self.session
    }
}

#[cfg(test)]
#[path = "on_disks_test.rs"]
mod tests;
