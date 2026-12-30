//! One round over a space or over the groups of a team: what is due is made and sent, and whoever misses a key gets it.

use azlin_seams::Entropy;
use azlin_space_log::UpTo;
use azlin_wire::verbs::KeyOf;

use super::{
    tell_damaged, Files, JustRead, NextGroupKeys, NextSpaceKey, NoNewKey, TeamJustRead, Why,
};
use crate::{
    signed_in::{OpensWith, SpaceKeys},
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

/// Why a round ended early. The next one begins again with what the lists say then.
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
/// See [`NotKept`].
pub async fn keep_groups(
    client: &Client,
    lists: &TeamJustRead<'_>,
    person: &OpensWith,
    ent: &mut (dyn Entropy + Send),
) -> Result<Round, NotKept> {
    // The envelopes that gave this person no key of a group. After that the servers name her as one who misses it.
    tell_damaged(client, person.damaged()).await?;
    let due = lists.next_groups()?;
    if !due.is_empty() {
        let groups: Vec<_> = due.iter().map(|due| due.group).collect();
        let next = NextGroupKeys::make(lists, &groups, ent)?;
        client.add_to_team(next.ask(), next.change()).await?;
        for part in next.later() {
            client.add_keys(part).await?;
        }
        return Ok(Round::ReadAgain);
    }
    for (group, epoch) in lists.groups_with_a_key(person)? {
        let missing = match client.missing_keys(KeyOf::Group { group }, epoch).await {
            Ok(missing) => missing.to_check(),
            // A newer key is there, or the person is out of this group. The next round knows it.
            Err(NotDone::Refused(_)) => continue,
            Err(why) => return Err(why.into()),
        };
        for part in lists.group_keys_for_others(person, &group, &missing, ent)? {
            client.add_keys(&part).await?;
        }
    }
    Ok(Round::Done)
}

/// The same for one space. `after` is the last entry of the log of the space that this device has read and checked
/// ([`Files::after`]).
///
/// It is called when the member list or the team log has new entries, and before a program writes into the space. Nobody
/// waits for the new key. Example: Bob is out, and only Anna manages "Plans". Ben may not make the key, so he writes on with
/// the newest one that the list names until Anna's laptop is awake. The servers have refused Bob since the first moment.
///
/// # Errors
///
/// See [`NotKept`]. [`NoNewKey::NotMine`]: nobody has given the newest key to this person yet.
pub async fn keep_space(
    client: &Client,
    lists: &JustRead<'_>,
    keys: &SpaceKeys,
    after: UpTo,
    ent: &mut (dyn Entropy + Send),
) -> Result<Round, NotKept> {
    tell_damaged(client, keys.damaged()).await?;
    let epoch = lists.newest(keys).map_err(NoNewKey::from)?.epoch;
    let space = keys.space();
    // First those who miss the key. When it is due as well, they get the next one with it.
    match client.missing_keys(KeyOf::Space { space }, epoch).await {
        Ok(missing) => {
            for part in lists.space_keys_for_others(keys, &missing.to_check(), ent)? {
                client.add_keys(&part).await?;
            }
        }
        // A newer key is there. The next round knows it.
        Err(NotDone::Refused(_)) => return Ok(Round::Done),
        Err(why) => return Err(why.into()),
    }
    let due = lists.space_key_due()?;
    let Some(due) = due.first() else {
        return Ok(Round::Done);
    };
    let ends = client.log_ends(lists.account(), space).await?;
    let files = Files { after, ends: &ends };
    let next = match NextSpaceKey::make(lists, keys, Why::Due(due.reason), &files, ent) {
        Ok(next) => next,
        // This person does not manage the space. A device of somebody who does makes the key.
        Err(NoNewKey::Refused(_)) => return Ok(Round::Done),
        Err(why) => return Err(why.into()),
    };
    client.change_space(next.ask(), next.change()).await?;
    for part in next.later() {
        client.add_keys(part).await?;
    }
    Ok(Round::ReadAgain)
}
