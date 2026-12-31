//! A device that watches, against a node of its own: what it hears, what it never hears, and that it misses none.
//!
//! The clock of these tests stands still as long as somebody has work to do, and jumps to the next moment for which
//! somebody waits. So the 20 seconds between two signs of life take no time.

use std::sync::atomic::{AtomicU8, Ordering};

use azlin_keys::Epoch;
use azlin_proto::contract4::native::Status;
use azlin_regbase::{DeviceId, MemberId, PeerAddress, PeerId, PolicyEpoch, SmallText, UserGroupId};
use azlin_registry::canon::{from_slice, to_vec};
use azlin_registry::check::AccountSays;
use azlin_registry::dispatch::{Command, Stopped};
use azlin_registry::events::keys::KeyPeople;
use azlin_registry::events::{Audience, EventKind, EventSubject, LogSubject};
use azlin_registry::testkit::{signing_key, SeededEntropy};
use azlin_seams::ChainSeq;
use azlin_wire::ids::{HeadNumber, RequestId};
use azlin_wire::question::Question;
use azlin_wire::refuse::{Missing, Refusal, WhyWait};
use azlin_wire::values::Amount;
use azlin_wire::verbs::{KeyOwner, KeysAt, Level, SpaceSpan, Subject, WantedSpace};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

use super::*;
use crate::s3d::feed::test_source::{device, may_all, Memory};
use crate::s3d::feed::Feed;
use crate::s3d::native::allowed::May;
use crate::s3d::native::between::{Behind, Broke, Gone};
use crate::s3d::native::limits::Share;
use crate::s3d::native::names::Bucket;
use crate::s3d::native::test_bed::{part, Bed, ALICE, BOB, HOUR};

const S1: SpaceId = SpaceId::from_bytes([1; 16]);
const S2: SpaceId = SpaceId::from_bytes([2; 16]);
const S3: SpaceId = SpaceId::from_bytes([3; 16]);
/// Somebody lets her in, and no device of hers knows it yet.
const NEW: SpaceId = SpaceId::from_bytes([4; 16]);
/// All of them on the screen, so each change goes out at once.
const LIVE: [(SpaceId, Level); 3] = [(S1, Level::Live), (S2, Level::Live), (S3, Level::Live)];
const REQUEST: RequestId = RequestId::from_bytes([5; 16]);
const EVERYBODY: Audience = Audience::AllDevicesOfAccount;

/// Long enough for the feed to have seen everything.
const A_MOMENT: Duration = Duration::from_secs(1);
/// Longer than any test waits for something that comes.
const FOR_EVER: Duration = Duration::from_secs(600);

// ---- the device ----

/// The body of the question: what the device says, as long as it holds the other end.
struct Speaks {
    from: mpsc::UnboundedReceiver<Bytes>,
    rest: Bytes,
}

impl Body for Speaks {
    async fn next(&mut self, most: usize) -> Result<Option<Bytes>, Broke> {
        while self.rest.is_empty() {
            match self.from.recv().await {
                Some(bytes) => self.rest = bytes,
                None => return Ok(None),
            }
        }
        let piece = self.rest.split_to(most.min(self.rest.len()));
        Ok(Some(piece))
    }
}

const GOES_ON: u8 = 0;
const IN_THE_ORDINARY_WAY: u8 = 1;

/// The answer. A piece waits until the device has taken the one before it.
struct Hears {
    to: mpsc::Sender<Bytes>,
    status: Option<mpsc::Sender<Start>>,
    ended: Arc<AtomicU8>,
}

impl Out for Hears {
    async fn begin(&mut self, start: Start) -> Result<(), Gone> {
        let to = self.status.take().expect("an answer begins once");
        to.send(start).await.map_err(|_| Gone::Left)
    }

    async fn piece(&mut self, piece: Bytes) -> Result<(), Gone> {
        assert!(self.status.is_none() && !piece.is_empty());
        self.to.send(piece).await.map_err(|_| Gone::Left)
    }

    async fn left(&mut self) {
        self.to.closed().await;
    }

    fn end(&mut self) -> Result<(), Gone> {
        self.ended.store(IN_THE_ORDINARY_WAY, Ordering::Relaxed);
        Ok(())
    }
}

/// How a line ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
    /// The device comes again to the same server.
    InTheOrdinaryWay,
    /// It goes to another one.
    Cut,
}

/// What a device hears next.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Next {
    News(News),
    End(Ended),
}

impl Next {
    #[track_caller]
    fn news(self) -> News {
        match self {
            Next::News(news) => news,
            Next::End(ended) => panic!("the line ended: {ended:?}"),
        }
    }
}

/// A device on a connection of its own.
struct Phone {
    who: Who,
    guest: Arc<Guest>,
}

/// One watch of a device.
struct Line {
    says: mpsc::UnboundedSender<Bytes>,
    hears: mpsc::Receiver<Bytes>,
    ended: Arc<AtomicU8>,
    /// The place of the last piece of news. It is all that the device keeps when the line breaks.
    place: Option<Position>,
}

impl Phone {
    async fn new(bed: &Bed, number: u8) -> Phone {
        let (who, guest) = device(bed, ALICE, number).await;
        Phone {
            who,
            guest: Arc::new(guest),
        }
    }

