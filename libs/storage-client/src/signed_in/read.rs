//! The way to the servers: the lists and the keys are asked for, checked, and what was seen is written down.
//!
//! Nothing that was read is kept before the end of the list is right. So a list that turns out to be an old one changes
//! nothing of what this device knew.

use std::time::Duration;

use azlin_cbor::{decode, encode, Limits};
use azlin_chain::HEAD_AGE_MOST;
use azlin_keys::strong::KeyBundle;
use azlin_known::{Read, Why};
use azlin_regbase::{Place, Written};
use azlin_seams::{AccountId, ChainSeq, Epoch, SpaceId, Stamp};
use azlin_wire::verbs::{KeysOf, Reading, Rest};

use crate::{
    client::Client,
    clock::NoTime,
    disk::{Name, Trouble},
    enroll::{person_key, DeviceNote, NoEntry, NoPersonKey, OwnDevice},
    fault::NotDone,
    new_keys::tell_damaged,
};

use super::{
    bad::{BadList, List},
    keys::{keys_of_person, OpensWith, PersonKeys, SpaceKeys},
    space::{MemberList, Who},
    team::TeamLog,
};

/// Why a list or a key is not here.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotRead {
    /// The question has no answer. What this device knew before still holds.
    #[error("{0}")]
    Asked(NotDone),
    /// An answer came, and this device does not go by it. [`BadList::is_alarm`] says whether the person has to hear of
    /// it.
    #[error("{why}")]
    List { list: List, why: BadList },
    /// This device cannot read or write down what it has seen. Without that it would believe an old list.
    #[error("{0}")]
    Disk(Trouble),
    /// This device does not have the key of its person.
    #[error(transparent)]
    Person(#[from] NoPersonKey),
    /// The storage says no signed time, so nobody can say whether an order that waits counts by now.
    #[error(transparent)]
    Time(#[from] NoTime),
}

impl NotRead {
    /// Whether another server may give a longer list or a newer head. One can be a moment behind the others.
    const fn ends_early(&self) -> bool {
        matches!(
            self,
            NotRead::List {
                why: BadList::EndsBefore { .. } | BadList::HeadOld { .. },
                ..
            }
        )
    }
}

impl From<NotDone> for NotRead {
    fn from(why: NotDone) -> NotRead {
        NotRead::Asked(why)
    }
}

impl From<Trouble> for NotRead {
    fn from(why: Trouble) -> NotRead {
        NotRead::Disk(why)
    }
}

/// How often a list that ends too early is asked for in all, and how long between two questions.
const LOOKS: usize = 3;
const LOOK_AGAIN: Duration = Duration::from_millis(500);

/// The last place of each list that this device has seen. It lies in the folder of the client, beside the heads of the
/// spaces.
#[derive(Clone, Copy, Debug)]
pub struct Remembered;

impl Remembered {
    /// Takes the places that another device of the person has seen, for a device that is new. From then on an older list
    /// is an alarm on the new device too.
    ///
    /// # Errors
    ///
    /// They cannot be written.
    pub async fn take_over(
        client: &Client,
        account: AccountId,
        note: &DeviceNote,
    ) -> Result<(), NotRead> {
        remember(client, Name::Team(account), &note.team).await?;
        for space in &note.spaces {
            remember(client, Name::Members(space.space), &space.chain).await?;
        }
        Ok(())
    }

    /// The last place of the team log that this device has seen. `None`: it has seen none.
    ///
    /// # Errors
    ///
    /// The file cannot be read.
    pub async fn team(client: &Client, account: AccountId) -> Result<Option<Place>, NotRead> {
        remembered(client, Name::Team(account)).await
    }

    /// The last place of the member list of a space that this device has seen. `None`: it has seen none.
    ///
    /// # Errors
    ///
    /// The file cannot be read.
    pub async fn members(client: &Client, space: SpaceId) -> Result<Option<Place>, NotRead> {
        remembered(client, Name::Members(space)).await
    }
}

async fn remembered(client: &Client, name: Name) -> Result<Option<Place>, NotRead> {
    let read = client.on_disk(move |folder| folder.read(name)).await?;
    let place = read.and_then(|bytes| {
        let value = decode(&bytes, &Limits::OBJECT).ok();
        match value.and_then(|value| Place::from_value(&value).ok()) {
            Some(place) => Read::Known(place),
            None => Read::NotKnown(Why::Unreadable),
        }
    });
    match place {
        Read::Known(place) => Ok(Some(place)),
        Read::NotThere => Ok(None),
        Read::NotKnown(why) => Err(Trouble::NotReadable(why).into()),
    }
}

async fn remember(client: &Client, name: Name, place: &Place) -> Result<(), NotRead> {
    let bytes = encode(&place.to_value(), &Limits::OBJECT)
        .map_err(|_| Trouble::NotReadable(Why::Unreadable))?;
    client
        .on_disk(move |folder| folder.write(name, &bytes))
        .await??;
    Ok(())
}

/// Reads the team log on to its end.
///
/// # Errors
///
/// See [`NotRead`]. `log` is as it was then.
pub async fn read_team(
    client: &Client,
    log: &mut TeamLog,
    reading: Reading,
) -> Result<(), NotRead> {
    let name = Name::Team(log.account());
    let known = remembered(client, name).await?;
    let mut looks = 1;
    let read = loop {
        match team_once(client, log, reading, known.as_ref()).await {
            Err(why) if why.ends_early() && looks < LOOKS => looks += 1,
            done => break done?,
        }
        tokio::time::sleep(LOOK_AGAIN).await;
    };
    if let Some(place) = read.place().filter(|place| known != Some(*place)) {
        remember(client, name, &place).await?;
    }
    *log = read;
    Ok(())
}

async fn team_once(
    client: &Client,
    log: &TeamLog,
    reading: Reading,
    known: Option<&Place>,
) -> Result<TeamLog, NotRead> {
    let bad = |why| NotRead::List {
        list: List::Team,
        why,
    };
    let mut log = log.clone();
    loop {
        // Behind the last number of all there is none. Whatever a server sends then stands at no place.
        let from = log.next().unwrap_or(ChainSeq::MIN);
        let part = client.team_log(log.account(), from, reading).await?;
        let signed = part.head.signed;
        is_of_now(client, signed).await?.map_err(bad)?;
        log.take(&part.rows, signed).map_err(bad)?;
        match part.rest {
            // Such a part has at least one entry, else the client would not have taken it.
            Rest::More => {}
            Rest::End => {
                log.check_end(&part.head.place, known).map_err(bad)?;
                return Ok(log);
            }
        }
    }
}

/// Whether a head was signed a moment ago, by the signed time and not by the clock of this computer. A head from next week
/// would end every wait of this week, and one from last week may keep a removal back.
async fn is_of_now(client: &Client, signed: Stamp) -> Result<Result<(), BadList>, NotRead> {
    let is_ahead = |now: Stamp| {
        let by = signed.elapsed_since(now);
        by.is_some_and(|by| by > HEAD_AGE_MOST)
    };
    let mut now = client.time().await??.time();
    if is_ahead(now) {
        // The clock of this computer may have stood still since it was told the time.
        let asked = client
            .until_stopped(Box::pin(client.asked_time()))
            .await??;
        now = asked.time();
    }
    let age = now.elapsed_since(signed);
    Ok(if is_ahead(now) {
        Err(BadList::HeadAhead { signed, now })
    } else if age.is_some_and(|age| age > HEAD_AGE_MOST) {
        Err(BadList::HeadOld { signed, now })
    } else {
        Ok(())
    })
}

/// Reads the member list of a space on to its end, and the team log too when an entry names something later than what
/// is known of it.
///
/// # Errors
///
/// See [`NotRead`]. `list` is as it was then.
pub async fn read_space(
    client: &Client,
    list: &mut MemberList,
    team: &mut TeamLog,
) -> Result<(), NotRead> {
    let name = Name::Members(list.space());
    let known = remembered(client, name).await?;
    let mut looks = 1;
    let read = loop {
        match space_once(client, list, team, known.as_ref()).await {
            Err(why) if why.ends_early() && looks < LOOKS => {
                tokio::time::sleep(LOOK_AGAIN).await;
            }
            Err(NotRead::List {
                why: BadList::NotReadSoFar { .. },
                ..
            }) if looks < LOOKS => read_team(client, team, Reading::Member).await?,
            done => break done?,
        }
        looks += 1;
    };
    if let Some(place) = read.place().filter(|place| known != Some(*place)) {
        remember(client, name, &place).await?;
    }
    *list = read;
    Ok(())
}

async fn space_once(
    client: &Client,
    list: &MemberList,
    team: &TeamLog,
    known: Option<&Place>,
) -> Result<MemberList, NotRead> {
    let space = list.space();
    let bad = |why| NotRead::List {
        list: List::Space(space),
        why,
    };
    let mut list = list.clone();
    loop {
        let from = list.next().unwrap_or(ChainSeq::MIN);
        let part = client.space_chain(team.account(), space, from).await?;
        let signed = part.head.signed;
        is_of_now(client, signed).await?.map_err(bad)?;
        list.take(&part.rows, team, signed).map_err(bad)?;
        match part.rest {
            Rest::More => {}
            Rest::End => {
                list.check_end(&part.head.place, known).map_err(bad)?;
                return Ok(list);
            }
        }
    }
}

/// Asks for the keys of the person of this device, and opens them, the newest first. The log says which ones they have to
/// be. The earlier ones open what nobody has sealed to the newest yet. An earlier one that is not here is left out.
///
/// # Errors
///
/// See [`NotRead`].
pub async fn read_person(
    client: &Client,
    log: &TeamLog,
    me: &OwnDevice,
    now: Stamp,
) -> Result<Vec<KeyBundle>, NotRead> {
    let wraps = client.wrapped_keys(KeysOf::Owner, Epoch::FIRST).await?;
    let team = log.at(now);
    let member = team.device(&me.id()).ok_or(NoEntry::NotIn);
    let member = member.map_err(NoPersonKey::from)?.member;
    let mine = me.strong().map_err(NoEntry::from);
    let mine = mine.map_err(NoPersonKey::from)?;
    let opened = keys_of_person(log, &member, mine.kem_secret(), &wraps, now);
    let PersonKeys { keys, damaged } = opened.map_err(NoPersonKey::NotYours)?;
    // The keys are here, whether the servers take this word now or the next time.
    let _not_heard = tell_damaged(client, &damaged).await;
    // The newest has to be here. When it is not, this says why.
    person_key(&team, me, &wraps, now)?;
    Ok(keys)
}

/// Asks for the keys of a space, and opens those that are for this person. Whether one is missing says
/// [`SpaceKeys::newest`].
///
/// # Errors
///
/// The question has no answer.
pub async fn read_keys(
    client: &Client,
    who: &Who,
    person: &OpensWith,
) -> Result<SpaceKeys, NotRead> {
    let list = who.list().state();
    let of = KeysOf::Space { space: list.id() };
    let wraps = client.wrapped_keys(of, Epoch::FIRST).await?;
    let opened = SpaceKeys::open(list, person, &wraps, who.now());
    Ok(opened.map_err(NoPersonKey::NotYours)?)
}
