//! A plan for somebody whose account nobody knows yet: it is written down, waits, and makes one account.

use std::collections::BTreeMap;

use azlin_creds::SeedSigner;
use azlin_regbase::{AccountId, AccountKind, AnchorSet, LeaderTime, SignedBytes};
use azlin_seams::{ByteCount, Hash48};

use super::support::{
    account_id, at, ctx_at, day, erased_line, facts, paid_row, paper_of, policy_of, signed,
    FakeDefaults, Paper,
};
use crate::account::entitlement::open_invited;
use crate::account::{
    apply_invitation, AccountOutcome, AccountRefusal, AccountWrite, EntitlementError,
    EntitlementFacts, EntitlementVerifier, InvitationOutcome, InvitationPut,
};
use crate::rows::{AccountState, InvitationRow};
use crate::store::{Change, MemRegistry, RegistryRead, RegistryStore};
use crate::testkit::signing_key;

fn hash(n: u8) -> Hash48 {
    Hash48::from_bytes([n; 48])
}

/// The double of the verifier: which secret a paper is for, and what it gives.
#[derive(Default)]
struct Papers {
    good: BTreeMap<Vec<u8>, (Hash48, EntitlementFacts)>,
    /// Those whose key was revoked.
    revoked: Vec<SignedBytes>,
}

impl EntitlementVerifier for Papers {
    fn verify(
        &self,
        _: &SignedBytes,
        _: &AccountId,
        _: &AnchorSet,
        _: LeaderTime,
    ) -> Result<EntitlementFacts, EntitlementError> {
        Err(EntitlementError::ForSomebodyElse)
    }

    fn invitation(
        &self,
        signed: &SignedBytes,
        secret_hash: &Hash48,
        _: &AnchorSet,
        _: LeaderTime,
    ) -> Result<EntitlementFacts, EntitlementError> {
        let paper = self.good.get(signed.as_bytes());
        let (whom, facts) = paper.ok_or(EntitlementError::BadSignature)?;
        if whom != secret_hash {
            return Err(EntitlementError::ForSomebodyElse);
        }
        if self.revoked.contains(signed) {
            return Err(EntitlementError::KeyRevoked);
        }
        Ok(facts.clone())
    }
}

/// A team of five, until day 100.
fn team() -> EntitlementFacts {
    let mut facts = facts(account_id(0), 1).facts;
    facts.kind = AccountKind::Team;
    facts.seats = 5;
    facts.quota = ByteCount::gib(100);
    facts
}

#[derive(Default)]
struct World {
    papers: Papers,
    registry: MemRegistry,
}

impl World {
    /// The paper `tag` for the secret `n`.
    fn signs(&mut self, tag: &str, n: u8, facts: EntitlementFacts) -> InvitationPut {
        self.knows(signed(tag), n, facts)
    }

    /// The same, for these bytes.
    fn knows(&mut self, signed: SignedBytes, n: u8, facts: EntitlementFacts) -> InvitationPut {
        let paper = (hash(n), facts);
        self.papers.good.insert(signed.as_bytes().to_vec(), paper);
        InvitationPut {
            secret_hash: hash(n),
            signed,
        }
    }

    fn put(&mut self, cmd: &InvitationPut, now: LeaderTime) -> InvitationOutcome {
        let done = apply_invitation(&self.registry, &self.papers, &ctx_at(1, now), cmd).unwrap();
        self.registry.commit(&done.changes).unwrap();
        done.reply
    }

    fn row(&self, n: u8) -> Option<InvitationRow> {
        self.registry.invitation(&hash(n)).unwrap()
    }

    /// Account `n` shows the secret of `row`.
    fn opens(&mut self, n: u8, row: &InvitationRow, now: LeaderTime) -> AccountOutcome {
        let account = account_id(n);
        let ctx = ctx_at(2, now);
        let done = open_invited(
            &self.registry,
            &self.papers,
            &FakeDefaults,
            &ctx,
            &account,
            row,
        )
        .unwrap();
        self.registry.commit(&done.changes).unwrap();
        done.reply
    }
}

fn refused(why: AccountRefusal) -> AccountOutcome {
    AccountOutcome::Refused(why)
}

