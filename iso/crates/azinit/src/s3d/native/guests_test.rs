//! Dora is a guest in a folder of Alice's company, and asks this node who the people are whose files she finds there. What she hears goes through the
//! checks that her program makes.

use azlin_chain::{ChainId, Head as EndOfList, HeadPin, Restores, Running};
use azlin_creds::AppPerms;
use azlin_guest_proof::testkit::{member, Company, Servers};
use azlin_guest_proof::{Account, Head, Keys, NoProof};
use azlin_regbase::document_verifier;
use azlin_registry::entries::{EntryRow, LogMark};
use azlin_registry::space_rows::{SpaceFact, SpaceRowOf};
use azlin_registry::Change;
use azlin_seams::{Epoch, Hash48, MemberId, Span, Stamp};
use azlin_spaces::{
    Belongs, Deletes, Grant, GrantRole, GrantState, Grantee, HistoryMode, LockRule, OtherTeam,
    Payer, Source, SpaceKind, SpaceRow,
};
use azlin_teamlog::Role;
use azlin_wire::body::Body;
use azlin_wire::refuse::{NotFound, Refusal, WhatRevoked, WhyForbidden, WhyWait};
use azlin_wire::verbs::MemberProof;

use super::super::allowed::{May, Yes};
use super::super::test_bed::{row, Bed, Fault, Got, NOW};
use super::*;

pub(crate) const ALICE: u8 = 1;
/// May write in the folder.
pub(crate) const BOB: u8 = 2;
/// Is in Alice's company, and not in the folder.
const ERIN: u8 = 4;
/// Belongs to the other company and is a guest in the folder.
pub(crate) const DORA: u8 = 7;

pub(crate) const PHOTOS: SpaceId = SpaceId::from_bytes([0x51; 16]);

/// A node that keeps both companies, and Dora on a connection of her own.
struct Office {
    bed: Bed,
    ours: Company,
    theirs: Company,
    /// Her number in the credential. The bed looks up her rights by it.
    dora: MemberId,
    guest: Guest,
}

impl Office {
    async fn new() -> Office {
        let mut ours = Company::new(1);
        ours.lets_in(ALICE, BOB, Role::Member, &[]);
        ours.lets_in(ALICE, ERIN, Role::Member, &[]);
        let mut theirs = Company::new(2);
        theirs.lets_in(ALICE, DORA, Role::Member, &[]);
        let bed = Bed::new();
        for company in [&ours, &theirs] {
            let account = company.account();
            let mut around = bed.desk.around();
            around.accounts.insert(account.to_string(), row(&account));
            around.registry.seed(&log_of(company));
        }
        let guest = Grantee::External {
            account: theirs.account(),
            member: member(DORA),
        };
        let who = [Grantee::Member(member(BOB)), guest];
        let rows = folder(&ours, PHOTOS, &who, GrantState::Active);
        bed.desk.around().registry.seed(&rows);

        let person = bed
            .authority
            .app(theirs.account(), &[(PHOTOS, AppPerms::READ)]);
        let guest = bed.guest(&person).await;
        let office = Office {
            dora: person.member,
            bed,
            ours,
            theirs,
            guest,
        };
        office.dora_may(May::Yes(Yes {
            owner: Some(office.ours.account()),
            space: Some(PHOTOS),
            places: Default::default(),
        }));
        office
    }

    /// What this node and the leader say about Dora's right from now on.
    fn dora_may(&self, may: May) {
        let mut around = self.bed.desk.around();
        around.rights.insert(self.dora, may.clone());
        around.rights_of_the_leader.insert(self.dora, may);
    }

    async fn asks(&self, space: Setting<SpaceId>, who: WhoIs) -> Got {
        let ask = MemberGet { space, who };
        self.bed.ask(&self.guest, ask, b"").await
    }

