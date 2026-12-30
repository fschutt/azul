//! Whether the right of whoever asked is the one that his order needs.

use azlin_contract::native::Right;
use azlin_keys::Span;
use azlin_regbase::{
    AccountId, AccountKind, AccountRole, AnchorSet, DayStart, DeviceId, EntitlementState, Features,
    LeaderTime, RegionSet, SealedBlob, SignedBytes, SpaceId,
};
use azlin_seams::ByteCount;

use super::support::{entry, CHECKS};
use crate::account::{
    AccountOutcome, AccountRefusal, EntitlementError, EntitlementFacts, EntitlementPut,
    EntitlementVerifier,
};
use crate::check::tests::bed::{
    account, device, elsewhere, is_yes, member, Bed, ANNA, BOB, CARL, DIARY, GUEST, PHOTOS,
};
use crate::check::{About, Asker, May, Places, Reach, Whether, Yes};
use crate::digest::registry_digest;
use crate::dispatch::requests::{RequestsCmd, Upload};
use crate::dispatch::watch::{WatchCmd, Way};
use crate::dispatch::{apply_batch, Answer, By, Checks, Command, Entry, Kind, Sender, Stopped};
use crate::error::Invariant;
use crate::rows::MemberState;
use crate::share_rows::example::coming;
use crate::space_rows::{SpaceFact, SpaceRowOf};
use crate::store::Change;
use crate::testkit::Fixture;

/// Every right there is.
fn rights() -> impl Iterator<Item = Right> {
    Right::ALL.iter().copied()
}

fn asks(asker: Asker, right: Right) -> Whether {
    Whether {
        asker,
        right,
        about: About::Account,
    }
}

fn yes(owner: AccountId, space: Option<SpaceId>) -> Yes {
    Yes {
        owner: Some(owner),
        space,
        places: Places::default(),
    }
}

/// The laptop of `n` says how it is woken.
fn is_woken(n: u8) -> Command {
    Command::Watch(WatchCmd::Reach {
        account: account(),
        member: member(n),
        device: device(n),
        way: Way::Push(SealedBlob::from_slice(&[7; 40]).expect("a short blob")),
    })
}

/// A file for a file request of Anna's account.
fn upload() -> Command {
    Command::Requests(RequestsCmd::Upload(Upload {
        account: account(),
        coming: coming(1, 100, None),
        sender: None,
    }))
}

fn stopped(rule: &'static str) -> Answer {
    Answer::Stopped(Stopped::Contradiction(Invariant::new(rule).into()))
}

/// Example: a program that may read a folder sends the question "may I read?" and the order "let Mallory in"
/// with it. Its server has a fault and passes both on.
#[test]
fn an_order_comes_with_its_own_right_and_with_no_other() {
    for kind in Kind::ALL {
        for right in rights() {
            let whether = asks(Asker::Stranger, right);
            let yes = Yes {
                owner: None,
                space: None,
                places: Places::default(),
            };
            let by = By::Asked {
                whether: &whether,
                yes: &yes,
            };
            let allowed = match kind.sender() {
                Sender::People(needs, _) => needs == right,
                Sender::Service(_) => right == Right::Service,
                Sender::Cluster(_) => false,
            };
            let heard = by.may_send(*kind);
            assert_eq!(heard.is_ok(), allowed, "{kind:?} with {right:?}");
        }
        // without anybody who asks: the leader's own work, and the papers that he has in his tables
        let alone = match kind.sender() {
            Sender::People(..) => false,
            Sender::Service(_) | Sender::Cluster(_) => true,
        };
        assert_eq!(By::Cluster.may_send(*kind).is_ok(), alone, "{kind:?}");
    }
}

