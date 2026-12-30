//! The marks of the connections, and the place that each of them tells.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use azlin_regbase::{AccountId, DeviceId, LogIndex, MemberId, MetaGroupId, PolicyEpoch, SpaceId};
use azlin_registry::events::keys::{Circle, KeyPeople};
use azlin_registry::events::{Audience, EventKind, EventSubject};
use azlin_wire::ids::{HeadNumber, ObjectName, RepositoryName, RequestId};
use azlin_wire::verbs::{KeysAt, Level, Position, WantedSpace};
use tokio::time::{sleep, Instant};

use super::super::source::Coming;
use super::super::test_source::Memory;
use super::{
    Begins, Due, Ear, Feed, LetGo, NoEar, Page, Part, Parts, Room, Round, Scope, Since, Source,
    Taken, Wanted, Woken, AWAITED_EVERY, CATCHES_UP, CUT_OFF, IN_HAND_MOST, ROUND, WRITTEN_MOST,
};
use crate::s3d::native::allowed::Who;
use crate::s3d::raft::OwnCopy;

const ANNA: AccountId = AccountId::from_bytes([0xa1; 16]);
const BERT: AccountId = AccountId::from_bytes([0xb0; 16]);
const S1: SpaceId = SpaceId::from_bytes([1; 16]);
const S2: SpaceId = SpaceId::from_bytes([2; 16]);
const S3: SpaceId = SpaceId::from_bytes([3; 16]);

fn who(account: AccountId, device: u8) -> Who {
    Who {
        account,
        member: MemberId::from_bytes([device; 16]),
        device: Some(DeviceId::from_bytes([device; 16])),
    }
}

fn wanted(space: SpaceId, level: Level) -> WantedSpace {
    WantedSpace { space, level }
}

/// A server that has read its database.
async fn server(group: &Memory) -> Arc<Feed> {
    with_room(group, Room::STANDARD).await
}

async fn with_room(group: &Memory, room: Room) -> Arc<Feed> {
    let feed = Feed::new(Arc::new(group.clone()), room);
    feed.round().await.unwrap();
    feed
}

/// Listens for the first time, to these spaces.
async fn listens(feed: &Arc<Feed>, device: u8, spaces: &[WantedSpace]) -> Ear {
    let count = spaces.len() as u64;
    let (ear, begins) = feed.listen(who(ANNA, device), &[], count).await.unwrap();
    assert_eq!(begins, Begins::Now);
    ear.want(spaces).unwrap();
    // of what happened before it hears nothing
    assert_eq!(ear.take().unwrap().scopes.len(), spaces.len());
    ear.told().unwrap();
    ear
}

fn at(ear: &Ear) -> u64 {
    ear.place().unwrap().index.get()
}

fn scopes(taken: &Taken) -> Vec<Scope> {
    taken.scopes.iter().map(|(scope, _)| *scope).collect()
}

fn everything_from(first: u64) -> Due {
    Due {
        first: LogIndex::new(first),
        parts: Parts::ALL,
    }
}

/// The first thing of the module: the place stays before the oldest change that was not told.
#[tokio::test]
async fn the_place_stays_before_the_oldest_change_that_was_not_told() {
    let group = Memory::new();
    let feed = server(&group).await;
    let spaces = [wanted(S1, Level::Live), wanted(S2, Level::Sync)];
    let ear = listens(&feed, 1, &spaces).await;
    // S2 is not on the screen, so it waits, and S1 goes out
    let waits = group.head(ANNA, S2, 1).get();
    group.head(ANNA, S1, 1);
    feed.round().await.unwrap();
    let taken = ear.take().unwrap();
    assert_eq!(scopes(&taken), [Scope::Space(S1)]);
    let told = ear.told().unwrap();
    assert_eq!(told.index.get(), waits - 1);
    // a place that was told once does not go back, whatever comes
    ear.ripen().unwrap();
    let taken = ear.take().unwrap();
    assert_eq!(scopes(&taken), [Scope::Space(S2)]);
    assert_eq!(at(&ear), waits - 1);
    assert_eq!(ear.told().unwrap().index, group.applied());
    assert!(ear.take().unwrap().is_empty());
}

