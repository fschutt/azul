//! A program asks this node for its spaces, and reads the answer as every client does.

use azlin_creds::{GrantClaims, Scope, Scopes};
use azlin_guest_proof::testkit::{member, Company};
use azlin_regbase::{AccountId, AccountKind, AccountRole, MemberKind, PolicyEpoch};
use azlin_registry::rows::{AppFacts, AppScopes, MemberState};
use azlin_registry::testkit::Fixture;
use azlin_registry::Change;
use azlin_seams::SpaceId;
use azlin_spaces::{GrantState, Grantee};
use azlin_teamlog::Role;
use azlin_wire::body::Body;
use azlin_wire::refuse::{Refusal, WhatRevoked, WhyWait};
use azlin_wire::verbs::{Rest, SpaceIs};

use super::super::allowed::{May, Yes};
use super::super::guests::tests::{folder, log_of, ALICE, DORA, PHOTOS};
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
        let ours = Company::new(1);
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
        self.bed.ask(&self.guest, SpaceList { after }, b"").await
    }
}

/// The spaces with their accounts, after the checks of a client.
fn whole(asked: Setting<SpaceId>, got: &Got) -> Vec<(SpaceId, AccountId)> {
    let answer = got.done::<SpaceListAnswer>();
    assert_eq!(answer.rest, Rest::End);
    let body = OwnSpaces::read(&got.body).expect("a list");
    let next = answer.next(&SpaceList { after: asked }, &body);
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