#[test]
fn an_order_is_in_the_name_of_whoever_asked() {
    let bed = Bed::new();
    let bob = Asker::Known(Box::new(bed.known(BOB)));
    let whether = asks(bob, Right::Own);
    let yes = yes(account(), None);
    let by = By::Asked {
        whether: &whether,
        yes: &yes,
    };
    assert_eq!(by.may_give(&is_woken(BOB)), Ok(()));
    let refused = Err(Invariant::new("not_its_sender"));
    assert_eq!(by.may_give(&is_woken(CARL)), refused);
    // another device of the same person is another one too
    let phone = Command::Watch(WatchCmd::Reach {
        account: account(),
        member: member(BOB),
        device: DeviceId::from_bytes([0x77; 16]),
        way: Way::NoPush,
    });
    assert_eq!(by.may_give(&phone), refused);
}

#[test]
fn an_order_stays_in_the_account_and_in_the_space_of_the_right() {
    let whether = asks(Asker::Stranger, Right::Drop);
    let upload = upload();
    let into = |space| {
        [Change::PutSpaceRow(SpaceRowOf {
            account: account(),
            fact: SpaceFact::Root(space),
        })]
    };
    let photos = yes(account(), Some(PHOTOS));
    let by = By::Asked {
        whether: &whether,
        yes: &photos,
    };
    assert_eq!(by.may_give(&upload), Ok(()));
    assert_eq!(by.may_write(&upload, &into(PHOTOS)), Ok(()));
    let other_space = Err(Invariant::new("not_its_space"));
    assert_eq!(by.may_write(&upload, &into(DIARY)), other_space);
    // one wrong row among many is enough
    let both = [into(PHOTOS), into(DIARY)].concat();
    assert_eq!(by.may_write(&upload, &both), other_space);

    // rows that belong to no space: the ones of the account go through, and those of another one do not
    let fx = Fixture::new();
    let person = |of| {
        let row = fx.member_row(of, member(BOB), AccountRole::Owner, MemberState::Active);
        [Change::PutMember(row)]
    };
    assert_eq!(by.may_write(&upload, &person(account())), Ok(()));
    let other_account = Err(Invariant::new("not_its_account"));
    assert_eq!(by.may_write(&upload, &person(elsewhere())), other_account);

    // the right is one in the account of the guest, and the order is about Anna's
    for wrong in [
        yes(elsewhere(), Some(PHOTOS)),
        Yes {
            owner: None,
            space: Some(PHOTOS),
            places: Places::default(),
        },
    ] {
        let by = By::Asked {
            whether: &whether,
            yes: &wrong,
        };
        assert_eq!(by.may_give(&upload), other_account);
    }

    // an order about a device has nothing to write in a space
    let bed = Bed::new();
    let whether = asks(Asker::Known(Box::new(bed.known(BOB))), Right::Own);
    let by = By::Asked {
        whether: &whether,
        yes: &photos,
    };
    assert_eq!(by.may_write(&is_woken(BOB), &into(PHOTOS)), other_space);
}

/// A wrong pair changes nothing, and the orders behind it count.
#[test]
fn a_wrong_order_is_refused_and_leaves_no_trace() {
    let bed = Bed::new();
    let whether = asks(Asker::Known(Box::new(bed.known(BOB))), Right::Own);
    let May::Yes(yes) = bed.hears(BOB, Right::Own, About::Account) else {
        panic!("a device may say something about itself");
    };
    let by = By::Asked {
        whether: &whether,
        yes: &yes,
    };
    let entry = entry(&bed.fx, 10);
    let orders = [is_woken(CARL), upload(), is_woken(BOB)];
    let mut store = bed.fx.reg.clone();
    let answers = apply_batch(&mut store, &entry, by, &orders).expect("the store answers");
    assert_eq!(answers[0].answer, stopped("not_its_sender"));
    assert_eq!(answers[1].answer, stopped("not_its_right"));
    assert!(answers[..2]
        .iter()
        .all(|one| one.events.is_empty() && one.effects.is_empty()));
    assert!(answers[2].answer.refusal().is_none(), "{answers:?}");

    let mut only_his = bed.fx.reg.clone();
    apply_batch(&mut only_his, &entry, by, &orders[2..]).expect("the store answers");
    assert_eq!(registry_digest(&store), registry_digest(&only_his));
    assert_ne!(registry_digest(&store), registry_digest(&bed.fx.reg));

    // nobody asked: then it is no order of the leader either
    let mut store = bed.fx.reg.clone();
    let answers = apply_batch(&mut store, &entry, By::Cluster, &orders[2..]);
    let answers = answers.expect("the store answers");
    assert_eq!(answers[0].answer, stopped("not_its_right"));
    assert_eq!(registry_digest(&store), registry_digest(&bed.fx.reg));
}