    /// Asks to watch. `Err`: why it may not.
    async fn asks(&self, bed: &Bed, places: &[Position], first: usize) -> Result<Line, Refusal> {
        let ask = Watch {
            cursor: List::new(places.to_vec()).unwrap(),
            first: Amount::of(first as u64),
        };
        let (says, from) = mpsc::unbounded_channel();
        let (to, hears) = mpsc::channel(1);
        let (status, mut starts) = mpsc::channel(1);
        let ended = Arc::new(AtomicU8::new(GOES_ON));
        let mut body = Speaks {
            from,
            rest: Bytes::new(),
        };
        let mut out = Hears {
            to,
            status: Some(status),
            ended: Arc::clone(&ended),
        };
        let (verbs, guest) = (bed.verbs.clone(), Arc::clone(&self.guest));
        tokio::spawn(async move {
            let ask = Question::from(ask);
            verbs.answer(&guest, ask, &mut body, &mut out).await
        });
        let start = starts.recv().await.expect("an answer");
        let header = &start.bytes[azlin_proto::contract4::native::RESPONSE_PREFIX_BYTES..];
        let answered = Answered::<WatchAnswer>::decode(start.status, header).unwrap();
        match answered.to_check() {
            Answered::Refused(refusal) => Err(refusal),
            Answered::Done(answer) => {
                assert_eq!(start.status, Status::Ok);
                assert_eq!(answer.alive.get(), ALIVE.as_secs());
                Ok(Line {
                    says,
                    hears,
                    ended,
                    place: places.first().copied(),
                })
            }
        }
    }

    /// Watches these spaces, from this place on.
    async fn watches(
        &self,
        bed: &Bed,
        place: Option<Position>,
        spaces: &[(SpaceId, Level)],
    ) -> Line {
        let places = place.as_slice();
        let line = self.asks(bed, places, spaces.len()).await.unwrap();
        line.wants(spaces);
        line
    }
}

impl Line {
    fn says(&self, wish: Wish) {
        let wish = frame(&WatchWish { wish }).unwrap();
        self.says.send(Bytes::from(wish)).unwrap();
    }

    fn wants(&self, spaces: &[(SpaceId, Level)]) {
        let wanted = spaces.iter();
        let wanted = wanted.map(|&(space, level)| WantedSpace { space, level });
        let wanted = List::new(wanted.collect()).unwrap();
        self.says(Wish::Spaces { wanted });
    }

    /// What it hears next, a sign of life too.
    async fn next(&mut self) -> Next {
        let piece = timeout(FOR_EVER, self.hears.recv()).await;
        let Some(piece) = piece.expect("the line is silent") else {
            return Next::End(match self.ended.load(Ordering::Relaxed) {
                GOES_ON => Ended::Cut,
                _ => Ended::InTheOrdinaryWay,
            });
        };
        let (prefix, news) = piece.split_first_chunk().unwrap();
        assert_eq!(room::<WatchNews>(*prefix).unwrap(), news.len());
        let WatchNews { at, news } = WatchNews::read(news).unwrap();
        self.place = Some(at);
        Next::News(news)
    }

    /// What it hears next, without the signs of life.
    async fn news(&mut self) -> Next {
        loop {
            match self.next().await {
                Next::News(News::Alive) => {}
                other => return other,
            }
        }
    }

    /// Everything that it hears until it was told all up to this entry.
    async fn up_to(&mut self, index: LogIndex) -> Vec<News> {
        let mut heard = Vec::new();
        while self.place.is_none_or(|place| place.index < index) {
            match self.next().await.news() {
                News::Alive => {}
                news => heard.push(news),
            }
        }
        heard
    }

    /// Everything that it hears until the line ends.
    async fn to_the_end(&mut self) -> (Vec<News>, Ended) {
        let mut heard = Vec::new();
        loop {
            match self.news().await {
                Next::News(news) => heard.push(news),
                Next::End(ended) => return (heard, ended),
            }
        }
    }
}

// ---- the node ----

fn group(bed: &Bed) -> Memory {
    Memory(Arc::clone(&bed.desk.group))
}

/// A node whose feed runs.
async fn node() -> Bed {
    let bed = Bed::new();
    runs(&bed).await;
    bed
}

async fn runs(bed: &Bed) {
    tokio::spawn(Arc::clone(&bed.desk.feed).run());
    sleep(A_MOMENT).await;
}

fn head(space: SpaceId, number: u64) -> News {
    let number = HeadNumber::new(number).unwrap();
    News::HeadChanged { space, number }
}

fn waiting(count: u64) -> News {
    News::InboxItem {
        request: REQUEST,
        waiting: Amount::of(count),
    }
}

/// Each of `expected` was heard, and no other thing. Twice is allowed.
#[track_caller]
fn has_all(heard: &[News], expected: &[News]) {
    for news in expected {
        assert!(heard.contains(news), "{news:?} is missing: {heard:?}");
    }
    for news in heard {
        assert!(expected.contains(news), "{news:?} is too much: {heard:?}");
    }
}

/// Something of each kind happens in the account of Alice, and something in the one of Bob. What her devices are to hear of it.
fn a_busy_night(group: &Memory) -> Vec<News> {
    let policy = PolicyEpoch::new(4);
    let (seq, op) = (ChainSeq::new(12), SmallText::new("device_add").unwrap());
    let epoch = Epoch::new(2).unwrap();
    group.head(ALICE, S1, 3);
    group.head(ALICE, S1, 4);
    group.says(
        ALICE,
        EventKind::PolicyChanged,
        EventSubject::Policy(policy),
        EVERYBODY,
    );
    group.drops(ALICE, S3, REQUEST, 1);
    group.head(BOB, S2, 50);
    group.says(
        ALICE,
        EventKind::KeyEpoch,
        EventSubject::SpaceKey { space: S1, epoch },
        EVERYBODY,
    );
    group.head(ALICE, S2, 1);
    let entry = EventSubject::TeamLog {
        seq,
        op: op.clone(),
        subject: LogSubject::Account,
    };
    group.says(ALICE, EventKind::LogAppended, entry, EVERYBODY);
    group.drops(ALICE, S3, REQUEST, 2);
    let chain = EventSubject::Space(S2);
    group.says(ALICE, EventKind::LogAppended, chain, EVERYBODY);
    let let_in = EventSubject::LetIn(NEW);
    group.says(ALICE, EventKind::LogAppended, let_in, EVERYBODY);
    group.entry();
    vec![
        head(S1, 4),
        head(S2, 1),
        waiting(2),
        News::PolicyChanged { epoch: policy },
        News::KeyEpoch {
            of: KeyOwner::Space { space: S1 },
            epoch,
        },
        News::TeamLog {
            account: ALICE,
            seq,
            op,
            subject: Subject::Account,
        },
        News::SpaceLog { space: S2 },
        News::SpaceLog { space: NEW },
    ]
}