/// What is in hand may still get lost with the connection, so it is not told yet.
#[tokio::test]
async fn what_is_in_hand_is_not_told_yet() {
    let group = Memory::new();
    let feed = server(&group).await;
    let ear = listens(&feed, 1, &[wanted(S1, Level::Live)]).await;
    let before = at(&ear);
    group.head(ANNA, S1, 1);
    feed.round().await.unwrap();
    ear.take().unwrap();
    // and somebody writes meanwhile
    group.head(ANNA, S1, 2);
    group.entry();
    feed.round().await.unwrap();
    assert_eq!(at(&ear), before);
    // the second change is told by itself, and the place stays before it
    assert_eq!(ear.told().unwrap().index.get(), before + 1);
    assert_eq!(scopes(&ear.take().unwrap()), [Scope::Space(S1)]);
    assert_eq!(ear.told().unwrap().index, group.applied());
}

#[tokio::test]
async fn the_place_moves_when_nobody_changes_one_of_its_spaces() {
    let group = Memory::new();
    let feed = server(&group).await;
    let ear = listens(&feed, 1, &[wanted(S1, Level::Sync)]).await;
    for _ in 0..5 {
        group.head(ANNA, S3, 1);
    }
    group.head(BERT, S2, 1);
    feed.round().await.unwrap();
    assert_eq!(at(&ear), group.applied().get());
    assert!(ear.take().unwrap().is_empty());
}

/// A device with 3,000 spaces names them in three pieces. When the line breaks after the first one, it has not heard of
/// the changes in the others.
#[tokio::test]
async fn the_place_stays_until_the_device_has_named_all_of_its_spaces() {
    let group = Memory::new();
    let slept_at = at(&listens(&server(&group).await, 1, &[]).await);
    group.head(ANNA, S1, 1);
    group.head(ANNA, S2, 1);
    let feed = server(&group).await;
    let place = Position {
        group: MetaGroupId::FIRST,
        epoch: place_of(&feed).epoch,
        index: LogIndex::new(slept_at),
    };
    let (ear, begins) = feed.listen(who(ANNA, 1), &[place], 3).await.unwrap();
    assert_eq!(begins, Begins::AtItsPlace);
    for (space, left) in [(S1, 2), (S2, 1), (S3, 0)] {
        ear.want(&[wanted(space, Level::Sync)]).unwrap();
        ear.take().unwrap();
        let told = ear.told().unwrap().index.get();
        let expected = match left {
            0 => group.applied().get(),
            _ => slept_at,
        };
        assert_eq!(told, expected, "{left} spaces are still missing");
    }
}

/// The place of a feed that has just read everything.
fn place_of(feed: &Arc<Feed>) -> Position {
    let (ear, _) = feed.sit_down(who(BERT, 99), 0).unwrap();
    ear.place().unwrap()
}

#[tokio::test]
async fn a_device_that_comes_back_hears_of_its_spaces_from_its_place_on() {
    let group = Memory::new();
    let feed = server(&group).await;
    group.head(ANNA, S1, 1);
    feed.round().await.unwrap();
    let ear = listens(&feed, 1, &[wanted(S1, Level::Sync)]).await;
    let place = ear.place().unwrap();
    drop(ear);
    group.head(ANNA, S1, 2);
    // and the server starts again: it knows nobody and no change
    let feed = server(&group).await;
    let (ear, begins) = feed.listen(who(ANNA, 1), &[place], 1).await.unwrap();
    assert_eq!(begins, Begins::AtItsPlace);
    ear.want(&[wanted(S1, Level::Sync)]).unwrap();
    let next = everything_from(place.index.get() + 1);
    let both = [(Scope::Account(ANNA), next), (Scope::Space(S1), next)];
    assert_eq!(ear.take().unwrap().scopes, both);
    // until it has heard them, its place is the old one
    assert_eq!(ear.place().unwrap(), place);
    assert_eq!(ear.told().unwrap().index, group.applied());
}

/// Three places of which this server cannot say what happened since. Each of them is "read everything again".
#[tokio::test(start_paused = true)]
async fn a_place_that_this_server_does_not_know_is_never_no_changes() {
    let group = Memory::new();
    group.found("the first life");
    let of_the_first = place_of(&server(&group).await);
    group.found("the second life");
    let feed = server(&group).await;
    let now = place_of(&feed);
    assert_ne!(of_the_first.epoch, now.epoch);
    let ahead = Position {
        index: LogIndex::new(now.index.get() + 1),
        ..now
    };
    let elsewhere = Position {
        group: MetaGroupId::new(7),
        ..now
    };
    for places in [
        vec![of_the_first],
        vec![ahead],
        vec![elsewhere],
        vec![now, elsewhere],
    ] {
        let (ear, begins) = feed.listen(who(ANNA, 1), &places, 0).await.unwrap();
        assert_eq!(begins, Begins::Anew, "{places:?}");
        assert_eq!(ear.place().unwrap(), now);
    }
}