/// The payments service has signed the paper that says "paid", and no other one.
struct Paid;

impl EntitlementVerifier for Paid {
    fn verify(
        &self,
        signed: &SignedBytes,
        _account: &AccountId,
        _anchors: &AnchorSet,
        now: LeaderTime,
    ) -> Result<EntitlementFacts, EntitlementError> {
        if signed.as_bytes() != b"paid" {
            return Err(EntitlementError::BadSignature);
        }
        Ok(EntitlementFacts {
            kind: AccountKind::Personal,
            seats: 1,
            quota: ByteCount::mib(100),
            retention: Span::days(30),
            features: Features::empty(),
            period_until: None,
            state: EntitlementState::Active,
            regions_allowed: RegionSet::empty(),
            issued_at: DayStart::of(now),
            version: 1,
        })
    }
}

/// Somebody has paid, and his browser brings the paper: he has no credential yet, or the one of his laptop,
/// or he has just opened a link. Who brings it says nothing, and who signed it says everything.
#[test]
fn a_paper_of_the_payments_service_counts_whoever_brings_it() {
    let bed = Bed::new();
    let mut of_a_link = bed.known(ANNA);
    of_a_link.who.device = None;
    let scopes = vec![azlin_creds::Scope::LinkRead {
        link: azlin_creds::LinkRef::from_bytes([1; 16]),
    }];
    of_a_link.reach = Reach::Only(azlin_creds::Scopes::new(scopes).expect("one scope"));
    let askers = [
        Asker::Stranger,
        Asker::Known(Box::new(bed.known(ANNA))),
        Asker::Known(Box::new(bed.known(GUEST))),
        Asker::Known(Box::new(of_a_link)),
    ];
    let new = AccountId::from_bytes([0xcc; 16]);
    let brings = |by: By<'_>, text: &str| {
        let order = Command::Entitlement(EntitlementPut {
            account: new,
            signed: SignedBytes::from_slice(text.as_bytes()).expect("a short paper"),
        });
        let entry = Entry {
            ctx: entry(&bed.fx, 10).ctx,
            checks: &Checks {
                entitlement: &Paid,
                ..CHECKS
            },
        };
        let mut store = bed.fx.reg.clone();
        let answers = apply_batch(&mut store, &entry, by, &[order]).expect("the store answers");
        let same = registry_digest(&store) == registry_digest(&bed.fx.reg);
        (answers[0].answer.clone(), same)
    };
    let forged = Answer::Account(AccountOutcome::Refused(AccountRefusal::BadEntitlement));
    let good = |(answer, same): (Answer, bool)| {
        matches!(answer, Answer::Account(AccountOutcome::Done(_))) && !same
    };
    for asker in askers {
        let heard = bed.may_as(asker.clone(), Right::Service, About::Account);
        assert!(is_yes(&heard), "{asker:?}: {heard:?}");
        let May::Yes(yes) = heard else { continue };
        let whether = asks(asker, Right::Service);
        let by = By::Asked {
            whether: &whether,
            yes: &yes,
        };
        assert!(good(brings(by, "paid")), "{whether:?}");
        assert_eq!(brings(by, "forged"), (forged.clone(), true), "{whether:?}");
    }
    // the leader brings the papers again after a restore
    assert!(good(brings(By::Cluster, "paid")));
    assert_eq!(brings(By::Cluster, "forged"), (forged, true));
}
