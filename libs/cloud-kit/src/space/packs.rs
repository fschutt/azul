//! Which packs of the index belong to the state of an entry.
//!
//! An entry names only the packs that are new with it and those that it replaces. So this goes back along the log, to the entry on which this
//! device stands already or to the first one, and then forward again. Every entry names the one before it with its hash, and the last one was
//! checked by the client. So a server that gives out another entry on the way is noticed.

use std::collections::{BTreeMap, HashSet};

use azlin_seams::SpaceId;
use azlin_space_log::{named_body, Before, Body, EntryRef, NotTaken};
use azul_storage::{meta::keys, runtime::block_on, DriveError};

use super::{
    entries::Entries,
    fault::not_judged,
    note::{Hex, LivePack, State, Sum},
    objects::Objects,
};

/// Reads the state that `entry` makes. `noted` is the state on which this device stands.
///
/// # Errors
///
/// An entry on the way back, or the index of a pack, could not be read. Then nobody knows the state, and none is made up.
pub(super) fn state_of(
    entries: &Entries,
    objects: &Objects,
    space: SpaceId,
    entry: &EntryRef,
    noted: Option<&State>,
) -> Result<State, DriveError> {
    let on = noted.and_then(State::entry);
    let mut way = Vec::new();
    let mut at = Some(*entry);
    let mut packs = Vec::new();
    while let Some(here) = at {
        if on == Some(here) {
            packs = noted.map(|noted| noted.packs.clone()).unwrap_or_default();
            break;
        }
        let body = body_of(entries, space, &here)?;
        at = match body.before {
            Before::First => None,
            Before::After(before) => Some(before),
            Before::Merged(..) => {
                return Err(DriveError::Protocol(format!(
                    "entry {} brings two histories together, and a storage with servers has one",
                    here.number()
                )))
            }
        };
        way.push((here.number().get(), body));
    }
    let live = go_forward(packs, &way);
    let mut state = State {
        entry: Hex::of(&entry.to_head_value()),
        number: entry.number().get(),
        root: Hex(String::new()),
        made_at: 0,
        packs: Vec::with_capacity(live.len()),
    };
    match way.first() {
        Some((_, newest)) => {
            state.root = Hex::of(newest.root.as_bytes());
            state.made_at = newest.made_at.as_secs();
        }
        // The way is empty only when the entry is the noted one.
        None => {
            return noted.cloned().ok_or_else(|| DriveError::Protocol(String::from("an entry without a state")));
        }
    }
    for pack in live {
        state.packs.push(with_sizes(objects, pack)?);
    }
    Ok(state)
}

/// The packs after the entries of `way`, which has the newest one first. The order in which they were added stays.
fn go_forward(from: Vec<LivePack>, way: &[(u64, Body)]) -> Vec<LivePack> {
    let mut gone = HashSet::new();
    let mut added = BTreeMap::new();
    for (step, (number, body)) in way.iter().rev().enumerate() {
        for pack in &body.replaced {
            let name = Hex::of(&pack.name);
            added.retain(|_, live: &mut LivePack| live.name != name);
            gone.insert(name);
        }
        for (place, pack) in body.added.iter().enumerate() {
            let name = Hex::of(&pack.name);
            gone.remove(&name);
            added.insert(
                (step, place),
                LivePack {
                    name,
                    data: Sum::of(&pack.data),
                    index: Sum::of(&pack.index),
                    pack_size: 0,
                    idx_size: 0,
                    number: *number,
                },
            );
        }
    }
    let mut live = from;
    live.retain(|pack| !gone.contains(&pack.name));
    live.extend(added.into_values());
    live
}

/// The two lengths of a pack stand in the first piece of its index, and an index without its two lengths is none.
fn with_sizes(objects: &Objects, mut pack: LivePack) -> Result<LivePack, DriveError> {
    if pack.idx_size > 0 {
        return Ok(pack);
    }
    let object = keys::idx(&pack.name.0);
    let index = pack.index.sealed().ok_or_else(|| DriveError::Corrupt {
        key: object.clone(),
        reason: String::from("the sum of it is no sum"),
    })?;
    objects.prove(&object, &index)?;
    let (whole, beside) = objects.head(&object)?;
    pack.idx_size = whole;
    pack.pack_size = beside;
    Ok(pack)
}

fn body_of(entries: &Entries, space: SpaceId, entry: &EntryRef) -> Result<Body, DriveError> {
    let opened = block_on(entries.opened(entry))?;
    named_body(opened.as_ref().map(Vec::as_slice), space, entry).map_err(|why| match why {
        NotTaken::Refused(why) => DriveError::Protocol(format!("entry {}: {why}", entry.number())),
        NotTaken::NotKnown(why) => not_judged(entry.number(), why),
    })
}

#[cfg(test)]
#[path = "packs_test.rs"]
mod packs_test;