// ---- it misses none ----

/// The lid of the laptop goes down in the evening, and in the morning it asks with its place.
#[tokio::test(start_paused = true)]
async fn a_device_that_slept_misses_no_change() {
    let bed = node().await;
    let group = group(&bed);
    let laptop = Phone::new(&bed, 1).await;
    group.head(ALICE, S1, 1);
    sleep(A_MOMENT).await;
    let mut line = laptop.watches(&bed, None, &LIVE).await;
    line.next().await.news();
    sleep(A_MOMENT).await;
    let second = group.head(ALICE, S1, 2);
    has_all(&line.up_to(second).await, &[head(S1, 2)]);
    let place = line.place;
    drop(line);

    let night = a_busy_night(&group);
    sleep(FOR_EVER).await;
    let mut line = laptop.watches(&bed, place, &LIVE).await;
    has_all(&line.up_to(group.applied()).await, &night);

    // and from then on it hears what happens, as if it had never slept
    let third = group.head(ALICE, S2, 2);
    has_all(&line.up_to(third).await, &[head(S2, 2)]);
}

/// The line breaks after each number of pieces that there can be. What was not heard before is heard after.
#[tokio::test(start_paused = true)]
async fn a_line_that_breaks_at_any_moment_loses_no_change() {
    let bed = node().await;
    let group = group(&bed);
    let phone = Phone::new(&bed, 1).await;
    let mut line = phone.watches(&bed, None, &LIVE).await;
    line.up_to(group.applied()).await;
    let place = line.place;
    drop(line);
    let night = a_busy_night(&group);
    sleep(A_MOMENT).await;
    for breaks_after in 0..=night.len() + 2 {
        // the node has noticed that the lines before are gone
        sleep(ALIVE + A_MOMENT).await;
        let mut line = phone.watches(&bed, place, &LIVE).await;
        let mut heard = Vec::new();
        for _ in 0..breaks_after {
            match line.next().await.news() {
                News::Alive => {}
                news => heard.push(news),
            }
        }
        let kept = line.place;
        drop(line);
        let mut line = phone.watches(&bed, kept, &LIVE).await;
        heard.extend(line.up_to(group.applied()).await);
        has_all(&heard, &night);
    }
}

/// The server has no list of changes in memory that could be lost with it.
#[tokio::test(start_paused = true)]
async fn a_server_that_starts_again_loses_no_change() {
    let bed = node().await;
    let phone = Phone::new(&bed, 1).await;
    let mut line = phone.watches(&bed, None, &LIVE).await;
    line.up_to(group(&bed).applied()).await;
    let place = line.place;
    // two changes that this server has told nobody of
    bed.desk.feed.close();
    let (heard, ended) = line.to_the_end().await;
    assert_eq!((heard, ended), (Vec::new(), Ended::InTheOrdinaryWay));
    let night = a_busy_night(&group(&bed));

    let bed = bed.again();
    let phone = Phone::new(&bed, 1).await;
    assert!(phone.asks(&bed, place.as_slice(), 0).await.is_err());
    runs(&bed).await;
    let mut line = phone.watches(&bed, place, &LIVE).await;
    let heard = line.up_to(group(&bed).applied()).await;
    has_all(&heard, &night);
}

/// The place of a piece of news says what was told, and never more: the device has 3,000 spaces and named one so far.
#[tokio::test(start_paused = true)]
async fn the_place_does_not_move_before_all_spaces_are_named() {
    let bed = node().await;
    let group = group(&bed);
    let phone = Phone::new(&bed, 1).await;
    let mut line = phone.watches(&bed, None, &LIVE).await;
    line.up_to(group.applied()).await;
    let place = line.place;
    drop(line);
    let night = a_busy_night(&group);
    sleep(A_MOMENT).await;
    let mut line = phone.asks(&bed, place.as_slice(), 3).await.unwrap();
    line.wants(&LIVE[..1]);
    let mut heard = Vec::new();
    while !heard.contains(&head(S1, 4)) {
        heard.push(line.next().await.news());
        assert_eq!(line.place, place);
    }
    // the line breaks here: the place is the old one, so the next watch hears of the other two
    drop(line);
    let mut line = phone.watches(&bed, place, &LIVE).await;
    has_all(&line.up_to(group.applied()).await, &night);
}

// ---- what cannot be told is said ----

/// Three places from which this server cannot go on. It says so first, and what comes after that is told.
#[tokio::test(start_paused = true)]
async fn a_place_that_the_server_no_longer_has_is_told_as_read_everything_again() {
    let bed = node().await;
    let group = group(&bed);
    let phone = Phone::new(&bed, 1).await;
    let mut line = phone.watches(&bed, None, &LIVE).await;
    line.next().await.news();
    let of_the_first_life = line.place.unwrap();
    group.found("the second life");
    assert_eq!(line.news().await, Next::End(Ended::Cut));

    let mut line = phone.watches(&bed, None, &LIVE).await;
    line.up_to(group.applied()).await;
    let now = line.place.unwrap();
    assert_ne!(now.epoch, of_the_first_life.epoch);
    let ahead = Position {
        index: LogIndex::new(now.index.get() + 1_000),
        ..now
    };
    for place in [of_the_first_life, ahead] {
        let mut line = phone.watches(&bed, Some(place), &LIVE).await;
        assert_eq!(line.next().await, Next::News(News::Resync), "{place:?}");
        assert_eq!(line.place.unwrap().epoch, now.epoch);
        let number = group.applied().get();
        let next = group.head(ALICE, S1, number);
        has_all(&line.up_to(next).await, &[head(S1, number)]);
    }
}