#[test]
fn whoever_shows_the_secret_first_gets_the_plan_of_the_paper() {
    let mut world = World::default();
    let paper = world.signs("a team", 1, team());
    assert_eq!(world.put(&paper, at(0, 5)), InvitationOutcome::Open);
    let row = world.row(1).expect("it is written down");
    assert_eq!((row.used_by, row.over_from), (None, day(100)));
    assert_eq!(row.signed, paper.signed);

    let AccountOutcome::Done(done) = world.opens(7, &row, at(3, 0)) else {
        panic!("the paper is good");
    };
    assert_eq!(
        (done.write, done.state),
        (AccountWrite::Created, AccountState::Writable)
    );
    let account = world.registry.account(&account_id(7)).unwrap().unwrap();
    assert_eq!((account.kind, account.seats), (AccountKind::Team, 5));
    assert_eq!(account.quota, ByteCount::gib(100));
    assert_eq!(account.period_until, Some(day(100)));
    assert_eq!(account.entitlement, Some(paper.signed));
    assert_eq!(account.policy, policy_of(AccountKind::Team));
}

/// The operator heard no answer and brings it again. Somebody has used it by then, and it does not open a second time.
#[test]
fn a_used_invitation_that_is_brought_again_stays_used() {
    let mut world = World::default();
    let paper = world.signs("a team", 1, team());
    assert_eq!(world.put(&paper, at(0, 0)), InvitationOutcome::Open);
    assert_eq!(world.put(&paper, at(0, 9)), InvitationOutcome::Already);
    let mut used = world.row(1).unwrap();
    used.used_by = Some(account_id(7));
    world
        .registry
        .commit(&[Change::PutInvitation(used.clone())])
        .unwrap();
    assert_eq!(world.put(&paper, at(1, 0)), InvitationOutcome::Already);
    assert_eq!(world.row(1), Some(used));
}

/// Two papers with one secret would be two plans for one link.
#[test]
fn a_second_paper_for_the_same_secret_is_refused_while_the_first_one_counts() {
    let mut world = World::default();
    let first = world.signs("old", 1, team());
    let mut more = team();
    more.seats = 500;
    let second = world.signs("new", 1, more);
    assert_eq!(world.put(&first, at(0, 0)), InvitationOutcome::Open);
    let conflict = InvitationOutcome::Refused(AccountRefusal::EntitlementConflict);
    assert_eq!(world.put(&second, at(0, 0)), conflict);
    assert_eq!(world.row(1).unwrap().signed, first.signed);

    // The key of the first one was stolen, and a new key signs. The link that Anna has works again.
    world.papers.revoked.push(first.signed.clone());
    let row = world.row(1).unwrap();
    assert_eq!(
        world.opens(7, &row, at(1, 0)),
        refused(AccountRefusal::KeyRevoked)
    );
    assert_eq!(world.put(&second, at(1, 0)), InvitationOutcome::Open);
    assert_eq!(world.row(1).unwrap().signed, second.signed);

    // But not after somebody has used it.
    let mut used = world.row(1).unwrap();
    used.used_by = Some(account_id(7));
    used.signed = first.signed;
    world
        .registry
        .commit(&[Change::PutInvitation(used)])
        .unwrap();
    let gone = InvitationOutcome::Refused(AccountRefusal::InvitationUsed);
    assert_eq!(world.put(&second, at(1, 0)), gone);
}

/// The payments key is stolen at noon. The operator signs this morning's invitation again with a new key, and nothing in it is
/// another: the day is the same one. RED when the group says that it has this one already, because Anna's link then never opens.
#[test]
fn an_invitation_that_is_signed_again_on_the_day_of_the_theft_opens() {
    let mut world = World::default();
    let says = Paper {
        whom: account_id(0),
        facts: team(),
    };
    let by = |key: u8| paper_of(&SeedSigner::new(signing_key(key)), &says, 1);
    let morning = world.knows(by(0x51), 1, team());
    let afternoon = world.knows(by(0x52), 1, team());
    assert_eq!(world.put(&morning, at(3, 0)), InvitationOutcome::Open);
    // while the key counts, the second one is a repeat
    assert_eq!(world.put(&afternoon, at(3, 1)), InvitationOutcome::Already);
    assert_eq!(world.row(1).unwrap().signed, morning.signed);

    world.papers.revoked.push(morning.signed.clone());
    assert_eq!(world.put(&afternoon, at(3, 2)), InvitationOutcome::Open);
    let row = world.row(1).unwrap();
    assert_eq!(row.signed, afternoon.signed);
    let AccountOutcome::Done(done) = world.opens(7, &row, at(3, 3)) else {
        panic!("the new paper is good");
    };
    assert_eq!(done.write, AccountWrite::Created);
    // whoever brings it once more after that gives nobody a second plan
    let mut used = row;
    used.used_by = Some(account_id(7));
    let written = Change::PutInvitation(used.clone());
    world.registry.commit(&[written]).unwrap();
    assert_eq!(world.put(&afternoon, at(3, 4)), InvitationOutcome::Already);
    assert_eq!(world.row(1), Some(used));
}

