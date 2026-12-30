//! Alice's company on a node: what becomes of the changes that her laptop sends, and how the log is read.
//!
//! The entries are signed ones of a real log. What an entry may do has its tests in the registry; here it is the way of a message there and back.

use azlin_chain::TeamHead;
use azlin_guest_proof::testkit::{device, member, Company};
use azlin_regbase::HelloFrom;
use azlin_registry::check::Places;
use azlin_registry::dispatch::team_log::refused::Apart;
use azlin_registry::dispatch::team_log::team_now;
use azlin_registry::entries::LogMark;
use azlin_registry::rows::{AccountRow, DeviceState, MemberState as RowState};
use azlin_registry::testkit::Fixture;
use azlin_registry::{Change, MemRegistry, RegistryStore as _};
use azlin_seams::{AccountKind, AccountRole, ChainSeq, Epoch, Hash48, KeyId};
use azlin_teamlog::{DecodedEntry, MemberState, Role, Signer};
use azlin_wire::frame::{room, FRAME_PREFIX_BYTES};
use azlin_wire::refuse::{Conflict, Forbidden, Refusal, WhyWait};
use azlin_wire::values::{EntryCount, Envelope, List};
use azlin_wire::verbs::{Again, Reading, Way, WhyUnsound, WrapKind, WrapPlace, WrappedKey};

use super::super::allowed::{May, Yes};
use super::super::names::Place;
use super::super::session::Guest;
use super::super::test_bed::{pack, row, Bed, Got, HERS, LAPTOP, NOW};
use super::*;
use crate::s3d::meta::registry::checks::Checker;
use crate::s3d::meta::registry::SqlRegistry;

const ALICE: u8 = 1;
const BOB: u8 = 2;
/// Alice's second device. Her first one is her laptop, with her own number.
const PHONE: u8 = 11;

const A_WEEK: u64 = 7 * 24 * 3600;

/// A node that keeps the company, and Alice's laptop on a connection.
struct Office {
    bed: Bed,
    company: Company,
    laptop: Guest,
}

impl Office {
    async fn new() -> Office {
        let mut company = Company::new(1);
        company.lets_in(ALICE, BOB, Role::Member, &[]);
        company.gets_a_device(ALICE, PHONE);
        let bed = Bed::new();
        let account = company.account();
        let person = bed.authority.device(account);
        let yes = May::Yes(Yes {
            owner: Some(account),
            space: None,
            places: Places::default(),
        });
        {
            let mut around = bed.desk.around();
            around.rights.insert(person.member, yes.clone());
            around.rights_of_the_leader.insert(person.member, yes);
        }
        bed.desk.group.with_db(|db| {
            let mut rows = SqlRegistry::new(&db.conn);
            rows.commit(&rows_of(&company)).expect("the rows of a team");
        });
        let (laptop, exporter) = bed.stranger();
        let shown = person.shows_as(HelloFrom::Device(LAPTOP), exporter);
        let (got, _) = bed.hello(&laptop, &shown).await;
        assert!(got.whole, "{got:?}");
        let office = Office {
            bed,
            company,
            laptop,
        };
        office.reads_on();
        office
    }

    /// This node has read all that the company has written.
    fn reads_on(&self) {
        let mut around = self.bed.desk.around();
        around.registry = MemRegistry::new();
        around.registry.seed(&rows_of(&self.company));
    }

    async fn sends(&self, change: &TeamChange) -> Got {
        let adding = Adding::Member;
        self.bed
            .ask(&self.laptop, TeamLogAppend { adding }, &bytes(change))
            .await
    }

    async fn takes_out(&self, change: &TeamChange) -> Got {
        self.bed
            .ask(&self.laptop, DeviceRemove {}, &bytes(change))
            .await
    }

    /// The orders that came to the leader.
    fn orders(&self) -> Vec<Command> {
        self.bed.desk.around().orders.clone()
    }

