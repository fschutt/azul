//! Which right lets whom do what, and what happens when it ends while something is under way. What a credential gives says
//! the registry, and it has the tests of that (`azlin_registry::check`).

use azlin_creds::{LinkRef, Scopes};
use azlin_proto::contract4::native::Status;
use azlin_regbase::{LogName, MemberId, Place as PlaceInLog, RequestId};
use azlin_registry::check::Places;
use azlin_registry::dispatch::sync::{HeadDone, SyncReply};
use azlin_registry::sync_rows::HeadPlace;
use azlin_seams::{Epoch, Hash48};
use azlin_wire::head::Header as _;
use azlin_wire::ids::{Again, DropId, HeadHash, HeadNumber, ObjectName, UploadId};
use azlin_wire::refuse::{Forbidden, HowEnded, Refusal};
use azlin_wire::values::Setting;
use azlin_wire::verbs::{
    Adding, Expected, HeadGet, HeadGetAnswer, HeadNow, HeadSet, HeadSetAnswer, Newest,
    ObjectDelete, TeamLogAppend,
};
use bytes::Bytes;

use super::super::answer::Ended;
use super::super::session::Guest;
use super::super::test_bed::*;
use super::objects::{CameFrom, Reads, Shows, WritesObjects};
use super::*;

/// Who somebody is in his account.
fn member(guest: &Guest) -> MemberId {
    guest.session().unwrap().known.who.member
}

/// RED when a new right gets in without a credential, or with one whose time is over, and nobody has decided that.
#[tokio::test]
async fn most_rights_hang_on_a_credential_that_counts_now() {
    let without = [
        Right::Anybody,
        Right::Drop,
        Right::OtherNode,
        Right::Service,
        Right::Joining,
    ];
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let known = laptop.session().unwrap().known.clone();
    let until = known.until.as_secs();
    let laptop = Asker::Known(Box::new(known));
    for &right in Right::ALL {
        let says = |asker: &Asker, now| {
            let whether = Whether {
                asker: asker.clone(),
                right,
                about: About::Space(HERS),
            };
            in_time_of(&whether, LeaderTime::from_secs(now))
        };
        let (stranger, too_late) = if without.contains(&right) {
            (Ok(()), Ok(()))
        } else {
            (Err(Refused::Stranger), Err(Refused::Expired))
        };
        assert_eq!(says(&Asker::Stranger, NOW), stranger, "{right:?}");
        assert_eq!(says(&laptop, until - 1), Ok(()), "{right:?}");
        assert_eq!(says(&laptop, until), too_late, "{right:?}");
    }
}

/// RED when the answer says of a space that it is there: whoever tries numbers then learns which ones are taken.
#[test]
fn whoever_never_had_a_right_hears_that_there_is_none() {
    let name = name_of(&pack(1_000));
    let log = LogName::from_bytes([1; 16]);
    let space = Refused::Missing(Missing::Space);
    let new = |voucher, why| {
        let account = ALICE;
        let about = About::NewAccount { account, voucher };
        (about, Refused::Forbidden(WhyForbidden::NewAccount { why }))
    };
    for (about, hears) in [
        (About::Space(HERS), space.clone()),
        (About::Object(HERS, name), space.clone()),
        (About::Log(HERS, log), space.clone()),
        (About::Members(HERS), space.clone()),
        (About::Orders(HERS), space),
        (
            About::Upload(UploadId::from_bytes([1; 16])),
            Refused::Missing(Missing::Upload),
        ),
        // the app offers to pay, or says that the link was not copied whole
        new(None, WhyNoAccount::NobodyPaid),
        new(
            Some(Hash48::from_bytes([1; 48])),
            WhyNoAccount::InvitationUnknown,
        ),
    ] {
        assert_eq!(not_there(&about), hears, "{about:?}");
    }
}

/// RED when a link for one file gets the others too.
#[test]
fn a_link_opens_the_object_in_the_header_and_no_other() {
    let (one, two) = (name_of(&pack(1_000)), name_of(&pack(1_000)));
    let reaches = <may::Open as Reads>::reaches;
    let about = About::Object(HERS, one.clone());
    assert!(reaches(&about, &one));
    assert!(!reaches(&about, &two));
    assert!(!reaches(&About::Space(HERS), &one));
}

