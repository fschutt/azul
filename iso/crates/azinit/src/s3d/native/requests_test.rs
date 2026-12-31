//! A tenant photographs his meter and sends the picture to the landlord, and a program of the landlord fetches it. The rows are the real ones. What
//! the leader of the metadata group says to an order says the test, because the orders have tests of their own.

use std::num::NonZeroU32;

use azlin_creds::{GrantClaims, Scope, Scopes};
use azlin_guest_proof::testkit::{member, Company};
use azlin_proto::contract4::native::Status;
use azlin_regbase::{
    AccountKind, AccountRole, DayStart, DropId, LeaderTime, MemberKind, PolicyEpoch, RequestId,
    SpaceId,
};
use azlin_registry::dispatch::requests::{RequestsCmd, RequestsReply};
use azlin_registry::dispatch::{Answer as Said, Command};
use azlin_registry::rows::{AccountRow, AppFacts, AppScopes, MemberState};
use azlin_registry::share_rows::{Gone, Here, RequestNow, ShareFact, ShareRowOf};
use azlin_registry::space_rows::{SpaceFact, SpaceRowOf};
use azlin_registry::testkit::{filler_seal_key, Fixture};
use azlin_registry::Change;
use azlin_requests::{Counted, Counts, DropRow};
use azlin_seams::ByteCount;
use azlin_spaces::{Actor, FileRequest, GrantRole, GrantState, Grantee, RequestRow};
use azlin_teamlog::Role;
use azlin_wire::body::Body as _;
use azlin_wire::refuse::{NotFound, Refusal, WhyForbidden, WhyWait};
use azlin_wire::values::{Count, InboxCount, ObjectLength, ReadBytes, ReadLength};
use azlin_wire::verbs::{
    After, AfterDrop, HowMuch, ObjectClass, ObjectGet, ObjectGetAnswer, ObjectList,
    ObjectListAnswer, Objects, Rest, Wanted, WhichObjects,
};

use super::super::allowed::{May, Yes};
use super::super::guests::tests::{folder, log_of, ALICE, DORA, PHOTOS};
use super::super::names::Place;
use super::super::test_bed::{row, Bed, Fault, Got, Person, HOUR, NOW};
use super::*;

/// The other folder of the company.
pub(crate) const DIARY: SpaceId = SpaceId::from_bytes([0x52; 16]);

/// A request into the photos, and one into the diary.
pub(crate) const METERS: RequestId = RequestId::from_bytes([0x11; 16]);
const LETTERS: RequestId = RequestId::from_bytes([0x22; 16]);

/// What a stored file has in these tests: enough servers for one of them to break.
const SAFE: Pieces = Pieces::Home {
    may_lose: MayLose::OneServer,
};
/// What a sender with nothing but the address hears about a file that came before, whether it lies there or a device has taken it out.
const NOTHING_TO_LOSE: Pieces = Pieces::Home {
    may_lose: MayLose::NoServer,
};

pub(crate) fn at(seconds: u64) -> LeaderTime {
    LeaderTime::from_secs(seconds)
}

/// Alice's company with two folders, and a program of Dora on a connection. The program has a number and grants of its own, as every app has.
pub(crate) struct Office {
    pub(crate) bed: Bed,
    pub(crate) company: Company,
    pub(crate) program: Guest,
}