/// The device comes from a server that had read a little further. This one hears of it a moment later.
#[tokio::test(start_paused = true)]
async fn a_server_that_is_a_moment_behind_waits_for_the_place_of_the_device() {
    let group = Memory::new();
    let feed = server(&group).await;
    group.head(ANNA, S1, 1);
    let further = place_of(&server(&group).await);
    let began = Instant::now();
    let catches_up = async {
        sleep(ROUND * 3).await;
        feed.round().await.unwrap();
    };
    let places = [further];
    let listens = feed.listen(who(ANNA, 1), &places, 0);
    let (listens, ()) = tokio::join!(listens, catches_up);
    assert_eq!(listens.unwrap().1, Begins::AtItsPlace);
    assert!(began.elapsed() < CATCHES_UP);
}

/// It neither holds up the others nor fills the memory: 1,000 changes in two spaces are two marks.
#[tokio::test]
async fn a_slow_device_costs_one_mark_for_each_space_and_nobody_waits_for_it() {
    let group = Memory::new();
    let feed = server(&group).await;
    let spaces = [wanted(S1, Level::Live), wanted(S2, Level::Sync)];
    let slow = listens(&feed, 1, &spaces).await;
    let quick = listens(&feed, 2, &spaces).await;
    let before = at(&slow);
    let request = RequestId::from_bytes([1; 16]);
    for number in 0..250 {
        let first = group.head(ANNA, S1, number + 1);
        group.head(ANNA, S2, number + 1);
        group.drops(ANNA, S1, request, number as u8);
        group.says(
            ANNA,
            EventKind::PolicyChanged,
            EventSubject::Policy(PolicyEpoch::new(number as u32)),
            Audience::AllDevicesOfAccount,
        );
        feed.round().await.unwrap();
        // the other one is woken, and hears of each of them
        assert_eq!(quick.woken().await, Woken::News);
        quick.ripen().unwrap();
        let taken = quick.take().unwrap();
        let all = [Scope::Account(ANNA), Scope::Space(S1), Scope::Space(S2)];
        assert_eq!(scopes(&taken), all);
        assert_eq!(taken.scopes[1].1.first, first);
        assert_eq!(quick.told().unwrap().index, group.applied());
    }
    // the account, S1 and S2 for the slow one, and four spaces that the two listen to
    assert_eq!(feed.holds(), (3, 4));
    assert_eq!(at(&slow), before);
    slow.ripen().unwrap();
    let taken = slow.take().unwrap();
    let firsts: Vec<u64> = taken
        .scopes
        .iter()
        .map(|(_, due)| due.first.get())
        .collect();
    // each mark stands at the first change that the device has not heard of
    assert_eq!(firsts, [before + 4, before + 1, before + 2]);
}

/// Packs in advance are only a hint, so what a slow device does not take is dropped, and never kept for it.
#[tokio::test]
async fn the_hints_for_a_slow_device_have_an_end() {
    let group = Memory::new();
    let feed = server(&group).await;
    let slow = listens(&feed, 1, &[wanted(S1, Level::Live)]).await;
    let off_the_screen = listens(&feed, 2, &[wanted(S1, Level::Sync)]).await;
    let most = WRITTEN_MOST as usize;
    for number in 0..most + 20 {
        let name = RepositoryName::parse(&format!("log/{number}")).unwrap();
        let name = ObjectName::Repository { name };
        group.object(ANNA, S1, &name);
    }
    feed.round().await.unwrap();
    assert_eq!(slow.take().unwrap().written.len(), most);
    assert!(off_the_screen.take().unwrap().is_empty());
    // and they do not hold the place back
    assert_eq!(slow.told().unwrap().index, group.applied());
}

