//! The way to the servers: the lists and the keys are asked for, checked, and what was seen is written down.
//!
//! Nothing that was read is kept before the end of the list is right. So a list that turns out to be an old one changes
//! nothing of what this device knew.

use std::{collections::BTreeSet, time::Duration};

use azlin_cbor::{decode, encode, Limits};
use azlin_chain::{ChainId, SeenHead, HEAD_AGE_MOST};
use azlin_keys::strong::KeyBundle;
use azlin_known::{Read, Why};
use azlin_regbase::{Beside, Place, ReadList, Written};
use azlin_seams::{AccountId, ChainSeq, Epoch, RestoreEpoch, SpaceId, Span, Stamp};
use azlin_space_log::{Author, Position};
use azlin_spaces::ToAsk;
use azlin_wire::verbs::{KeysOf, Reading, Rest, SpaceRow};

use crate::{
    client::Client,
    clock::NoTime,
    disk::{Name, Trouble},
    enroll::{person_key, DeviceNote, NoEntry, NoPersonKey, OwnDevice},
    fault::NotDone,
    new_keys::tell_damaged,
    teller::Teller,
};

use super::{
    after_restore::{read_records, Through},
    bad::{BadList, List},
    keys::{keys_of_person, OpensWith, PersonKeys, SpaceKeys},
    others::{Heard, Round, QUESTIONS},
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
    /// Whether another server may give a longer list or a newer head. One can be a moment behind the others, or its disk came back from a
    /// copy of Friday.
    ///
    /// The other alarms are none of these: somebody has signed two entries for one place, or an entry that never was in the list. That
    /// a second server shows the right list does not make it good, so the person hears of it at once.
    const fn ends_early(&self) -> bool {
        matches!(
            self,
            NotRead::List {
                why: BadList::EndsBefore { .. }
                    | BadList::HeadOld { .. }
                    | BadList::LeavesOut { .. },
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

/// How much newer a head for the same place has to be before it is written down again. An app that is open reads its lists
/// every few seconds, and a disk should not be written that often. So after a new start this device goes by a head that is
/// up to an hour older than the last one that it saw.
const WRITE_AGAIN: Span = Span::hours(1);

/// The last signed head of each list that this device has seen: how far the list went, and when. It lies in the folder of
/// the client, beside the heads of the spaces.
///
/// The place says that nothing was taken away since. The time says that a new entry is not from before. Example: Bob is
/// taken out today, and somebody who has broken into the servers writes "last month" beside it. Then all that Bob has
/// written since would count for nothing. Anna's phone has a head of last night in which Bob is still there, so it is an
/// alarm, also when the phone was switched off in between. And once the phone has read the entry, it remembers one hash over
/// the times of all entries, so nobody can give it that false time at the next start.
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
        remember(client, Name::Team(account), &told(note.team)).await?;
        for space in &note.spaces {
            remember(client, Name::Members(space.space), &told(space.chain)).await?;
        }
        Ok(())
    }

    /// Takes the place of the member list that an invitation names, for a guest who has never read that list. From then on
    /// a server cannot show him the list from before he was let in.
    ///
    /// Example: Carol was let in with entry 9, and an entry 8 took Mallory out. A server that shows Carol only the first
    /// seven entries is an alarm at the first look.
    ///
    /// After a restore of the storage the numbers begin again at the last entry of the copy, so the restore is compared before
    /// the number. Carol has seen entry 10, and the new invitation names entry 7 of the list after the restore: that is the
    /// later one.
    ///
    /// # Errors
    ///
    /// It cannot be written, or what this device has seen before cannot be read.
    pub async fn invited(client: &Client, space: SpaceId, place: &Place) -> Result<(), NotRead> {
        let is_later = match Remembered::members(client, space).await? {
            None => true,
            Some(seen) => match place.beside(&seen.place) {
                Beside::After | Beside::LaterRestore => true,
                Beside::Same | Beside::Before | Beside::EarlierRestore | Beside::OtherHash => false,
            },
        };
        if is_later {
            remember(client, Name::Members(space), &told(*place)).await
        } else {
            Ok(())
        }
    }

    /// The last head of the team log that this device has seen. `None`: it has seen none.
    ///
    /// # Errors
    ///
    /// The file cannot be read.
    pub async fn team(client: &Client, account: AccountId) -> Result<Option<SeenHead>, NotRead> {
        remembered(client, Name::Team(account)).await
    }

    /// The last head of the member list of a space that this device has seen. `None`: it has seen none.
    ///
    /// # Errors
    ///
    /// The file cannot be read.
    pub async fn members(client: &Client, space: SpaceId) -> Result<Option<SeenHead>, NotRead> {
        remembered(client, Name::Members(space)).await
    }
}

/// A place that somebody has named to this device without the rest of its head: another device of the person, or an
/// invitation. It has the earliest time there is, so no entry is said to be from before it, and it says nothing about the
/// times of the entries.
const fn told(place: Place) -> SeenHead {
    SeenHead {
        place,
        times: None,
        signed: Stamp::from_secs(0),
    }
}

async fn remembered(client: &Client, name: Name) -> Result<Option<SeenHead>, NotRead> {
    let read = client.on_disk(move |folder| folder.read(name)).await?;
    let head = read.and_then(|bytes| {
        let value = decode(&bytes, &Limits::OBJECT).ok();
        match value.and_then(|value| SeenHead::from_value(&value).ok()) {
            Some(head) => Read::Known(head),
            None => Read::NotKnown(Why::Unreadable),
        }
    });
    match head {
        Read::Known(head) => Ok(Some(head)),
        Read::NotThere => Ok(None),
        Read::NotKnown(why) => Err(Trouble::NotReadable(why).into()),
    }
}

async fn remember(client: &Client, name: Name, head: &SeenHead) -> Result<(), NotRead> {
    let bytes = encode(&head.to_value(), &Limits::OBJECT)
        .map_err(|_| Trouble::NotReadable(Why::Unreadable))?;
    client
        .on_disk(move |folder| folder.write(name, &bytes))
        .await??;
    Ok(())
}

/// Writes down the head of a list that was read to its end, when it says more than the one that lies there.
async fn keep(
    client: &Client,
    name: Name,
    lies: Option<SeenHead>,
    read: Option<SeenHead>,
) -> Result<(), NotRead> {
    let Some(read) = read else {
        return Ok(());
    };
    let says_the_same = lies.is_some_and(|lies| {
        let newer_by = read.signed.elapsed_since(lies.signed);
        let is_the_same = read.place == lies.place && read.times == lies.times;
        is_the_same && newer_by.is_none_or(|by| by < WRITE_AGAIN)
    });
    if says_the_same {
        Ok(())
    } else {
        remember(client, name, &read).await
    }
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
    let lies = remembered(client, name).await?;
    let mut start = log.clone();
    if let Some(head) = lies {
        start.sees(head);
    }
    let (mut looks, mut teller) = (1, Teller::default());
    let read = loop {
        match team_once(client, &start, reading, &mut teller).await {
            Err(NotRead::List {
                why: BadList::SetBack { restores },
                ..
            }) => {
                start = team_by_records(client, &start, restores).await?;
                continue;
            }
            Err(why) if why.ends_early() && looks < LOOKS => looks += 1,
            done => break done?,
        }
        teller.doubt();
        tokio::time::sleep(LOOK_AGAIN).await;
    };
    keep(client, name, lies, read.seen()).await?;
    *log = read;
    Ok(())
}

/// The team log, to be read from its beginning by the record of the restore with this number.
async fn team_by_records(
    client: &Client,
    log: &TeamLog,
    number: RestoreEpoch,
) -> Result<TeamLog, NotRead> {
    let list = List::Team;
    let seen = log.seen().map(|head| head.place.restores);
    let lists = [(ChainId::team_log(log.account()), seen)];
    if number > ReadList::restores(log) {
        let records = read_records(client, Through::Team, list, &lists, number).await?;
        if let Ok(by) = log.by(records) {
            if ReadList::restores(&by) >= number {
                return Ok(by);
            }
        }
    }
    // The record is here. It is about the files of one space, or it does not say what is left of this list.
    let why = BadList::NotAnnounced { restores: number };
    Err(NotRead::List { list, why })
}

/// See [`team_by_records`]. The record that a server shows in a space has the rows of the space, and one for each team log that
/// the member list names.
async fn space_by_records(
    client: &Client,
    members: &MemberList,
    team: &TeamLog,
    number: RestoreEpoch,
) -> Result<MemberList, NotRead> {
    let space = members.space();
    let list = List::Space(space);
    let place = |seen: Option<SeenHead>| seen.map(|head| head.place.restores);
    let of_team = (ChainId::team_log(team.account()), place(team.seen()));
    let mut lists = vec![(ChainId::space(space), place(members.seen()))];
    if members.account() == team.account() {
        lists.push(of_team);
    }
    if number > ReadList::restores(members) {
        let records = read_records(client, Through::Space(space), list, &lists, number).await?;
        if let Ok(by) = members.by(records) {
            if ReadList::restores(&by) >= number {
                return Ok(by);
            }
        }
    }
    let why = BadList::NotAnnounced { restores: number };
    Err(NotRead::List { list, why })
}

async fn team_once(
    client: &Client,
    log: &TeamLog,
    reading: Reading,
    teller: &mut Teller,
) -> Result<TeamLog, NotRead> {
    let bad = |why| NotRead::List {
        list: List::Team,
        why,
    };
    let mut log = log.clone();
    let known = log.seen();
    loop {
        // Behind the last number of all there is none. Whatever a server sends then stands at no place.
        let from = log.next().unwrap_or(ChainSeq::MIN);
        let part = client
            .team_log_by(log.account(), from, reading, teller)
            .await?;
        let signed = part.head.signed;
        is_of_now(client, signed).await?.map_err(bad)?;
        log.knows_restore_of(&part.head.place).map_err(bad)?;
        log.take(&part.rows, signed).map_err(bad)?;
        match part.rest {
            // Such a part has at least one entry, else the client would not have taken it.
            Rest::More => {}
            Rest::End => {
                let place = known.map(|head| head.place);
                log.check_end(&part.head.place, place.as_ref())
                    .map_err(bad)?;
                if let Some(head) = &known {
                    log.check_times(head).map_err(bad)?;
                }
                // It asks for the times under this head as well.
                log.check_team(&part.signed).map_err(bad)?;
                // Only now: every entry up to this head was held against the one from before.
                log.sees(SeenHead::from(&part.head));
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
/// is known of it. `team` is the log of the own team, also when the space belongs to another account.
///
/// About somebody of another account who has signed an entry the servers are asked first. Example: Carol was a guest and
/// has left. Her phone has signed that, and Anna's laptop asks whose phone it is before it takes the entry.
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
    let lies = remembered(client, name).await?;
    let mut start = list.clone();
    if let Some(head) = lies {
        start.sees(head);
    }
    let (mut looks, mut teller) = (1, Teller::default());
    let read = loop {
        match space_once(client, &start, team, &mut teller).await {
            Err(NotRead::List {
                list: List::Space(_),
                why: BadList::SetBack { restores },
            }) => {
                start = space_by_records(client, &start, team, restores).await?;
                continue;
            }
            Err(why) if why.ends_early() && looks < LOOKS => {
                teller.doubt();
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
    keep(client, name, lies, read.seen()).await?;
    *list = read;
    Ok(())
}

async fn space_once(
    client: &Client,
    list: &MemberList,
    team: &TeamLog,
    teller: &mut Teller,
) -> Result<MemberList, NotRead> {
    let space = list.space();
    let bad = |why| NotRead::List {
        list: List::Space(space),
        why,
    };
    let mut list = list.clone();
    let known = list.seen();
    loop {
        let from = list.next().unwrap_or(ChainSeq::MIN);
        let part = client
            .space_chain_by(list.account(), space, from, teller)
            .await?;
        let signed = part.head.signed;
        is_of_now(client, signed).await?.map_err(bad)?;
        list.knows_restore_of(&part.head.place).map_err(bad)?;
        take_part(client, &mut list, &part.rows, team, signed).await?;
        match part.rest {
            Rest::More => {}
            Rest::End => {
                let place = known.map(|head| head.place);
                list.check_end(&part.head.place, place.as_ref())
                    .map_err(bad)?;
                let head = SeenHead::from(&part.head);
                for head in known.iter().chain([&head]) {
                    list.check_times(head).map_err(bad)?;
                }
                list.sees(head);
                end_waits(client, &mut list, team).await?;
                return Ok(list);
            }
        }
    }
}

/// Takes the entries of one answer. When one of them was signed by somebody of whom nobody here has shown anything yet, the
/// servers are asked about him, and the list is read on from there.
async fn take_part(
    client: &Client,
    list: &mut MemberList,
    mut rows: &[SpaceRow],
    team: &TeamLog,
    signed: Stamp,
) -> Result<(), NotRead> {
    let of = List::Space(list.space());
    let mut round = Round::default();
    loop {
        let (at, who, otherwise) = match list.take(rows, team, signed) {
            Err(BadList::AskFirst { at, who, otherwise }) => (at, who, otherwise),
            done => return done.map_err(|why| NotRead::List { list: of, why }),
        };
        // Those before it are in the list by now.
        let taken = rows.iter().take_while(|row| row.seq < at).count();
        if taken > 0 {
            rows = rows.get(taken..).unwrap_or_default();
            round = Round::default();
        }
        let (state, others) = list.with_others();
        match round.ask(client, state, others, &who).await? {
            Heard::SomethingNew => {}
            Heard::NothingNew => return Err(round.stuck(of, *otherwise)),
        }
    }
}

/// For a guest: asks what became of the orders whose wait is over by the end of the list. A member finds that in the log of
/// his team.
async fn end_waits(client: &Client, list: &mut MemberList, team: &TeamLog) -> Result<(), NotRead> {
    let of = List::Space(list.space());
    let mut round = Round::default();
    let mut questions: BTreeSet<ToAsk> = list.ended_wait(team).into_iter().collect();
    loop {
        let (state, others) = list.with_others();
        let heard = round.ask(client, state, others, &questions).await?;
        let (who, otherwise) = match list.check_waits(team) {
            Err(BadList::AskFirst { who, otherwise, .. }) => (who, otherwise),
            done => return done.map_err(|why| NotRead::List { list: of, why }),
        };
        // The same questions again, and none of them was asked now.
        if heard == Heard::NothingNew && who == questions {
            return Err(round.stuck(of, *otherwise));
        }
        questions = who;
    }
}

/// Reads how far the author of the newest key had read the log of each guest's account, unless this device knows it already. See
/// [`Others::table_to_read`].
///
/// A server can hide the table and cannot change it. When no server shows it, everything goes on without it, or whoever hides it could
/// close the space. It is asked for again with the next question about a guest.
async fn read_places(client: &Client, list: &mut MemberList) {
    let space = list.space();
    let (state, others) = list.with_others();
    let Some((epoch, named)) = others.table_to_read(state) else {
        return;
    };
    match client.log_guests_of_key(space, epoch, &named).await {
        Ok(Some(table)) => others.has_read(named, &table),
        // When the servers cannot be reached at all, the question about the guest says so right after this.
        Ok(None) | Err(_) => {}
    }
}

/// Asks the servers about those of these authors who belong to another account, when nobody has shown yet whether they were
/// there. `who` answers for them afterwards. Whoever is still not shown stays "not known", and can be asked about again
/// later.
///
/// Example: Carol, a guest, changes a file in Anna's folder. Anna's laptop does not know the phone that signed the change. So
/// it asks for the proof, and takes the file only when that shows that the phone is Carol's and that she was not out.
///
/// # Errors
///
/// No server answers, one of them shows what cannot come from an honest one ([`BadList::NoProof`]), or they refuse this device
/// itself, for example because its credential ran out. What was shown until then stays in `list` and `who`.
pub async fn read_guests(
    client: &Client,
    list: &mut MemberList,
    who: &mut Who,
    authors: &[(Author, Position)],
) -> Result<(), NotRead> {
    let to_ask = |who: &Who| -> BTreeSet<ToAsk> {
        who.ask(|lists| {
            let of_each = authors.iter();
            of_each
                .flat_map(|(author, at)| lists.to_ask(author, at))
                .collect()
        })
    };
    if to_ask(who).is_empty() {
        return Ok(());
    }
    read_places(client, list).await;
    who.has_heard(list);
    let mut round = Round::default();
    loop {
        let questions = to_ask(who);
        let (state, others) = list.with_others();
        match round.ask(client, state, others, &questions).await? {
            Heard::SomethingNew => who.has_heard(list),
            Heard::NothingNew => return round.end(),
        }
    }
}

/// Asks the servers for the keys of all guests who may read in this space, as far as nobody has shown them just now. A [`Who`]
/// that is made from the list afterwards answers for them ([`Who::key_of_guest`]). `now` is the time of the servers at this
/// moment.
///
/// Example: Bob is taken out of "Plans", and Anna's laptop makes the next key. Carol of another company is in there too. Her
/// newest key stands in the log of her company, which Anna may not read. So the servers show the entry with which Carol has
/// signed it, and the laptop seals the key of "Plans" to that one.
///
/// # Errors
///
/// As for [`read_guests`]. Somebody who is not shown is none: he stays "not known", and nothing is sealed to him.
pub async fn read_guest_keys(
    client: &Client,
    list: &mut MemberList,
    now: Stamp,
) -> Result<(), NotRead> {
    // Before the question who is shown: whoever was shown before a place in the table is asked about once more.
    read_places(client, list).await;
    let (state, others) = list.with_others();
    let ask = others.keys_to_ask(state, now);
    for some in ask.chunks(QUESTIONS) {
        let mut round = Round::default();
        let (state, others) = list.with_others();
        let some: BTreeSet<ToAsk> = some.iter().copied().collect();
        let _new_or_not = round.ask(client, state, others, &some).await?;
        round.end()?;
    }
    Ok(())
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