    /// What Dora's program makes of the answer.
    fn takes(&self, company: &Company, who: &WhoIs, got: &Got) -> Result<Account, NoProof> {
        let answer = got.done::<MemberGetAnswer>();
        let proof = MemberProof::read(&got.body).expect("a proof");
        let servers: &Servers = &self.bed.desk.signs;
        let signatures = document_verifier();
        let keys = Keys {
            documents: servers.documents(),
            signatures: &signatures,
        };
        let how = Head::New {
            pin: &mut HeadPin::new(),
            known: &Restores::new(),
            now: servers.time(Stamp::from_secs(NOW)),
            running: Running::since_the_start(Span::ZERO),
        };
        let mut knows = Account::new(company.account(), company.first_entry());
        knows.take(who, &answer.head, &proof, how, &keys)?;
        Ok(knows)
    }
}

/// The entries of a company as rows, and how far they were read.
pub(crate) fn log_of(company: &Company) -> Vec<Change> {
    let mut mark = None;
    let mut rows = Vec::new();
    for (sent, entry) in company.log() {
        let row = EntryRow {
            account: company.account(),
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
    let mark = mark.expect("a first entry");
    rows.push(Change::PutLogMark(mark));
    rows
}

/// A folder in which all of these may write, or might once.
pub(crate) fn folder(
    company: &Company,
    space: SpaceId,
    who: &[Grantee],
    state: GrantState,
) -> Vec<Change> {
    let now = SpaceRow {
        space,
        account: company.account(),
        kind: SpaceKind::Shared,
        key_epoch: Epoch::FIRST,
        history: HistoryMode::Full,
        chain_head: EndOfList {
            chain: ChainId::space(space),
            seq: ChainSeq::new(3),
            hash: Hash48::from_bytes([7; 48]),
        },
        created_by: member(ALICE),
        archived_at: None,
        history_days: None,
        new_objects: LockRule::None,
    };
    let grants = who.iter().map(|who| {
        let grant = Grant {
            grantee: *who,
            role: GrantRole::Editor,
            cap_bytes: None,
            payer: Payer::Owner,
            deletes: Deletes::WithinTheLimits,
            source: Source::Chain(ChainSeq::new(2)),
            state,
            added_at: company.now(),
            removed_at: match state {
                GrantState::Active => None,
                GrantState::Revoked => Some(company.now()),
            },
        };
        SpaceFact::Grant(space, grant)
    });
    let facts = std::iter::once(SpaceFact::Now(now)).chain(grants);
    let account = company.account();
    facts
        .map(|fact| Change::PutSpaceRow(SpaceRowOf { account, fact }))
        .collect()
}

fn who(n: u8) -> WhoIs {
    WhoIs::Member { member: member(n) }
}

const IN_THE_FOLDER: Setting<SpaceId> = Setting::Is(PHOTOS);

fn nobody() -> Refusal {
    let what = Missing::Person;
    NotFound { what }.into()
}

#[tokio::test]
async fn a_guest_can_check_who_somebody_in_the_folder_is() {
    let office = Office::new().await;
    // Bob, who may write there, and Alice, who may take somebody out of it.
    for n in [BOB, ALICE] {
        let got = office.asks(IN_THE_FOLDER, who(n)).await;
        let knows = office.takes(&office.ours, &who(n), &got).expect("a proof");
        assert_eq!(knows.member(&member(n)), Read::Known(Belongs::Yes), "{n}");
        assert_eq!(knows.member(&member(ERIN)), knows.member(&member(99)));
    }
    // Another guest of the folder is asked about in the same way, and the answer is about his company.
    let got = office.asks(IN_THE_FOLDER, who(DORA)).await;
    let knows = office
        .takes(&office.theirs, &who(DORA), &got)
        .expect("a proof");
    assert_eq!(knows.member(&member(DORA)), Read::Known(Belongs::Yes));
    let taken = office.takes(&office.ours, &who(DORA), &got);
    assert_eq!(taken.err(), Some(NoProof::OtherAccount));
}

#[tokio::test]
async fn a_guest_hears_the_same_about_a_stranger_and_an_invented_number() {
    let office = Office::new().await;
    for n in [ERIN, 99] {
        let got = office.asks(IN_THE_FOLDER, who(n)).await;
        assert_eq!(got.refused(), nobody(), "{n}");
        assert!(got.body.is_empty());
    }
}

/// Dora's connection stays open all day. At noon her company lets her go. This node has not read that yet, and the leader has.
#[tokio::test]
async fn a_guest_who_was_let_go_hears_nothing_more_on_an_open_connection() {
    let office = Office::new().await;
    let got = office.asks(IN_THE_FOLDER, who(BOB)).await;
    office
        .takes(&office.ours, &who(BOB), &got)
        .expect("a proof");

    let out = May::Revoked(WhatRevoked::Member);
    let desk = &office.bed.desk;
    desk.around().rights_of_the_leader.insert(office.dora, out);
    for n in [BOB, ERIN] {
        let got = office.asks(IN_THE_FOLDER, who(n)).await;
        let Refusal::Revoked(told) = got.refused() else {
            panic!("{:?}", got.refused());
        };
        assert_eq!(told.what, WhatRevoked::Member);
    }
}

/// Bob is taken out of his company. Whoever asks about him gets a proof that says so.
#[tokio::test]
async fn somebody_who_left_is_shown_as_out() {
    let mut office = Office::new().await;
    office.ours.takes_out(BOB);
    let rows = log_of(&office.ours);
    office.bed.desk.around().registry.seed(&rows);
    let got = office.asks(IN_THE_FOLDER, who(BOB)).await;
    let knows = office
        .takes(&office.ours, &who(BOB), &got)
        .expect("a proof");
    let says = knows.member(&member(BOB));
    assert!(
        matches!(says, Read::Known(Belongs::NoMore { .. })),
        "{says:?}"
    );
}

/// Without a space somebody asks about his own company, about anybody in it, and hears also that somebody is not there.
#[tokio::test]
async fn somebody_asks_about_his_own_company() {
    let office = Office::new().await;
    office.dora_may(May::Yes(Yes {
        owner: Some(office.theirs.account()),
        space: None,
        places: Default::default(),
    }));
    let got = office.asks(Setting::Unset, who(ALICE)).await;
    let knows = office
        .takes(&office.theirs, &who(ALICE), &got)
        .expect("a proof");
    assert_eq!(knows.member(&member(ALICE)), Read::Known(Belongs::Yes));
    let got = office.asks(Setting::Unset, who(99)).await;
    let knows = office
        .takes(&office.theirs, &who(99), &got)
        .expect("a proof");
    assert_eq!(knows.member(&member(99)), Read::NotThere);

    office.dora_may(May::Smaller);
    let got = office.asks(Setting::Unset, who(ALICE)).await;
    let Refusal::Forbidden(told) = got.refused() else {
        panic!("{:?}", got.refused());
    };
    assert_eq!(told.why, WhyForbidden::Role);
}

/// Nobody leads the metadata group, or the rows cannot be read. That is "ask again", and never "there is nobody like that".
#[tokio::test]
async fn what_cannot_be_read_now_is_no_no() {
    let office = Office::new().await;
    for (fault, why) in [
        (Fault::NoLeader, WhyWait::TooFew),
        (Fault::NoRows, WhyWait::Node),
    ] {
        office.bed.desk.around().fault = Some(fault);
        for n in [BOB, 99] {
            let got = office.asks(IN_THE_FOLDER, who(n)).await;
            assert_eq!(got.waits(), why, "{n}");
        }
        office.bed.desk.around().fault = None;
    }
    // An entry in the middle of the log is damaged.
    let mut rows = log_of(&office.ours);
    let Some(Change::AddEntry(row)) = rows.get_mut(1) else {
        panic!("a second entry");
    };
    row.entry.truncate(10);
    office.bed.desk.around().registry.seed(&rows[1..2]);
    let got = office.asks(IN_THE_FOLDER, who(BOB)).await;
    assert_eq!(got.waits(), WhyWait::Node);
}