#[tokio::test]
async fn each_level_hears_what_it_wants_to_hear() {
    let group = Memory::new();
    let feed = server(&group).await;
    let spaces = [
        wanted(S1, Level::Live),
        wanted(S2, Level::Sync),
        wanted(S3, Level::Notify),
    ];
    let ear = listens(&feed, 1, &spaces).await;
    for space in [S1, S2, S3] {
        group.head(ANNA, space, 1);
    }
    feed.round().await.unwrap();
    assert_eq!(scopes(&ear.take().unwrap()), [Scope::Space(S1)]);
    ear.ripen().unwrap();
    assert_eq!(scopes(&ear.take().unwrap()), [Scope::Space(S2)]);
    ear.told().unwrap();

    let request = RequestId::from_bytes([1; 16]);
    let first = group.drops(ANNA, S3, request, 1);
    feed.round().await.unwrap();
    ear.ripen().unwrap();
    let parts = Parts::of(Part::Drops);
    let due = Due { first, parts };
    assert_eq!(ear.take().unwrap().scopes, [(Scope::Space(S3), due)]);
    ear.told().unwrap();

    // S3 comes on the screen, and S1 is of no interest any more
    ear.want(&[wanted(S3, Level::Live), wanted(S1, Level::Off)])
        .unwrap();
    ear.take().unwrap();
    ear.told().unwrap();
    group.head(ANNA, S1, 2);
    group.head(ANNA, S3, 2);
    feed.round().await.unwrap();
    assert_eq!(scopes(&ear.take().unwrap()), [Scope::Space(S3)]);
    assert_eq!(ear.told().unwrap().index, group.applied());
    let mut spaces = ear.spaces().unwrap();
    spaces.sort_unstable();
    assert_eq!(spaces, [S2, S3]);
}

/// Somebody says again and again that a key does not open. RED when each of these wakes the others, or when the last one is forgotten: the others hear
/// of the first one at once, and of the rest one time, when the hour is over. A device that wants only notices does not hear it at all.
#[tokio::test(start_paused = true)]
async fn that_somebody_waits_for_a_key_is_said_once_an_hour() {
    let group = Memory::new();
    let feed = server(&group).await;
    let spaces = [wanted(S1, Level::Live), wanted(S2, Level::Notify)];
    let ear = listens(&feed, 1, &spaces).await;
    let staff = KeyPeople::Circle(Circle::Staff);
    let table = [
        (KeysAt::Space { space: S1 }, KeyPeople::Readers(S1)),
        (KeysAt::Space { space: S2 }, KeyPeople::Readers(S2)),
        (KeysAt::Account { account: ANNA }, staff),
    ];
    // somebody waits in all three places. What the device is to hear from which place on
    let waits = || {
        let [in_space, _, in_account] = table.map(|(at, from)| {
            let subject = EventSubject::KeyAwaited { at, from };
            group.says(ANNA, EventKind::KeyAwaited, subject, from.audience())
        });
        let parts = Parts::of(Part::Awaited);
        [
            (Scope::Account(ANNA), in_account),
            (Scope::Space(S1), in_space),
        ]
        .map(|(scope, first)| (scope, Due { first, parts }))
    };
    let first = waits();
    feed.round().await.unwrap();
    assert_eq!(ear.take().unwrap().scopes, first);
    ear.told().unwrap();

    let second = waits();
    feed.round().await.unwrap();
    for _ in 0..3 {
        sleep(AWAITED_EVERY / 4).await;
        waits();
        feed.round().await.unwrap();
        ear.ripen().unwrap();
        assert!(ear.take().unwrap().is_empty());
        // the place of the device does not stand still for an hour
        assert_eq!(at(&ear), group.applied().get());
    }
    sleep(AWAITED_EVERY / 4).await;
    feed.round().await.unwrap();
    let mut taken = ear.take().unwrap().scopes;
    taken.sort_by_key(|(scope, _)| *scope);
    assert_eq!(taken, second);
    ear.told().unwrap();

    // then nobody waits for an hour, and the next one is told at once again
    sleep(AWAITED_EVERY).await;
    feed.round().await.unwrap();
    assert!(ear.take().unwrap().is_empty());
    let next = waits();
    feed.round().await.unwrap();
    assert_eq!(ear.take().unwrap().scopes, next);
}

#[tokio::test]
async fn an_account_hears_its_own_news_only() {
    let group = Memory::new();
    let feed = server(&group).await;
    let anna = listens(&feed, 1, &[]).await;
    let (bert, _) = feed.listen(who(BERT, 2), &[], 0).await.unwrap();
    let policy = EventSubject::Policy(PolicyEpoch::new(1));
    let all = Audience::AllDevicesOfAccount;
    group.says(BERT, EventKind::PolicyChanged, policy, all);
    feed.round().await.unwrap();
    assert!(anna.take().unwrap().is_empty());
    assert_eq!(scopes(&bert.take().unwrap()), [Scope::Account(BERT)]);
}

