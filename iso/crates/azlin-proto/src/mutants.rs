//! The mutation standard (RF16, classes K29 and K30): a guard that a fix added is proved by
//! turning it OFF and watching a test fail. The verifiers did that by hand (B6-2's M1 to M4, the
//! C4 tables, T11) and the step was not kept, so the next change to a test lost it. Here it is
//! kept: a [`Mutant`] is a named guard with the tests that must fail without it ([`Killer`]), the
//! product line carries `mutant!("id")`, and `iso/scripts/mutants.sh` runs each killer twice, with
//! `AZLIN_MUTANT=<id>` (it must fail) and without (it must pass).
//!
//! ```ignore
//! if !azlin_proto::mutant!("batch_fdatasync") {
//!     for v in written { v.sync_via(faults, label)?; }
//! }
//! ```
//!
//! The macro is `false` unless the crate is built with the feature `mutants`. The feature is turned
//! on by the `dev` features of azinit and azctl and by NOTHING that ships:
//! `ar3_4_no_shipped_build_has_mutants` reads every manifest and every image command line. The
//! registry starts empty: a row exists when its `mutant!` site does (B30-MUTANTS places the lines,
//! one commit per crate, in the test round); the ids still to place are [`UNPLACED`]. The other
//! gates of the standard are `ar3_4_mutant_sites_match_the_registry` (the sites and the rows are
//! the same set) and `ar3_4_every_mutant_has_a_killer_that_exists`.

/// What must fail without the guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Killer {
    /// A unit test, as `crate::module::path::test_name`.
    Test(&'static str),
    /// A chaos scenario of `azctl test chaos`, by name: for the guards only a cluster can see.
    Chaos(&'static str),
    /// A gate test of azlin-proto, by name.
    Gate(&'static str),
}

/// One guard that can be turned off.
#[derive(Debug, Clone, Copy)]
pub struct Mutant {
    /// The id the macro names and `AZLIN_MUTANT` carries.
    pub id: &'static str,
    /// What the line establishes (the property a test must hold).
    pub guard: &'static str,
    /// Where the `mutant!` line is: `file::function`.
    pub site: &'static str,
    /// The tests that must fail with the guard off. At least one.
    pub killers: &'static [Killer],
}

/// The guards with a `mutant!` line. A row without its line, or a line without its row, fails
/// `ar3_4_mutant_sites_match_the_registry`.
pub const MUTANTS: &[Mutant] = &[];

/// The ids the standard asks for (AR3-4's seed list, the backend ones) that have no site yet, each
/// to be placed by the lane of its finding or by B30-MUTANTS. It only shrinks: an id placed moves
/// to [`MUTANTS`] with its killers.
pub const UNPLACED: &[&str] = &[
    "batch_fdatasync",
    "batch_sync_retired",
    "tombstone_marks_wrote",
    "hrana_begin_error_read",
    "hrana_commit_rollback_discriminator",
    "event_queue_drops_on_any_failure",
    "heartbeat_backoff_off",
    "restore_snapshot_fetch_error_passes_over",
    "restore_404_sidecar_dropped",
    "audit_budget_oldest_first",
    "set_aside_no_notice",
    "canary_cache_hit_allowed",
    "canary_no_evidence_pages",
    "compaction_watch_off",
    "heal_order_reversed",
    "backfill_not_resumed",
    "repair_pause_ignored",
    "slow_disk_waited_on",
    "gc_row_end_by_clock",
    "retention_ignores_stale_control",
    "restore_request_age_gate_off",
    "raft_gate_unknown_is_base",
    "init_probe_plain_http",
    "keychain_read_error_as_absent",
    "refund_undo_on_any_error",
    "give_back_on_maybe",
    "trial_item3_ticks_on_failed_drill",
    "trial_item1_ticks_on_zero_suites",
    "audit_size_only_counted_as_blake3",
    "page_unknown_class_resolves",
];

/// The environment variable that names the one mutant of a process.
pub const ENV: &str = "AZLIN_MUTANT";

/// Whether the mutant `id` is the one this process runs with: always `false` without the feature
/// `mutants`, so a shipped build carries a constant `false` at every site. One mutant per process,
/// read once.
#[inline(always)]
#[must_use]
pub fn on(id: &str) -> bool {
    #[cfg(feature = "mutants")]
    {
        static ACTIVE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        ACTIVE
            .get_or_init(|| std::env::var(ENV).ok().filter(|v| !v.is_empty()))
            .as_deref()
            == Some(id)
    }
    #[cfg(not(feature = "mutants"))]
    {
        let _ = id;
        false
    }
}

/// `mutant!("id")`: whether the guard `id` is turned off in this process (see the module).
#[macro_export]
macro_rules! mutant {
    ($id:literal) => {
        $crate::mutants::on($id)
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Without the feature (the default build, and so a shipped one) no id is ever on, whatever
    /// the environment says. (With it, the variable names the one mutant: the runner's job.)
    #[cfg(not(feature = "mutants"))]
    #[test]
    fn a_default_build_runs_no_mutant() {
        assert!(!on("batch_fdatasync"));
        assert!(!crate::mutant!("batch_fdatasync"));
        assert!(!on(""));
    }

    /// `iso/scripts/mutants.sh` reads the registry through this: with `AZLIN_MUTANTS_LIST=1` it
    /// prints one `MUTANT<TAB>id<TAB>kind<TAB>spec` line per killer, and does nothing otherwise.
    #[test]
    fn list_the_registry_for_the_runner() {
        if std::env::var_os("AZLIN_MUTANTS_LIST").is_none() {
            return;
        }
        for m in MUTANTS {
            for k in m.killers {
                let (kind, spec) = match k {
                    Killer::Test(t) => ("test", *t),
                    Killer::Chaos(c) => ("chaos", *c),
                    Killer::Gate(g) => ("gate", *g),
                };
                println!("MUTANT\t{}\t{kind}\t{spec}", m.id);
            }
        }
    }

    #[test]
    fn the_unplaced_ids_are_unique_and_not_registered() {
        let mut seen = std::collections::BTreeSet::new();
        for id in UNPLACED {
            assert!(seen.insert(*id), "{id}: twice");
            assert!(
                id.chars()
                    .all(|c| c.is_ascii_lowercase() || c == '_' || c.is_ascii_digit()),
                "{id}"
            );
            assert!(
                !MUTANTS.iter().any(|m| m.id == *id),
                "{id}: placed and unplaced"
            );
        }
        assert_eq!(UNPLACED.len(), 30);
        for m in MUTANTS {
            assert!(!m.killers.is_empty(), "{}: a mutant nothing kills", m.id);
        }
    }
}