    /// What the leader says to the next order.
    fn leader_says(&self, why: NotAdded) {
        let says = Answer::TeamLog(TeamLogReply::Refused(why));
        self.bed.desk.around().replies.push_back(says);
    }
}

fn bytes(change: &TeamChange) -> Vec<u8> {
    change.write().expect("a short change")
}

/// The newest entry of the company as a change.
fn newest(company: &Company) -> TeamChange {
    let newest = company.entries().last().expect("a first entry");
    TeamChange {
        entries: List::new(vec![newest.clone()]).expect("one entry"),
        keys: List::new(Vec::new()).expect("no key"),
        note: Setting::Unset,
    }
}

/// The company goes on with this, and that is the change which its laptop sends. The node has not heard of it yet.
fn next(office: &mut Office, does: impl FnOnce(&mut Company)) -> TeamChange {
    does(&mut office.company);
    newest(&office.company)
}

/// The rows of the company: its log, and the tables that go with it.
fn rows_of(company: &Company) -> Vec<Change> {
    let base = Fixture::new();
    let account = company.account();
    let person = |n: u8, role| base.member_row(account, member(n), role, RowState::Active);
    let its_device = |of: u8, n: u8| {
        let row = base.device_row(account, member(of), device(n), DeviceState::Active);
        Change::PutDevice(row)
    };
    let mut rows = vec![
        Change::PutAccount(base.account_row(account, AccountKind::Team)),
        Change::PutMember(person(ALICE, AccountRole::Owner)),
        Change::PutMember(person(BOB, AccountRole::Member)),
        its_device(ALICE, ALICE),
        its_device(ALICE, PHONE),
        its_device(BOB, BOB),
    ];
    let mut mark = None;
    for (sent, entry) in company.log() {
        let row = EntryRow {
            account,
            key: EntryKey {
                log: LogOf::Team,
                seq: entry.seq,
            },
            time: entry.at,
            hash: entry.hash,
            entry: sent.encode().expect("a short entry"),
        };
        mark = Some(LogMark::after(mark.as_ref(), &row, None));
        rows.push(Change::AddEntry(row));
    }
    rows.extend(mark.map(Change::PutLogMark));
    rows
}

fn end(company: &Company) -> (ChainSeq, Hash48) {
    let place = company.place();
    (place.seq, place.hash)
}

fn no_role() -> Refusal {
    let why = WhyForbidden::Role;
    Forbidden { why }.into()
}

// ---- a change ----

/// No disk takes a new piece of a file: two signed maps have one number, for example, and the operator has not said which one counts. Alice's phone was
/// stolen on that day, and Bob has left. Both go all the same, because entries, rows and keys lie with the metadata and never on the disks.
#[tokio::test]
async fn a_device_and_a_person_are_taken_out_during_a_dispute() {
    let mut office = Office::new().await;
    office.bed.desk.fill_disks(12);
    let piece = vec![7; 2_000];
    let put = office.bed.put(HERS, &piece);
    let got = office.bed.ask(&office.laptop, put.clone(), &piece).await;
    assert_eq!(got.waits(), WhyWait::TooFew);

    let change = next(&mut office, |company| {
        company.takes_out_device(ALICE, PHONE)
    });
    let added = office.takes_out(&change).await.done::<EntryAdded>();
    assert_eq!((added.seq, added.hash), end(&office.company));
    assert_eq!(added.again, Again::Now);
    office.reads_on();
    let change = next(&mut office, |company| company.takes_out(BOB));
    let added = office.sends(&change).await.done::<EntryAdded>();
    assert_eq!((added.seq, added.hash), end(&office.company));

    office.bed.desk.group.with_db(|db| {
        let rows = SqlRegistry::new(&db.conn);
        let phone = rows.device(&device(PHONE)).expect("the store answers");
        assert_eq!(phone.map(|row| row.state), Some(DeviceState::Revoked));
        // the other owners have some days to say no
        let checker = Checker::new();
        let later = LeaderTime::from_secs(NOW + A_WEEK);
        let team = team_now(&rows, checker.teams(), &office.company.account(), later);
        let team = team.expect("the team");
        let bob = team.member(&member(BOB)).map(|row| row.state);
        assert_eq!(bob, Some(MemberState::Removed));
        let laptop = team.device(&device(ALICE)).expect("Alice's laptop");
        assert!(laptop.state.is_active_at(later));
    });
    let got = office.bed.ask(&office.laptop, put, &piece).await;
    assert_eq!(got.waits(), WhyWait::TooFew, "it is still so");
}