/// With more scopes than one hand holds, the place stays before those that are left.
#[tokio::test]
async fn many_scopes_are_taken_in_parts() {
    let group = Memory::new();
    let feed = server(&group).await;
    let many = IN_HAND_MOST as u8 + 10;
    let space = |number: u8| SpaceId::from_bytes([number; 16]);
    let spaces: Vec<WantedSpace> = (0..many)
        .map(|number| wanted(space(number), Level::Live))
        .collect();
    let (ear, _) = feed.listen(who(ANNA, 1), &[], 0).await.unwrap();
    // the last space in the order of the ids has the first change
    for number in (0..many).rev() {
        group.head(ANNA, space(number), 1);
    }
    let before = at(&ear);
    ear.want(&spaces).unwrap();
    feed.round().await.unwrap();
    assert_eq!(ear.take().unwrap().scopes.len(), IN_HAND_MOST);
    assert_eq!(ear.told().unwrap().index.get(), before);
    assert_eq!(ear.take().unwrap().scopes.len(), 10);
    assert_eq!(ear.told().unwrap().index, group.applied());
}

/// A scope with more rows than one page has: what is left keeps the place.
#[tokio::test]
async fn a_scope_that_goes_on_keeps_the_place_before_its_rest() {
    let group = Memory::new();
    let feed = server(&group).await;
    let ear = listens(&feed, 1, &[]).await;
    for _ in 0..10 {
        group.entry();
    }
    feed.round().await.unwrap();
    let rest = everything_from(group.applied().get() - 3);
    ear.goes_on(Scope::Account(ANNA), rest).unwrap();
    assert_eq!(ear.told().unwrap().index.get(), group.applied().get() - 4);
    let taken = ear.take().unwrap();
    assert_eq!(taken.scopes, [(Scope::Account(ANNA), rest)]);
}

#[tokio::test]
async fn whoever_leaves_gives_his_room_back() {
    let group = Memory::new();
    let room = Room {
        watches: 3,
        watches_of_one: 2,
        spaces_in_one: 2,
        spaces_of_account: 3,
        spaces: 4,
    };
    let feed = with_room(&group, room).await;
    let both = [wanted(S1, Level::Sync), wanted(S2, Level::Sync)];
    let first = listens(&feed, 1, &both).await;
    let second = listens(&feed, 1, &[wanted(S1, Level::Sync)]).await;
    let third = feed.listen(who(ANNA, 1), &[], 0).await;
    assert_eq!(third.err(), Some(NoEar::TooMany));
    // one more in the watch, and one more in the account
    let third = first.want(&[wanted(S3, Level::Sync)]);
    assert_eq!(third, Err(NoEar::TooMany));
    drop(first);
    assert_eq!(feed.holds(), (0, 1));
    let another = listens(&feed, 2, &both).await;
    let one_more = second.want(&[wanted(S3, Level::Sync)]);
    assert_eq!(one_more, Err(NoEar::NotHere));
    // the server itself has room for three
    let berts = feed.listen(who(BERT, 3), &[], 0).await.unwrap();
    let full = feed.listen(who(BERT, 4), &[], 0).await;
    assert_eq!(full.err(), Some(NoEar::NotHere));
    drop((second, another, berts));
    assert_eq!(feed.holds(), (0, 0));
    listens(&feed, 1, &both).await;
}

/// The group was founded anew. Its numbers begin again, so nobody goes on with the old ones.
#[tokio::test]
async fn a_new_life_of_the_group_lets_go_of_everybody() {
    let group = Memory::new();
    group.found("the first life");
    let feed = server(&group).await;
    let ear = listens(&feed, 1, &[wanted(S1, Level::Live)]).await;
    group.found("the second life");
    group.head(ANNA, S1, 1);
    feed.round().await.unwrap();
    assert_eq!(ear.woken().await, Woken::News);
    assert_eq!(ear.take(), Err(LetGo));
    assert_eq!(ear.place(), Err(LetGo));
    let more = ear.want(&[wanted(S2, Level::Live)]);
    assert_eq!(more, Err(NoEar::NotHere));
    assert_eq!(feed.holds(), (0, 0));
}

