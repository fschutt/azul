use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use azlin_proto::contract4::native::{LimitId, Status};
use azlin_proto::units::ByteSize;
use azlin_regbase::AccountId;
use tokio::task::JoinSet;

use super::super::answer::Told;
use super::pace::Rate;
use super::*;

const NO_RATES: Rates = Rates {
    questions: Rate::NoLimit,
    bytes: Rate::NoLimit,
};

fn customer(number: u8) -> Share {
    Share::Of(bucket(number))
}

fn bucket(number: u8) -> Bucket {
    Bucket::of(&AccountId::from_bytes([number; 16]))
}

fn node(places: usize) -> Arc<Fair> {
    let all = at_least_one(places);
    let sizes = Sizes {
        questions: all,
        bodies: all,
        connections: all,
        watches: all,
    };
    Arc::new(Fair::new(sizes, NO_RATES))
}

fn status(refused: Refused) -> Status {
    match refused.told() {
        Told::Refusal(refusal, _) => refusal.status(),
        Told::Nothing => panic!("the client hears nothing"),
    }
}

/// What a customer got while a node was busy.
#[derive(Debug, Clone, Copy, Default)]
struct Got {
    done: u32,
    told: u32,
    /// The longest time that an upload stood in the line.
    waited: Duration,
}

type Log = Arc<Mutex<HashMap<Share, Got>>>;

