//! The gate kit (ARCH29 C3a; the owner's instruction of 2026-11-07): the exceptions of a gate live
//! at their sites, its debts are generated, and the ratchet is git and not a number a lane types.
//! A hand-counted [`Allow::exactly`](super::Allow::exactly) row is what lanes fitted to each
//! other's uncommitted hunks (OC-11: the units gate red in 22 files, the AR3 tables off by two or
//! three).
//!
//! The kit is additive: `Allow` and [`judge`](super::judge) stay for the gates that have not
//! moved, and every gate file written against them compiles unchanged.
//!
//! - [`annotation`]: `// gate:<needle> allow: <one sentence> [<register-id>]` at the hit, read by
//!   [`read`], which gives each hit its [`Site`] and lists the comments that are no annotation or
//!   take no hit.
//! - [`committed`]: a gate never reads an uncommitted register or table (SCHEMA-MONEY2-26): the
//!   last commit's copy of a file, with a documented fallback to the disk for a tree that is not a
//!   git work tree, and the list of files that differ from the last commit.
//! - [`baseline`]: the debt of a gate, a generated `<gate>.baseline.tsv` of counts per file and
//!   needle, which the kit can lower and cannot raise; git is the ratchet.
//! - [`judgement`]: [`judge`] takes the hits with their annotations, the old API's allowances and
//!   the [`Debt`], and answers with the findings; [`Gate::run`] is the whole gate. `GATE_BASELINE=
//!   write` lowers the baselines that fell, `=init` creates one, both on a clean tree only;
//!   `GATE_SLACK=fail` makes a baseline row above the code a finding ([`Slack`]).

pub mod annotation;
pub mod baseline;
pub mod committed;
pub mod judgement;

pub use annotation::{
    id_is_valid, notes_of, parse_annotation, read, Annotation, Note, Reading, Site, GRAMMAR,
    ID_GRAMMAR,
};
pub use baseline::{Delta, Table};
pub use committed::{changed, lookup, lookup_in, Committed, Lookup, Source};
pub use judgement::{
    judge, judge_in, judge_with, verdict, Debt, Gate, Mode, Slack, Verdict, ENV, SLACK_ENV,
};