/// More devices were taken out while the laptop slept than the account keeps rows of. It does not hear of the last thousand
/// only, as if that were all.
#[tokio::test(start_paused = true)]
async fn more_revocations_than_the_server_keeps_are_read_everything_again() {
    let bed = node().await;
    let group = group(&bed);
    let laptop = Phone::new(&bed, 1).await;
    let mut line = laptop.watches(&bed, None, &[]).await;
    line.next().await.news();
    let place = line.place;
    drop(line);
    for number in 0..=crate::s3d::feed::rows::ENDED_MOST {
        let mut id = [0xee; 16];
        id[..4].copy_from_slice(&number.to_be_bytes());
        let out = EventSubject::Device(DeviceId::from_bytes(id));
        group.says(ALICE, EventKind::Revoked, out, EVERYBODY);
    }
    sleep(A_MOMENT).await;
    let mut line = laptop.watches(&bed, place, &[]).await;
    assert_eq!(line.news().await, Next::News(News::Resync));
    let heard = line.up_to(group.applied()).await;
    let revoked = |news: &News| matches!(news, News::Revoked { .. });
    assert!(heard.iter().all(revoked));
    assert_eq!(heard.len(), crate::s3d::feed::rows::ENDED_MOST as usize);
}

/// "I cannot read it" ends the line, and the device goes to another server with its place. It is never silence.
#[tokio::test(start_paused = true)]
async fn a_change_that_cannot_be_read_cuts_the_line() {
    let bed = node().await;
    let group = group(&bed);
    let phone = Phone::new(&bed, 1).await;
    let mut line = phone.watches(&bed, None, &LIVE).await;
    line.up_to(group.applied()).await;
    let place = line.place;
    let policy = EventSubject::Policy(PolicyEpoch::new(1));
    group.0.with_db(|db| {
        // before the feed has looked: the clock of the test stands still
        let broken = "create trigger broken after insert on feed begin update feed set news = x'00' where scope = new.scope and same = new.same; end";
        db.conn.execute(broken, []).unwrap();
    });
    group.says(ALICE, EventKind::PolicyChanged, policy, EVERYBODY);
    assert_eq!(line.news().await, Next::End(Ended::Cut));
    assert_eq!(line.place, place);
}

// ---- whoever is removed ----

/// The change of 12:01 is not told to somebody who was taken out at noon, on a line that has been open since the morning.
#[tokio::test(start_paused = true)]
async fn whoever_is_removed_hears_no_further_change_on_an_open_line() {
    let bed = node().await;
    let group = group(&bed);
    let (bobs, annas) = (Phone::new(&bed, 1).await, Phone::new(&bed, 2).await);
    let mut line = bobs.watches(&bed, None, &LIVE).await;
    let mut other = annas.watches(&bed, None, &LIVE).await;
    let first = group.head(ALICE, S1, 1);
    for line in [&mut line, &mut other] {
        has_all(&line.up_to(first).await, &[head(S1, 1)]);
    }

    let out = May::Revoked(WhatRevoked::Device);
    bed.desk.around().rights.insert(bobs.who.member, out);
    let policy = EventSubject::Policy(PolicyEpoch::new(1));
    group.says(ALICE, EventKind::PolicyChanged, policy, EVERYBODY);
    group.head(ALICE, S1, 2);
    group.head(ALICE, S2, 1);
    let device = bobs.who.device.unwrap();
    let what = azlin_wire::verbs::Ended::Device { device };
    let last = [News::Revoked { what }];
    let (heard, ended) = line.to_the_end().await;
    has_all(&heard, &last);
    assert_eq!(ended, Ended::InTheOrdinaryWay);
    // and he may not begin again, with whatever place
    for place in [None, line.place] {
        let again = bobs.asks(&bed, place.as_slice(), 0).await;
        assert!(matches!(again.err(), Some(Refusal::Revoked(_))));
    }
    let heard = other.up_to(group.applied()).await;
    let epoch = PolicyEpoch::new(1);
    let all = [head(S1, 2), head(S2, 1), News::PolicyChanged { epoch }];
    has_all(&heard, &all);
}

/// Also when nothing changes: the line does not stay open until the next change.
#[tokio::test(start_paused = true)]
async fn whoever_is_removed_loses_the_line_within_a_sign_of_life() {
    let bed = node().await;
    let phone = Phone::new(&bed, 1).await;
    let mut line = phone.watches(&bed, None, &LIVE).await;
    line.next().await.news();
    let removed = Instant::now();
    let member = phone.who.member;
    let out = May::Revoked(WhatRevoked::Member);
    bed.desk.around().rights.insert(member, out);
    let (heard, ended) = line.to_the_end().await;
    let what = azlin_wire::verbs::Ended::Member { member };
    assert_eq!(heard, [News::Revoked { what }]);
    assert_eq!(ended, Ended::InTheOrdinaryWay);
    assert!(removed.elapsed() <= ALIVE);
}

/// The news were read from the database, the device takes them slowly, and in between its person is removed. The right is asked
/// before each piece, so only what was on its way already still gets there.
#[tokio::test(start_paused = true)]
async fn whoever_is_removed_in_the_middle_of_the_news_does_not_hear_the_rest() {
    let bed = node().await;
    let group = group(&bed);
    let phone = Phone::new(&bed, 1).await;
    let spaces: Vec<(SpaceId, Level)> = (10..20)
        .map(|number| (SpaceId::from_bytes([number; 16]), Level::Live))
        .collect();
    let mut line = phone.watches(&bed, None, &spaces).await;
    line.next().await.news();
    for (space, _) in &spaces {
        group.head(ALICE, *space, 1);
    }
    // ten pieces are read, and the first ones wait for the device
    sleep(A_MOMENT).await;
    let out = May::Revoked(WhatRevoked::Member);
    bed.desk.around().rights.insert(phone.who.member, out);
    let (mut heard, _) = line.to_the_end().await;
    assert!(matches!(heard.pop(), Some(News::Revoked { .. })));
    // one lies in the line, and one waits behind it
    assert!(heard.len() <= 2, "{heard:?}");
}

