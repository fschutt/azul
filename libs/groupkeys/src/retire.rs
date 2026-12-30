//! Which stored wraps may go.
//!
//! The old one goes last. A new key is made and wrapped to everybody, the server takes both, and only then the
//! wraps of the old key may go. Whoever deletes first and is cut off in between locks people out.
//!
//! *Example.* The key of "sales" has the number 5 now. Anna and Ben have wraps of number 5, Clara's is missing
//! because she needs a new key herself. So the wraps of number 4 stay. Clara gets hers the day after, and then
//! they may go, unless a space still has an older key that is sealed to number 4.

use std::collections::{BTreeMap, BTreeSet};

use azlin_keys::{Epoch, GroupId, KeyId};

use crate::error::TreeError;
use crate::reconcile::{receivers, Inputs, Stands};
use crate::tree::KeyTree;
use crate::wrap::Slot;

/// Which keys of groups the keys of the spaces are still sealed to.
#[derive(Clone, Copy, Debug)]
pub enum InUse<'a> {
    /// All of them.
    Known(&'a BTreeSet<(GroupId, Epoch)>),
    /// It was not looked up, or not for every space. Then no wrap of an older key goes.
    NotKnown,
}

/// The places of the wraps that may go. The call changes nothing.
///
/// For a group whose key is good, and of whose key everybody has a wrap who gets one, these are:
///
/// * the wraps of its newest key that are for nobody in the group: the old key of a member who has a new one;
/// * the wraps of an older key, when neither the key of a space nor a wrap that stays is sealed to it.
///
/// All other groups stay as they are, also those that are not in the shape.
///
/// # Errors
///
/// `TooDeep` or `Cycle` for a shape that no call can have made.
pub fn may_go(
    tree: &KeyTree,
    inputs: &Inputs<'_>,
    in_use: InUse<'_>,
) -> Result<Vec<Slot>, TreeError> {
    // The highest groups first: a wrap of the key of "company" can be sealed to an older key of "sales".
    let mut order = Vec::with_capacity(inputs.shape.len());
    for group in inputs.shape.groups() {
        order.push((inputs.shape.depth_of(&group)?, group));
    }
    order.sort();
    let mut sealed_to: BTreeMap<KeyId, usize> = BTreeMap::new();
    for wrap in tree.wraps() {
        *sealed_to.entry(wrap.to).or_default() += 1;
    }

    let none = BTreeMap::new();
    let mut all = Vec::new();
    for (_, group) in order {
        let good = match inputs.groups.get(&group) {
            Some(Stands::Good) => tree.current(&group),
            Some(Stands::MakeNext | Stands::DueElsewhere | Stands::NobodyIn) | None => None,
        };
        let Some(newest) = good else { continue };
        let wanted: Result<BTreeSet<KeyId>, _> = receivers(tree, inputs, &group, &none)
            .into_iter()
            .map(|(_, found)| found.map(KeyId::of_kem))
            .collect();
        let Ok(wanted) = wanted else { continue };
        let have = |id: &KeyId| tree.wraps.contains_key(&(group, newest.epoch, *id));
        if !wanted.iter().all(have) {
            continue;
        }
        let mut go: Vec<Slot> = Vec::new();
        for key in tree.keys_of(group) {
            let wraps = tree.wraps_at(group, key.epoch).map(|wrap| wrap.slot());
            if key.epoch == newest.epoch {
                go.extend(wraps.filter(|(_, _, to)| !wanted.contains(to)));
                continue;
            }
            let free = match in_use {
                InUse::Known(used) => !used.contains(&(group, key.epoch)),
                InUse::NotKnown => false,
            };
            let left = sealed_to.get(&KeyId::of_kem(&key.public)).copied();
            if free && left.unwrap_or(0) == 0 {
                go.extend(wraps);
            }
        }
        for (_, _, to) in &go {
            if let Some(count) = sealed_to.get_mut(to) {
                *count = count.saturating_sub(1);
            }
        }
        all.extend(go);
    }
    Ok(all)
}

#[cfg(test)]
#[path = "retire_test.rs"]
mod retire_test;
