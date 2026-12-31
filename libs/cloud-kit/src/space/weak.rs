//! The drive of a space, for somebody who must not keep it open.
//!
//! Example: the person presses Lock. The window lets go of the drive, and with the last one who has it its keys leave the memory. A list of the
//! open drives may not be the one who still has it.

use std::sync::{Arc, Weak};

use azul_storage::encrypted::AutoEncrypted;

use super::{log::SpaceLog, SpaceDrive};

/// The drive of a space as long as somebody else has it.
pub struct WeakDrive {
    gate: Weak<AutoEncrypted>,
    log: Weak<SpaceLog>,
}

impl WeakDrive {
    /// The drive, when somebody still has it.
    #[must_use]
    pub fn upgrade(&self) -> Option<SpaceDrive> {
        Some(SpaceDrive {
            gate: self.gate.upgrade()?,
            log: self.log.upgrade()?,
        })
    }
}

impl SpaceDrive {
    #[must_use]
    pub fn weak(&self) -> WeakDrive {
        WeakDrive {
            gate: Arc::downgrade(&self.gate),
            log: Arc::downgrade(&self.log),
        }
    }
}