/// Bob is taken out of one space and stays in the account. That is the last thing that he hears of it, and the rest goes on.
#[tokio::test(start_paused = true)]
async fn whoever_leaves_one_space_goes_on_hearing_of_the_others() {
    let bed = node().await;
    let group = group(&bed);
    let phone = Phone::new(&bed, 1).await;
    let mut line = phone.watches(&bed, None, &LIVE).await;
    line.up_to(group.applied()).await;
    let out = (phone.who.member, S1);
    bed.desk.around().out_of.insert(out);
    let epoch = Epoch::new(2).unwrap();
    let (is_out, his) = (EventSubject::Space(S1), Audience::MemberDevices(out.0));
    group.says(ALICE, EventKind::Revoked, is_out, his);
    group.head(ALICE, S1, 1);
    group.drops(ALICE, S1, REQUEST, 1);
    let key = EventSubject::SpaceKey { space: S1, epoch };
    group.says(ALICE, EventKind::KeyEpoch, key, EVERYBODY);
    let chain = EventSubject::Space(S1);
    group.says(ALICE, EventKind::LogAppended, chain, EVERYBODY);
    let last = group.head(ALICE, S2, 1);
    let is_out = News::SpaceLog { space: S1 };
    let heard = line.up_to(last).await;
    has_all(&heard, &[is_out.clone(), head(S2, 1)]);
    let times = heard.iter().filter(|news| **news == is_out).count();
    assert_eq!(times, 1);

    // somebody lets him in again, and he hears of the space at the next change
    bed.desk.around().out_of.remove(&out);
    let last = group.head(ALICE, S1, 2);
    has_all(&line.up_to(last).await, &[head(S1, 2)]);
}

/// Two people have S1 on the screen when somebody calls a key of it damaged. The laptop of Alice's company may bring another key and hears that
/// somebody waits for one. The phone belongs to a guest, who cannot, and it hears of the space and nothing of this word.
#[tokio::test(start_paused = true)]
async fn a_device_that_may_not_give_the_key_hears_nothing_of_whoever_waits() {
    let bed = node().await;
    let group = group(&bed);
    let (laptop, phone) = (Phone::new(&bed, 1).await, Phone::new(&bed, 2).await);
    let guest = may_all(BOB);
    bed.desk.around().rights.insert(phone.who.member, guest);
    let mut laptop = laptop.watches(&bed, None, &LIVE).await;
    let mut phone = phone.watches(&bed, None, &LIVE).await;
    let at = KeysAt::Space { space: S1 };
    let everybody = Audience::AllDevicesOfAccount;
    for from in [KeyPeople::Readers(S1), KeyPeople::Managers(S1)] {
        let waits = EventSubject::KeyAwaited { at, from };
        group.says(ALICE, EventKind::KeyAwaited, waits, everybody);
    }
    let last = group.head(ALICE, S1, 1);
    let heard = laptop.up_to(last).await;
    has_all(&heard, &[News::KeyAwaited { at }, head(S1, 1)]);
    let heard = phone.up_to(last).await;
    has_all(&heard, &[head(S1, 1)]);
}

/// A group gets another key, and the phone belongs to somebody who is not in it. It hears of the rules of the account, which hold for everybody, and
/// nothing of the group.
#[tokio::test(start_paused = true)]
async fn whoever_is_not_in_a_group_hears_nothing_of_its_keys() {
    let bed = node().await;
    let group = group(&bed);
    let phone = Phone::new(&bed, 1).await;
    let mut line = phone.watches(&bed, None, &LIVE).await;
    let key = EventSubject::GroupKey {
        group: UserGroupId::from_bytes([4; 16]),
        epoch: Epoch::new(2).unwrap(),
    };
    group.says(ALICE, EventKind::KeyEpoch, key, EVERYBODY);
    let epoch = PolicyEpoch::new(4);
    let rules = EventSubject::Policy(epoch);
    let last = group.says(ALICE, EventKind::PolicyChanged, rules, EVERYBODY);
    let heard = line.up_to(last).await;
    has_all(&heard, &[News::PolicyChanged { epoch }]);
}

/// Bob's laptop sleeps while somebody seals him the key that he missed. RED when it has to ask by itself to find the key.
#[tokio::test(start_paused = true)]
async fn a_key_that_came_in_the_night_is_told_in_the_morning_and_to_nobody_else() {
    let bed = node().await;
    let group = group(&bed);
    let (laptop, other) = (Phone::new(&bed, 1).await, Phone::new(&bed, 2).await);
    let mut line = laptop.watches(&bed, None, &LIVE).await;
    let mut others = other.watches(&bed, None, &LIVE).await;
    line.up_to(group.applied()).await;
    let place = line.place;
    drop(line);
    let at = KeysAt::Account { account: ALICE };
    let to = KeyPeople::Person(laptop.who.member);
    let comes = EventSubject::KeyArrived { at, to };
    let last = group.says(ALICE, EventKind::KeyArrived, comes, to.audience());
    let mut line = laptop.watches(&bed, place, &LIVE).await;
    let heard = line.up_to(last).await;
    has_all(&heard, &[News::KeyArrived { at }]);
    has_all(&others.up_to(last).await, &[]);
}