/// The entry counts, and the answer gets lost on the way. The laptop sends the same once more, and hears the number. The group hears nothing of it.
#[tokio::test]
async fn a_change_that_is_sent_again_needs_no_second_order() {
    let office = Office::new().await;
    let again = office.sends(&newest(&office.company)).await;
    let (seq, hash) = end(&office.company);
    let time = office.company.log().last().expect("an entry").1.at;
    let expected = EntryAdded {
        seq,
        hash,
        time,
        again: Again::Already,
    };
    assert_eq!(again.done::<EntryAdded>(), expected);
    assert!(office.orders().is_empty());
}

/// The provider of the off-site copy has a bad evening while Alice throws her stolen phone out. The phone is out at once, but her laptop does not hear
/// "it is out": a restore from the copy of last night would bring the phone back. The laptop asks again, and hears it when the line is there.
#[tokio::test]
async fn nobody_hears_that_a_device_is_out_before_it_stands_beside_the_copies() {
    let mut office = Office::new().await;
    let account = office.company.account();
    office.bed.desk.around().copy_answers = false;
    let change = next(&mut office, |company| {
        company.takes_out_device(ALICE, PHONE)
    });
    assert_eq!(office.takes_out(&change).await.waits(), WhyWait::NotNow);
    assert_eq!(office.orders().len(), 1, "the entry counts");
    office.reads_on();
    assert_eq!(office.takes_out(&change).await.waits(), WhyWait::NotNow);

    office.bed.desk.around().copy_answers = true;
    let added = office.takes_out(&change).await.done::<EntryAdded>();
    assert_eq!(added.again, Again::Already);
    assert_eq!((added.seq, added.hash), end(&office.company));
    assert_eq!(office.orders().len(), 1, "and it is written once");
    assert_eq!(office.bed.desk.around().told_who_is_out, [account]);
}

/// A new device takes nobody out, so it waits for no copy.
#[tokio::test]
async fn a_change_that_takes_nobody_out_waits_for_no_copy() {
    let mut office = Office::new().await;
    office.bed.desk.around().copy_answers = false;
    let change = next(&mut office, |company| company.makes_group(1, None));
    let added = office.sends(&change).await.done::<EntryAdded>();
    assert_eq!((added.seq, added.hash), end(&office.company));
    assert!(office.bed.desk.around().told_who_is_out.is_empty());
}

/// Alice's laptop writes an entry without the one that her phone has written a second before. It hears which one is the newest, reads the log and
/// signs again.
#[tokio::test]
async fn who_is_late_hears_which_entry_is_the_newest() {
    let mut office = Office::new().await;
    let before = office.company.clone();
    office.company.makes_group(1, None);
    office.reads_on();
    let mut late = before;
    late.makes_group(2, None);
    let got = office.sends(&newest(&late)).await;
    let (seq, hash) = end(&office.company);
    let with = Lost::Entry { seq, hash };
    assert_eq!(got.refused(), Conflict { with }.into());
    assert!(office.orders().is_empty());
}