/// RED when somebody who only reads a space gets the papers that a customer has sent to it, before anybody has looked at them.
#[test]
fn what_lies_in_a_request_is_shown_to_whoever_changes_the_space() {
    let shows: [(fn(CameFrom) -> bool, bool); 3] = [
        (<may::Read as Shows>::shows, false),
        (<may::Open as Shows>::shows, false),
        (<may::Change as Shows>::shows, true),
    ];
    for (shows, a_request) in shows {
        assert!(shows(CameFrom::TheSpace));
        assert_eq!(shows(CameFrom::ARequest), a_request);
    }
}

/// A question with the right to change the space can be about one file. RED when it gets another one with it.
#[test]
fn whoever_asks_for_one_file_gets_no_other() {
    let request = RequestId::from_bytes([1; 16]);
    let file = |drop| ObjectName::Drop {
        request,
        drop: DropId::from_bytes([drop; 16]),
    };
    let about = About::Object(HERS, file(1));
    for reaches in [
        <may::Change as Reads>::reaches,
        <may::Change as WritesObjects>::may_put,
    ] {
        assert!(reaches(&about, &file(1)));
        assert!(!reaches(&about, &file(2)));
    }
}

/// The owner of an account can take Bob out of a space in which he is not himself. For that he reads its member list and its
/// orders. RED when he gets a file with it, or puts one there.
#[test]
fn a_right_to_a_list_of_people_is_none_to_a_file() {
    let one = name_of(&pack(1_000));
    for (about, files) in [
        (About::Space(HERS), true),
        (About::Members(HERS), false),
        (About::Orders(HERS), false),
    ] {
        for reaches in [
            <may::Read as Reads>::reaches,
            <may::Change as Reads>::reaches,
            <may::Append as Reads>::reaches,
            <may::Manage as Reads>::reaches,
            <may::Change as WritesObjects>::may_put,
        ] {
            assert_eq!(reaches(&about, &one), files, "{about:?}");
        }
    }
}

/// RED when whoever has the address of a file request can write into another one, or among the files of the space.
#[test]
fn a_file_request_takes_what_is_for_it_and_nothing_else() {
    let (his, another) = (
        RequestId::from_bytes([1; 16]),
        RequestId::from_bytes([2; 16]),
    );
    let drop = DropId::from_bytes([3; 16]);
    let file = |request| ObjectName::Drop { request, drop };
    let may_put = <may::Drop as WritesObjects>::may_put;
    let about = About::Request(his);
    assert!(may_put(&about, &file(his)));
    assert!(!may_put(&about, &file(another)));
    assert!(!may_put(&about, &name_of(&pack(1_000))));
    assert!(!may_put(&about, &part("log/1")));
}

const HOW: HowEnded = HowEnded::ByEntry {
    place: PlaceInLog {
        seq: azlin_seams::ChainSeq::MIN,
        hash: Hash48::from_bytes([5; 48]),
        restores: azlin_seams::RestoreEpoch::ZERO,
    },
};

/// What somebody hears whose right has ended, when the server can show the entry.
fn ended() -> Refusal {
    let why = WhyForbidden::Ended { how: HOW };
    Forbidden { why }.into()
}

fn set_head() -> HeadSet {
    HeadSet {
        space: HERS,
        expected: Expected::Never,
        key_epoch: Epoch::new(1).unwrap(),
    }
}

/// The body of `head_set`.
fn a_head() -> Vec<u8> {
    let new = new_head(b"a head", &part("log/1"), b"an entry");
    new.encode().unwrap()
}

/// The registry took the head.
fn taken() -> SyncReply {
    SyncReply::Head(HeadDone {
        again: Again::Now,
        at: HeadPlace {
            number: HeadNumber::new(1).unwrap(),
            hash: HeadHash::from_bytes([1; 48]),
            time: LeaderTime::from_secs(NOW),
        },
    })
}

/// Somebody was taken out. The leader knows it, and this server still has what he could do before.
fn only_the_leader_knows(bed: &Bed, who: MemberId, before: &May) {
    let mut around = bed.desk.around();
    around.rights.insert(who, before.clone());
    around.rights_of_the_leader.insert(who, May::Ended);
}

/// Bob is taken out of the space. In the same second his program asks another server for a file, which has not heard of it. RED when he gets
/// one: it can be newer than the entry that took him out. RED too when he hears which files are not there.
#[tokio::test]
async fn who_was_taken_out_gets_no_file_over_another_server() {
    let bed = Bed::new();
    let guest = bed.laptop().await;
    let bob = member(&guest);
    let yes = bed.desk.around().rights[&bob].clone();
    bed.desk.around().ended = Some(Ended {
        how: HOW,
        proof: Bytes::from_static(b"the entries of the list"),
    });
    let (kept, _) = bed.store(&guest, HERS, &pack(1_000)).await;
    assert_eq!(bed.read(&guest, &kept).await.status(), Status::Ok);
    for name in [kept, name_of(&pack(2_000))] {
        only_the_leader_knows(&bed, bob, &yes);
        let got = bed.read(&guest, &name).await;
        assert_eq!(got.refused(), ended(), "{name:?}");
    }
}