/// The credential of a device counts for some hours. Then the line ends in the ordinary way, and nothing was missed.
#[tokio::test(start_paused = true)]
async fn a_credential_that_runs_out_ends_the_line_in_the_ordinary_way() {
    let bed = node().await;
    let phone = Phone::new(&bed, 1).await;
    let mut line = phone.watches(&bed, None, &LIVE).await;
    line.next().await.news();
    bed.desk.around().now += HOUR;
    group(&bed).head(ALICE, S1, 1);
    let ended = line.to_the_end().await;
    assert_eq!(ended, (Vec::new(), Ended::InTheOrdinaryWay));
}

// ---- a slow device ----

/// One device takes no piece for an hour. The other one hears each change within a moment, and the memory does not
/// grow. Then the slow one hears where things stand now, and not each step on the way.
#[tokio::test(start_paused = true)]
async fn a_slow_device_holds_up_nobody_and_does_not_fill_the_memory() {
    let bed = node().await;
    let group = group(&bed);
    let (slow, quick) = (Phone::new(&bed, 1).await, Phone::new(&bed, 2).await);
    let mut slow = slow.watches(&bed, None, &LIVE).await;
    let mut quick = quick.watches(&bed, None, &LIVE).await;
    sleep(A_MOMENT).await;
    let steps = 200;
    for number in 1..=steps {
        let began = Instant::now();
        group.head(ALICE, S1, number);
        let last = group.head(ALICE, S2, number);
        let heard = quick.up_to(last).await;
        assert!(heard.contains(&head(S1, number)), "{heard:?}");
        assert!(heard.contains(&head(S2, number)), "{heard:?}");
        assert!(began.elapsed() <= A_MOMENT, "{:?}", began.elapsed());
    }
    let (marks, _) = bed.desk.feed.holds();
    assert!(marks <= 3, "{marks} marks");
    let heard = slow.up_to(group.applied()).await;
    for space in [S1, S2] {
        assert!(heard.contains(&head(space, steps)), "{heard:?}");
    }
    assert!(heard.len() < 10, "{heard:?}");
}

/// A device that takes nothing does not keep the server from stopping.
#[tokio::test(start_paused = true)]
async fn a_server_that_stops_does_not_wait_for_a_slow_device() {
    let bed = node().await;
    let group = group(&bed);
    let phone = Phone::new(&bed, 1).await;
    let line = phone.watches(&bed, None, &LIVE).await;
    for number in 1..=5 {
        group.head(ALICE, S1, number);
        group.head(ALICE, S2, number);
        sleep(A_MOMENT).await;
    }
    let feed: &Arc<Feed> = &bed.desk.feed;
    assert!(feed.holds().1 > 0);
    feed.close();
    sleep(A_MOMENT).await;
    assert_eq!(feed.holds(), (0, 0));
    drop(line);
}

// ---- what somebody hears, and when ----

/// What takes a right away goes out before the files, also when it happened after them.
#[tokio::test(start_paused = true)]
async fn what_is_about_safety_goes_out_first() {
    let bed = node().await;
    let group = group(&bed);
    let phone = Phone::new(&bed, 1).await;
    let mut line = phone.watches(&bed, None, &LIVE).await;
    line.up_to(group.applied()).await;
    let place = line.place;
    drop(line);
    for space in [S1, S2, S3] {
        group.head(ALICE, space, 1);
    }
    let member = MemberId::from_bytes([9; 16]);
    let out = EventSubject::Member(member);
    group.says(ALICE, EventKind::Revoked, out, EVERYBODY);
    sleep(A_MOMENT).await;
    let mut line = phone.watches(&bed, place, &LIVE).await;
    let what = azlin_wire::verbs::Ended::Member { member };
    assert_eq!(line.news().await.news(), News::Revoked { what });
}

/// A space that is not on the screen was changed 50 times in 10 seconds. That is a few pieces of news, and the last one has
/// the newest number.
#[tokio::test(start_paused = true)]
async fn a_space_that_is_not_on_the_screen_makes_one_piece_of_news_every_few_seconds() {
    let bed = node().await;
    let group = group(&bed);
    let phone = Phone::new(&bed, 1).await;
    let mut line = phone.watches(&bed, None, &[(S1, Level::Sync)]).await;
    line.up_to(group.applied()).await;
    let writes = async {
        for number in 1..=50 {
            group.head(ALICE, S1, number);
            sleep(Duration::from_millis(200)).await;
        }
        group.applied()
    };
    let hears = async {
        let mut heard = Vec::new();
        while heard.last() != Some(&head(S1, 50)) {
            heard.push(line.news().await.news());
        }
        heard
    };
    let (_, heard) = tokio::join!(writes, hears);
    assert!((2..=4).contains(&heard.len()), "{heard:?}");
}

/// Where a phone answers is for the other devices of its person, and only as long as it counts.
#[tokio::test(start_paused = true)]
async fn an_address_goes_to_the_other_devices_as_long_as_it_counts() {
    let bed = node().await;
    let group = group(&bed);
    let phone = Phone::new(&bed, 1).await;
    let now = bed.desk.around().now;
    let mut random = SeededEntropy::new(9);
    let mut address = |device: u8, until: u64| {
        let peer = PeerId::from_bytes([device; 32]);
        let device = DeviceId::from_bytes([device; 16]);
        let until = LeaderTime::from_secs(until);
        PeerAddress::sign(device, peer, until, &signing_key(1), &mut random).unwrap()
    };
    let (own, its) = (address(1, now + 600), address(2, now + 600));
    let old = address(3, now);
    let of_another = address(4, now + 600);
    let mut line = phone.watches(&bed, None, &[]).await;
    line.up_to(group.applied()).await;
    let hers = Audience::MemberDevices(phone.who.member);
    let others = Audience::MemberDevices(MemberId::from_bytes([9; 16]));
    for (address, audience) in [
        (own, hers),
        (its.clone(), hers),
        (old, hers),
        (of_another, others),
    ] {
        let subject = EventSubject::Peer(address);
        group.says(ALICE, EventKind::PeerOnline, subject, audience);
    }
    let heard = line.up_to(group.applied()).await;
    has_all(&heard, &[News::PeerOnline { address: its }]);
}

