//! People of another company in a folder, with the logs of two companies as their servers keep them.
//!
//! Alice's company has the folder "photos". Dora works for another company, and is a guest in it.

use azlin_chain::{ChainId, Head};
use azlin_contract::native::Right;
use azlin_contract::ReadOnlyWhy;
use azlin_guest_proof::testkit::{device, group, invitation, member, Company};
use azlin_keys::Epoch;
use azlin_regbase::{CredentialNonce, PolicyEpoch};
use azlin_seams::{AccountKind, AccountRole, Stamp};
use azlin_spaces::{
    Deletes, Grant, GrantRole, GrantState, HistoryMode, LockRule, Payer, Source, SpaceKind,
    SpaceRow,
};
use azlin_teamlog::Op;
use azlin_wire::head::Header;
use azlin_wire::refuse::WhatRevoked;

use super::*;
use crate::check::{may, About, Asker, Known, May, Reach, Whether, Who};
use crate::dispatch::team_log::RecentTeams;
use crate::entries::{EntryRow, LogMark};
use crate::rows::{AccountDoor, AccountRow, DeviceState, Holds, MemberState};
use crate::store::Change;
use crate::testkit::{FaultyRead, Fixture, FIRST_KEY};

/// Owns the company with the folder. In Dora's company the owner has the same number.
pub(crate) const ALICE: u8 = 1;
/// Has a right in the folder himself.
pub(crate) const BOB: u8 = 2;
/// Has one through the group "sales".
pub(crate) const CARL: u8 = 3;
/// Is in the company and has no right in the folder.
pub(crate) const ERIN: u8 = 4;
/// Belongs to the other company.
pub(crate) const DORA: u8 = 7;
/// Is in the other company too, and has no right in the folder.
pub(crate) const FRED: u8 = 8;

pub(crate) const EUROPE: u8 = 20;
/// Stands below "europe".
pub(crate) const SALES: u8 = 21;
/// Is in the company and has no right in the folder.
pub(crate) const LAWYERS: u8 = 22;

pub(crate) const PHOTOS: SpaceId = SpaceId::from_bytes([0x51; 16]);
/// Another folder of the same company.
pub(crate) const DIARY: SpaceId = SpaceId::from_bytes([0x52; 16]);

/// What the servers of a storage have in their tables.
pub(crate) struct Bed {
    pub(crate) fx: Fixture,
    pub(crate) teams: RecentTeams,
    pub(crate) now: LeaderTime,
}

impl Bed {
    pub(crate) fn new(companies: &[&Company]) -> Bed {
        let mut bed = Bed {
            fx: Fixture::new(),
            teams: RecentTeams::new(1_000),
            now: Stamp::from_secs(0),
        };
        for company in companies {
            bed.reads(company);
        }
        bed
    }

