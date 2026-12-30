//! Which right lets whom do what, and what happens when it ends while something is under way.

use azlin_creds::{AppScope, LinkRef, LogRef, RequestRef};
use azlin_regbase::{DeviceId, MemberId};
use azlin_wire::head::Header;
use azlin_wire::ids::DropId;
use azlin_wire::refuse::{Forbidden, Refusal, WhyForbidden};
use azlin_wire::values::List;
use azlin_wire::verbs::{
    Deleted, Deletions, Expected, HeadGet, HeadGetAnswer, HeadNow, HeadSet, HeadSetAnswer, Newest,
    ObjectDelete, ObjectDeleteBody,
};

use super::super::names::Lies;
use super::super::test_bed::*;
use super::objects::{Reads, WritesObjects};
use super::*;

/// All rights, in the order of the protocol.
const RIGHTS: [Right; 15] = [
    Right::Anybody,
    Right::Own,
    Right::Member,
    Right::Read,
    Right::Open,
    Right::Change,
    Right::Append,
    Right::Drop,
    Right::Manage,
    Right::Signed,
    Right::OwnUpload,
    Right::OtherNode,
    Right::Service,
    Right::Joining,
    Right::Recovering,
];

fn known(reach: Reach) -> Asker {
    let device = match reach {
        Reach::AllOfThePerson => Some(DeviceId::from_bytes([7; 16])),
        Reach::Only(_) => None,
    };
    Asker::Known(Known {
        who: Who {
            account: ALICE,
            member: MemberId::from_bytes([5; 16]),
            device,
        },
        reach,
        until: LeaderTime::from_secs(NOW + HOUR),
    })
}

fn only(scope: Scope) -> Asker {
    known(Reach::Only(Scopes::new(vec![scope]).unwrap()))
}

fn app(perms: AppPerms) -> Asker {
    only(Scope::App(AppScope { space: HERS, perms }))
}

/// One caller of each kind, and for each the rights that he has in the space of Alice by his credential alone. The table is
/// written by hand. RED when a new right, or a new kind of credential, gets in without somebody deciding it.
#[test]
fn what_a_credential_gives_by_itself() {
    use Right::{Anybody, Append, Change, Manage, Open, OwnUpload, Read};
    let (read, write, manage) = (AppPerms::READ, AppPerms::WRITE, AppPerms::MANAGE);
    let link = LinkRef::from_bytes([3; 16]);
    let request = RequestRef::from_bytes([3; 16]);
    let log = LogRef::from_bytes([3; 16]);
    let table: [(&str, Asker, &[Right]); 10] = [
        ("a stranger", Asker::Stranger, &[Anybody]),
        (
            "a device, whose rights are in the registry",
            known(Reach::AllOfThePerson),
            &[Anybody, OwnUpload],
        ),
        (
            "a link",
            only(Scope::LinkRead { link }),
            &[Anybody, OwnUpload],
        ),
        (
            "a file request",
            only(Scope::RequestUpload { request }),
            &[Anybody, OwnUpload],
        ),
        (
            "a comment log",
            only(Scope::LogAppend { log }),
            &[Anybody, OwnUpload],
        ),
        (
            "an app that reads",
            app(read),
            &[Anybody, Read, Open, OwnUpload],
        ),
        ("an app that writes", app(write), &[Anybody, OwnUpload]),
        (
            "an app that reads and writes",
            app(read.union(write)),
            &[Anybody, Read, Open, Change, Append, OwnUpload],
        ),
        (
            "an app that manages",
            app(manage),
            &[Anybody, Manage, OwnUpload],
        ),
        (
            "an app with everything",
            app(read.union(write).union(manage)),
            &[Anybody, Read, Open, Change, Append, Manage, OwnUpload],
        ),
    ];
    for (name, asker, has) in table {
        for right in RIGHTS {
            let whether = Whether {
                asker: asker.clone(),
                right,
                about: About::Space(HERS),
            };
            let may = by_the_credential(&whether);
            let yes = matches!(may, May::Yes(_));
            assert_eq!(yes, has.contains(&right), "{name}, {right:?}: {may:?}");
        }
    }
}

