use azlin_creds::{verify_entitlement, Canonical, SignedEntitlement, Signer};
use azlin_keys::{Secret, Span};
use azlin_regbase::{
    AccountId, AccountKind, AnchorSet, DayStart, DocumentKey, EntitlementState, Features,
    KeyWindow, LeaderTime, RegionId, RegionSet,
};
use azlin_seams::ByteCount;
use azlin_token::pay_asks::Paper;

use super::*;

const T: i64 = 1_767_100_000;

fn now() -> UnixSecs<WorkerClock> {
    UnixSecs::new(T)
}

fn today() -> LeaderTime {
    LeaderTime::from_secs(T.unsigned_abs())
}

fn shared(byte: u8, whom: For) -> SharedKey {
    SharedKey::parse(&b64(&[byte; 32]), whom).unwrap()
}

/// The keys of the function, and a list with the payments key as the map names it.
fn keys() -> (Keys, AnchorSet) {
    let key = DocumentKey::generate(&mut OsEntropy).unwrap();
    let secret = b64(key.secret().as_slice());
    let settings = Settings::these(&[
        ("PAYMENTS_KEY", &secret),
        ("OWED_KEY", &b64(&[1; 32])),
        ("INVITE_KEY", &b64(&[2; 32])),
    ]);
    let keys = Keys::of(&settings).ok().unwrap();
    let anchors = AnchorSet {
        payments: vec![KeyWindow {
            public: keys.payments.public(),
            not_before: LeaderTime::from_secs(0),
            not_after: None,
            revoked_from: None,
        }],
        ..AnchorSet::empty()
    };
    (keys, anchors)
}

fn claims(whom: EntitlementFor) -> EntitlementClaims {
    EntitlementClaims {
        whom,
        kind: AccountKind::Personal,
        seats: 1,
        quota: ByteCount::gib(500),
        retention: Span::days(14),
        features: Features::empty(),
        period_until: DayStart::of(today()).plus_days(Span::days(30)),
        state: EntitlementState::Active,
        regions_allowed: RegionSet::new(vec![RegionId::new(1)]).unwrap(),
        issued_at: DayStart::of(today()),
        version: 1,
    }
}

const ANNA: AccountId = AccountId::from_bytes([10; 16]);

fn anna() -> EntitlementFor {
    EntitlementFor::Account(ANNA)
}

/// The secret in the link of an invitation.
fn link() -> Secret<32> {
    Secret::from_bytes([3; 32])
}

fn guest() -> EntitlementFor {
    EntitlementFor::who_shows(&link())
}

fn paper(whom: EntitlementFor, owed: &SharedKey) -> Paper {
    let claims = b64(&claims(whom).canonical_bytes().unwrap());
    Paper {
        account: "0a".to_string(),
        version: 1,
        seal: owed.seal(&claims),
        claims,
    }
}

fn ask(papers: Vec<Paper>) -> String {
    serde_json::to_string(&ToSign::Owed { papers }).unwrap()
}

fn invitation(whom: EntitlementFor, at: i64, key: &SharedKey) -> String {
    let bytes = claims(whom).canonical_bytes().unwrap();
    let made = Invitation::new(UnixSecs::new(at), &bytes, key);
    serde_json::to_string(&ToSign::Invitation(made)).unwrap()
}

/// The sentence that the caller gets.
fn refused(done: Result<Signed, Wrong>) -> String {
    match done {
        Err(Refused(why)) => why,
        Err(Failed(why)) => panic!("{why}"),
        Ok(_) => panic!("it was signed"),
    }
}

/// What the function signs is what the servers of the storage take.
#[test]
fn a_sealed_paper_comes_back_signed_by_the_payments_key() {
    let (keys, anchors) = keys();
    let owed = shared(1, For::Owed);
    let signed = keys
        .sign(&ask(vec![paper(anna(), &owed); 2]), now())
        .ok()
        .unwrap();
    assert_eq!(signed.papers.len(), 2);
    for text in signed.papers {
        let paper = SignedEntitlement::decode(&b64_decode(&text).unwrap()).unwrap();
        let good = verify_entitlement(&paper, &anchors, today()).expect("the servers take it");
        let hers = good.for_account(ANNA).expect("it is for Anna");
        assert_eq!(*hers.claims(), claims(anna()));
    }
    let invited = invitation(guest(), T, &shared(2, For::Invite));
    let signed = keys.sign(&invited, now()).ok().unwrap();
    let paper = SignedEntitlement::decode(&b64_decode(&signed.papers[0]).unwrap()).unwrap();
    let good = verify_entitlement(&paper, &anchors, today()).expect("the servers take it");
    let taken = good.for_secret(&link(), today()).expect("she has the link");
    assert_eq!(*taken.claims(), claims(guest()));
}

/// `pay.settle` cannot make an invitation, the operator cannot give an account more, and nobody else gets anything signed.
#[test]
fn each_key_opens_its_own_kind_of_paper() {
    let (keys, _) = keys();
    let (owed, invite) = (shared(1, For::Owed), shared(2, For::Invite));
    let mut changed = paper(anna(), &owed);
    changed.claims = paper(guest(), &owed).claims;
    for (what, ask) in [
        (
            "a guest under the seal of a payment",
            ask(vec![paper(guest(), &owed)]),
        ),
        (
            "an account under the seal of the operator",
            invitation(anna(), T, &invite),
        ),
        (
            "another key",
            ask(vec![paper(anna(), &shared(3, For::Owed))]),
        ),
        (
            "the key of another step",
            ask(vec![paper(anna(), &shared(2, For::Owed))]),
        ),
        ("other words under the seal", ask(vec![changed.clone()])),
        (
            "one bad one among good ones",
            ask(vec![paper(anna(), &owed), changed]),
        ),
        ("an old invitation", invitation(guest(), T - 3_600, &invite)),
        (
            "too many",
            ask(vec![paper(anna(), &owed); MOST_PAPERS as usize + 1]),
        ),
        ("no paper", "{}".to_string()),
        ("no JSON", "?".to_string()),
    ] {
        assert!(!refused(keys.sign(&ask, now())).is_empty(), "{what}");
    }
}

#[test]
fn a_missing_key_is_named_and_a_bad_one_is_not_shown() {
    let settings = Settings::these(&[("PAYMENTS_KEY", "c2VjcmV0"), ("OWED_KEY", &b64(&[1; 32]))]);
    let Err(Failed(why)) = Keys::of(&settings) else {
        panic!("it has six bytes");
    };
    assert!(
        why.contains("PAYMENTS_KEY") && !why.contains("c2VjcmV0"),
        "{why}"
    );
}