    /// Takes every entry of this company up to now.
    pub(crate) fn reads(&mut self, company: &Company) {
        let account = company.account();
        self.now = self.now.max(company.now());
        let row = self.fx.account_row(account, AccountKind::Team);
        let mut changes = vec![Change::PutAccount(row)];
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
            changes.push(Change::AddEntry(row));
        }
        let team = company.settled();
        changes.push(Change::PutLogMark(LogMark {
            settled: company.now(),
            due: team.waiting().map(|waiting| waiting.counts_from).min(),
            ..mark.expect("a first entry")
        }));
        self.fx.reg.seed(&changes);
    }

    /// The rows beside the log, for somebody with one device.
    pub(crate) fn has_rows(&mut self, company: &Company, n: u8) {
        let account = company.account();
        let role = AccountRole::Member;
        let person = self
            .fx
            .member_row(account, member(n), role, MemberState::Active);
        let laptop = self
            .fx
            .device_row(account, member(n), device(n), DeviceState::Active);
        self.fx
            .reg
            .seed(&[Change::PutMember(person), Change::PutDevice(laptop)]);
    }

    pub(crate) fn has_folder(&mut self, company: &Company, space: SpaceId) {
        self.folder(company, space, None);
    }

    /// Nobody writes into it any more, from now on.
    pub(crate) fn is_archived(&mut self, company: &Company, space: SpaceId) {
        self.folder(company, space, Some(self.now));
    }

    fn folder(&mut self, company: &Company, space: SpaceId, archived_at: Option<LeaderTime>) {
        let row = SpaceRow {
            space,
            account: company.account(),
            kind: SpaceKind::Shared,
            key_epoch: Epoch::FIRST,
            history: HistoryMode::Full,
            chain_head: Head {
                chain: ChainId::space(space),
                seq: ChainSeq::new(3),
                hash: Hash48::from_bytes([7; 48]),
            },
            created_by: member(ALICE),
            archived_at,
            history_days: None,
            new_objects: LockRule::None,
        };
        self.fact(company, SpaceFact::Now(row));
    }

    pub(crate) fn lets_in(
        &mut self,
        company: &Company,
        space: SpaceId,
        who: Grantee,
        state: GrantState,
    ) {
        let grant = Grant {
            grantee: who,
            role: GrantRole::Editor,
            cap_bytes: None,
            payer: Payer::Owner,
            deletes: Deletes::WithinTheLimits,
            source: Source::Chain(ChainSeq::new(2)),
            state,
            added_at: self.now,
            removed_at: match state {
                GrantState::Active => None,
                GrantState::Revoked => Some(self.now),
            },
        };
        self.fact(company, SpaceFact::Grant(space, grant));
    }

    pub(crate) fn fact(&mut self, company: &Company, fact: SpaceFact) {
        let account = company.account();
        let row = SpaceRowOf { account, fact };
        self.fx.reg.seed(&[Change::PutSpaceRow(row)]);
    }

    /// Asks as the rules of a member list of this company do.
    fn asks<T>(
        &self,
        here: &Company,
        ask: impl Fn(&OtherAccounts<'_, crate::store::MemRegistry>) -> T,
    ) -> T {
        let others = OtherAccounts::new(&self.fx.reg, &self.teams, here.account(), self.now);
        let answer = ask(&others);
        assert_eq!(others.failure(), None);
        answer
    }

    fn guest(&self, here: &Company, of: &Company, n: u8) -> Read<GuestSays> {
        self.asks(here, |others| others.guest(of.account(), member(n)))
    }

    /// Whose team is asked about somebody, over this folder.
    fn team_of(&self, space: SpaceId, who: &WhoIs) -> Result<AccountId, NotToAsk> {
        team_of(&self.fx.reg, &self.teams, &space, who, self.now)
    }

    /// The credential that the laptop of a guest got just now. It is good for an hour.
    pub(crate) fn credential(&self, of: &Company, n: u8) -> Known {
        Known {
            who: Who {
                account: of.account(),
                member: member(n),
                device: Some(device(n)),
            },
            nonce: CredentialNonce::from_bytes([n; 16]),
            signed_with: FIRST_KEY,
            rules: PolicyEpoch::new(1),
            place: of.place(),
            reach: Reach::AllOfThePerson,
            since: self.now,
            until: Stamp::from_secs(self.now.as_secs() + 3_600),
            signed_in: None,
        }
    }

    fn hears(&self, known: &Known, space: SpaceId, right: Right) -> May {
        let whether = Whether {
            asker: Asker::Known(Box::new(known.clone())),
            right,
            about: About::Space(space),
        };
        may(&self.fx.reg, &self.teams, &whether, self.now).expect("the store answers")
    }
}

/// Alice's company: Bob, Carl in "sales", and Erin.
pub(crate) fn alices() -> Company {
    let mut company = Company::new(1);
    company.makes_group(EUROPE, None);
    company.makes_group(SALES, Some(EUROPE));
    company.makes_group(LAWYERS, None);
    company.lets_in(ALICE, BOB, Role::Member, &[]);
    company.lets_in(ALICE, CARL, Role::Member, &[SALES]);
    company.lets_in(ALICE, ERIN, Role::Member, &[LAWYERS]);
    company
}