/// An app of another space hears that there is none. A link hears that its role is too small: it knows the space already.
#[test]
fn a_space_that_an_app_was_never_given_is_not_there() {
    let whether = |asker, space| Whether {
        asker,
        right: Right::Read,
        about: About::Space(space),
    };
    let all = AppPerms::READ.union(AppPerms::WRITE);
    assert_eq!(by_the_credential(&whether(app(all), HIS)), May::Never);
    let writes = app(AppPerms::WRITE);
    assert_eq!(by_the_credential(&whether(writes, HERS)), May::Smaller);
}

/// RED when a link for one file gets the others too, or the head, which names all of them.
#[test]
fn a_link_opens_the_object_in_the_header_and_no_other() {
    let (one, two) = (name_of(&pack(1_000)), name_of(&pack(1_000)));
    let about = About::Object(HERS, one.clone());
    let reaches = <may::Open as Reads>::reaches;
    assert!(reaches(&about, &Lies::Object(one.clone())));
    assert!(!reaches(&about, &Lies::Object(two)));
    assert!(!reaches(&about, &Lies::Head));
    assert!(!reaches(&About::Space(HERS), &Lies::Object(one)));
}

/// RED when whoever has the address of a file request can write into another one, or among the files of the space.
#[test]
fn a_file_request_takes_what_is_for_it_and_nothing_else() {
    let (his, another) = (
        RequestId::from_bytes([1; 16]),
        RequestId::from_bytes([2; 16]),
    );
    let drop = DropId::from_bytes([3; 16]);
    let file = |request| Lies::Object(ObjectName::Drop { request, drop });
    let may_put = <may::Drop as WritesObjects>::may_put;
    let about = About::Request(his);
    assert!(may_put(&about, &file(his)));
    assert!(!may_put(&about, &file(another)));
    assert!(!may_put(&about, &Lies::Object(name_of(&pack(1_000)))));
    assert!(!may_put(&about, &Lies::Object(part("log/1"))));
    assert!(!may_put(&about, &Lies::Head));
}

fn ended() -> Refusal {
    let why = WhyForbidden::Ended;
    Forbidden { why }.into()
}

fn set_head() -> HeadSet {
    HeadSet {
        space: HERS,
        expected: Expected::Never,
        key_epoch: azlin_seams::Epoch::new(1).unwrap(),
    }
}

/// Bob is taken out of the space. In the same second his program sends a file to another server, which has not heard of it.
/// The leader has, and he decides. RED when the server that was asked decides: the file, the head and the delete then
/// count.
#[tokio::test]
async fn who_was_taken_out_writes_nothing_over_another_server() {
    let bed = Bed::new();
    let bob = bed
        .authority
        .app(ALICE, &[(HERS, AppPerms::READ.union(AppPerms::WRITE))]);
    let guest = bed.guest(&bob).await;
    let (kept, _) = bed.store(&guest, HERS, &pack(1_000)).await;
    let bytes = pack(2_000);
    let upload = bed.upload(&guest, HERS, &bytes).await;
    let out = |bed: &Bed| {
        let mut around = bed.desk.around();
        around.rights.clear();
        around.rights_of_the_leader.insert(bob.member, May::Ended);
    };

    out(&bed);
    let got = bed
        .ask(&guest, commit(HERS, upload, name_of(&bytes)), b"")
        .await;
    assert_eq!(got.refused(), ended());
    assert_eq!(bed.desk.entries().last(), Some(&"SessionAbort"));
    out(&bed);
    let got = bed.ask(&guest, set_head(), b"a head").await;
    assert_eq!(got.refused(), ended());
    out(&bed);
    let names = List::new(vec![kept.clone()]).unwrap();
    let body = ObjectDeleteBody { names }.encode().unwrap();
    let got = bed.ask(&guest, ObjectDelete { space: HERS }, &body).await;
    let told = Deletions::decode(&got.body).unwrap();
    assert!(!told.outcomes.as_slice().contains(&Deleted::Gone));

    // this server has caught up by now, so it refuses the next question by itself
    let before = bed.desk.entries().len();
    let got = bed.ask(&guest, set_head(), b"a head").await;
    assert_eq!(got.refused(), ended());
    assert_eq!(bed.desk.entries().len(), before);

    // nothing of it is there, and what was there before is
    let alice = bed.alice().await;
    let there = bed.read(&alice, &kept).await;
    assert_eq!(there.body.len(), 1_000);
    let gone = bed.read(&alice, &name_of(&bytes)).await;
    assert_eq!(
        gone.status(),
        azlin_proto::contract4::native::Status::NotFound
    );
    let head = HeadGet {
        space: HERS,
        newest: Newest::Never,
    };
    let head = bed
        .ask(&alice, head, b"")
        .await
        .done::<HeadGetAnswer>()
        .head;
    assert!(matches!(head, HeadNow::Never { .. }), "{head:?}");
}