/// The app may let anybody press "take this device out", because `device_remove` does nothing else. With an entry inside that makes Bob an admin it
/// would do more than it says.
#[tokio::test]
async fn an_entry_that_is_no_removal_does_not_come_in_as_one() {
    let mut office = Office::new().await;
    let change = next(&mut office, |company| company.gets_role(BOB, Role::Admin));
    let refused = office.takes_out(&change).await.refused();
    let why = WhyBad::NotAllowed;
    assert_eq!(refused, BadRequest { why }.into());
    assert!(office.orders().is_empty());

    // as what it is, it goes to the group
    office.leader_says(NotAdded::Rules(RuleSays::RoleTooNew));
    assert_eq!(office.sends(&change).await.refused(), no_role());
    let append = Append {
        account: office.company.account(),
        by: AddsAs::Member,
        change,
    };
    let order = Command::TeamLog(TeamLogCmd::Append(append));
    assert_eq!(office.orders(), vec![order]);
}

/// Something with the name of a key and no key inside. A device would find that out on the day on which it needs the key, so the change stops here.
#[tokio::test]
async fn a_change_with_a_key_that_is_none_goes_nowhere() {
    let mut office = Office::new().await;
    let change = next(&mut office, |company| company.makes_group(1, None));
    let epoch = Epoch::FIRST;
    let wrap = WrappedKey {
        kind: WrapKind::MemberKey,
        epoch,
        recipient: a_key(),
        of: KeyOf::Member {
            member: member(ALICE),
        },
        envelope: Envelope::new(vec![9; 40]).expect("a short envelope"),
    };
    let change = TeamChange {
        keys: List::new(vec![wrap]).expect("one key"),
        ..change
    };
    let why = WhyUnsound::Suite;
    let why = WhyBad::Wrap { epoch, why };
    let refused = office.sends(&change).await.refused();
    assert_eq!(refused, BadRequest { why }.into());
    assert!(office.orders().is_empty());
}

fn a_key() -> KeyId {
    KeyId::from_bytes([4; 32])
}

// ---- as whom somebody writes ----

/// Somebody new sends the first entry of this company.
async fn opens(bed: &Bed, company: &Company, voucher: Setting<Voucher>) -> Got {
    let account = company.account();
    let adding = Adding::First { account, voucher };
    let (guest, _) = bed.stranger();
    bed.ask(&guest, TeamLogAppend { adding }, &bytes(&newest(company)))
        .await
}

/// Anna opens an account from the page of the prices. Without a payment nothing of it comes to the group, and a secret that opens nothing does not
/// either: what comes there lies in the log of every server. When somebody has paid, her entry goes on, although she has no credential yet.
#[tokio::test]
async fn the_first_entry_of_an_account_goes_on_when_somebody_has_paid() {
    let bed = Bed::new();
    let company = Company::new(3);
    let account = company.account();
    let yes = May::Yes(Yes {
        owner: Some(account),
        space: None,
        places: Places::default(),
    });
    bed.desk.around().strangers = Some(yes);
    let secret = Setting::Is(Voucher::from_bytes([3; 32]));
    for (voucher, why) in [
        (Setting::Unset, WhyNoAccount::NobodyPaid),
        (secret, WhyNoAccount::InvitationUnknown),
    ] {
        let why = WhyForbidden::NewAccount { why };
        let refused = opens(&bed, &company, voucher).await.refused();
        assert_eq!(refused, Forbidden { why }.into());
    }
    assert!(bed.desk.around().orders.is_empty());

    let paid = Fixture::new().account_row(account, AccountKind::Team);
    let (seq, hash) = end(&company);
    let added = EntryAdded {
        seq,
        hash,
        time: LeaderTime::from_secs(NOW),
        again: Again::Now,
    };
    {
        let mut around = bed.desk.around();
        around.registry.seed(&[Change::PutAccount(paid)]);
        let says = Answer::TeamLog(TeamLogReply::Added(added.clone()));
        around.replies.push_back(says);
    }
    // another company sends its own first entry under this number
    let other = Company::new(4);
    let adding = Adding::First {
        account,
        voucher: Setting::Unset,
    };
    let (guest, _) = bed.stranger();
    let foreign = bytes(&newest(&other));
    let got = bed.ask(&guest, TeamLogAppend { adding }, &foreign).await;
    let why = WhyBad::NotAllowed;
    assert_eq!(got.refused(), BadRequest { why }.into());
    assert!(bed.desk.around().orders.is_empty());

    let got = opens(&bed, &company, Setting::Unset).await;
    assert_eq!(got.done::<EntryAdded>(), added);
    let append = Append {
        account,
        by: AddsAs::First { invitation: None },
        change: newest(&company),
    };
    let order = Command::TeamLog(TeamLogCmd::Append(append));
    assert_eq!(bed.desk.around().orders, vec![order]);
}