/// Bob is taken out of the space. In the same second his program sends a file to another server, which has not heard of it.
/// The leader has, and he decides. RED when the server that was asked decides: the file, the head and the delete then
/// count.
#[tokio::test]
async fn who_was_taken_out_writes_nothing_over_another_server() {
    let bed = Bed::new();
    let guest = bed.laptop().await;
    let bob = member(&guest);
    let yes = bed.desk.around().rights[&bob].clone();
    bed.desk.around().ended = Some(Ended {
        how: HOW,
        proof: Bytes::from_static(b"the entries of the list"),
    });
    let (kept, _) = bed.store(&guest, HERS, &pack(1_000)).await;
    let bytes = pack(2_000);
    let upload = bed.upload(&guest, HERS, &bytes).await;
    let out = |bed: &Bed| only_the_leader_knows(bed, bob, &yes);

    out(&bed);
    let ask = commit(HERS, upload, name_of(&bytes));
    assert_eq!(bed.ask(&guest, ask, b"").await.refused(), ended());
    assert_eq!(bed.desk.entries().last(), Some(&"SessionAbort"));
    out(&bed);
    let got = bed.ask(&guest, set_head(), &a_head()).await;
    assert_eq!(got.refused(), ended());
    out(&bed);
    let order = record().encode().unwrap();
    let got = bed.ask(&guest, ObjectDelete { space: HERS }, &order).await;
    assert_eq!(got.refused(), ended());
    assert!(bed.desk.sync_orders().is_empty());

    // this server has caught up by now, so it refuses the next question by itself
    let before = bed.desk.entries().len();
    let got = bed.ask(&guest, set_head(), &a_head()).await;
    assert_eq!(got.refused(), ended());
    assert_eq!(bed.desk.entries().len(), before);

    // nothing of it is there, and what was there before is
    let alice = bed.alice().await;
    let there = bed.read(&alice, &kept).await;
    assert_eq!((there.status(), there.whole), (Status::Ok, true));
    let gone = bed.read(&alice, &name_of(&bytes)).await;
    assert_eq!(gone.status(), Status::NotFound);
    let head = HeadGet {
        space: HERS,
        newest: Newest::Never,
    };
    let head = bed.ask(&alice, head, b"").await;
    let head = head.done::<HeadGetAnswer>().head;
    assert!(matches!(head, HeadNow::Never { .. }), "{head:?}");
}

/// The leader has not heard of a right that this server knows already: somebody was let in a moment ago, or he got his right
/// back. He may ask again, and nothing was done. RED when that is "you may not".
#[tokio::test]
async fn a_leader_that_is_behind_refuses_nobody_for_good() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let who = member(&laptop);
    let yes = bed.desk.around().rights[&who].clone();
    let leader = |says| {
        let mut around = bed.desk.around();
        around.rights.insert(who, yes.clone());
        around.rights_of_the_leader.insert(who, says);
    };
    leader(May::Behind);
    let got = bed.ask(&laptop, set_head(), &a_head()).await;
    assert_eq!(got.status(), Status::Lagging);
    assert!(bed.desk.sync_orders().is_empty());

    leader(yes.clone());
    bed.desk.will_say(taken());
    let got = bed.ask(&laptop, set_head(), &a_head()).await;
    assert_eq!(got.done::<HeadSetAnswer>().again, Again::Now);
}

/// A handler that was written for one right gets nothing from a question that needs another one. RED when the handler of
/// `object_list` can be given to `object_delete`: whoever reads then deletes.
#[tokio::test]
async fn a_question_makes_the_right_that_it_needs_and_no_other() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let inner = bed.verbs.inner();
    let delete = ObjectDelete { space: HERS };
    let smaller: Result<Allowed<_, may::Read>, Refused> = inner.enter(&alice, &delete).await;
    assert_eq!(smaller.err(), Some(Refused::NotReadable));
    let right: Result<Allowed<_, may::Change>, Refused> = inner.enter(&alice, &delete).await;
    assert!(right.is_ok());
}

