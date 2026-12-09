//! The verbs of the cloud client: sync a folder, estimate it, read its status, and make a link.
//!
//! The command line `azdrive` and the Sync SDK call these functions for everything that needs an
//! account or a sync session. The verbs that need only a drive (put, get, list, remove, head) are
//! in `azul_storage::verbs`, and the errors and the control are the same.
//!
//! A verb here blocks and returns an owned report that serialises to JSON. It never prints,
//! never exits and keeps no state of its own: the session and the account it is given hold
//! everything.

use azul_storage::verbs::{OpsError, OpsErrorKind};

use crate::error::CloudError;
use crate::token::TokenError;

pub mod link;
pub mod sync;

pub use link::{link_create, link_list, link_revoke};
pub use sync::{
    sync_estimate, sync_pass, sync_resolve, sync_status, SyncPassReport, SyncStatusReport,
};

impl From<CloudError> for OpsError {
    fn from(error: CloudError) -> OpsError {
        // The message is the whole chain ("what was done: why it failed"); the kind is the root's.
        let message = error.to_string();
        match error.root() {
            CloudError::Drive(drive) => {
                let mut ops = OpsError::from(drive.clone());
                ops.message = message;
                ops
            }
            CloudError::Token(token) => {
                let (kind, status, code, retry_after) = match token {
                    TokenError::Connect(_) => (OpsErrorKind::TryLater, None, None, None),
                    TokenError::SignIn(_) => (OpsErrorKind::Denied, None, None, None),
                    TokenError::Refused { status, code, .. } => {
                        let kind = match status {
                            401 | 403 => OpsErrorKind::Denied,
                            404 => OpsErrorKind::NotFound,
                            409 | 412 => OpsErrorKind::Conflict,
                            402 | 507 => OpsErrorKind::StorageFull,
                            400 | 422 => OpsErrorKind::Usage,
                            _ => OpsErrorKind::Other,
                        };
                        (kind, Some(*status), Some(code.clone()), None)
                    }
                    TokenError::Busy { status, code, retry_after, .. } => {
                        (OpsErrorKind::TryLater, Some(*status), Some(code.clone()), *retry_after)
                    }
                    TokenError::Protocol(_) => (OpsErrorKind::Other, None, None, None),
                    TokenError::Config(_) => (OpsErrorKind::Usage, None, None, None),
                };
                OpsError { kind, message, status, code, retry_after }
            }
            CloudError::Keyring(_) => OpsError::new(OpsErrorKind::Denied, message),
            CloudError::Io(_) => OpsError::new(OpsErrorKind::Io, message),
            CloudError::Failed(_) | CloudError::Context { .. } => {
                OpsError::new(OpsErrorKind::Other, message)
            }
        }
    }
}