/// The packs that somebody sends before his head: a device with the space on the screen fetches them in advance.
#[tokio::test(start_paused = true)]
async fn whoever_has_the_space_on_the_screen_hears_of_the_packs_before_the_head() {
    let bed = node().await;
    let group = group(&bed);
    let phone = Phone::new(&bed, 1).await;
    let both = [(S1, Level::Live), (S2, Level::Sync)];
    let mut line = phone.watches(&bed, None, &both).await;
    line.up_to(group.applied()).await;
    let name = part("log/1");
    group.object(ALICE, S1, &name);
    let last = group.object(ALICE, S2, &name);
    let names = List::new(vec![name]).unwrap();
    let written = News::ObjectsWritten { space: S1, names };
    let heard = line.news().await.news();
    assert_eq!(heard, written);
    has_all(&line.up_to(last).await, &[]);

    // and nobody who may not read there
    let out = (phone.who.member, S1);
    bed.desk.around().out_of.insert(out);
    let name = part("log/2");
    let last = group.object(ALICE, S1, &name);
    has_all(&line.up_to(last).await, &[]);
}

#[tokio::test(start_paused = true)]
async fn a_line_without_news_says_that_it_is_alive() {
    let bed = node().await;
    let phone = Phone::new(&bed, 1).await;
    let mut line = phone.watches(&bed, None, &LIVE).await;
    line.next().await.news();
    for _ in 0..5 {
        let began = Instant::now();
        assert_eq!(line.next().await, Next::News(News::Alive));
        assert!(began.elapsed() <= ALIVE);
    }
}

// ---- comparing ----

/// The device does not know what it missed. It sends hashes over its list, and hears which parts of it are not the same.
#[tokio::test(start_paused = true)]
async fn a_device_that_compares_its_list_hears_which_parts_have_changed() {
    let bed = node().await;
    let group = group(&bed);
    let phone = Phone::new(&bed, 1).await;
    for (space, number) in [(S1, 3), (S2, 8)] {
        group.head(ALICE, space, number);
    }
    sleep(A_MOMENT).await;
    let mut line = phone.watches(&bed, None, &LIVE).await;
    let part = |connection: &[u8; 64], space, number| SpaceRange {
        from: space,
        to: space,
        fingerprint: SpaceRange::fingerprint_of(connection, [(space, HeadNumber::new(number))]),
    };
    // S2 has another head than the device knows, and S3 has none at all, which the device knows
    let here = phone.guest.exporter();
    let here = here.as_bytes();
    let ranges = vec![part(here, S1, 3), part(here, S2, 7), part(here, S3, 0)];
    let ranges = List::new(ranges).unwrap();
    line.says(Wish::Compare { ranges });
    let only = |space| News::Differ {
        spans: List::new(vec![SpaceSpan {
            from: space,
            to: space,
        }])
        .unwrap(),
    };
    assert_eq!(line.news().await.news(), only(S2));

    // a space that he may not read any more is not in the list of the node either
    let out = (phone.who.member, S1);
    bed.desk.around().out_of.insert(out);
    let ranges = vec![part(here, S1, 3), part(here, S2, 8)];
    let ranges = List::new(ranges).unwrap();
    line.says(Wish::Compare { ranges });
    assert_eq!(line.news().await.news(), only(S1));

    // hashes that were made for another connection say nothing here
    let ranges = List::new(vec![part(&[7; 64], S2, 8)]).unwrap();
    line.says(Wish::Compare { ranges });
    assert_eq!(line.news().await.news(), only(S2));
}

// ---- what a device sends ----

/// The network tears a wish wherever it likes.
#[tokio::test(start_paused = true)]
async fn a_wish_that_comes_in_single_bytes_is_read() {
    let bed = node().await;
    let group = group(&bed);
    let phone = Phone::new(&bed, 1).await;
    let mut line = phone.asks(&bed, &[], 3).await.unwrap();
    for part in LIVE.chunks(1) {
        let wanted = part.iter();
        let wanted = wanted.map(|&(space, level)| WantedSpace { space, level });
        let wanted = List::new(wanted.collect()).unwrap();
        let wish = Wish::Spaces { wanted };
        for byte in frame(&WatchWish { wish }).unwrap() {
            line.says.send(Bytes::copy_from_slice(&[byte])).unwrap();
        }
    }
    sleep(A_MOMENT).await;
    let last = group.head(ALICE, S3, 1);
    has_all(&line.up_to(last).await, &[head(S3, 1)]);
}

/// A length that no wish has, bytes that are none, and one space with two levels. The line is cut before any more is kept.
#[tokio::test(start_paused = true)]
async fn what_is_no_wish_cuts_the_line() {
    let bed = node().await;
    let phone = Phone::new(&bed, 1).await;
    let too_long = vec![0xff; 4];
    let no_wish = [&4_u32.to_be_bytes()[..], &[0xff; 4]].concat();
    let space = S1;
    let twice = [Level::Live, Level::Off].map(|level| WantedSpace { space, level });
    let wanted = List::new(twice.to_vec()).unwrap();
    let wish = Wish::Spaces { wanted };
    let contradicts_itself = frame(&WatchWish { wish }).unwrap();
    for bytes in [too_long, no_wish, contradicts_itself] {
        let mut line = phone.asks(&bed, &[], 0).await.unwrap();
        line.says.send(Bytes::from(bytes)).unwrap();
        let ended = line.to_the_end().await;
        assert_eq!(ended, (Vec::new(), Ended::Cut));
    }
}