/// The company of Dora and Fred.
pub(crate) fn doras() -> Company {
    let mut company = Company::new(2);
    company.lets_in(ALICE, DORA, Role::Member, &[]);
    company.lets_in(ALICE, FRED, Role::Member, &[]);
    company
}

pub(crate) fn as_guest(of: &Company, n: u8) -> Grantee {
    Grantee::External {
        account: of.account(),
        member: member(n),
    }
}

/// Both companies. Bob, everybody in "europe" and Dora may write in the photos; the diary is Erin's.
pub(crate) fn a_shared_folder(ours: &Company, theirs: &Company) -> Bed {
    let mut bed = Bed::new(&[ours, theirs]);
    bed.has_folder(ours, PHOTOS);
    bed.has_folder(ours, DIARY);
    let active = GrantState::Active;
    bed.lets_in(ours, PHOTOS, Grantee::Member(member(BOB)), active);
    bed.lets_in(ours, PHOTOS, Grantee::Group(group(EUROPE)), active);
    bed.lets_in(ours, PHOTOS, as_guest(theirs, DORA), active);
    bed.lets_in(ours, DIARY, Grantee::Member(member(ERIN)), active);
    bed
}

const fn person(n: u8) -> WhoIs {
    WhoIs::Member {
        member: MemberId::from_bytes([n; 16]),
    }
}

const fn in_group(n: u8, of: u8) -> WhoIs {
    WhoIs::InGroup {
        member: MemberId::from_bytes([n; 16]),
        group: GroupId::from_bytes([of; 16]),
    }
}

fn standing(says: &Read<GuestSays>) -> Option<Standing> {
    match says {
        Read::Known(says) => Some(says.standing),
        Read::NotThere | Read::NotKnown(_) => None,
    }
}

// ---- a right for a guest ----

#[test]
fn a_guest_is_known_by_the_log_of_his_own_company() {
    let (ours, theirs) = (alices(), doras());
    let bed = Bed::new(&[&ours, &theirs]);
    let first_entry = theirs.first_entry();
    let says = Read::Known(GuestSays {
        first_entry,
        standing: Standing::Active,
    });
    assert_eq!(bed.guest(&ours, &theirs, DORA), says);
    assert_eq!(bed.guest(&ours, &theirs, 99), Read::NotThere);
}

/// Dora's company takes her out while her laptop is connected and her credential is good for another hour. The next question is refused, before
/// the row of Dora was written anew, and nobody had to change the member list of the folder.
#[test]
fn a_guest_who_left_his_company_is_out_at_the_next_question() {
    let (ours, mut theirs) = (alices(), doras());
    let mut bed = a_shared_folder(&ours, &theirs);
    bed.has_rows(&theirs, DORA);
    let known = bed.credential(&theirs, DORA);
    assert!(matches!(
        bed.hears(&known, PHOTOS, Right::Read),
        May::Yes(_)
    ));
    assert!(matches!(
        bed.hears(&known, PHOTOS, Right::Change),
        May::Yes(_)
    ));

    let out = Op::MemberRemove {
        member: member(DORA),
    };
    theirs.adds(ALICE, &[], out);
    bed.reads(&theirs);
    let member_is_out = May::Revoked(WhatRevoked::Member);
    assert_eq!(bed.hears(&known, PHOTOS, Right::Read), member_is_out);
    assert_eq!(bed.hears(&known, PHOTOS, Right::Change), member_is_out);
    let says = bed.guest(&ours, &theirs, DORA);
    assert_eq!(standing(&says), Some(Standing::NotActive));
}

