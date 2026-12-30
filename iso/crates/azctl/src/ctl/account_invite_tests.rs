//! An invitation is a link that works, or no link.

use std::sync::Mutex;

use azlin_client::first::AzlinText;
use azlin_creds::{verify_entitlement, EntitlementError, SignedEntitlement, Signer};
use azlin_proto::placement::sign::PublicKeys;
use azlin_proto::units::{UnixSecs, WorkerClock};
use azlin_proto::{b64, b64_decode};
use azlin_regbase::{AnchorSet, KeyWindow};
use azlin_token::pay_asks::{SharedKey, Signed};
use serde_json::{json, Value};

use super::super::payments_key::tests::{first_map, T0};
use super::*;

const DAY: i64 = 86_400;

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

/// A team of five with 2 TB for a hundred days.
fn team() -> InviteArgs {
    InviteArgs {
        kind: AccountKind::Team,
        space: ByteSize::parse("2TB").expect("a size"),
        seats: 5,
        until: azlin_proto::time::ymd(T0 + 100 * DAY),
        site: None,
        key_file: None,
        cluster: "eu1".to_string(),
    }
}

/// The servers of the storage. They believe the payments key.
struct Servers {
    anchors: AnchorSet,
    /// What they say instead of looking at the paper.
    says: Option<Put>,
    has: Mutex<Vec<SignedEntitlement>>,
}

impl Servers {
    fn that_trust(key: &SeedSigner) -> Servers {
        let window = KeyWindow {
            public: key.public(),
            not_before: at(T0),
            not_after: None,
            revoked_from: None,
        };
        Servers {
            anchors: AnchorSet {
                payments: vec![window],
                ..AnchorSet::empty()
            },
            says: None,
            has: Mutex::default(),
        }
    }
}

impl Storage for Servers {
    async fn put(&self, paper: Vec<u8>) -> Put {
        if let Some(said) = &self.says {
            return said.clone();
        }
        let paper = SignedEntitlement::decode(&paper).expect("a paper");
        match verify_entitlement(&paper, &self.anchors, at(T0)) {
            Ok(good) if good.waits().is_some() => {
                self.has.lock().unwrap().push(paper);
                Put::Has
            }
            Ok(_) => Put::Refused("it is for an account".to_string()),
            Err(why) => Put::Refused(why.to_string()),
        }
    }
}

/// RED when the link of an invitation does not open the plan that the operator has signed. A new cluster takes nobody without one,
/// so nobody could ever open its first account.
#[tokio::test]
async fn the_first_person_comes_in_with_an_invitation() {
    let (key, map) = cluster();
    let servers = Servers::that_trust(&key);
    let here: Signs<'_, LiveSite> = Signs::Here(&key);
    let invited = invite_with(&map, &team(), &here, &servers, T0)
        .await
        .expect("an invitation");
    assert!(!invited.qr.is_empty(), "the link is too long for a picture");
    assert!(text(&invited).contains(&invited.link));

    // Anna has the link and nothing else
    let Ok(AzlinText::Invited(link)) = AzlinText::read(&invited.link) else {
        panic!("{}", invited.link);
    };
    assert_eq!(link.storage.server(), map.servers[0].udp[0]);
    assert_eq!(link.storage.root(), map.root);
    // her app writes the first rules of the account, before a server tells it the plan
    assert_eq!(link.kind, AccountKind::Team);
    let held = servers.has.lock().unwrap().remove(0);
    let shows = |secret: [u8; 32], now: i64| {
        let genuine = verify_entitlement(&held, &servers.anchors, at(now)).expect("a good paper");
        let shown = genuine.for_secret(&Secret::from_bytes(secret), at(now));
        shown.map(|plan| plan.claims().clone())
    };
    let secret = *link.secret.bytes();
    let plan = shows(secret, T0).expect("it is her plan");
    assert_eq!((plan.kind, plan.seats), (AccountKind::Team, 5));
    assert_eq!(plan.quota, ByteCount::new(2_000_000_000_000));
    // the last day counts, and the day after it does not
    assert!(shows(secret, T0 + 100 * DAY).is_ok());
    let after = shows(secret, T0 + 101 * DAY).expect_err("it is over");
    assert_eq!(after, EntitlementError::Over);
    let other = shows([0; 32], T0).expect_err("somebody guesses");
    assert_eq!(other, EntitlementError::ForSomebodyElse);
}