/// A device that has said all it wants ends its half of the stream. It goes on hearing.
#[tokio::test(start_paused = true)]
async fn a_device_that_says_no_more_goes_on_hearing() {
    let bed = node().await;
    let group = group(&bed);
    let phone = Phone::new(&bed, 1).await;
    let mut line = phone.watches(&bed, None, &LIVE).await;
    let (closed, _) = mpsc::unbounded_channel();
    line.says = closed;
    sleep(A_MOMENT).await;
    let last = group.head(ALICE, S1, 1);
    has_all(&line.up_to(last).await, &[head(S1, 1)]);
}

/// Each line costs memory, so a device has a few and no more. One that ends makes room.
#[tokio::test(start_paused = true)]
async fn a_device_has_a_few_lines_at_a_time() {
    let bed = node().await;
    let phone = Phone::new(&bed, 1).await;
    let mut lines = Vec::new();
    for _ in 0..crate::s3d::feed::Room::STANDARD.watches_of_one {
        lines.push(phone.asks(&bed, &[], 0).await.unwrap());
    }
    match phone.asks(&bed, &[], 0).await.err() {
        Some(Refusal::RetryAfter(told)) => assert_eq!(told.why, WhyWait::Questions),
        other => panic!("{other:?}"),
    }
    lines.pop();
    // the node notices it when it says something next
    sleep(ALIVE + A_MOMENT).await;
    assert!(phone.asks(&bed, &[], 0).await.is_ok());
}

/// A company with thousands of devices gets a fifth of the streams of a server at most, however many of them ask. RED
/// without the place in `Talk`.
#[tokio::test(start_paused = true)]
async fn one_customer_does_not_take_all_streams_of_news() {
    let bed = node().await;
    let share = Share::Of(Bucket::of(&ALICE));
    let mut others: Vec<_> = std::iter::from_fn(|| bed.desk.fair.watch(&share).ok()).collect();
    assert!(others.len() > 1_000, "{}", others.len());
    let phone = Phone::new(&bed, 1).await;
    let refused = phone.asks(&bed, &[], 0).await.err();
    let status = refused.map(|refused| refused.status());
    assert_eq!(status, Some(Status::Overloaded), "another server has room");

    // another customer notices nothing of it
    let (who, guest) = device(&bed, BOB, 2).await;
    let guest = Arc::new(guest);
    let bobs = Phone { who, guest };
    assert!(bobs.asks(&bed, &[], 0).await.is_ok());

    others.pop();
    let line = phone.asks(&bed, &[], 0).await.unwrap();
    assert!(bed.desk.fair.watch(&share).is_err(), "it has the last one");
    drop(line);
    // the node notices it when it says something next
    sleep(ALIVE + A_MOMENT).await;
    assert!(bed.desk.fair.watch(&share).is_ok());
}

/// A mail server is an app, and it watches the spaces that it was let into. Whoever has shown no credential hears nothing.
#[tokio::test(start_paused = true)]
async fn an_app_watches_and_a_stranger_does_not() {
    let bed = node().await;
    let who = Phone::new(&bed, 1).await.who;
    let stranger = Phone {
        who,
        guest: Arc::new(bed.stranger().0),
    };
    let refused = stranger.asks(&bed, &[], 0).await.err();
    assert!(matches!(refused, Some(Refusal::Forbidden(_))));
    assert_eq!(bed.desk.feed.holds(), (0, 0));
    let app = Phone {
        who,
        guest: Arc::new(bed.alice().await),
    };
    assert!(app.asks(&bed, &[], 0).await.is_ok());
}

// ---- push_register ----

fn reach(way: Way) -> Says {
    Says(WatchCmd::Reach {
        account: ALICE,
        member: MemberId::from_bytes([5; 16]),
        device: DeviceId::from_bytes([7; 16]),
        way,
    })
}

/// The order that the metadata group gets is the one that the device meant.
#[test]
fn what_a_device_says_about_its_ways_reaches_the_registry() {
    let token = SealedBlob::from_slice(&[3; 1_500]).unwrap();
    for way in [Way::Push(token), Way::NoPush, Way::NoPeer] {
        let Says(meant) = reach(way.clone());
        let Ok(RaftRequest::Registry { order, objects, .. }) = reach(way).request() else {
            panic!("another entry");
        };
        assert!(objects.is_none());
        let order: Command = from_slice(&order).unwrap();
        assert!(matches!(order, Command::Watch(said) if said == meant));
    }
}

#[test]
fn each_answer_of_the_registry_has_a_word_for_the_device() {
    let said = |answer: Answer| {
        Says::done(RaftResponse::Registry {
            answer: to_vec(&answer),
            objects: None,
        })
    };
    let bad = || Refused::Bad(Bad::NotAllowed { field: "address" });
    assert_eq!(said(Answer::Watch(WatchReply::Kept)), Ok(()));
    for (why, refused) in [
        (
            NoReach::Revoked,
            Refused::Revoked(WhatRevoked::Device, Read::NotKnown(Why::NoAnswer)),
        ),
        (NoReach::NoDevice, Refused::OutOfScope),
        (NoReach::NotActive, Refused::OutOfScope),
        (NoReach::OfAnother, bad()),
        (NoReach::NotSigned, bad()),
        (NoReach::Over, bad()),
        (NoReach::TooLong, bad()),
    ] {
        let answer = Answer::Watch(WatchReply::Refused(why));
        assert_eq!(said(answer), Err(refused), "{why:?}");
    }
    for (stopped, refused) in [
        (Stopped::Account(AccountSays::Closed), Refused::Shut),
        (Stopped::NoSuchAccount, Refused::Missing(Missing::Person)),
    ] {
        assert_eq!(said(Answer::Stopped(stopped)), Err(refused));
    }
}
