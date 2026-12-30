//! `group_rekey`: may the signer give the group this key? (planning/architecture.md sections 5.6 and 5.9)
//!
//! Whoever signs it knows the secret half for a moment, because his device makes the key and seals it to the
//! people of the group. So it is the same people as for taking somebody out of the group: an owner or an admin
//! of the account, a group admin for the groups of its scope, and an admin or an owner of the group or of one
//! above it. He does not have to be in the group himself.
//!
//! It does not ask whether a key is due. An administrator may give a group a new key whenever he wants, for
//! example because every device that had the old one is gone.

use super::*;
use crate::ops::NextGroupKey;

/// `group_rekey` | admin; group_admin for a group of its scope; an admin or an owner of the group or of one
/// above it | the group exists, archived or not; the number is the next one; it is another key than the one
/// that the group has | none.
pub(super) fn group_rekey(
    c: &Ctx<'_>,
    group: &GroupId,
    key: &NextGroupKey,
) -> Result<Vec<MemberId>, Refusal> {
    let g = gate(c, row(OpName::GroupRekey), None)?;
    c.group_known(group)?;
    if !reach_group(c, &g, group) {
        return Err(c.out_of_scope());
    }
    c.state
        .check_next_group_key(group, key)
        .map_err(|why| args(why.words()))?;
    require(c, row(OpName::GroupRekey), QuorumFacts::default(), false)
}