/// RED when somebody gets a link that opens nothing, because the storage did not take the paper.
#[tokio::test]
async fn a_link_is_shown_only_when_the_storage_has_the_invitation() {
    let (key, map) = cluster();
    let here: Signs<'_, LiveSite> = Signs::Here(&key);
    let mut servers = Servers::that_trust(&key);
    for said in [
        Put::Refused("no".to_string()),
        Put::NoAnswer("nobody is there".to_string()),
        Put::SameNumber,
        Put::Higher(2),
    ] {
        servers.says = Some(said);
        let done = invite_with(&map, &team(), &here, &servers, T0).await;
        let why = done.err().expect("no link").to_string();
        assert!(!why.contains("invite="), "{why}");
    }
    // the storage believes another key
    let another = SeedSigner::generate(&mut OsEntropy).expect("a key");
    let servers = Servers::that_trust(&another);
    let done = invite_with(&map, &team(), &here, &servers, T0).await;
    assert!(done.is_err());
}

/// A payments site that signs invitations, as `pay.sign` does.
struct Payments {
    signer: SeedSigner,
    invite: SharedKey,
    /// How many seats it signs, whatever it was asked for.
    seats: Option<u32>,
}

impl Site for Payments {
    async fn call(&self, name: &str, input: &Value) -> anyhow::Result<Value> {
        assert_eq!(name, "pay.sign");
        let ask = input["ask"].as_str().expect("an ask");
        let ToSign::Invitation(Invitation { at, claims, seal }) = serde_json::from_str(ask)? else {
            panic!("{ask}");
        };
        assert!(self.invite.fits(&Invitation::text(at, &claims), &seal));
        let mut claims = EntitlementClaims::decode_payload(&b64_decode(&claims).expect("base64"))?;
        claims.seats = self.seats.unwrap_or(claims.seats);
        let signed = sign_entitlement(&self.signer, claims, &mut OsEntropy)?;
        let papers = vec![b64(&signed.encode()?)];
        Ok(json!({ "answer": serde_json::to_string(&Signed { papers })? }))
    }
}

/// An invitation by a payments site that signs so many seats, and how many papers the storage has then.
async fn by_a_site(seats: Option<u32>) -> (anyhow::Result<Invited>, usize) {
    let (signer, map) = cluster();
    let servers = Servers::that_trust(&signer);
    let shared = || SharedKey::parse(&b64(&[1; 32]), For::Invite).expect("a key");
    let site = Payments {
        signer,
        invite: shared(),
        seats,
    };
    let key = shared();
    let clock = || UnixSecs::<WorkerClock>::new(T0);
    let there = Signs::There(Desk {
        site: &site,
        key: &key,
        clock: &clock,
    });
    let invited = invite_with(&map, &team(), &there, &servers, T0).await;
    let papers = servers.has.lock().unwrap().len();
    (invited, papers)
}

/// Whoever has a payments site keeps the key there, and this computer never has it.
#[tokio::test]
async fn a_payments_site_signs_an_invitation() {
    let (invited, papers) = by_a_site(None).await;
    assert!(invited.is_ok());
    assert_eq!(papers, 1);
}

/// RED when the operator reads "5 seats" and sends a link that gives one: the site is of another version, and its paper is good.
#[tokio::test]
async fn a_site_that_signs_something_else_makes_no_link() {
    let (invited, papers) = by_a_site(Some(1)).await;
    assert!(invited.is_err());
    assert_eq!(
        papers, 0,
        "the storage has an invitation that nobody asked for"
    );
}

#[test]
fn a_plan_has_room_people_and_a_last_day() {
    let of = |args: &InviteArgs| {
        claims_of(
            args,
            EntitlementFor::who_shows(&Secret::from_bytes([1; 32])),
            T0,
        )
    };
    let until = |until: &str| InviteArgs {
        until: until.to_string(),
        ..team()
    };
    for wrong in [
        InviteArgs { seats: 0, ..team() },
        InviteArgs {
            space: ByteSize::parse("0").expect("a size"),
            ..team()
        },
        until(&azlin_proto::time::ymd(T0 - DAY)),
        until("next year"),
        until(""),
    ] {
        assert!(of(&wrong).is_err(), "{wrong:?}");
    }
    // a plan for this one day
    let today = of(&until(&azlin_proto::time::ymd(T0))).expect("it is not over");
    let tomorrow = DayStart::of(at(T0 + DAY));
    assert_eq!(today.period_until, Some(tomorrow));
}