impl Office {
    pub(crate) async fn new() -> Office {
        let mut company = Company::new(1);
        company.lets_in(ALICE, DORA, Role::Member, &[]);
        let (bed, made, account) = (Bed::new(), Fixture::new(), company.account());
        let (role, active) = (AccountRole::Member, MemberState::Active);
        let mut dora = made.member_row(account, member(DORA), role, active);
        dora.kind = MemberKind::App;
        dora.app = Some(AppFacts {
            apps: AppScopes::new(b"scans\n".to_vec()).expect("a short name"),
            expires_at: None,
            attestation_policy: None,
        });
        {
            let mut around = bed.desk.around();
            bed.desk.has(row(&account));
            let first = made.account_row(account, AccountKind::Team);
            around.registry.seed(&[Change::PutAccount(first)]);
            around.registry.seed(&log_of(&company));
            around.registry.seed(&[Change::PutMember(dora)]);
            for space in [PHOTOS, DIARY] {
                let rows = folder(&company, space, &[], GrantState::Active);
                around.registry.seed(&rows);
            }
        }
        let person = Person {
            member: member(DORA),
            ..bed.authority.device(account)
        };
        let claims = GrantClaims {
            policy_epoch: PolicyEpoch::new(1),
            scopes: Some(Scopes::new(vec![Scope::AppItself]).expect("one scope")),
            place: company.place(),
            ..person.claims()
        };
        let person = person.with(bed.authority.sign(claims));
        let program = bed.guest(&person).await;
        let office = Office {
            bed,
            company,
            program,
        };
        for (request, space) in [(METERS, PHOTOS), (LETTERS, DIARY)] {
            office.request(request, space, None);
        }
        office.asks_about(Some(PHOTOS));
        office
    }

    pub(crate) fn seed(&self, changes: &[Change]) {
        self.bed.desk.around().registry.seed(changes);
    }

    pub(crate) fn share(&self, fact: ShareFact) {
        let account = self.company.account();
        self.seed(&[Change::PutShareRow(ShareRowOf { account, fact })]);
    }

    /// Everybody may ask about this space, or the program about its account. What a question finds there say the rows.
    pub(crate) fn asks_about(&self, space: Option<SpaceId>) {
        let yes = May::Yes(Yes {
            owner: Some(self.company.account()),
            space,
            places: Default::default(),
        });
        let mut around = self.bed.desk.around();
        around.rights.insert(member(DORA), yes.clone());
        around
            .rights_of_the_leader
            .insert(member(DORA), yes.clone());
        around.strangers = Some(yes);
    }

    /// Lets the program into a folder.
    pub(crate) fn lets_in(&self, space: SpaceId, role: GrantRole) {
        let dora = [Grantee::Member(member(DORA))];
        let mut rows = folder(&self.company, space, &dora, GrantState::Active);
        for change in &mut rows {
            if let Change::PutSpaceRow(SpaceRowOf {
                fact: SpaceFact::Grant(_, grant),
                ..
            }) = change
            {
                grant.role = role;
            }
        }
        self.seed(&rows);
    }

    /// A request of Alice for three files and 10 MiB.
    fn request(&self, request: RequestId, space: SpaceId, ended_at: Option<LeaderTime>) {
        let row = RequestRow {
            request: FileRequest {
                request,
                key: filler_seal_key(1),
                writer: None,
                expires: Some(at(NOW + HOUR)),
                most_files: NonZeroU32::new(3).expect("not 0"),
                most_bytes: ByteCount::mib(10),
            },
            made_at: at(NOW - 60),
            by: Actor {
                account: self.company.account(),
                member: member(ALICE),
            },
            set_at: at(NOW - 60),
            ended_at,
        };
        self.share(ShareFact::Request(RequestNow {
            space,
            row,
            counted: Counted::default(),
            link: None,
        }));
    }

    /// What the leader says to the next order about a file.
    pub(crate) fn leader_says(&self, reply: RequestsReply) {
        let mut around = self.bed.desk.around();
        around.replies.push_back(Said::Requests(reply));
    }

    /// The files for which the leader got an order.
    fn ordered(&self) -> Vec<Upload> {
        let around = self.bed.desk.around();
        let orders = around.orders.iter().map(|order| match order {
            Command::Requests(RequestsCmd::Upload(file)) => file.clone(),
            other => panic!("{other:?}"),
        });
        orders.collect()
    }

