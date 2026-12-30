//! A program asks this node for its spaces, and reads the answer as every client does.

use azlin_creds::{GrantClaims, Scope, Scopes};
use azlin_guest_proof::testkit::{device, member, Company};
use azlin_proto::contract4::native::Status;
use azlin_regbase::{AccountId, AccountKind, AccountRole, HelloFrom, MemberKind, PolicyEpoch};
use azlin_registry::rows::{AppFacts, AppScopes, DeviceState, MemberState};
use azlin_registry::testkit::Fixture;
use azlin_registry::Change;
use azlin_spaces::{GrantState, Grantee};
use azlin_teamlog::Role;
use azlin_wire::body::Body;
use azlin_wire::refuse::{Forbidden, Refusal, WhatRevoked, WhyWait};
use azlin_wire::verbs::{Others, SpaceIs, SpacesRest, UnmanagedSpace, WhichSpaces};

use super::super::allowed::Yes;
use super::super::guests::tests::{folder, log_of, ALICE, BOB, DORA, PHOTOS};
use super::super::session::Guest;
use super::super::test_bed::{row, Bed, Fault, Got, Person};
use super::*;

/// In Dora's own company.
const SKETCHES: SpaceId = SpaceId::from_bytes([0x50; 16]);

/// Alice's company with a folder in which Dora is a guest, and Dora's own company. Her calendar program is on a connection.
struct Office {
    bed: Bed,
    ours: Company,
    theirs: Company,
    guest: Guest,
}

impl Office {
    async fn new() -> Office {
        let mut ours = Company::new(1);
        ours.lets_in(ALICE, BOB, Role::Member, &[]);
        let mut theirs = Company::new(2);
        theirs.lets_in(ALICE, DORA, Role::Member, &[]);
        let bed = Bed::new();
        let made = Fixture::new();
        for company in [&ours, &theirs] {
            let account = company.account();
            let mut around = bed.desk.around();
            around.accounts.insert(account.to_string(), row(&account));
            let first = made.account_row(account, AccountKind::Team);
            around.registry.seed(&[Change::PutAccount(first)]);
            around.registry.seed(&log_of(company));
        }
        let account = theirs.account();
        let role = AccountRole::Member;
        let mut dora = made.member_row(account, member(DORA), role, MemberState::Active);
        dora.kind = MemberKind::App;
        dora.app = Some(AppFacts {
            apps: AppScopes::new(b"calendar\n".to_vec()).expect("a short name"),
            expires_at: None,
            attestation_policy: None,
        });
        bed.desk.around().registry.seed(&[Change::PutMember(dora)]);

        let person = Person {
            member: member(DORA),
            ..bed.authority.device(account)
        };
        let claims = GrantClaims {
            policy_epoch: PolicyEpoch::new(1),
            scopes: Some(Scopes::new(vec![Scope::AppItself]).expect("one scope")),
            place: theirs.place(),
            ..person.claims()
        };
        let person = person.with(bed.authority.sign(claims));
        let guest = bed.guest(&person).await;
        let office = Office {
            bed,
            ours,
            theirs,
            guest,
        };
        office.is_guest(GrantState::Active);
        office.may_ask(May::Yes(Yes {
            owner: Some(account),
            space: None,
            places: Default::default(),
        }));
        office
    }

    fn is_guest(&self, state: GrantState) {
        let dora = Grantee::External {
            account: self.theirs.account(),
            member: member(DORA),
        };
        let rows = folder(&self.ours, PHOTOS, &[dora], state);
        self.bed.desk.around().registry.seed(&rows);
    }

    /// What the node and the leader say to a question about her account.
    fn may_ask(&self, may: May) {
        let mut around = self.bed.desk.around();
        around.rights.insert(member(DORA), may.clone());
        around.rights_of_the_leader.insert(member(DORA), may);
    }

    async fn asks(&self, after: Setting<SpaceId>) -> Got {
        self.bed.ask(&self.guest, mine(after), b"").await
    }

    /// Somebody of Alice's company at his laptop. What he may see there says the registry.
    async fn at_a_laptop(&self, n: u8) -> Guest {
        let (account, person) = (self.ours.account(), member(n));
        let made = Fixture::new();
        let role = AccountRole::Member;
        let row = made.member_row(account, person, role, MemberState::Active);
        let laptop = made.device_row(account, person, device(n), DeviceState::Active);
        let yes = May::Yes(Yes {
            owner: Some(account),
            space: None,
            places: Default::default(),
        });
        {
            let mut around = self.bed.desk.around();
            let rows = [Change::PutMember(row), Change::PutDevice(laptop)];
            around.registry.seed(&rows);
            around.rights.insert(person, yes.clone());
            around.rights_of_the_leader.insert(person, yes);
        }
        let person = Person {
            member: person,
            ..self.bed.authority.device(account)
        };
        let claims = GrantClaims {
            device: Some(device(n)),
            policy_epoch: PolicyEpoch::new(1),
            place: self.ours.place(),
            ..person.claims()
        };
        let person = person.with(self.bed.authority.sign(claims));
        let (guest, exporter) = self.bed.stranger();
        let shown = person.shows_as(HelloFrom::Device(device(n)), exporter);
        let (got, _) = self.bed.hello(&guest, &shown).await;
        assert_eq!(got.status(), Status::Ok, "{got:?}");
        guest
    }
}

fn mine(after: Setting<SpaceId>) -> SpaceList {
    let which = WhichSpaces::Mine;
    SpaceList { which, after }
}

/// The spaces of the company that nobody takes care of. `without`: as if this one had left.
fn left_alone(without: Setting<MemberId>) -> SpaceList {
    SpaceList {
        which: WhichSpaces::WithoutManager { without },
        after: Setting::Unset,
    }
}

