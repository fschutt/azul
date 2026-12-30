//! An account of a cluster of one's own gets another plan, and only what the operator has named changes.

use std::sync::Mutex;

use azlin_creds::Signer;
use azlin_keycert::Role;
use azlin_keys::Secret;
use azlin_orders::HexBytes;
use azlin_proto::placement::fixture;
use azlin_proto::placement::map::FreeAccount;
use azlin_proto::placement::sign::PublicKeys;
use azlin_proto::units::UnixSecs;

use super::super::payments_key::tests::{first_map, T0};
use super::*;

const DAY: i64 = 86_400;
const ANNA: AccountId = AccountId::from_bytes([0xa1; 16]);
const CARL: AccountId = AccountId::from_bytes([0xca; 16]);

fn at(second: i64) -> LeaderTime {
    LeaderTime::from_secs(second.unsigned_abs())
}

/// The payments key of the operator, and the map that names it.
fn cluster() -> (SeedSigner, ClusterMap) {
    let key = SeedSigner::generate(&mut OsEntropy).expect("a key");
    let mut map = first_map();
    let public = PublicKeys::from_signer(&key.public().to_bytes()).expect("a key of a map");
    map::name_payments_key(&mut map, &public, T0).expect("the first one");
    (key, map)
}

/// The day `days` after the first one, as the operator writes it.
fn day(days: i64) -> String {
    azlin_proto::time::ymd(T0 + days * DAY)
}

/// `azctl account set` without a value that changes something.
fn nothing_named() -> SetArgs {
    SetArgs {
        account: ANNA,
        kind: None,
        space: None,
        seats: None,
        until: None,
        yes: false,
        cluster: "eu1".to_string(),
    }
}

fn space(text: &str) -> Option<ByteSize> {
    Some(ByteSize::parse(text).expect("a size"))
}

/// The plan of an invitation: a team of five with 2 TB, for a hundred days.
fn invited() -> EntitlementClaims {
    EntitlementClaims {
        whom: EntitlementFor::who_shows(&Secret::from_bytes([1; 32])),
        kind: AccountKind::Team,
        seats: 5,
        quota: ByteCount::new(2_000_000_000_000),
        retention: Span::days(30),
        features: Features::empty(),
        period_until: Some(over_from(&day(100), T0).expect("a day")),
        state: EntitlementState::Active,
        regions_allowed: RegionSet::empty(),
        issued_at: DayStart::of(at(T0)),
        version: 1,
    }
}

/// The same plan, made out to Anna's account.
fn hers() -> EntitlementClaims {
    EntitlementClaims {
        whom: EntitlementFor::Account(ANNA),
        ..invited()
    }
}

fn signed(key: &SeedSigner, claims: EntitlementClaims) -> Vec<u8> {
    let paper = sign_entitlement(key, claims, &mut OsEntropy).expect("a paper");
    paper.encode().expect("bytes")
}

/// The storage with the row of one account.
struct Servers {
    anchors: AnchorSet,
    now: i64,
    has: Mutex<Option<Vec<u8>>>,
    /// What the servers say about the account when `has` is empty.
    without_a_paper: ItsPaper,
    /// Papers that somebody else brings while the operator thinks, one before each `put`.
    others: Mutex<Vec<Vec<u8>>>,
}

impl Servers {
    fn with(map: &ClusterMap, now: i64, has: Option<Vec<u8>>) -> Servers {
        Servers {
            anchors: payments_key::anchors_of(map, &[]),
            now,
            has: Mutex::new(has),
            without_a_paper: ItsPaper::NoAccount,
            others: Mutex::default(),
        }
    }

    fn claims(&self) -> EntitlementClaims {
        let has = self.has.lock().unwrap();
        let paper = SignedEntitlement::decode(has.as_ref().expect("a paper")).expect("it reads");
        paper.claims().clone()
    }
}