    /// The bytes of a file that is stored in the folder with the photos.
    fn stored(&self, drop: u8) -> Option<u64> {
        let name = ObjectName::Drop {
            request: METERS,
            drop: id(drop),
        };
        let place = Place::object(&self.company.account(), &PHOTOS, &name);
        let (bucket, key) = (place.bucket().as_str(), place.key());
        let row = self
            .bed
            .desk
            .group
            .with_db(|db| db.object(bucket, key, false));
        row.expect("the database").map(|object| object.size.get())
    }

    pub(crate) async fn stranger_sends(&self, drop: u8, file: &[u8]) -> Got {
        let (stranger, _) = self.bed.stranger();
        self.bed.ask(&stranger, meter(drop, file), file).await
    }

    /// The row of a file that lies in a request.
    fn lies_there(&self, request: RequestId, drop: u8, file: &[u8]) -> DropRow {
        let row = DropRow {
            what: Piece {
                sent: Sent {
                    request,
                    ..coming(drop, file).sent
                },
                first: None,
            },
            at: at(NOW),
            counts: Counts::ForGood,
        };
        self.share(ShareFact::Here(Here { row, sender: None }));
        row
    }
}

fn id(drop: u8) -> DropId {
    DropId::from_bytes([drop; 16])
}

/// A file as a device seals it, as far as somebody without the key can tell: the head of an envelope, and random bytes.
pub(crate) fn sealed(length: usize) -> Vec<u8> {
    let head = [&b"AZX\x01\x01\x00\x05"[..], &[7; 16], &[0]].concat();
    [head, azlin_proto::random_vec(length)].concat()
}

fn coming(drop: u8, file: &[u8]) -> Piece {
    Piece {
        sent: Sent {
            request: METERS,
            drop: id(drop),
            length: file.len() as u64,
            hash: azlin_content::pack::pack_name(file),
        },
        first: None,
    }
}

/// The question with which somebody sends the picture of a meter.
pub(crate) fn meter(drop: u8, file: &[u8]) -> RequestUpload {
    let sent = coming(drop, file).sent;
    RequestUpload {
        request: sent.request,
        drop: sent.drop,
        length: ObjectLength::new(sent.length).expect("a short file"),
        hash: sent.hash,
        sender: Setting::Unset,
        first: Setting::Unset,
    }
}

/// What a sender hears, and how many servers have signed for his file.
#[track_caller]
fn heard(got: &Got) -> (Dropped, usize) {
    let outcome = got.done::<RequestUploadAnswer>().outcome;
    let signed = match outcome {
        Dropped::Now { .. } | Dropped::Already { .. } => {
            let receipts = DropReceipts::read(&got.body).expect("receipts").receipts;
            receipts.as_slice().len()
        }
        Dropped::IdTaken
        | Dropped::Over
        | Dropped::TooManyFiles
        | Dropped::TooManyBytes
        | Dropped::OtherSender
        | Dropped::NoFirst
        | Dropped::TakenOut => {
            assert!(got.body.is_empty());
            0
        }
    };
    (outcome, signed)
}

/// RED when somebody who only found the address of a request learns from the answer which servers have the file.
#[tokio::test]
async fn a_stranger_hears_that_his_file_is_there_and_not_where() {
    let office = Office::new().await;
    office.leader_says(RequestsReply::Taken);
    let file = sealed(5_000);
    let got = office.stranger_sends(1, &file).await;
    assert_eq!(heard(&got), (Dropped::Now { pieces: SAFE }, 0));
    assert_eq!(office.stored(1), Some(file.len() as u64));
    let order = Upload {
        account: office.company.account(),
        coming: coming(1, &file),
        sender: None,
    };
    assert_eq!(office.ordered(), [order]);
}

/// The server that takes in mail deletes a mail on its own disk only with these receipts.
#[tokio::test]
async fn whoever_has_a_grant_for_this_request_hears_where_his_file_is() {
    let office = Office::new().await;
    let uploader = |request| GrantRole::Uploader { request };
    let roles = [
        (uploader(METERS), 1),
        (uploader(LETTERS), 0),
        (GrantRole::Editor, 0),
    ];
    for (drop, (role, signed)) in (1..).zip(roles) {
        office.lets_in(PHOTOS, role);
        office.leader_says(RequestsReply::Taken);
        let file = sealed(5_000);
        let ask = meter(drop, &file);
        let got = office.bed.ask(&office.program, ask, &file).await;
        let now = Dropped::Now { pieces: SAFE };
        assert_eq!(heard(&got), (now, signed), "{role:?}");
    }
}