/// Anybody may send the first entry of an account and name an account in it that has been here for years. RED when that takes a place from this
/// account: 256 such questions whose bodies come slowly, and no computer of the customer gets its files.
#[tokio::test]
async fn a_stranger_takes_no_place_of_the_account_that_he_names() {
    let bed = Bed::new();
    let yes = May::Yes(Yes {
        owner: Some(ALICE),
        space: None,
        places: Places::default(),
    });
    bed.desk.around().strangers = Some(yes);
    let (stranger, _) = bed.stranger();
    let adding = Adding::First {
        account: ALICE,
        voucher: Setting::Unset,
    };
    let first = TeamLogAppend { adding };
    let inner = bed.verbs.inner();
    let entered: Result<Allowed<_, may::Joining>, Refused> = inner.enter(&stranger, &first).await;
    assert!(entered.is_ok());
    let seats = std::mem::take(&mut bed.desk.around().seats);
    assert_eq!(seats, [Share::Network(HERE)]);

    let app = bed.alice().await;
    let delete = ObjectDelete { space: HERS };
    let entered: Result<Allowed<_, may::Change>, Refused> = inner.enter(&app, &delete).await;
    assert!(entered.is_ok());
    let seats = std::mem::take(&mut bed.desk.around().seats);
    assert_eq!(seats, [Share::Of(Bucket::of(&ALICE))]);
}

/// RED when a new right lets somebody without a credential count for a customer, or when the visitors of a link count as the customer himself.
#[tokio::test]
async fn the_share_of_an_account_is_for_its_credentials() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let known = laptop.session().unwrap().known.clone();
    let link = LinkRef::from_bytes([3; 16]);
    let through_a_link = Known {
        reach: Reach::Only(Scopes::new(vec![Scope::LinkRead { link }]).unwrap()),
        ..known.clone()
    };
    let hers = Bucket::of(&ALICE);
    let share = |asker: Asker, right| {
        let whether = Whether {
            asker,
            right,
            about: About::Space(HERS),
        };
        share_of(HERE, &whether, Some(hers.clone()))
    };
    for &right in Right::ALL {
        let network = Some(Share::Network(HERE));
        assert_eq!(share(Asker::Stranger, right), network, "{right:?}");
        assert_eq!(share(Asker::OtherNode, right), None, "{right:?}");
        let (device, visitor) = match hangs_on(right) {
            HangsOn::SomethingElse => (network.clone(), network),
            HangsOn::TheCredential => (
                Some(Share::Of(hers.clone())),
                Some(Share::VisitorsOf(hers.clone())),
            ),
        };
        let asker = Asker::Known(Box::new(known.clone()));
        assert_eq!(share(asker, right), device, "{right:?}");
        let asker = Asker::Known(Box::new(through_a_link.clone()));
        assert_eq!(share(asker, right), visitor, "{right:?}");
    }
}

/// A question that goes on for hours asks again. RED when the answer of the first time is kept.
#[tokio::test]
async fn a_right_that_ends_is_noticed_while_a_question_goes_on() {
    let bed = Bed::new();
    let guest = bed.alice().await;
    let ask = HeadGet {
        space: HERS,
        newest: Newest::Never,
    };
    let allowed: Allowed<_, may::Read> = bed.verbs.inner().enter(&guest, &ask).await.ok().unwrap();
    assert_eq!(allowed.still().await, Ok(()));
    assert_eq!(allowed.look(|rows| rows.account(&ALICE)).await, Ok(None));
    let out = Refused::Ended(Read::NotKnown(Why::NoAnswer));
    let who = member(&guest);
    bed.desk.around().rights.insert(who, May::Ended);
    assert_eq!(allowed.still().await, Err(out.clone()));
    let rows = allowed.look(|rows| rows.account(&ALICE)).await;
    assert_eq!(rows, Err(out));
    bed.desk.around().rights.clear();
    bed.desk.around().now = NOW + 100 * HOUR;
    assert_eq!(allowed.still().await, Err(Refused::Expired));
}

/// A stolen laptop is taken out of an account that nobody paid for. RED when such a question asks what the account owes.
#[test]
fn people_are_taken_out_whatever_the_account_owes() {
    const fn asks<R: Kind>() -> bool {
        <R::Held as Held>::ASKS_THE_ACCOUNT
    }
    let people = [
        asks::<may::Signed>(),
        asks::<may::Joining>(),
        asks::<may::Recovering>(),
        asks::<may::Own>(),
    ];
    assert_eq!(people, [false; 4]);
    assert!(asks::<may::Change>());
}