/// Anna has paid, opens her account and stores her first photo. Her account stands in the registry and nowhere else, as on a real server: the leader of the bed
/// has an empty control database. RED when the credential, the server or the leader looks for the account there.
#[tokio::test]
async fn a_new_account_stores_its_first_file() {
    let bed = Bed::new();
    let company = Company::new(3);
    let account = company.account();
    let paid = AccountRow {
        kind: AccountKind::Team,
        ..row(&account)
    };
    bed.desk.has(paid.clone());
    let yes = May::Yes(Yes {
        owner: Some(account),
        space: None,
        places: Places::default(),
    });
    let person = bed.authority.device(account);
    {
        let mut around = bed.desk.around();
        around.registry.seed(&[Change::PutAccount(paid)]);
        around.strangers = Some(yes.clone());
        around.rights.insert(person.member, yes.clone());
        around.rights_of_the_leader.insert(person.member, yes);
    }
    let added = opens(&bed, &company, Setting::Unset).await;
    let added = added.done::<EntryAdded>();
    assert_eq!((added.seq, added.hash), end(&company));

    let (laptop, exporter) = bed.stranger();
    let shown = person.shows_as(HelloFrom::Device(LAPTOP), exporter);
    let (got, _) = bed.hello(&laptop, &shown).await;
    assert!(got.whole, "{got:?}");
    let photo = pack(50_000);
    let (name, _) = bed.store(&laptop, HERS, &photo).await;
    let place = Place::object(&account, &HERS, &name);
    let (bucket, key) = (place.bucket().as_str(), place.key());
    let lies = bed.desk.group.with_db(|db| db.object(bucket, key, false));
    assert!(lies.expect("the rows").is_some());
    assert_eq!(bed.read(&laptop, &name).await.body, photo);
    assert_eq!(bed.desk.holds(&account).own, photo.len() as u64);
}

/// Bob opens the link of his invitation. The door looks the invitation up under these two numbers, and the order goes to the group for the same two.
/// A program with a fault that asks for one place and writes in another one would write where nobody has looked.
#[test]
fn the_order_is_for_the_place_that_the_door_has_looked_at() {
    let company = Company::new(1);
    let account = company.account();
    let another = Company::new(2).account();
    let secret = Voucher::from_bytes([3; 32]);
    let other_secret = Voucher::from_bytes([4; 32]);
    let bob = member(BOB);
    let first = |account, voucher| Adding::First { account, voucher };
    let set = Setting::Is;
    let invited = |account, member| Adding::Invited { account, member };
    let cases = [
        (AddsAs::Member, Adding::Member, true),
        (AddsAs::Recovering, Adding::Recovering, true),
        (AddsAs::Invited { member: bob }, invited(account, bob), true),
        (
            AddsAs::Invited { member: bob },
            invited(another, bob),
            false,
        ),
        (
            AddsAs::Invited { member: bob },
            invited(account, member(ALICE)),
            false,
        ),
        (AddsAs::Invited { member: bob }, Adding::Member, false),
        (AddsAs::Member, invited(account, bob), false),
        (
            AddsAs::First { invitation: None },
            first(account, Setting::Unset),
            true,
        ),
        (
            AddsAs::First { invitation: None },
            first(another, Setting::Unset),
            false,
        ),
        (
            AddsAs::First {
                invitation: Some(secret),
            },
            first(account, set(secret)),
            true,
        ),
        // the door has asked for the invitation with another secret
        (
            AddsAs::First {
                invitation: Some(secret),
            },
            first(account, set(other_secret)),
            false,
        ),
        (
            AddsAs::First {
                invitation: Some(secret),
            },
            first(account, Setting::Unset),
            false,
        ),
    ];
    for (by, adding, fits) in cases {
        let ask = TeamLogAppend { adding };
        let change = Append {
            account,
            by,
            change: first_change_as(by, &company),
        };
        let order = TeamLogCmd::Append(change);
        let says = order.is_what_was_asked(TeamLogAppend::VERB, &ask.about());
        assert_eq!(says.is_ok(), fits, "{by:?} {adding:?}");
        if fits {
            let says = order.is_what_was_asked(DeviceRemove::VERB, &ask.about());
            assert!(says.is_err(), "the other message: {by:?}");
        }
    }
}