#[tokio::test]
async fn a_file_that_nobody_has_sealed_is_never_written() {
    let office = Office::new().await;
    let open = b"%PDF-1.7 the meter shows 4711 ".repeat(200);
    let behind_a_head = [&sealed(0)[..], &open].concat();
    for file in [open, behind_a_head] {
        let got = office.stranger_sends(1, &file).await;
        let refused = got.refused();
        assert!(matches!(refused, Refusal::NotSealed(_)), "{refused:?}");
    }
    assert!(office.bed.desk.entries().is_empty());
    assert!(office.ordered().is_empty());
}

/// The body is empty here and breaks off, so a server that reads it before it looks at the rows gives another answer.
#[tokio::test]
async fn a_request_that_is_over_is_told_before_the_first_byte_comes() {
    let office = Office::new().await;
    office.request(METERS, PHOTOS, Some(at(NOW - 1)));
    let (stranger, _) = office.bed.stranger();
    let ask = meter(1, &sealed(5_000));
    let got = office.bed.ask(&stranger, ask, b"").await;
    assert_eq!(heard(&got), (Dropped::Over, 0));

    let nobody_made_it = RequestUpload {
        request: RequestId::from_bytes([0x33; 16]),
        ..meter(1, &sealed(5_000))
    };
    let got = office.bed.ask(&stranger, nobody_made_it, b"").await;
    let what = Missing::Request;
    assert_eq!(got.refused(), NotFound { what }.into());
    assert!(office.bed.desk.entries().is_empty());
}

/// The company has not paid, or its storage is full. Its tenants hear something about the request and not about the company.
#[tokio::test]
async fn what_is_wrong_with_the_account_hears_only_somebody_with_a_grant() {
    let office = Office::new().await;
    let account = office.company.account();
    let request = METERS;
    office.lets_in(PHOTOS, GrantRole::Uploader { request });
    let file = sealed(5_000);
    let program = || office.bed.ask(&office.program, meter(1, &file), &file);

    office.bed.desk.change(&account, |row| {
        row.quota = ByteCount::new(100);
    });
    let got = office.stranger_sends(1, &file).await;
    assert_eq!(heard(&got), (Dropped::TooManyBytes, 0));
    let refused = program().await.refused();
    assert!(matches!(refused, Refusal::QuotaExceeded(_)), "{refused:?}");

    office.bed.desk.freeze(&account);
    let got = office.stranger_sends(1, &file).await;
    assert_eq!(heard(&got), (Dropped::Over, 0));
    let Refusal::Forbidden(told) = program().await.refused() else {
        panic!("it may send again at once");
    };
    assert_eq!(told.why, WhyForbidden::Unpaid);
    assert!(office.ordered().is_empty());
}

/// The answer got lost, so the tenant sends his picture once more. By the third time the landlord has taken it out.
#[tokio::test]
async fn a_file_that_came_before_is_not_written_again() {
    let office = Office::new().await;
    office.leader_says(RequestsReply::Taken);
    let file = sealed(5_000);
    office.stranger_sends(1, &file).await;
    let row = office.lies_there(METERS, 1, &file);
    let entries = office.bed.desk.entries();

    let before = office.stranger_sends(1, &file).await;
    let pieces = NOTHING_TO_LOSE;
    assert_eq!(heard(&before), (Dropped::Already { pieces }, 0));

    let (account, sent) = (office.company.account(), row.what.sent);
    office.seed(&[Change::DropShareRow {
        account,
        request: sent.request,
        drop: sent.drop,
    }]);
    office.share(ShareFact::Gone(Gone { row, at: at(NOW) }));
    // RED when the tenant can see on which day the landlord has read his file
    let after = office.stranger_sends(1, &file).await;
    assert_eq!((heard(&after), &after.body), (heard(&before), &before.body));

    // A sender with a grant for this request hears what happened. Without that he would wait for receipts that never come.
    let role = GrantRole::Uploader { request: METERS };
    office.lets_in(PHOTOS, role);
    let ask = meter(1, &file);
    let got = office.bed.ask(&office.program, ask, &file).await;
    assert_eq!(heard(&got), (Dropped::TakenOut, 0));

    // another picture under the same number is no second try
    let got = office.stranger_sends(1, &sealed(5_000)).await;
    assert_eq!(heard(&got), (Dropped::IdTaken, 0));
    assert_eq!(office.bed.desk.entries(), entries, "nobody wrote again");
}