#[tokio::test]
async fn a_feed_that_has_read_nothing_or_was_closed_takes_nobody() {
    let group = Memory::new();
    let feed = Feed::new(Arc::new(group), Room::STANDARD);
    let early = feed.listen(who(ANNA, 1), &[], 0).await;
    assert_eq!(early.err(), Some(NoEar::NotHere));
    feed.round().await.unwrap();
    let ear = listens(&feed, 1, &[]).await;
    feed.close();
    assert_eq!(ear.woken().await, Woken::Closing);
    let late = feed.listen(who(ANNA, 1), &[], 0).await;
    assert_eq!(late.err(), Some(NoEar::NotHere));
}

/// A copy that can lose its connection to the others.
struct Cut {
    group: Memory,
    copy: AtomicU8,
}

impl Cut {
    fn is(&self, copy: OwnCopy) {
        let copy = match copy {
            OwnCopy::UpToDate => 0,
            OwnCopy::Behind => 1,
            OwnCopy::NotKnown => 2,
        };
        self.copy.store(copy, Ordering::Relaxed);
    }
}

impl Source for Cut {
    fn copy(&self) -> OwnCopy {
        match self.copy.load(Ordering::Relaxed) {
            0 => OwnCopy::UpToDate,
            1 => OwnCopy::Behind,
            _ => OwnCopy::NotKnown,
        }
    }

    fn round(&self, since: Since) -> Coming<Round> {
        self.group.round(since)
    }

    fn pages(&self, wanted: Vec<Wanted>) -> Coming<Vec<Page>> {
        self.group.pages(wanted)
    }

    fn heads(
        &self,
        spaces: Vec<(AccountId, SpaceId)>,
    ) -> Coming<Vec<(SpaceId, Option<HeadNumber>)>> {
        self.group.heads(spaces)
    }
}

/// It would say "I am alive" for hours, and never that a file has changed.
#[tokio::test(start_paused = true)]
async fn a_server_that_is_cut_off_from_the_others_lets_go_of_the_devices() {
    let source = Arc::new(Cut {
        group: Memory::new(),
        copy: AtomicU8::new(0),
    });
    let feed = Feed::new(Arc::clone(&source) as Arc<dyn Source>, Room::STANDARD);
    let runs = tokio::spawn(Arc::clone(&feed).run());
    sleep(ROUND * 2).await;
    let ear = listens(&feed, 1, &[]).await;

    // while the others choose a new leader nobody is sent away
    source.is(OwnCopy::NotKnown);
    sleep(CUT_OFF / 2).await;
    assert!(ear.place().is_ok());
    // one that hears the others and is behind goes on, and takes nobody new
    source.is(OwnCopy::Behind);
    sleep(CUT_OFF * 3).await;
    assert!(ear.place().is_ok());
    let new = feed.listen(who(ANNA, 2), &[], 0).await;
    assert_eq!(new.err(), Some(NoEar::NotHere));

    source.is(OwnCopy::NotKnown);
    sleep(CUT_OFF + Duration::from_secs(1)).await;
    assert_eq!(ear.place(), Err(LetGo));
    let new = feed.listen(who(ANNA, 2), &[], 0).await;
    assert_eq!(new.err(), Some(NoEar::NotHere));

    // it hears the others again, and whoever comes is told what happened meanwhile
    source.is(OwnCopy::UpToDate);
    listens(&feed, 1, &[]).await;
    feed.close();
    runs.await.unwrap();
}

/// The rounds go on by themselves, and wake whoever listens.
#[tokio::test(start_paused = true)]
async fn a_change_wakes_the_device_within_a_moment() {
    let group = Memory::new();
    let feed = Feed::new(Arc::new(group.clone()), Room::STANDARD);
    let runs = tokio::spawn(Arc::clone(&feed).run());
    sleep(ROUND * 2).await;
    let ear = listens(&feed, 1, &[wanted(S1, Level::Live)]).await;
    // the calls of `want` above rang the bell already
    assert_eq!(ear.woken().await, Woken::News);
    group.head(ANNA, S1, 1);
    let began = Instant::now();
    assert_eq!(ear.woken().await, Woken::News);
    assert!(began.elapsed() <= ROUND * 2);
    assert_eq!(scopes(&ear.take().unwrap()), [Scope::Space(S1)]);
    feed.close();
    runs.await.unwrap();
}