/// A change that is right for whoever sends it like this.
fn first_change_as(by: AddsAs, company: &Company) -> TeamChange {
    match by {
        AddsAs::First { .. } => newest(company),
        AddsAs::Member => {
            let mut company = company.clone();
            company.makes_group(1, None);
            newest(&company)
        }
        AddsAs::Invited { .. } => {
            let mut company = company.clone();
            company.lets_in(ALICE, BOB, Role::Member, &[]);
            newest(&company)
        }
        AddsAs::Recovering => {
            let entry = signed_by_a_paper(company);
            TeamChange {
                entries: List::new(vec![entry]).expect("one entry"),
                ..newest(company)
            }
        }
    }
}

/// An entry that names Alice's paper as the one who signs. Whether the signature holds is the question of the group.
fn signed_by_a_paper(company: &Company) -> TeamEntry {
    let (_, last) = company.log().last().expect("an entry");
    let entry = DecodedEntry {
        account: company.account(),
        seq: last.seq.next().expect("a short log"),
        prev: last.hash,
        at: company.now(),
        epoch: last.epoch,
        signer: Signer::Recovery {
            member: member(ALICE),
            way: Way::Code,
        },
        op: company.device_add(ALICE, PHONE),
        names: None,
    };
    company.signed(&entry, &device(ALICE), &[])
}

// ---- what the device hears ----

/// Each refusal of the group is a word that a device can do something with: read on, ask for a person, make one more key. "Try again" would be wrong
/// for all of them.
#[test]
fn a_refusal_says_what_the_device_can_do() {
    let place = WrapPlace {
        epoch: Epoch::FIRST,
        kind: WrapKind::Escrow,
        recipient: a_key(),
    };
    let of_names = WrapPlace {
        kind: WrapKind::Names,
        ..place
    };
    let alice = member(ALICE);
    let (seq, hash) = (ChainSeq::new(4), Hash48::from_bytes([2; 48]));
    let nobody = |why| Refused::Forbidden(WhyForbidden::NewAccount { why });
    let cases = [
        (
            NotAdded::NotNewest { seq, hash },
            Refused::Lost(Lost::Entry { seq, hash }),
        ),
        (
            NotAdded::LeftOut {
                member: alice,
                place,
            },
            Refused::Lost(Lost::NoWrap {
                of: KeyOf::Member { member: alice },
                place,
            }),
        ),
        (
            NotAdded::LeftOut {
                member: alice,
                place: of_names,
            },
            Refused::Lost(Lost::NoWrap {
                of: KeyOf::Names,
                place: of_names,
            }),
        ),
        (NotAdded::NoAccount, nobody(WhyNoAccount::NobodyPaid)),
        (
            NotAdded::Invitation(InvitationSays::Used),
            nobody(WhyNoAccount::InvitationUsed),
        ),
        (
            NotAdded::Invitation(InvitationSays::Unknown),
            nobody(WhyNoAccount::InvitationUnknown),
        ),
        (NotAdded::Rules(RuleSays::Passkey), Refused::NoPerson),
        (
            NotAdded::Rules(RuleSays::SignerRevoked),
            Refused::Forbidden(WhyForbidden::EntrySignature),
        ),
        (
            NotAdded::Rules(RuleSays::QuorumShort),
            Refused::Forbidden(WhyForbidden::Quorum),
        ),
        (
            // the same answer as for a number that nobody has
            NotAdded::Rules(RuleSays::Invitation),
            Refused::Missing(Missing::Person),
        ),
        (NotAdded::Rules(RuleSays::AccountDeleted), Refused::Shut),
        (
            NotAdded::Together(Apart::LockWithoutNewKey),
            Refused::Bad(Bad::NotAllowed { field: "entries" }),
        ),
        (NotAdded::TimeNotAgreed, Refused::TimeNotKnown),
        (
            NotAdded::SofterRules {
                kind: AccountKind::Business,
            },
            nobody(WhyNoAccount::SofterRules {
                kind: AccountKind::Business,
            }),
        ),
    ];
    for (says, hears) in cases {
        assert_eq!(refused(says), hears, "{says:?}");
    }
}