/// Alice takes Dora out of the folder. Her company still has her, and her connection is open.
#[test]
fn a_guest_who_was_taken_out_of_the_folder_hears_that_it_ended() {
    let (ours, theirs) = (alices(), doras());
    let mut bed = a_shared_folder(&ours, &theirs);
    bed.has_rows(&theirs, DORA);
    bed.has_rows(&theirs, FRED);
    let known = bed.credential(&theirs, DORA);
    bed.lets_in(&ours, PHOTOS, as_guest(&theirs, DORA), GrantState::Revoked);
    assert_eq!(bed.hears(&known, PHOTOS, Right::Read), May::Ended);
    // Whoever was never in it does not hear that there is such a folder.
    assert_eq!(bed.hears(&known, DIARY, Right::Read), May::Never);
    let fred = bed.credential(&theirs, FRED);
    assert_eq!(bed.hears(&fred, PHOTOS, Right::Read), May::Never);
}

/// Dora left her company with entry 20. Alice's program has not heard of it and lets her into a folder afterwards, with place 19 of the log of
/// Dora's company. The place is right, and the group still has two reasons to refuse.
#[test]
fn a_guest_who_was_out_of_his_own_account_gets_nothing_from_a_later_grant() {
    let (ours, mut theirs) = (alices(), doras());
    let read = theirs.place();
    theirs.takes_out(DORA);
    let bed = Bed::new(&[&ours, &theirs]);
    let of = theirs.account();
    assert_eq!(bed.asks(&ours, |others| others.fits(of, &read)), Fits::Same);
    let Read::Known(out) = bed.asks(&ours, |others| others.taken_out_after(of, read.seq)) else {
        panic!("the log is here");
    };
    assert!(out
        .iter()
        .any(|loss| loss.had == [as_guest(&theirs, DORA)] && loss.at == theirs.place().seq));
    let says = bed.guest(&ours, &theirs, DORA);
    assert_eq!(standing(&says), Some(Standing::NotActive));
    // Fred is still there, and is not named.
    assert_eq!(
        standing(&bed.guest(&ours, &theirs, FRED)),
        Some(Standing::Active)
    );
    assert!(!out
        .iter()
        .any(|loss| loss.had.contains(&as_guest(&theirs, FRED))));
}

#[test]
fn somebody_who_was_only_invited_is_not_let_in() {
    let (ours, mut theirs) = (alices(), doras());
    theirs.adds(ALICE, &[], invitation(30, Role::Member, [].into()));
    let bed = Bed::new(&[&ours, &theirs]);
    let says = bed.guest(&ours, &theirs, 30);
    assert_eq!(standing(&says), Some(Standing::NotActive));
}

#[test]
fn nobody_of_a_closed_account_is_let_in() {
    let (ours, theirs) = (alices(), doras());
    let mut bed = Bed::new(&[&ours, &theirs]);
    let open = bed.fx.account_row(theirs.account(), AccountKind::Team);
    let archived = AccountRow {
        holds: Holds::empty()
            .with(ReadOnlyWhy::Archived)
            .expect("a reason of a row"),
        ..open.clone()
    };
    // Somebody has stolen the papers of the owner, and the operator has closed the door.
    let shut = AccountRow {
        door: AccountDoor::Closed,
        ..open
    };
    for row in [archived, shut] {
        bed.fx.reg.seed(&[Change::PutAccount(row)]);
        let says = bed.guest(&ours, &theirs, DORA);
        assert_eq!(standing(&says), Some(Standing::NotActive));
    }
}

/// The other company is with another metadata group. That is no "no", and no yes either: the rules refuse a grant for somebody who is not known.
#[test]
fn a_company_that_is_not_here_is_not_known() {
    let (ours, theirs) = (alices(), doras());
    let bed = Bed::new(&[&ours]);
    let of = theirs.account();
    let no_answer = Why::NoAnswer;
    assert_eq!(bed.guest(&ours, &theirs, DORA), Read::NotKnown(no_answer));
    let place = theirs.place();
    assert_eq!(
        bed.asks(&ours, |others| others.fits(of, &place)),
        Fits::NotReadYet
    );
    assert_eq!(
        bed.asks(&ours, |others| others.taken_out_after(of, place.seq)),
        Read::NotKnown(no_answer)
    );
}