/// Two senders at the same moment: this server let both of them send, and the leader takes one. The bytes of the other go away again.
#[tokio::test]
async fn what_the_leader_does_not_take_leaves_no_bytes() {
    let office = Office::new().await;
    let pieces = NOTHING_TO_LOSE;
    for (why, outcome) in [
        (NotTaken::ThereAlready, Dropped::Already { pieces }),
        (NotTaken::TooManyFiles, Dropped::TooManyFiles),
        (NotTaken::Over, Dropped::Over),
    ] {
        office.leader_says(RequestsReply::Refused(why));
        let got = office.stranger_sends(1, &sealed(5_000)).await;
        assert_eq!(heard(&got), (outcome, 0));
        assert_eq!(office.bed.desk.entries().last(), Some(&"SessionAbort"));
        assert_eq!(office.stored(1), None);
    }
}

/// RED when a file whose answer from the leader got lost is told as "not there" although it is, or the other way round.
#[tokio::test]
async fn a_lost_answer_of_the_leader_is_looked_up() {
    const ORDER: &str = "Registry";
    let office = Office::new().await;
    office.leader_says(RequestsReply::Taken);
    office.bed.desk.around().fault = Some(Fault::LostAfter(ORDER));
    let got = office.stranger_sends(1, &sealed(5_000)).await;
    assert_eq!(heard(&got), (Dropped::Now { pieces: SAFE }, 0));

    office.leader_says(RequestsReply::Taken);
    office.bed.desk.around().fault = Some(Fault::LostBefore(ORDER));
    let file = sealed(5_000);
    let got = office.stranger_sends(2, &file).await;
    assert_eq!(got.waits(), WhyWait::Node);
    assert_eq!(office.stored(2), None);
    // the same question once more, as the program of the sender asks it by itself
    let got = office.stranger_sends(2, &file).await;
    assert_eq!(heard(&got), (Dropped::Now { pieces: SAFE }, 0));
    assert_eq!(office.stored(2), Some(file.len() as u64));
}