// ---- the log ----

impl Office {
    async fn reads(&self, from: ChainSeq, most: u32) -> (TeamLogGetAnswer, Vec<TeamRow>) {
        let ask = TeamLogGet {
            from,
            most: EntryCount::new(most.into()).expect("some entries"),
            reading: Reading::Member,
        };
        let got = self.bed.ask(&self.laptop, ask, b"").await;
        let answer = got.done::<TeamLogGetAnswer>();
        (answer, rows_in(&got.body))
    }
}

fn rows_in(mut body: &[u8]) -> Vec<TeamRow> {
    let mut rows = Vec::new();
    while let Some((prefix, rest)) = body.split_first_chunk::<FRAME_PREFIX_BYTES>() {
        let (row, rest) = rest.split_at(room::<TeamRow>(*prefix).expect("a length"));
        rows.push(TeamRow::decode(row).expect("a row"));
        body = rest;
    }
    assert!(body.is_empty(), "half a row");
    rows
}

/// A new device reads the log from its first entry on, two entries at a time. The head is signed for the whole log and is the same in each part, so the
/// device knows at the end that nothing is missing.
#[tokio::test]
async fn the_log_comes_in_parts_with_the_head_of_the_whole() {
    let office = Office::new().await;
    let whole: Vec<TeamEntry> = office.company.entries().cloned().collect();
    let tree = office.company.settled().rows().expect("a tree");
    let head = TeamHead {
        signed: LeaderTime::from_secs(NOW),
        ..office.company.head_with(tree.root())
    };
    let head = office.bed.desk.signs.sign(head);

    let mut read = Vec::new();
    let mut from = ChainSeq::MIN;
    loop {
        let (answer, rows) = office.reads(from, 2).await;
        assert_eq!(answer.head, head);
        assert_eq!(answer.rows.get(), rows.len() as u64);
        let last = rows.last().expect("each part has an entry").seq;
        read.extend(rows);
        match answer.rest {
            Rest::More => from = last.next().expect("a short log"),
            Rest::End => break,
        }
        assert!(read.len() < whole.len(), "it goes on behind the end");
    }
    let places = read.iter().map(|row| row.seq.get());
    assert!(places.eq(0..whole.len() as u64));
    let entries: Vec<TeamEntry> = read.into_iter().map(|row| row.entry).collect();
    assert_eq!(entries, whole);
}

/// A device that has read all asks whether there is more. It hears "no" with a head that was signed now, and not "there is no such log".
#[tokio::test]
async fn behind_the_newest_entry_there_is_a_head_and_no_row() {
    let office = Office::new().await;
    let behind = office.company.place().seq.next().expect("a short log");
    let (answer, rows) = office.reads(behind, 100).await;
    assert_eq!((answer.rest, rows.len()), (Rest::End, 0));
    let says = answer.head.told();
    assert_eq!(says.place, office.company.place());
}
