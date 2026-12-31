//! One round over a space or over the groups of a team: what is due is made and sent, and whoever misses a key gets it.
//!
//! The first step goes by the signed lists alone. *Example.* Bob is out of "Plans" since this morning, and the server that Anna's
//! laptop asks is hacked and helps him. Whatever it says about people who miss a key, the laptop knows from the lists that key 8
//! is due, and makes it. A step that fails keeps the round from no other step, and the caller hears of it at the end.

use azlin_seams::{Entropy, Epoch, GroupId};
use azlin_spaces::{Due, DueReason, SpaceRefusal};
use azlin_wire::{
    refuse::Refusal,
    verbs::{KeyOf, MissingWrap, NewWraps},
};

use super::{
    servers::Servers, tell_damaged, Files, JustRead, NextGroupKeys, NextSpaceKey, NoNewKey,
    ReadSoFar, TeamJustRead, Why,
};
use crate::{
    signed_in::{BadList, OpensWith, SpaceKeys, WhyNot},
    Client, NotDone,
};

/// What a round came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Round {
    /// No new key was needed from this device.
    Done,
    /// A new key was sent. Whether it counts says the list, so the lists are read again, and then comes the next round.
    ReadAgain,
}

/// Why a step of a round failed, the first one that did. The next round begins again with what the lists say then.
#[derive(Clone, Debug, thiserror::Error)]
pub enum NotKept {
    #[error(transparent)]
    Key(#[from] NoNewKey),
    /// The question has no answer. A refusal is often another device that was faster.
    #[error("{0}")]
    Asked(NotDone),
}

impl From<NotDone> for NotKept {
    fn from(why: NotDone) -> NotKept {
        NotKept::Asked(why)
    }
}

/// Makes the keys that groups of the team need from this device, and seals the good ones to whoever misses them.
///
/// A program calls it when the team log has new entries, and once a day. When [`TeamJustRead::next_groups`] names a group
/// and it was not this device that took somebody out, the program first waits for [`wait_first`](super::wait_first) and
/// reads the log again.
///
/// # Errors
///
/// See [`NotKept`]. The other steps of the round were done all the same.
pub async fn keep_groups(
    client: &Client,
    lists: &TeamJustRead<'_>,
    person: &OpensWith,
    ent: &mut (dyn Entropy + Send),
) -> Result<Round, NotKept> {
    round_of_groups(client, lists, person, ent).await
}

pub(super) async fn round_of_groups(
    servers: &impl Servers,
    lists: &TeamJustRead<'_>,
    person: &OpensWith,
    ent: &mut (dyn Entropy + Send),
) -> Result<Round, NotKept> {
    let made = due_groups(servers, lists, &mut *ent).await;
    if let Ok(Round::ReadAgain) = made {
        return made;
    }
    let mut all = made;
    // The envelopes that gave this person no key of a group. After that the servers name her as one who misses it.
    let told = tell_damaged(servers, person.damaged()).await;
    all = all.and_then(|round| told.map(|()| round).map_err(NotKept::from));
    for (group, epoch) in lists.groups_with_a_key(person)? {
        let given = group_for_others(servers, lists, person, (group, epoch), &mut *ent).await;
        all = all.and_then(|round| given.map(|()| round));
    }
    all
}

async fn due_groups(
    servers: &impl Servers,
    lists: &TeamJustRead<'_>,
    ent: &mut (dyn Entropy + Send),
) -> Result<Round, NotKept> {
    let due = lists.next_groups()?;
    if due.is_empty() {
        return Ok(Round::Done);
    }
    let groups: Vec<_> = due.iter().map(|due| due.group).collect();
    let next = NextGroupKeys::make(lists, &groups, ent)?;
    servers.change_team(&next).await?;
    // The keys count by now. Whoever does not get his envelope here is named in the next round.
    let _in_the_next_round = add_all(servers, next.later()).await;
    Ok(Round::ReadAgain)
}

async fn group_for_others(
    servers: &impl Servers,
    lists: &TeamJustRead<'_>,
    person: &OpensWith,
    (group, epoch): (GroupId, Epoch),
    ent: &mut (dyn Entropy + Send),
) -> Result<(), NotKept> {
    let missing = who_misses(servers, KeyOf::Group { group }, epoch).await?;
    let parts = lists.group_keys_for_others(person, &group, &missing, ent)?;
    Ok(add_all(servers, &parts).await?)
}

/// The same for one space. `due` is what [`due_in_space`](super::due_in_space) gave, and `read` says how far this device has read the
/// files and the conversations of the space. When nothing is due, nobody looks at `read`.
///
/// A program calls it for each space of the person: when the member list or the team log has new entries, once a day, and
/// before it writes into the space. The daily round is for spaces that nobody opens. Example: Carol lost every device and has a
/// new key since. She gets the key of the archive of 2019 from the first colleague whose computer goes round.
///
/// In a space with guests the program first asks which keys are theirs ([`read_guest_keys`](crate::signed_in::read_guest_keys)),
/// and makes `lists` from the list that knows it then. A guest who was not shown gets the key in a later round.
///
/// Nobody waits for the new key. Example: Bob is out, and only Anna manages "Plans". Ben may not make the key, so he writes on
/// with the newest one that the list names until Anna's laptop is awake. The servers have refused Bob since the first moment.
///
/// # Errors
///
/// See [`NotKept`]. The other steps of the round were done all the same. [`NoNewKey::NotMine`]: nobody has given the newest
/// key to this person yet.
pub async fn keep_space(
    client: &Client,
    lists: &JustRead<'_>,
    keys: &SpaceKeys,
    due: &[Due],
    read: &ReadSoFar<'_>,
    ent: &mut (dyn Entropy + Send),
) -> Result<Round, NotKept> {
    round_of_space(client, lists, keys, due, read, ent).await
}

pub(super) async fn round_of_space(
    servers: &impl Servers,
    lists: &JustRead<'_>,
    keys: &SpaceKeys,
    due: &[Due],
    read: &ReadSoFar<'_>,
    ent: &mut (dyn Entropy + Send),
) -> Result<Round, NotKept> {
    let made = match due.first() {
        Some(due) => next_key(servers, lists, keys, due.reason, read, &mut *ent).await,
        None => Ok(Round::Done),
    };
    if let Ok(Round::ReadAgain) = made {
        return made;
    }
    let told = tell_damaged(servers, keys.damaged()).await;
    let given = space_for_others(servers, lists, keys, &mut *ent).await;
    let linked = older_keys(servers, lists, keys, ent).await;
    let round = made?;
    given?;
    linked?;
    told?;
    Ok(round)
}

async fn next_key(
    servers: &impl Servers,
    lists: &JustRead<'_>,
    keys: &SpaceKeys,
    why: DueReason,
    read: &ReadSoFar<'_>,
    ent: &mut (dyn Entropy + Send),
) -> Result<Round, NotKept> {
    let ends = servers.ends(lists.account(), keys.space()).await?;
    let files = Files {
        read: *read,
        ends: &ends,
    };
    let next = match NextSpaceKey::make(lists, keys, Why::Due(why), &files, ent) {
        Ok(next) => next,
        Err(why) if somebody_else_makes_it(&why) => return Ok(Round::Done),
        Err(why) => return Err(why.into()),
    };
    servers.change_space(&next).await?;
    // The key counts by now. Whoever does not get his envelope here is named in the next round.
    let _in_the_next_round = add_all(servers, next.later()).await;
    Ok(Round::ReadAgain)
}

/// Whether the entry of the key is refused because this person does not manage the space. Then a device of somebody who does
/// makes it. Every other refusal is a fault that has to be heard: the key is due, and this device was the one to make it.
pub(super) fn somebody_else_makes_it(why: &NoNewKey) -> bool {
    matches!(
        why,
        NoNewKey::Refused(BadList::Entry {
            why: WhyNot::Space(SpaceRefusal::NotAManager { .. }),
            ..
        })
    )
}

async fn space_for_others(
    servers: &impl Servers,
    lists: &JustRead<'_>,
    keys: &SpaceKeys,
    ent: &mut (dyn Entropy + Send),
) -> Result<(), NotKept> {
    let epoch = lists.newest(keys).map_err(NoNewKey::from)?.epoch;
    let space = keys.space();
    let missing = who_misses(servers, KeyOf::Space { space }, epoch).await?;
    let parts = lists.space_keys_for_others(keys, &missing, ent)?;
    Ok(add_all(servers, &parts).await?)
}

async fn older_keys(
    servers: &impl Servers,
    lists: &JustRead<'_>,
    keys: &SpaceKeys,
    ent: &mut (dyn Entropy + Send),
) -> Result<(), NotKept> {
    let parts = lists.older_keys_again(keys, ent)?;
    Ok(add_all(servers, &parts).await?)
}

/// Who misses this key, by the word of a server. Nobody, when it knows a newer key: then the next round asks for that one.
async fn who_misses(
    servers: &impl Servers,
    of: KeyOf,
    key: Epoch,
) -> Result<Vec<MissingWrap>, NotDone> {
    match servers.missing(of, key).await {
        Err(NotDone::Refused(why)) if matches!(why.to_ask_next(), Refusal::Conflict(_)) => {
            Ok(Vec::new())
        }
        answer => answer,
    }
}

async fn add_all(servers: &impl Servers, parts: &[NewWraps]) -> Result<(), NotDone> {
    for part in parts {
        servers.add(part).await?;
    }
    Ok(())
}