/// The program of the landlord fetches the picture. RED when it gets other bytes, or when it still gets them after the days of a ban are over: whoever
/// changes a space looks at what is there also then, and the bytes are for nobody.
#[tokio::test]
async fn whoever_changes_the_folder_gets_the_file_until_the_account_is_closed() {
    let office = Office::new().await;
    office.leader_says(RequestsReply::Taken);
    let file = sealed(5_000);
    let got = office.stranger_sends(1, &file).await;
    assert_eq!(heard(&got).0, Dropped::Now { pieces: SAFE });

    let get = |from, much| ObjectGet {
        space: PHOTOS,
        object: Wanted::Drop {
            request: METERS,
            drop: id(1),
        },
        from: ReadBytes::new(from).expect("a place in a short file"),
        much,
    };
    let list = || ObjectList {
        space: PHOTOS,
        class: ObjectClass::Drop,
        which: WhichObjects::There,
        after: After::Start,
        most: Count::new(10).expect("a small number"),
    };
    let ten = HowMuch::Bytes {
        count: ReadLength::new(10).expect("a short part"),
    };
    let parts = [
        (0, HowMuch::ToTheEnd, &file[..]),
        (100, ten, &file[100..110]),
        (file.len() as u64, HowMuch::ToTheEnd, &file[..0]),
    ];
    for (from, much, part) in parts {
        let ask = get(from, much);
        let got = office.bed.ask(&office.program, ask, b"").await;
        let told = got.done::<ObjectGetAnswer>();
        assert_eq!(told.whole.get(), file.len() as u64);
        assert!(got.whole && got.body == part, "{from}");
    }
    let got = office.bed.ask(&office.program, list(), b"").await;
    assert_eq!(got.done::<ObjectListAnswer>().rest, Rest::End);
    let objects = Objects::read(&got.body).expect("a list").objects;
    let name = ObjectName::Drop {
        request: METERS,
        drop: id(1),
    };
    let names = objects.as_slice().iter().map(|object| &object.name);
    assert_eq!(names.collect::<Vec<_>>(), [&name]);

    let over = DayStart::of(at(NOW - 48 * HOUR));
    let account = office.company.account();
    let close = |row: &mut AccountRow| row.ban_until = Some(over);
    office.bed.desk.change(&account, close);
    let whole = get(0, HowMuch::ToTheEnd);
    let got = office.bed.ask(&office.program, whole, b"").await;
    assert_eq!((got.status(), got.body.len()), (Status::Revoked, 0));
    let got = office.bed.ask(&office.program, list(), b"").await;
    assert_eq!((got.status(), got.body.len()), (Status::Revoked, 0));
}

// ---- the list ----

impl Office {
    async fn lists(&self, of: InboxOf) -> Got {
        let ask = InboxList {
            of,
            after: AfterDrop::Start,
            most: InboxCount::new(10).expect("a small number"),
        };
        self.bed.ask(&self.program, ask, b"").await
    }
}

/// The requests and the first byte of the number of each file.
#[track_caller]
fn files_of(got: &Got) -> Vec<(RequestId, u8)> {
    assert_eq!(got.done::<InboxListAnswer>().rest, Rest::End);
    let inbox = Inbox::read(&got.body).expect("a list");
    let files = inbox.files.as_slice().iter();
    files
        .map(|file| (file.request, file.drop.as_bytes()[0]))
        .collect()
}

/// RED when the server answers with the right that the question came in with: for "everything" that is the one that everybody in the account has.
#[tokio::test]
async fn a_program_hears_of_no_file_in_a_folder_that_it_only_reads() {
    let office = Office::new().await;
    office.lets_in(PHOTOS, GrantRole::Viewer);
    office.lets_in(DIARY, GrantRole::Editor);
    office.lies_there(METERS, 1, &sealed(10));
    office.lies_there(LETTERS, 2, &sealed(10));

    office.asks_about(None);
    let all = office.lists(InboxOf::Everything).await;
    assert_eq!(files_of(&all), [(LETTERS, 2)]);

    office.asks_about(Some(DIARY));
    let space = DIARY;
    let got = office.lists(InboxOf::Space { space }).await;
    assert_eq!(files_of(&got), [(LETTERS, 2)]);

    // this server has read an older member list, by which the program may change the photos
    office.asks_about(Some(PHOTOS));
    let request = METERS;
    let got = office.lists(InboxOf::Request { request }).await;
    assert!(files_of(&got).is_empty());
}

/// A device that heard "no files" would tell its person that no mail came.
#[tokio::test]
async fn a_server_that_cannot_read_gives_no_empty_inbox() {
    let office = Office::new().await;
    office.asks_about(None);
    for (fault, why) in [
        (Fault::NoLeader, WhyWait::TooFew),
        (Fault::NoRows, WhyWait::Node),
    ] {
        office.bed.desk.around().fault = Some(fault);
        let got = office.lists(InboxOf::Everything).await;
        assert_eq!(got.waits(), why);
        assert!(got.body.is_empty());
        office.bed.desk.around().fault = None;
    }
}
