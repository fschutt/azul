//! `group_rekey`: may the signer give the group this key? (planning/architecture.md sections 5.6 and 5.9)
//!
//! Whoever signs it knows the secret half for a moment, because his device makes the key and seals it to the
//! people of the group. So it is the same people as for taking somebody out of the group: an owner or an admin
//! of the account, a group admin for the groups of its scope, and an admin or an owner of the group or of one
//! above it. He does not have to be in the group himself.
//!
//! It does not ask whether a key is due. An administrator may give a group a new key whenever he wants, for
//! example because every device that had the old one is gone.

use azlin_regbase::SealPublic;
use azlin_seams::Epoch;

use super::*;
use crate::ops::NextGroupKey;
use crate::receivers::Claim;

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
    require(c, row(OpName::GroupRekey), QuorumFacts::default())
}

impl TeamState {
    /// Whether an entry `group_rekey` of this device for this group would be taken at `now`. The device asks before it
    /// makes a key.
    ///
    /// *Example.* Carol administers "sales, Berlin" and takes Bob out of it. The keys of "sales, Berlin" and of
    /// "sales" are due. Carol's laptop makes the first one. The second one is made by somebody who
    /// administers "sales".
    ///
    /// Implements planning/architecture.md section 5.6.
    ///
    /// Caller: the device that makes the keys which are due (KEYS-IN).
    pub fn may_rekey(&self, device: &DeviceId, group: &GroupId, now: Stamp) -> Claim {
        match self.tries_a_key(device, group, now) {
            Some(Ok(_)) => Claim::Yes,
            Some(Err(_)) | None => Claim::No,
        }
    }

    /// `None`: the device or its person does not count now, or every number is used.
    fn tries_a_key(
        &self,
        device: &DeviceId,
        group: &GroupId,
        now: Stamp,
    ) -> Option<Result<Vec<MemberId>, Refusal>> {
        let device = self.device(device)?;
        let member = self.member(&device.member)?;
        if !device.state.is_active_at(now) || member.state != MemberState::Active {
            return None;
        }
        // The rule asks who signs, for which group and with which number. The key itself is not made yet, so
        // the one of the device stands in its place.
        let columns = device.keys.columns();
        let key = NextGroupKey {
            epoch: match self.group_key(group) {
                Some(newest) => newest.epoch.next()?,
                None => Epoch::FIRST,
            },
            public: SealPublic::new(columns.suite(), columns.kem_pub().to_vec()).ok()?,
        };
        let op = Op::GroupRekey {
            group: *group,
            keys: key.clone(),
        };
        let persons = BTreeSet::new();
        let c = Ctx {
            state: self,
            now,
            account: self.account(),
            seq: self.tip().next_seq()?,
            op: &op,
            sealed: None,
            cosigners: &[],
            persons: &persons,
            who: Who::Member { device, member },
        };
        Some(group_rekey(&c, group, &key))
    }
}