#[test]
fn a_place_with_another_hash_or_from_later_does_not_fit() {
    let (ours, mut theirs) = (alices(), doras());
    let bed = Bed::new(&[&ours, &theirs]);
    let of = theirs.account();
    let read = theirs.place();
    let invented = Place {
        hash: Hash48::from_bytes([9; 48]),
        ..read
    };
    let fits = |place: &Place| bed.asks(&ours, |others| others.fits(of, place));
    assert_eq!(fits(&read), Fits::Same);
    assert_eq!(fits(&invented), Fits::OtherHash);
    theirs.takes_out(FRED);
    assert_eq!(fits(&theirs.place()), Fits::NotReadYet);
}

/// Whichever read of the store fails: the answer is "not known", and the failure stands beside it. So the whole step is given up, and no server
/// refuses an entry that the others take.
#[test]
fn a_store_that_does_not_answer_is_no_answer_about_a_guest() {
    let (ours, theirs) = (alices(), doras());
    let bed = Bed::new(&[&ours, &theirs]);
    let of = theirs.account();
    let place = theirs.place();
    let ask = |nth: usize, what: fn(&Asked<'_>, AccountId, &Place) -> bool| {
        let store = FaultyRead::new(&bed.fx.reg, nth);
        // A memory without a state, so the entries are read each time.
        let teams = RecentTeams::new(1_000);
        let others = OtherAccounts::new(&store, &teams, ours.account(), bed.now);
        (
            what(&others, of, &place),
            others.failure(),
            store.calls() >= nth,
        )
    };
    let questions: [fn(&Asked<'_>, AccountId, &Place) -> bool; 3] = [
        |others, of, _| matches!(others.guest(of, member(DORA)), Read::Known(_)),
        |others, of, place| others.fits(of, place) == Fits::Same,
        |others, of, place| matches!(others.taken_out_after(of, place.seq), Read::Known(_)),
    ];
    for what in questions {
        let mut nth = 1;
        loop {
            let (answered, failure, failed) = ask(nth, what);
            if !failed {
                assert_eq!((answered, failure), (true, None), "read {nth}");
                break;
            }
            let why = Some(StoreError::Unavailable);
            assert_eq!((answered, failure), (false, why), "read {nth}");
            nth += 1;
        }
        assert!(nth > 2, "each question reads the store");
    }
}

/// The accounts of guests over a store that fails.
type Asked<'a> = OtherAccounts<'a, FaultyRead<&'a crate::store::MemRegistry>>;

// ---- about whom somebody may ask ----

#[test]
fn one_may_ask_about_everybody_whose_signature_can_stand_in_the_folder() {
    let (ours, theirs) = (alices(), doras());
    let mut bed = a_shared_folder(&ours, &theirs);
    for n in [ALICE, BOB, CARL, ERIN] {
        bed.has_rows(&ours, n);
    }
    for n in [DORA, FRED] {
        bed.has_rows(&theirs, n);
    }
    let of_device = |n| WhoIs::Device { device: device(n) };
    let (here, there) = (Ok(ours.account()), Ok(theirs.account()));
    // Bob himself, Carl through a group, and Alice, who may take somebody out of any folder.
    for n in [ALICE, BOB, CARL] {
        assert_eq!(bed.team_of(PHOTOS, &person(n)), here, "{n}");
        assert_eq!(bed.team_of(PHOTOS, &of_device(n)), here, "{n}");
    }
    assert_eq!(bed.team_of(PHOTOS, &person(DORA)), there);
    assert_eq!(bed.team_of(PHOTOS, &of_device(DORA)), there);
}

/// Dora asks about people of Alice's company who are not in the folder, about numbers that she made up, and about a folder with another member
/// list. All of it has the same answer.
#[test]
fn a_guest_hears_of_nobody_who_is_not_in_the_folder() {
    let (ours, theirs) = (alices(), doras());
    let mut bed = a_shared_folder(&ours, &theirs);
    bed.has_rows(&ours, ERIN);
    bed.has_rows(&theirs, FRED);
    let nobody = Err(NotToAsk::Nobody);
    for n in [ERIN, FRED, 99] {
        let of_device = WhoIs::Device { device: device(n) };
        assert_eq!(bed.team_of(PHOTOS, &person(n)), nobody, "{n}");
        assert_eq!(bed.team_of(PHOTOS, &of_device), nobody, "{n}");
    }
    for n in [BOB, CARL, DORA] {
        assert_eq!(bed.team_of(DIARY, &person(n)), nobody, "{n}");
    }
    let no_such_space = SpaceId::from_bytes([0x99; 16]);
    assert_eq!(bed.team_of(no_such_space, &person(BOB)), nobody);
}

#[test]
fn a_question_about_a_group_needs_a_group_with_a_right() {
    let (ours, theirs) = (alices(), doras());
    let bed = a_shared_folder(&ours, &theirs);
    let here = Ok(ours.account());
    let nobody = Err(NotToAsk::Nobody);
    assert_eq!(bed.team_of(PHOTOS, &in_group(CARL, EUROPE)), here);
    // "sales" gives him the right, and the member list names only "europe".
    assert_eq!(bed.team_of(PHOTOS, &in_group(CARL, SALES)), nobody);
    assert_eq!(bed.team_of(PHOTOS, &in_group(ERIN, LAWYERS)), nobody);
    // Bob is in the folder, and whether he is in "europe" is told to nobody.
    assert_eq!(bed.team_of(PHOTOS, &in_group(BOB, EUROPE)), nobody);
    assert_eq!(bed.team_of(DIARY, &in_group(CARL, EUROPE)), nobody);
}

/// What somebody wrote until he left still counts, and a phone that Dora buys next year checks it. So she may still ask about him.
#[test]
fn one_may_ask_about_somebody_whose_right_has_ended() {
    let (mut ours, mut theirs) = (alices(), doras());
    ours.puts(CARL, SALES, false);
    theirs.takes_out(DORA);
    let mut bed = a_shared_folder(&ours, &theirs);
    let ended = GrantState::Revoked;
    bed.lets_in(&ours, PHOTOS, as_guest(&theirs, DORA), ended);
    bed.lets_in(&ours, PHOTOS, Grantee::Member(member(BOB)), ended);
    let (here, there) = (Ok(ours.account()), Ok(theirs.account()));
    assert_eq!(bed.team_of(PHOTOS, &person(DORA)), there);
    assert_eq!(bed.team_of(PHOTOS, &person(BOB)), here);
    assert_eq!(bed.team_of(PHOTOS, &person(CARL)), here);
    assert_eq!(bed.team_of(PHOTOS, &in_group(CARL, EUROPE)), here);
}

/// Bob was an administrator for some months. He has taken people out of folders in which he never was.
#[test]
fn one_may_ask_about_a_former_administrator() {
    let (mut ours, theirs) = (alices(), doras());
    ours.gets_role(ERIN, Role::Admin);
    ours.gets_role(ERIN, Role::Member);
    let bed = a_shared_folder(&ours, &theirs);
    assert_eq!(bed.team_of(PHOTOS, &person(ERIN)), Ok(ours.account()));
}

/// Two guests of two companies have one number. The answer is about one of them, and the signed head in it says about which.
#[test]
fn two_guests_with_one_number_are_not_mixed_up() {
    let (ours, theirs) = (alices(), doras());
    let mut third = Company::new(3);
    third.lets_in(ALICE, DORA, Role::Member, &[]);
    let mut bed = a_shared_folder(&ours, &theirs);
    bed.reads(&third);
    let active = GrantState::Active;
    bed.lets_in(&ours, PHOTOS, as_guest(&third, DORA), active);
    let found = bed.team_of(PHOTOS, &person(DORA));
    assert_eq!(found, Ok(theirs.account().min(third.account())));
}

#[test]
fn a_store_that_does_not_answer_is_no_no() {
    let (ours, theirs) = (alices(), doras());
    let mut bed = a_shared_folder(&ours, &theirs);
    bed.has_rows(&theirs, DORA);
    let questions = [
        person(CARL),
        person(DORA),
        person(99),
        in_group(CARL, EUROPE),
        WhoIs::Device {
            device: device(DORA),
        },
    ];
    for who in questions {
        let right = bed.team_of(PHOTOS, &who);
        let mut nth = 1;
        loop {
            let store = FaultyRead::new(&bed.fx.reg, nth);
            let teams = RecentTeams::new(1_000);
            let found = team_of(&store, &teams, &PHOTOS, &who, bed.now);
            if store.calls() < nth {
                assert_eq!(found, right, "{who:?}");
                break;
            }
            let unreadable = NoTeam::Unreadable(StoreError::Unavailable);
            assert_eq!(
                found,
                Err(NotToAsk::Team(unreadable)),
                "{who:?}, read {nth}"
            );
            nth += 1;
        }
    }
}

// ---- the team in a signed head ----

/// The clock of this server is a minute behind the one of the leader. The head still covers the newest entry, and its root is the one that each
/// member works out at the time in the head.
#[test]
fn a_head_is_never_older_than_the_entries_under_it() {
    let ours = alices();
    let bed = Bed::new(&[&ours]);
    let behind = Stamp::from_secs(bed.now.as_secs() - 60);
    let later = Stamp::from_secs(bed.now.as_secs() + 60);
    for (clock, signed) in [(behind, ours.now()), (later, later)] {
        let to_sign = team_to_sign(&bed.fx.reg, &bed.teams, &ours.account(), clock);
        let to_sign = to_sign.expect("the log is here");
        let root = to_sign.team.rows().expect("a tree").root();
        assert_eq!(root, ours.settled().rows().expect("a tree").root());
        let head = to_sign.head(root).expect("a head");
        let right = azlin_chain::TeamHead {
            signed,
            ..ours.head_with(root)
        };
        assert_eq!(head, right);
    }
    let nobody = AccountId::from_bytes([0x77; 16]);
    let none = team_to_sign(&bed.fx.reg, &bed.teams, &nobody, bed.now);
    assert_eq!(none.map(|to_sign| to_sign.at), Err(NoTeam::NotBegun));
}

/// Bob becomes an administrator, and that counts a day later. Before that the servers lose the time, and three hours after the end of the wait
/// somebody asks. The head says the last second before the end, and every device that lets the orders count up to there works out the same root.
#[test]
fn a_head_without_agreed_time_ends_before_the_first_wait() {
    let mut ours = alices();
    let becomes_admin = Op::MemberRole {
        member: member(BOB),
        role: Role::Admin,
        admin_scope: None,
    };
    ours.adds(ALICE, &[], becomes_admin);
    let mut bed = Bed::new(&[&ours]);
    let team = ours.settled();
    let ends = team.waiting().map(|waiting| waiting.counts_from);
    let end = ends.min().expect("an order that waits").as_secs();
    let clock = Stamp::from_secs(end + 3 * 3_600);
    bed.fx.reg.agree_until(ours.now());
    let mut heads = Vec::new();
    for signed in [end - 1, end + 3 * 3_600] {
        let to_sign = team_to_sign(&bed.fx.reg, &bed.teams, &ours.account(), clock);
        let to_sign = to_sign.expect("the log is here");
        assert_eq!(to_sign.at, Stamp::from_secs(signed));
        ours.waits(signed - ours.now().as_secs());
        let root = to_sign.team.rows().expect("a tree").root();
        assert_eq!(root, ours.settled().rows().expect("a tree").root());
        heads.push(to_sign.head(root).expect("a head"));
        // Now they agree again.
        bed.fx.reg.agree_until(clock);
    }
    assert_ne!(heads[0].state, heads[1].state);
    assert_eq!(heads[0].place, heads[1].place);
}