impl Storage for Servers {
    async fn put(&self, paper: Vec<u8>) -> Put {
        let mut has = self.has.lock().unwrap();
        if let Some(other) = self.others.lock().unwrap().pop() {
            *has = Some(other);
        }
        let brought = SignedEntitlement::decode(&paper).expect("a paper");
        let good = verify_entitlement(&brought, &self.anchors, at(self.now))
            .and_then(|good| good.for_account(ANNA));
        let good = match good {
            Ok(good) => good,
            Err(why) => return Put::Refused(why.to_string()),
        };
        if let Some(held) = has.as_ref() {
            let held = SignedEntitlement::decode(held).expect("a paper");
            let counts = verify_entitlement(&held, &self.anchors, at(self.now)).is_ok();
            let held = held.claims().version;
            if counts && good.version() < held {
                return Put::Higher(held);
            }
            if counts && good.version() == held {
                return Put::SameNumber;
            }
        }
        *has = Some(paper);
        Put::Has
    }
}

impl Accounts for Servers {
    async fn paper_of(&self, _: &AccountId) -> anyhow::Result<ItsPaper> {
        Ok(match self.has.lock().unwrap().clone() {
            Some(paper) => ItsPaper::Signed {
                entitlement: HexBytes(paper),
            },
            None => self.without_a_paper.clone(),
        })
    }
}

/// An operator who says `yes` or no to every question, and what he was asked.
struct Operator {
    says: bool,
    asked: Mutex<Vec<String>>,
}

impl Operator {
    fn who_says(says: bool) -> Operator {
        Operator {
            says,
            asked: Mutex::default(),
        }
    }