/// One connection that uploads one object after the other, as an app does that has much to send. How long each takes
/// comes from `seed` and not from a clock or from the system.
async fn uploads(fair: Arc<Fair>, who: Share, log: Log, mut seed: u64) {
    loop {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let start = Instant::now();
        let turn = fair.turn(&who, Way::In).await;
        let waited = start.elapsed();
        match turn {
            Ok(turn) => {
                tokio::time::sleep(Duration::from_millis(500 + (seed >> 33) % 1_000)).await;
                drop(turn);
                let mut log = log.lock().unwrap();
                let got = log.entry(who.clone()).or_default();
                got.done += 1;
                got.waited = got.waited.max(waited);
            }
            Err(refused) => {
                assert!(matches!(refused, Refused::TooFast { .. } | Refused::Busy));
                log.lock().unwrap().entry(who.clone()).or_default().told += 1;
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

/// Lets each customer upload over so many connections for a minute.
async fn a_minute(fair: &Arc<Fair>, customers: &[(u8, u64)]) -> Vec<Got> {
    let log = Log::default();
    let mut all = JoinSet::new();
    for (number, connections) in customers {
        for connection in 0..*connections {
            let seed = (u64::from(*number) << 32) | connection;
            all.spawn(uploads(
                Arc::clone(fair),
                customer(*number),
                Arc::clone(&log),
                seed,
            ));
        }
    }
    tokio::time::sleep(Duration::from_secs(60)).await;
    all.shutdown().await;
    let log = log.lock().unwrap();
    customers
        .iter()
        .map(|(number, _)| log.get(&customer(*number)).copied().unwrap_or_default())
        .collect()
}

/// A customer with a thousand connections sends as much as the node takes. Another one has a single connection, and
/// each of his uploads begins at once. RED with one line for all, where he stands behind a thousand others.
#[tokio::test(start_paused = true)]
async fn one_customer_does_not_starve_another() {
    let fair = node(8);
    let got = a_minute(&fair, &[(1, 1_000), (2, 1)]).await;
    let [greedy, other] = got[..] else {
        panic!("{got:?}");
    };
    assert_eq!(other.waited, Duration::ZERO, "{other:?}");
    assert_eq!(other.told, 0);
    // 60 seconds, and one upload takes a second on average
    assert!((50..=75).contains(&other.done), "{other:?}");
    // the greedy one is not switched off: he has a half of the eight places
    assert!((200..=280).contains(&greedy.done), "{greedy:?}");
    // and whoever of his got no place heard it
    assert!(greedy.told > 0);
    // nobody holds anything after the minute
    assert_eq!(fair.load(), Load::Free);
    assert_eq!(fair.bodies_in.free(), 8);
}

/// Two customers with much to send: 400 connections against 40. RED when a connection counts and not its customer.
#[tokio::test(start_paused = true)]
async fn many_connections_bring_no_larger_share() {
    let got = a_minute(&node(12), &[(1, 400), (2, 40)]).await;
    let [many, few] = got[..] else {
        panic!("{got:?}");
    };
    assert!(few.done > 200, "{few:?}");
    assert!(many.done * 10 <= few.done * 11, "{many:?} {few:?}");
}

/// Eleven greedy ones for eight places. RED when somebody among them gets nothing for a minute.
#[tokio::test(start_paused = true)]
async fn with_more_customers_than_places_each_gets_his_turn() {
    let customers: Vec<(u8, u64)> = (1..=11).map(|number| (number, 50)).collect();
    let got = a_minute(&node(8), &customers).await;
    for each in &got {
        assert!(each.done >= 20, "{got:?}");
    }
}

/// RED when the visitors of a public link use up what its owner needs for his own work.
#[test]
fn the_visitors_of_a_link_do_not_lock_out_its_owner() {
    let fair = node(8);
    let visitors = Share::VisitorsOf(bucket(1));
    let many: Vec<Seat> = std::iter::from_fn(|| fair.enter(&visitors, Moves::Bytes).ok()).collect();
    assert_eq!(many.len(), 4);
    drop(fair.enter(&customer(1), Moves::Bytes).unwrap());

    let fair = Fair::new(Sizes::of(ByteSize::gib(8), &door()), Rates::STANDARD);
    fair.charge(&visitors, ByteSize::tib(1));
    assert!(fair.enter(&visitors, Moves::Bytes).is_err());
    drop(fair.enter(&customer(1), Moves::Bytes).unwrap());
}

fn door() -> settings::Limits {
    settings::Limits::for_memory(ByteSize::gib(8))
}

/// Each limit ends in an answer, and it is the one of the table in the protocol where that has a row for it.
#[tokio::test(start_paused = true)]
async fn whoever_reaches_a_limit_hears_it() {
    let fair = node(2);
    let (own, other, third) = (customer(1), customer(2), customer(3));

    let _seats = [
        fair.enter(&own, Moves::Little).unwrap(),
        fair.enter(&other, Moves::Little).unwrap(),
    ];
    let again = Err(Refused::TooFast { seconds: 1 });
    assert_eq!(fair.enter(&own, Moves::Little).map(drop), again);
    let elsewhere = Err(Refused::Busy);
    assert_eq!(fair.enter(&third, Moves::Little).map(drop), elsewhere);

    for way in [Way::In, Way::Out] {
        let _turns = [
            fair.turn(&own, way).await.unwrap(),
            fair.turn(&other, way).await.unwrap(),
        ];
        assert_eq!(fair.turn(&own, way).await.map(drop), again);
        assert_eq!(fair.turn(&third, way).await.map(drop), elsewhere);
    }

    let _connected = [
        fair.connect(&bucket(1)).unwrap(),
        fair.connect(&bucket(2)).unwrap(),
    ];
    let _watching = [fair.watch(&own).unwrap(), fair.watch(&other).unwrap()];
    for (limit, refused) in [
        (
            LimitId::ConnectionsPerNode,
            fair.connect(&bucket(3)).unwrap_err(),
        ),
        (
            LimitId::WatchStreamsPerNode,
            fair.watch(&third).unwrap_err(),
        ),
    ] {
        assert_eq!(limit.at_limit(), Some(status(refused)), "{limit:?}");
    }
    // whoever has his share of the connections of this node is sent on as well
    assert_eq!(fair.connect(&bucket(1)).map(drop), elsewhere);
    assert_eq!(fair.watch(&own).map(drop), elsewhere);
}

/// RED when somebody who asks too fast is told a time after which he is refused again, or when the refused question
/// keeps its place.
#[tokio::test(start_paused = true)]
async fn whoever_asks_too_fast_hears_how_long_to_wait() {
    let rates = Rates {
        questions: Rate::InASecond(2),
        bytes: Rate::InASecond(1_000),
    };
    let fair = Fair::new(Sizes::of(ByteSize::gib(8), &door()), rates);
    let who = customer(1);
    for _ in 0..8 {
        drop(fair.enter(&who, Moves::Little).unwrap());
    }
    let too_fast = fair.enter(&who, Moves::Little).map(drop);
    assert_eq!(too_fast, Err(Refused::TooFast { seconds: 1 }));
    assert_eq!(fair.questions.held_by(&who), 0);
    tokio::time::sleep(Duration::from_secs(1)).await;
    drop(fair.enter(&who, Moves::Little).unwrap());

    fair.charge(&who, ByteSize::new(9_500));
    let too_much = fair.enter(&who, Moves::Bytes).map(drop);
    assert_eq!(too_much, Err(Refused::TooFast { seconds: 6 }));
    tokio::time::sleep(Duration::from_secs(6)).await;
    drop(fair.enter(&who, Moves::Bytes).unwrap());
}

/// RED when an upload that runs is hidden from the clients that choose a node.
#[tokio::test(start_paused = true)]
async fn a_client_sees_how_busy_the_node_is() {
    let fair = node(8);
    assert_eq!(fair.load(), Load::Free);
    let mut turns = Vec::new();
    for number in 1..=4 {
        turns.push(fair.turn(&customer(number), Way::In).await.unwrap());
    }
    assert_eq!(fair.load(), Load::Free);
    turns.push(fair.turn(&customer(5), Way::In).await.unwrap());
    assert_eq!(fair.load(), Load::Busy);
    for number in 6..=8 {
        turns.push(fair.turn(&customer(number), Way::In).await.unwrap());
    }
    assert_eq!(fair.load(), Load::Full);
    // reading goes on
    drop(fair.turn(&customer(9), Way::Out).await.unwrap());
    turns.clear();
    assert_eq!(fair.load(), Load::Free);
}

/// RED when a small server takes as many bodies as a large one, or when a number of the table is passed.
#[test]
fn the_sizes_follow_the_memory() {
    let of = |memory: ByteSize| Sizes::of(memory, &settings::Limits::for_memory(memory));
    let small = of(ByteSize::gib(4));
    assert_eq!(small.bodies.get(), 64);
    assert_eq!(small.questions.get(), 1_024);
    let large = of(ByteSize::gib(64));
    assert_eq!(large.bodies.get(), 256);
    assert_eq!(large.questions.get(), 16_384);
    let watches = u64::try_from(large.watches.get()).unwrap();
    assert_eq!(watches, WATCH_STREAMS_PER_NODE);
    // even without memory it serves somebody
    let none = of(ByteSize::ZERO);
    assert_eq!((none.bodies.get(), none.questions.get()), (8, 256));
}
