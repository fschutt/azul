//! The dry run over the real rules of the registry: what it says is what the servers then do.

use azlin_registry::account::delete::{apply_delete, DeleteFacts};
use azlin_registry::account::AccountOutcome;
use azlin_registry::base::{AccountId, AccountKind, LogIndex};
use azlin_registry::store::{Change, MemRegistry, Overlay, RegistryRead, RegistryStore};
use azlin_registry::testkit::Fixture;
use azlin_registry::{registry_digest, Applied, ApplyCtx, ApplyError};

use crate::dryrun::{
    compare_outcomes, dry_run_batch, ApplyFailure, OutcomeHash, Scratch, ScratchFault, Unwind,
};
use crate::testing::{Dice, NOW};

#[derive(Debug, Clone, Copy)]
enum Ask {
    Delete(AccountId),
    Cancel(AccountId),
    /// A fault in the program that this account runs into.
    Trap(AccountId),
}

fn apply(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    ask: &Ask,
) -> Result<Applied<AccountOutcome>, ApplyError> {
    let entry_hash = [7; 32];
    match *ask {
        Ask::Delete(account) => apply_delete(
            view,
            ctx,
            &DeleteFacts::Requested {
                account,
                entry_hash,
            },
        ),
        Ask::Cancel(account) => apply_delete(
            view,
            ctx,
            &DeleteFacts::Cancelled {
                account,
                entry_hash,
            },
        ),
        Ask::Trap(account) => {
            let done = apply_delete(
                view,
                ctx,
                &DeleteFacts::Requested {
                    account,
                    entry_hash,
                },
            );
            panic!("a fault in the program: {}", done.is_ok());
        }
    }
}

fn outcome_of(applied: &Applied<AccountOutcome>) -> OutcomeHash {
    OutcomeHash::of(format!("{:?} {:?}", applied.changes, applied.reply).as_bytes())
}

/// The registry's own scratch view, with the changes of the requests that went through.
struct OnTop<'a> {
    base: &'a MemRegistry,
    ctx: ApplyCtx,
    kept: Vec<Change>,
    open: Vec<Change>,
}

impl OnTop<'_> {
    fn view(&self) -> Overlay<'_, MemRegistry> {
        let mut view = Overlay::new(self.base);
        view.push(&self.kept);
        view.push(&self.open);
        view
    }
}

impl Scratch for OnTop<'_> {
    type Request = Ask;

    fn applied(&mut self) -> Result<LogIndex, ScratchFault> {
        Ok(LogIndex::ZERO)
    }

    fn savepoint(&mut self) -> Result<(), ScratchFault> {
        Ok(())
    }

    fn try_apply(&mut self, ask: &Ask) -> Result<OutcomeHash, ApplyFailure> {
        match apply(&self.view(), &self.ctx, ask) {
            Ok(applied) => {
                let outcome = outcome_of(&applied);
                self.open = applied.changes;
                Ok(outcome)
            }
            Err(ApplyError::Store(why)) => Err(ApplyFailure::Store(ScratchFault(why.to_string()))),
            Err(ApplyError::Invariant(why)) => Err(ApplyFailure::Rule(why.name)),
        }
    }

    fn rollback_to_savepoint(&mut self) -> Result<(), ScratchFault> {
        self.open.clear();
        Ok(())
    }

    fn release_savepoint(&mut self) -> Result<(), ScratchFault> {
        self.kept.append(&mut self.open);
        Ok(())
    }

    fn rollback_all(&mut self) -> Result<(), ScratchFault> {
        self.open.clear();
        Ok(())
    }
}

/// Six accounts, the same ones each time.
fn registry() -> (Fixture, Vec<AccountId>) {
    let mut fixture = Fixture::personal();
    let mut accounts = vec![fixture.account];
    for n in 1..6 {
        let account = AccountId::from_bytes([n; 16]);
        let row = fixture.account_row(account, AccountKind::Personal);
        fixture
            .reg
            .commit(&[Change::PutAccount(row)])
            .expect("a row");
        accounts.push(account);
    }
    (fixture, accounts)
}

/// Three hundred batches: what the dry run let through is applied by a server on its own copy, and it comes to the same outcomes and to
/// the same state.
#[test]
fn the_dry_run_is_the_real_apply() {
    let mut refused = 0;
    for seed in 1..=300 {
        let (leader, accounts) = registry();
        let mut dice = Dice::new(seed);
        let batch: Vec<Ask> = (0..12)
            .map(|_| {
                let account = accounts[dice.below(accounts.len() as u64) as usize];
                match dice.below(10) {
                    0 => Ask::Trap(account),
                    1..=5 => Ask::Delete(account),
                    _ => Ask::Cancel(account),
                }
            })
            .collect();
        let ctx = leader.ctx(1, NOW.as_secs());
        let mut scratch = OnTop {
            base: &leader.reg,
            ctx,
            kept: Vec::new(),
            open: Vec::new(),
        };
        let run = dry_run_batch(&mut scratch, batch, LogIndex::ZERO, &Unwind).expect("an answer");
        refused += run.refused.len();
        let expected_state = registry_digest(&scratch.view()).expect("a digest");
        let tried: Vec<OutcomeHash> = run.accepted.iter().map(|one| one.outcome).collect();

        let (mut server, _) = registry();
        let mut applied = Vec::new();
        for one in &run.accepted {
            let done = apply(&server.reg, &ctx, &one.request).expect("it stops no server");
            applied.push(outcome_of(&done));
            server.reg.commit(&done.changes).expect("a commit");
        }
        assert_eq!(compare_outcomes(&tried, &applied), Ok(()), "seed {seed}");
        assert_eq!(
            registry_digest(&server.reg).expect("a digest"),
            expected_state,
            "seed {seed}"
        );
    }
    assert!(refused > 0, "some requests ran into the fault");
}