    fn questions(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

async fn set(
    map: &ClusterMap,
    args: &SetArgs,
    key: &SeedSigner,
    servers: &Servers,
    operator: &Operator,
) -> anyhow::Result<Done> {
    let asks = |question: &str| -> anyhow::Result<bool> {
        operator.asked.lock().unwrap().push(question.to_string());
        Ok(operator.says)
    };
    set_with(map, &[], args, key, servers, &asks, servers.now).await
}

/// RED when the operator cannot go on with an account whose last day has come. In a cluster of one's own nobody pays, so nobody but
/// him ever signs the next plan, and every account would end for good with the invitation it came with.
#[tokio::test]
async fn an_account_of_ones_own_cluster_goes_on_after_its_first_end() {
    let (key, map) = cluster();
    // a hundred and three days later: the plan of the invitation is over since two
    let now = T0 + 103 * DAY;
    let servers = Servers::with(&map, now, Some(signed(&key, invited())));
    let operator = Operator::who_says(true);
    let next_end = SetArgs {
        until: Some(Until::Day(day(400))),
        ..nothing_named()
    };
    let done = set(&map, &next_end, &key, &servers, &operator).await;
    let Done::Changed { before, now: gets } = done.expect("it goes on") else {
        panic!("nothing was changed");
    };
    let before = before.expect("the plan of the invitation");
    assert_eq!(before.last_day, Some(day(100)));
    assert_eq!(gets.last_day, Some(day(400)));

    // it is Anna's own now, one number higher, and all that was not named is as it was
    let held = servers.claims();
    let first = invited();
    assert_eq!(held.whom, EntitlementFor::Account(ANNA));
    assert_eq!(held.version, 2);
    assert_eq!(
        (held.kind, held.seats, held.quota, held.retention),
        (first.kind, first.seats, first.quota, first.retention)
    );
    // the last day counts, and the day after it does not
    let over = held.period_until.expect("an end").start();
    assert!(at(T0 + 400 * DAY) < over && over <= at(T0 + 401 * DAY));

    // and without an end at all
    let never = SetArgs {
        until: Some(Until::Never),
        ..nothing_named()
    };
    let done = set(&map, &never, &key, &servers, &operator).await;
    let done = done.expect("it has no end");
    assert!(text(&done, now).contains("no end"));
    assert_eq!(servers.claims().period_until, None);
    // He was asked once, for the invitation. The next plan is made out to Anna and takes nothing away.
    assert_eq!(operator.questions(), 1);
}

/// RED when a server shows the invitation of somebody else, with 10 TB, and the operator gives that to Anna without having seen it.
#[tokio::test]
async fn an_invitation_is_shown_because_it_does_not_say_whose_it_is() {
    let (key, map) = cluster();
    let of_somebody = EntitlementClaims {
        quota: ByteCount::new(10_000_000_000_000),
        ..invited()
    };
    let servers = Servers::with(&map, T0, Some(signed(&key, of_somebody.clone())));
    let operator = Operator::who_says(false);
    let never = SetArgs {
        until: Some(Until::Never),
        ..nothing_named()
    };
    let done = set(&map, &never, &key, &servers, &operator).await;
    assert_eq!(done.expect("a no is no error"), Done::Left);
    assert_eq!(servers.claims(), of_somebody);
    let asked = operator.asked.lock().unwrap().join("\n");
    assert!(asked.contains("10.0 TB"), "{asked}");
}

/// *Example:* `--space 4TB` for a team of five until the end of the year: the five and the last day stay.
#[tokio::test]
async fn only_what_is_named_changes() {
    let (key, map) = cluster();
    let servers = Servers::with(&map, T0, Some(signed(&key, hers())));
    let operator = Operator::who_says(false);
    let more = SetArgs {
        space: space("4TB"),
        ..nothing_named()
    };
    let done = set(&map, &more, &key, &servers, &operator).await;
    assert!(matches!(done, Ok(Done::Changed { .. })));
    let held = servers.claims();
    assert_eq!(held.quota, ByteCount::new(4_000_000_000_000));
    assert_eq!(held.period_until, invited().period_until);
    assert_eq!((held.kind, held.seats), (AccountKind::Team, 5));

    // the same once more, and a run that names nothing: no new paper
    for args in [more, nothing_named()] {
        let done = set(&map, &args, &key, &servers, &operator).await;
        assert!(matches!(done, Ok(Done::Same { .. })), "{args:?}");
        assert_eq!(servers.claims().version, 2);
    }
}

/// RED when an account loses something, and the operator reads it only afterwards.
#[tokio::test]
async fn an_account_loses_nothing_without_a_yes() {
    let (key, map) = cluster();
    let less = [
        (
            SetArgs {
                space: space("1TB"),
                ..nothing_named()
            },
            "less space",
        ),
        (
            SetArgs {
                seats: Some(4),
                ..nothing_named()
            },
            "fewer seats",
        ),
        (
            SetArgs {
                until: Some(Until::Day(day(99))),
                ..nothing_named()
            },
            "ends earlier",
        ),
    ];
    for (args, what) in less {
        let servers = Servers::with(&map, T0, Some(signed(&key, hers())));
        let operator = Operator::who_says(false);
        let done = set(&map, &args, &key, &servers, &operator).await;
        assert_eq!(done.expect("a no is no error"), Done::Left);
        assert_eq!(servers.claims(), hers(), "{what}");
        let asked = operator.asked.lock().unwrap().join("\n");
        assert!(asked.contains(what), "{asked}");
        assert!(
            asked.contains("2.0 TB"),
            "what it has now is missing: {asked}"
        );

        let operator = Operator::who_says(true);
        let done = set(&map, &args, &key, &servers, &operator).await;
        assert!(matches!(done, Ok(Done::Changed { .. })), "{what}");
        assert_eq!(operator.questions(), 1);
    }
    // an end where there was none is one that comes earlier
    let endless = EntitlementClaims {
        period_until: None,
        ..hers()
    };
    assert_eq!(gets_less(&endless, &hers()).len(), 1);
    assert!(gets_less(&hers(), &endless).is_empty());
}

/// RED when a run takes away what somebody else has just given. The number that is too low is the sign, and a higher one is no answer.
#[tokio::test]
async fn whoever_was_slower_looks_and_asks_again() {
    let (key, map) = cluster();
    let more = SetArgs {
        space: space("4TB"),
        ..nothing_named()
    };
    let ten_seats = || EntitlementClaims {
        seats: 10,
        version: 2,
        ..hers()
    };
    let raced = || {
        let servers = Servers::with(&map, T0, Some(signed(&key, hers())));
        *servers.others.lock().unwrap() = vec![signed(&key, ten_seats())];
        servers
    };

    let (servers, operator) = (raced(), Operator::who_says(true));
    let done = set(&map, &more, &key, &servers, &operator).await;
    assert!(matches!(done, Ok(Done::Changed { .. })));
    let asked = operator.asked.lock().unwrap().join("\n");
    assert!(asked.contains("Somebody else"), "{asked}");
    let held = servers.claims();
    assert_eq!(
        (held.seats, held.version),
        (10, 3),
        "the ten seats are gone"
    );
    assert_eq!(held.quota, ByteCount::new(4_000_000_000_000));

    let (servers, operator) = (raced(), Operator::who_says(false));
    let done = set(&map, &more, &key, &servers, &operator).await;
    assert_eq!(done.expect("a no is no error"), Done::Left);
    assert_eq!(servers.claims(), ten_seats());

    // `--yes` was said to another plan than the one that is there now
    let (servers, operator) = (raced(), Operator::who_says(true));
    let yes = SetArgs { yes: true, ..more };
    let done = set(&map, &yes, &key, &servers, &operator).await;
    assert!(done.is_err());
    assert_eq!(servers.claims(), ten_seats());
}

/// Somebody types a wrong number: the storage would open an account for nobody, so the operator hears that there is none.
#[tokio::test]
async fn an_account_that_nobody_knows_needs_a_whole_plan_and_a_yes() {
    let (key, map) = cluster();
    let servers = Servers::with(&map, T0, None);
    let operator = Operator::who_says(false);
    let more = SetArgs {
        space: space("4TB"),
        ..nothing_named()
    };
    assert!(set(&map, &more, &key, &servers, &operator).await.is_err());
    let whole = SetArgs {
        kind: Some(AccountKind::Family),
        seats: Some(4),
        until: Some(Until::Never),
        ..more
    };
    let done = set(&map, &whole, &key, &servers, &operator).await;
    assert_eq!(done.expect("a no is no error"), Done::Left);
    assert!(servers.has.lock().unwrap().is_none());

    let operator = Operator::who_says(true);
    let done = set(&map, &whole, &key, &servers, &operator).await;
    assert!(matches!(done, Ok(Done::Changed { before: None, .. })));
    assert_eq!(servers.claims().version, 1);
    let asked = operator.asked.lock().unwrap();
    assert!(asked[0].contains("knows no account"), "{asked:?}");

    // the account is there and never had a plan: the question must not say that nobody knows it
    let servers = Servers {
        without_a_paper: ItsPaper::None,
        ..Servers::with(&map, T0, None)
    };
    let free = ClusterMap {
        sign_up: SignUp::Free(FreeAccount {
            kind: AccountKind::Personal,
            bytes: 5_000_000_000,
            seats: 1,
        }),
        ..map.clone()
    };
    for (map, says) in [(&map, None), (&free, Some("5.0 GB and 1 seat"))] {
        let operator = Operator::who_says(false);
        let done = set(map, &whole, &key, &servers, &operator).await;
        assert_eq!(done.expect("a no is no error"), Done::Left);
        let asked = operator.asked.lock().unwrap();
        assert!(asked[0].contains("never had a plan"), "{asked:?}");
        assert_eq!(asked[0].contains("a free account has"), says.is_some());
        assert!(says.is_none_or(|says| asked[0].contains(says)), "{asked:?}");
    }
}

/// RED when a server can put a plan into the hands of the operator that nobody has signed, or one of somebody else.
#[tokio::test]
async fn a_server_that_shows_a_false_plan_changes_nothing() {
    let (key, map) = cluster();
    let operator = Operator::who_says(true);
    let until = SetArgs {
        until: Some(Until::Never),
        ..nothing_named()
    };
    let of_carl = signed(
        &key,
        EntitlementClaims {
            whom: EntitlementFor::Account(CARL),
            ..invited()
        },
    );
    let mut forged = signed(&key, invited());
    let last = forged.len() - 1;
    forged[last] ^= 1;
    for false_one in [of_carl, forged, b"no paper".to_vec()] {
        let servers = Servers::with(&map, T0, Some(false_one.clone()));
        let done = set(&map, &until, &key, &servers, &operator).await;
        assert!(done.is_err());
        assert_eq!(*servers.has.lock().unwrap(), Some(false_one));
    }
    assert_eq!(operator.questions(), 0);
}

/// A thief has signed himself the highest number. His plan is no beginning for the next one, and his number holds no other back.
#[tokio::test]
async fn a_plan_of_a_stolen_key_is_no_beginning() {
    let (key, map) = cluster();
    let thief = SeedSigner::generate(&mut OsEntropy).expect("a key");
    let his = signed(
        &thief,
        EntitlementClaims {
            quota: ByteCount::new(u64::MAX),
            version: u64::MAX,
            ..invited()
        },
    );
    let servers = Servers::with(&map, T0, Some(his));
    let operator = Operator::who_says(true);
    let more_seats = SetArgs {
        seats: Some(6),
        ..nothing_named()
    };
    let done = set(&map, &more_seats, &key, &servers, &operator).await;
    assert!(done.is_err(), "the space of the thief goes on");
    let whole = SetArgs {
        kind: Some(AccountKind::Team),
        space: space("2TB"),
        until: Some(Until::Day(day(100))),
        ..more_seats
    };
    let done = set(&map, &whole, &key, &servers, &operator).await;
    assert!(matches!(done, Ok(Done::Changed { .. })));
    let held = servers.claims();
    assert_eq!(held.quota, ByteCount::new(2_000_000_000_000));
    assert_eq!(held.version, 1);
}

/// RED when the operator goes on with a plan of 10 TB that a thief has signed. The map names the stolen key until its day, and the word of
/// the operator stands beside the map.
#[tokio::test]
async fn a_key_that_was_ended_counts_only_for_what_it_signed_before() {
    let (old, mut map) = cluster();
    let now = T0 + 3 * DAY;
    let new = SeedSigner::generate(&mut OsEntropy).expect("a key");
    let public = PublicKeys::from_signer(&new.public().to_bytes()).expect("a key of a map");
    map::name_payments_key(&mut map, &public, now).expect("the next one");
    let big = EntitlementClaims {
        quota: ByteCount::new(10_000_000_000_000),
        issued_at: DayStart::of(at(T0 + DAY)),
        version: 900,
        ..hers()
    };
    let never = SetArgs {
        until: Some(Until::Never),
        ..nothing_named()
    };
    for (stolen, counts) in [(T0 + DAY, false), (T0 + 2 * DAY, true)] {
        let by = fixture::map_key(1);
        let stolen = UnixSecs::new(stolen);
        let word = SignerRevocation::issue(Role::Payments, old.public().id(), stolen, &by);
        let ended = [word.expect("a word")];
        let servers = Servers {
            anchors: payments_key::anchors_of(&map, &ended),
            ..Servers::with(&map, now, Some(signed(&old, big.clone())))
        };
        let asks = |_: &str| -> anyhow::Result<bool> { Ok(true) };
        let done = set_with(&map, &ended, &never, &new, &servers, &asks, now).await;
        assert_eq!(done.is_ok(), counts);
        assert_eq!(servers.claims().version, if counts { 901 } else { 900 });
    }
}

#[test]
fn what_makes_no_plan_is_refused_before_anything_is_signed() {
    let has = Has::Counts(invited());
    let wrong = [
        SetArgs {
            seats: Some(0),
            ..nothing_named()
        },
        SetArgs {
            space: space("0"),
            ..nothing_named()
        },
        SetArgs {
            kind: Some(AccountKind::Personal),
            ..nothing_named()
        },
        SetArgs {
            until: Some(Until::Day(day(-1))),
            ..nothing_named()
        },
        SetArgs {
            until: Some(Until::Day("soon".to_string())),
            ..nothing_named()
        },
    ];
    for args in wrong {
        assert!(next_of(&has, &args, T0).is_err(), "{args:?}");
    }
    let highest = Has::Counts(EntitlementClaims {
        version: u64::MAX,
        ..invited()
    });
    assert!(next_of(&highest, &nothing_named(), T0).is_err());
}

/// Both sizes are "2.0 TB" in short, and the operator has to see which one is less.
#[test]
fn two_sizes_that_look_the_same_are_shown_in_bytes() {
    let of = |bytes: u64| Plan {
        space: ByteSize::new(bytes),
        ..plan_of(&invited())
    };
    let (had, gets) = (of(2_010_000_000_000), of(2_040_000_000_000));
    let shown = side_by_side(Some(&had), &gets, T0);
    assert!(shown.contains("2010000000000 bytes"), "{shown}");
    assert!(shown.contains("2040000000000 bytes"), "{shown}");
    let shown = side_by_side(Some(&had), &had, T0);
    assert!(shown.contains("2.0 TB"), "{shown}");
}
