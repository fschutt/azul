//! Input limits of the key tree. Above a cap a call returns `TooMany` with the number that was
//! too big, and changes nothing. The defaults are generous. A caller that needs more passes its
//! own limits (a setting), and the error says which field to raise.

use crate::error::TreeError;

/// The deepest chain of groups: a top-level group has depth 0 and a group at depth 16 is the
/// deepest. The same number as the team log's `MAX_GROUP_DEPTH`.
pub const MAX_DEPTH: usize = 16;

/// The caps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeLimits {
    /// The most groups in one shape.
    pub max_groups: usize,
    /// The most direct members of one group.
    pub max_members_per_group: usize,
    /// The deepest group. Never above [`MAX_DEPTH`].
    pub max_depth: usize,
    /// The most keys that the log names, old ones too.
    pub max_keys: usize,
    /// The most wraps one tree holds.
    pub max_wraps: usize,
    /// The most wraps one `reconcile` makes. A removal in a big company is one wrap per member
    /// of each group on the path, and each wrap costs a hybrid key exchange.
    pub max_plan_wraps: usize,
}

impl Default for TreeLimits {
    fn default() -> Self {
        TreeLimits {
            max_groups: 20_000,
            max_members_per_group: 100_000,
            max_depth: MAX_DEPTH,
            max_keys: 200_000,
            max_wraps: 1_000_000,
            max_plan_wraps: 200_000,
        }
    }
}

/// `Ok` when `len <= max`, else `TooMany` naming `what`.
///
/// # Errors
///
/// `TooMany` when the input is over its cap.
pub fn cap(what: &'static str, len: usize, max: usize) -> Result<(), TreeError> {
    if len > max {
        Err(TreeError::TooMany { what, len, max })
    } else {
        Ok(())
    }
}