/// The spaces with their accounts, after the checks of a client.
fn whole(asked: Setting<SpaceId>, got: &Got) -> Vec<(SpaceId, AccountId)> {
    let answer = got.done::<SpaceListAnswer>();
    assert_eq!(answer.rest, SpacesRest::End);
    let body = OwnSpaces::read(&got.body).expect("a list");
    let next = answer.next(&mine(asked), &body);
    assert_eq!(next.expect("a part that goes on"), None);
    let spaces = body.spaces.as_slice().iter();
    spaces
        .map(|own| {
            assert_eq!(own.state, SpaceIs::InUse);
            (own.space, own.account)
        })
        .collect()
}

#[tokio::test]
async fn a_guest_finds_the_space_of_the_other_account() {
    let office = Office::new().await;
    let photos = (PHOTOS, office.ours.account());
    let got = office.asks(Setting::Unset).await;
    assert_eq!(whole(Setting::Unset, &got), [photos]);

    let rows = folder(
        &office.theirs,
        SKETCHES,
        &[Grantee::Member(member(DORA))],
        GrantState::Active,
    );
    office.bed.desk.around().registry.seed(&rows);
    let got = office.asks(Setting::Unset).await;
    let sketches = (SKETCHES, office.theirs.account());
    assert_eq!(whole(Setting::Unset, &got), [sketches, photos]);
    let after = Setting::Is(SKETCHES);
    let got = office.asks(after).await;
    assert_eq!(whole(after, &got), [photos]);
}

#[tokio::test]
async fn who_was_taken_out_does_not_hear_of_it() {
    let office = Office::new().await;
    office.is_guest(GrantState::Revoked);
    let got = office.asks(Setting::Unset).await;
    assert_eq!(whole(Setting::Unset, &got), []);

    // Now her own company lets her go. This node has read it, and she hears it instead of a list.
    office.may_ask(May::Revoked(WhatRevoked::Member));
    let got = office.asks(Setting::Unset).await;
    let Refusal::Revoked(told) = got.refused() else {
        panic!("{:?}", got.refused());
    };
    assert_eq!(told.what, WhatRevoked::Member);
    assert!(got.body.is_empty());
}

/// Alice owns the company. The photos have no manager, and Dora of the other company is in them. Then she is taken out, and nobody is left.
#[tokio::test]
async fn an_owner_hears_which_spaces_nobody_takes_care_of() {
    let office = Office::new().await;
    let alice = office.at_a_laptop(ALICE).await;
    for (state, others) in [
        (GrantState::Active, Others::SomebodyIsIn),
        (GrantState::Revoked, Others::Nobody),
    ] {
        office.is_guest(state);
        let asked = left_alone(Setting::Is(member(BOB)));
        let got = office.bed.ask(&alice, asked.clone(), b"").await;
        let answer = got.done::<SpaceListAnswer>();
        let body = UnmanagedSpaces::read(&got.body).expect("a list");
        let next = answer.next_unmanaged(&asked, &body);
        assert_eq!(next.expect("a part that goes on"), None);
        let photos = UnmanagedSpace {
            space: PHOTOS,
            state: SpaceIs::InUse,
            others,
        };
        assert_eq!(body.spaces.as_slice(), [photos]);
    }
}

/// Bob is a member like every other one, so he does not hear which folders the company has.
#[tokio::test]
async fn a_member_hears_nothing_about_the_whole_company() {
    let office = Office::new().await;
    let bob = office.at_a_laptop(BOB).await;
    let got = office.bed.ask(&bob, left_alone(Setting::Unset), b"").await;
    let why = WhyForbidden::Role;
    assert_eq!(got.refused(), Refusal::Forbidden(Forbidden { why }));
    assert!(got.body.is_empty());
}

/// Alice wants to let Bob go. A list that is too short would tell her that nothing is lost with him.
#[tokio::test]
async fn a_server_that_cannot_read_does_not_say_that_all_have_a_manager() {
    let office = Office::new().await;
    let alice = office.at_a_laptop(ALICE).await;
    for (fault, why) in [
        (Fault::NoLeader, WhyWait::TooFew),
        (Fault::NoRows, WhyWait::Node),
    ] {
        office.bed.desk.around().fault = Some(fault);
        let got = office
            .bed
            .ask(&alice, left_alone(Setting::Unset), b"")
            .await;
        assert_eq!(got.waits(), why);
        assert!(got.body.is_empty());
        office.bed.desk.around().fault = None;
    }
}

/// Nobody leads the metadata group, or no row can be read, or an entry of her company is damaged. A program that heard "no spaces" would make
/// a new, empty one, and its person would think that her files are gone.
#[tokio::test]
async fn a_server_that_cannot_read_gives_no_empty_list() {
    let office = Office::new().await;
    for (fault, why) in [
        (Fault::NoLeader, WhyWait::TooFew),
        (Fault::NoRows, WhyWait::Node),
    ] {
        office.bed.desk.around().fault = Some(fault);
        let got = office.asks(Setting::Unset).await;
        assert_eq!(got.waits(), why);
        assert!(got.body.is_empty());
        office.bed.desk.around().fault = None;
    }
    let mut damaged = log_of(&office.theirs);
    let Some(Change::AddEntry(row)) = damaged.get_mut(1) else {
        panic!("a second entry");
    };
    row.entry.truncate(10);
    office.bed.desk.around().registry.seed(&damaged[1..2]);
    let got = office.asks(Setting::Unset).await;
    assert_eq!(got.waits(), WhyWait::Node);
}