/// The leader has not heard of a right that this server knows already: somebody was let in a moment ago, or he got his right
/// back. He may ask again, and nothing was done. RED when that is "you may not".
#[tokio::test]
async fn a_leader_that_is_behind_refuses_nobody_for_good() {
    let bed = Bed::new();
    let alice = bed
        .authority
        .app(ALICE, &[(HERS, AppPerms::READ.union(AppPerms::WRITE))]);
    let guest = bed.guest(&alice).await;
    bed.desk
        .around()
        .rights_of_the_leader
        .insert(alice.member, May::Behind);
    let got = bed.ask(&guest, set_head(), b"a head").await;
    let status = azlin_proto::contract4::native::Status::Lagging;
    assert_eq!(got.status(), status);
    bed.desk.around().rights_of_the_leader.clear();
    bed.desk.around().rights.clear();
    let got = bed.ask(&guest, set_head(), b"a head").await;
    got.done::<HeadSetAnswer>();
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

/// A question that goes on for hours asks again. RED when the answer of the first time is kept.
#[tokio::test]
async fn a_right_that_ends_is_noticed_while_a_question_goes_on() {
    let bed = Bed::new();
    let alice = bed.authority.app(ALICE, &[(HERS, AppPerms::READ)]);
    let guest = bed.guest(&alice).await;
    let ask = HeadGet {
        space: HERS,
        newest: Newest::Never,
    };
    let allowed: Allowed<_, may::Read> = bed.verbs.inner().enter(&guest, &ask).await.ok().unwrap();
    assert_eq!(allowed.still().await, Ok(()));
    assert_eq!(allowed.look(|rows| rows.account(&ALICE)).await, Ok(None));
    bed.desk.around().rights.insert(alice.member, May::Ended);
    assert_eq!(allowed.still().await, Err(Refused::Ended));
    let rows = allowed.look(|rows| rows.account(&ALICE)).await;
    assert_eq!(rows, Err(Refused::Ended));
    bed.desk.around().rights.clear();
    bed.desk.around().now = NOW + 100 * HOUR;
    assert_eq!(allowed.still().await, Err(Refused::Expired));
}

/// A stolen laptop is taken out of an account that nobody paid for, and while the control database is silent. RED when such a
/// question waits for the rows of the database.
#[test]
fn people_are_taken_out_whatever_the_account_owes() {
    assert!(stands_for(Standing::RowsTooOld, work_of(Right::Signed)).is_ok());
    assert!(!<<may::Signed as Kind>::Held as Held>::ASKS_THE_ACCOUNT);
    let objects = stands_for(Standing::RowsTooOld, work_of(Right::Change));
    assert_eq!(objects, Err(Refused::NotNow));
}