#[test]
fn an_invitation_ends_with_its_last_day() {
    let mut world = World::default();
    let paper = world.signs("a team", 1, team());
    assert_eq!(world.put(&paper, at(99, 86_399)), InvitationOutcome::Open);
    let row = world.row(1).unwrap();
    assert_eq!(
        world.opens(7, &row, at(100, 0)),
        refused(AccountRefusal::InvitationOver)
    );
    let late = world.signs("too late", 2, team());
    let over = InvitationOutcome::Refused(AccountRefusal::InvitationOver);
    assert_eq!(world.put(&late, at(100, 0)), over);
    assert_eq!(world.row(2), None);
    let mut endless = team();
    endless.period_until = None;
    let endless = world.signs("without an end", 3, endless);
    let bad = InvitationOutcome::Refused(AccountRefusal::BadEntitlement);
    assert_eq!(world.put(&endless, at(0, 0)), bad);
}

#[test]
fn a_paper_that_is_not_for_this_secret_is_not_written_down() {
    let mut world = World::default();
    let mut paper = world.signs("a team", 1, team());
    paper.secret_hash = hash(2);
    let wrong = InvitationOutcome::Refused(AccountRefusal::WrongAccount);
    assert_eq!(world.put(&paper, at(0, 0)), wrong);
    let forged = InvitationPut {
        secret_hash: hash(1),
        signed: signed("forged"),
    };
    let bad = InvitationOutcome::Refused(AccountRefusal::BadEntitlement);
    assert_eq!(world.put(&forged, at(0, 0)), bad);
    assert_eq!((world.row(1), world.row(2)), (None, None));
}

/// Anna has a plan that she pays for, and tries a link that was meant for somebody new.
#[test]
fn an_account_that_somebody_pays_for_does_not_change_by_an_invitation() {
    let mut world = World::default();
    let mine = paid_row(account_id(7), AccountKind::Family, day(200));
    world
        .registry
        .commit(&[Change::PutAccount(mine.clone())])
        .unwrap();
    let paper = world.signs("a team", 1, team());
    world.put(&paper, at(0, 0));
    let row = world.row(1).unwrap();
    let conflict = refused(AccountRefusal::EntitlementConflict);
    assert_eq!(world.opens(7, &row, at(1, 0)), conflict);
    assert_eq!(world.registry.account(&account_id(7)).unwrap(), Some(mine));
}

#[test]
fn an_invitation_brings_no_erased_account_back() {
    let mut world = World::default();
    let paper = world.signs("a team", 1, team());
    world.put(&paper, at(0, 0));
    let row = world.row(1).unwrap();
    world
        .registry
        .commit(&[erased_line(account_id(7))])
        .unwrap();
    let gone = refused(AccountRefusal::Erased);
    assert_eq!(world.opens(7, &row, at(1, 0)), gone);
    assert_eq!(world.registry.account(&account_id(7)).unwrap(), None);
    // Its secret is not used up by that.
    let AccountOutcome::Done(_) = world.opens(8, &row, at(1, 0)) else {
        panic!("somebody else can use it");
    };
}

/// A verifier that knows no invitations opens none.
#[test]
fn without_a_check_of_invitations_there_are_none() {
    struct Old;
    impl EntitlementVerifier for Old {
        fn verify(
            &self,
            _: &SignedBytes,
            _: &AccountId,
            _: &AnchorSet,
            _: LeaderTime,
        ) -> Result<EntitlementFacts, EntitlementError> {
            Ok(team())
        }
    }
    let cmd = InvitationPut {
        secret_hash: hash(1),
        signed: signed("a team"),
    };
    let done = apply_invitation(&MemRegistry::new(), &Old, &ctx_at(1, at(0, 0)), &cmd).unwrap();
    let wrong = InvitationOutcome::Refused(AccountRefusal::WrongAccount);
    assert_eq!((done.reply, done.changes.len()), (wrong, 0));
}
