//! The judgement of a gate of the kit (ARCH29 C3a): [`judge`] takes what [`read`] found (the hits,
//! each with the annotation that excuses it, and the findings about the annotations), the
//! [`Allow`]ances of the gates that have not moved to the kit yet, and the [`Debt`] the gate
//! carries, and answers with the findings; empty, the gate holds.
//!
//! A hit is judged in this order, so the comment at the site is the first word:
//!
//! 1. an annotation on its line or the line above excuses it (`// gate:<needle> allow: <why>`),
//!    and it counts nowhere;
//! 2. an [`Allow`] that takes it (`Allow::exactly` stays for the migration, its count and its
//!    "nothing uses it" check as before);
//! 3. the debt: with [`Debt::Baseline`], the hits that are left are counted per file and needle
//!    against the committed baseline ([`Table::excess`]): more fails, fewer is a note, a file or
//!    needle with no row is more. With [`Debt::None`] each of them fails with its file and line.
//!
//! `GATE_BASELINE=write` lowers the baselines of the gates it runs (only the rows that fell; a rise
//! or a new file is refused) and `GATE_BASELINE=init` creates one that does not exist. Both are the
//! work of a clean tree: a baseline records committed code, so the writer refuses while any file
//! the gate read, or the baseline, differs from the last commit ([`changed`]), where CI runs (`CI`
//! or `AZ_CI`), and outside a git work tree. The judgement reads the baseline as the last commit
//! holds it ([`lookup_in`]), so a half-edited baseline of another lane never moves a verdict.
//!
//! A row that is above what the code holds (a site was fixed and the baseline not lowered) is a
//! note on stderr, which a passing `cargo test` never shows, and leaves headroom that a new site
//! in the same file and needle then fills unseen. `GATE_SLACK=fail` ([`Slack`]; `ci-local.sh
//! --tests` and the coordinator's RUN set it) makes each such row a finding that names the command
//! that lowers it; locally it stays a note, so a lane is not stopped by a neighbour's fix.

use std::path::Path;

use super::annotation::{read, Reading, Site};
use super::baseline::{Delta, Table};
use super::committed::{changed, lookup_in, Committed, Lookup};
use crate::pins::gate::{apply, files, repo, self_test, Allow, Hit, Needle, Root};
use crate::pins::in_ci;

/// The environment switch that writes baselines: `write` or `init`.
pub const ENV: &str = "GATE_BASELINE";

/// The environment switch that makes a baseline row above the code a finding: `fail`.
pub const SLACK_ENV: &str = "GATE_SLACK";

/// The debt a gate carries beside its annotations and allowances.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Debt {
    /// None: every hit is excused at its site or by an allowance, or it fails.
    None,
    /// A generated baseline, as a path from the repository's root that ends in
    /// `.baseline.tsv` (by convention `iso/gates/<gate>.baseline.tsv`). The hits that remain are
    /// counted against it.
    Baseline(&'static str),
}

/// What `GATE_BASELINE` asks of this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Judge only.
    Judge,
    /// Lower the baselines that fell (`GATE_BASELINE=write`).
    Write,
    /// Create a baseline that does not exist yet (`GATE_BASELINE=init`).
    Init,
}

impl Mode {
    /// The mode of the variables `GATE_BASELINE`, `CI` and `AZ_CI`: unset or empty judges; `write`
    /// and `init` write, and are refused where CI runs (as `UPDATE_PINS` is: CI only checks, so no
    /// baseline can rewrite itself and pass there); any other word is an error.
    pub fn parse(var: Option<&str>, ci: Option<&str>, az_ci: Option<&str>) -> Result<Mode, String> {
        let wanted = match var {
            None | Some("") => return Ok(Mode::Judge),
            Some("write") => Mode::Write,
            Some("init") => Mode::Init,
            Some(other) => {
                return Err(format!(
                    "{ENV}={other}: the words are `write` (lower the baselines that fell) and `init` (create a baseline that does not exist)"
                ))
            }
        };
        if in_ci(ci, az_ci) {
            return Err(format!(
                "{ENV} where CI runs (CI or AZ_CI is set): CI only checks the baselines. Write them on a checkout and commit the diff"
            ));
        }
        Ok(wanted)
    }

    /// [`Mode::parse`] of this process's environment.
    pub fn from_env() -> Result<Mode, String> {
        let get = |name: &str| match std::env::var(name) {
            Ok(v) => Ok(Some(v)),
            Err(std::env::VarError::NotPresent) => Ok(None),
            Err(std::env::VarError::NotUnicode(_)) => Err(format!("{name} is not valid Unicode")),
        };
        let var = get(ENV)?;
        let ci = get("CI")?;
        let az_ci = get("AZ_CI")?;
        Mode::parse(var.as_deref(), ci.as_deref(), az_ci.as_deref())
    }
}

/// What a baseline row that is above what the code holds means to this run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slack {
    /// A note on stderr (the local default: a lane that is not the one that fixed the site is not
    /// stopped by it).
    Note,
    /// A finding that names the command that lowers the row (`GATE_SLACK=fail`).
    Fail,
}

impl Slack {
    /// The mode of the variable `GATE_SLACK`: unset or empty is a note, `fail` is a finding, any
    /// other word is an error (a misspelt switch must not read as the default).
    pub fn parse(var: Option<&str>) -> Result<Slack, String> {
        match var {
            None | Some("") => Ok(Slack::Note),
            Some("fail") => Ok(Slack::Fail),
            Some(other) => Err(format!(
                "{SLACK_ENV}={other}: the word is `fail` (a baseline row above the code is a finding); unset it for a note"
            )),
        }
    }

    /// [`Slack::parse`] of this process's environment.
    pub fn from_env() -> Result<Slack, String> {
        match std::env::var(SLACK_ENV) {
            Ok(v) => Slack::parse(Some(&v)),
            Err(std::env::VarError::NotPresent) => Slack::parse(None),
            Err(std::env::VarError::NotUnicode(_)) => {
                Err(format!("{SLACK_ENV} is not valid Unicode"))
            }
        }
    }
}

/// What the judgement found, before any file is written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Verdict {
    /// What fails the gate; empty, it holds.
    pub findings: Vec<String>,
    /// The baseline rows the code is under: notes to lower the baseline, never failures.
    pub slack: Vec<String>,
    /// The hits no annotation and no allowance took, counted as a baseline counts them: what
    /// `GATE_BASELINE=write` and `=init` would record.
    pub open: Table,
}

/// The finding for a hit nothing excuses (with no baseline to count it in).
fn bare(hit: &Hit) -> String {
    format!(
        "{}:{}: {} ({}): no annotation and no allowance; to excuse it write `// gate:{} allow: <one sentence> [<register-id>]` there",
        hit.rel, hit.line, hit.text, hit.needle, hit.needle
    )
}

/// The judgement, pure: nothing is read from the environment, the disk or git. `baseline` is the
/// debt's table (`None`: the gate carries no debt, so a hit that is left fails).
pub fn verdict(reading: &Reading, allows: &[Allow], baseline: Option<&Table>) -> Verdict {
    let mut findings = reading.strays.clone();
    let unexcused = reading
        .sites
        .iter()
        .filter(|s| s.annotation.is_none())
        .map(|s: &Site| &s.hit);
    let (left, allowance) = apply(unexcused, allows);
    findings.extend(allowance);
    let open = Table::counting(left.iter().copied());
    let mut slack = Vec::new();
    match baseline {
        None => findings.extend(left.iter().map(|h| bare(h))),
        Some(table) => {
            for over in table.excess(&open) {
                findings.push(over.over());
                // which of the hits of that place is the new one cannot be told: all of them
                findings.extend(
                    left.iter()
                        .filter(|h| h.rel == over.file && h.needle == over.needle)
                        .map(|h| format!("{}:{}: {}", h.rel, h.line, h.text)),
                );
            }
            slack.extend(table.slack(&open).iter().map(Delta::under));
        }
    }
    Verdict {
        findings,
        slack,
        open,
    }
}

/// Where a baseline may stand: relative to the repository's root, ending in `.baseline.tsv` (the
/// ratchet script finds baselines by that name), no `..`.
fn path_problem(path: &str) -> Option<String> {
    let wrong = path.is_empty()
        || path.starts_with('/')
        || path.contains("..")
        || !path.ends_with(".baseline.tsv");
    wrong.then(|| {
        format!("{path:?}: a baseline is a path from the repository's root that ends in .baseline.tsv, with no `..`")
    })
}

/// A tree whose code can be recorded: no file this gate read, and not the baseline (when there is
/// one), differs from the last commit.
fn clean(root: &Path, reading: &Reading, baseline: Option<&str>) -> Result<(), String> {
    let mut paths: Vec<String> = reading.read.clone();
    paths.extend(baseline.map(str::to_string));
    match changed(root, &paths) {
        Ok(dirty) if dirty.is_empty() => Ok(()),
        Ok(dirty) => Err(format!(
            "{ENV} refuses a tree that differs from the last commit in files this gate reads ({} of them, first: {}): \
             a baseline records committed code only, so commit or revert them first",
            dirty.len(),
            dirty.iter().take(5).cloned().collect::<Vec<_>>().join(", ")
        )),
        Err(why) => Err(format!(
            "{ENV} needs a git work tree to know that the code it counts is committed: {why}"
        )),
    }
}

/// Writes `table` as the file `rel` of `root`, its directory made.
fn write_file(root: &Path, rel: &str, table: &Table) -> Result<(), String> {
    let path = root.join(rel);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(&path, table.render()).map_err(|e| format!("{}: {e}", path.display()))
}

/// The command that lowers the baseline `path` for the gate that is running: its test, in its
/// crate (cargo sets `CARGO_PKG_NAME`, and libtest names a test's thread by its path), with the
/// switch that writes it. What is not known is said in angle brackets.
fn lowering_command(path: &str) -> String {
    let pkg = match std::env::var("CARGO_PKG_NAME") {
        Ok(name) if !name.is_empty() => name,
        // not run by cargo: the words say what goes there
        Ok(_) | Err(_) => "<the gate's crate>".to_string(),
    };
    let test = match std::thread::current().name() {
        Some(name) if name != "main" => name.to_string(),
        // `--test-threads=1` runs on the main thread: no name to filter by
        Some(_) | None => "<this gate's test>".to_string(),
    };
    format!(
        "{ENV}=write cargo test -p {pkg} --lib {test} (on a clean tree, with `--features dev` for azctl and azinit; it rewrites {path}, then commit it)"
    )
}

/// The finding for a baseline row above the code under `GATE_SLACK=fail`: the note, why it is
/// one, and the command that lowers it.
fn slack_finding(note: &str, path: &str) -> String {
    format!(
        "{note}; {SLACK_ENV}=fail: the row is above the code, so the next site added to that file and needle fits in the headroom unseen. Lower it: {}",
        lowering_command(path)
    )
}

/// The verdict of a gate that holds a baseline (`path`): its slack rows are notes on stderr, or
/// findings under `GATE_SLACK=fail`; its findings returned.
fn finish(
    reading: &Reading,
    allows: &[Allow],
    table: Option<&Table>,
    path: &str,
    slack: Slack,
) -> Vec<String> {
    let v = verdict(reading, allows, table);
    let mut findings = v.findings;
    match slack {
        Slack::Note => {
            for note in &v.slack {
                eprintln!("note: {note}");
            }
        }
        Slack::Fail => findings.extend(v.slack.iter().map(|note| slack_finding(note, path))),
    }
    findings
}

/// `GATE_BASELINE=write`: the rows that fell, lowered, in the file.
fn lower(
    root: &Path,
    reading: &Reading,
    allows: &[Allow],
    path: &str,
    table: &Table,
) -> Vec<String> {
    let v = verdict(reading, allows, Some(table));
    if !v.findings.is_empty() {
        let mut out = v.findings;
        out.push(format!(
            "{path}: {ENV}=write wrote nothing: the gate has findings, which come first"
        ));
        return out;
    }
    if let Err(why) = clean(root, reading, Some(path)) {
        return vec![format!("{path}: {why}")];
    }
    let lowered = match table.lowered_to(&v.open) {
        Ok(lowered) => lowered,
        Err(refused) => return refused,
    };
    if lowered == *table {
        eprintln!("{ENV}=write: {path} already holds what the code holds");
        return Vec::new();
    }
    match write_file(root, path, &lowered) {
        Ok(()) => {
            eprintln!(
                "{ENV}=write: {path} lowered from {} to {} hits in {} rows",
                table.total(),
                lowered.total(),
                lowered.rows().count()
            );
            Vec::new()
        }
        Err(why) => vec![why],
    }
}

/// `GATE_BASELINE=init`: the baseline that does not exist, from the code as it stands.
fn create(root: &Path, reading: &Reading, allows: &[Allow], path: &str) -> Vec<String> {
    let counted = verdict(reading, allows, None).open;
    let v = verdict(reading, allows, Some(&counted));
    if !v.findings.is_empty() {
        let mut out = v.findings;
        out.push(format!(
            "{path}: {ENV}=init wrote nothing: the gate has findings besides its debt, which come first"
        ));
        return out;
    }
    if counted.is_empty() {
        return vec![format!(
            "{path}: {ENV}=init wrote nothing: the gate holds no debt (Debt::None is the gate without a baseline)"
        )];
    }
    if let Err(why) = clean(root, reading, None) {
        return vec![format!("{path}: {why}")];
    }
    match write_file(root, path, &counted) {
        Ok(()) => {
            eprintln!(
                "{ENV}=init: {path} created with {} hits in {} rows; the commit says why this debt exists",
                counted.total(),
                counted.rows().count()
            );
            Vec::new()
        }
        Err(why) => vec![why],
    }
}

/// [`judge`] with its surroundings given: the repository's `root` and the `mode` of the run; a
/// baseline row above the code is a note ([`Slack::Note`]).
pub fn judge_in(
    root: &Path,
    reading: &Reading,
    allows: &[Allow],
    debt: Debt,
    mode: Result<Mode, String>,
) -> Vec<String> {
    judge_with(root, reading, allows, debt, mode, Ok(Slack::Note))
}

/// [`judge_in`] with the `slack` of the run given too (`Err`: `GATE_SLACK` named a word that is
/// none, which fails a gate that holds a baseline, as a bad `mode` does).
pub fn judge_with(
    root: &Path,
    reading: &Reading,
    allows: &[Allow],
    debt: Debt,
    mode: Result<Mode, String>,
    slack: Result<Slack, String>,
) -> Vec<String> {
    let Debt::Baseline(path) = debt else {
        return verdict(reading, allows, None).findings;
    };
    if let Some(why) = path_problem(path) {
        return vec![why];
    }
    let mode = match mode {
        Ok(mode) => mode,
        Err(why) => return vec![why],
    };
    let slack = match slack {
        Ok(slack) => slack,
        Err(why) => return vec![why],
    };
    let stored = match lookup_in(root, path) {
        Lookup::Found(Committed { text, .. }) => match Table::parse(&text) {
            Ok(table) => Some(table),
            Err(why) => return vec![format!("{path}: {why}")],
        },
        Lookup::Missing => None,
        Lookup::Failed(why) => return vec![format!("{path}: cannot be read: {why}")],
    };
    match (mode, stored) {
        (Mode::Judge, Some(table)) => finish(reading, allows, Some(&table), path, slack),
        (Mode::Judge, None) => {
            let mut out = vec![format!(
                "{path}: the baseline does not exist; `{ENV}=init` creates it from the code as it stands (on a clean tree; the commit says how many hits and why)"
            )];
            out.extend(verdict(reading, allows, None).findings);
            out
        }
        (Mode::Write, Some(table)) => lower(root, reading, allows, path, &table),
        (Mode::Write, None) => vec![format!(
            "{path}: no baseline to lower; `{ENV}=init` creates one"
        )],
        (Mode::Init, Some(_)) => vec![format!(
            "{path}: the baseline exists; `{ENV}=write` lowers it, nothing raises it"
        )],
        (Mode::Init, None) => create(root, reading, allows, path),
    }
}

/// The findings of a gate of the kit: empty, it holds. The repository's root is
/// [`repo`], the mode and the slack are those of the environment ([`Mode::from_env`],
/// [`Slack::from_env`]).
pub fn judge(reading: &Reading, allows: &[Allow], debt: Debt) -> Vec<String> {
    judge_with(
        &repo(),
        reading,
        allows,
        debt,
        Mode::from_env(),
        Slack::from_env(),
    )
}

/// A gate of the kit: where it reads, what it looks for, where that may stand and what debt it
/// carries. `gate::Gate` is the one without annotations and baselines, which stays for the gates
/// that have not moved.
pub struct Gate<'a> {
    pub name: &'a str,
    pub roots: &'a [Root],
    pub needles: Vec<Needle>,
    pub allows: &'a [Allow],
    pub debt: Debt,
}

impl Gate<'_> {
    /// The needles' own cases ([`self_test`]), the files ([`files`]), their hits with their
    /// annotations ([`read`]) and the judgement ([`judge`]); fails with every finding. The reading,
    /// for a gate's own further checks.
    pub fn run(&self) -> Reading {
        self_test(&self.needles);
        let read_files = files(self.roots);
        let reading = read(&read_files, &self.needles);
        let wrong = judge(&reading, self.allows, self.debt);
        assert!(
            wrong.is_empty(),
            "{}: {} finding(s):\n{}",
            self.name,
            wrong.len(),
            wrong.join("\n")
        );
        reading
    }
}

#[cfg(test)]
mod tests {
    use super::super::annotation::{read as read_files_for, Annotation};
    use super::super::committed::scratch::Repo;
    use super::*;
    use crate::pins::gate::{code, Code};

    const BASELINE: &str = "iso/gates/t.baseline.tsv";

    fn hit(rel: &str, line: usize, needle: &str) -> Hit {
        Hit {
            rel: rel.to_string(),
            line,
            needle: needle.to_string(),
            text: format!("the code of {rel}:{line}"),
        }
    }

    fn excused(rel: &str, line: usize, needle: &str) -> Site {
        Site {
            hit: hit(rel, line, needle),
            annotation: Some(Annotation {
                needle: needle.to_string(),
                reason: "why".to_string(),
                id: None,
            }),
        }
    }

    fn bare_site(rel: &str, line: usize, needle: &str) -> Site {
        Site {
            hit: hit(rel, line, needle),
            annotation: None,
        }
    }

    fn reading(sites: Vec<Site>) -> Reading {
        let mut read: Vec<String> = sites.iter().map(|s| s.hit.rel.clone()).collect();
        read.sort();
        read.dedup();
        Reading {
            sites,
            strays: Vec::new(),
            read,
        }
    }

    fn table(rows: &[(&str, &str, usize)]) -> Table {
        let mut text = format!("{}\n", super::super::baseline::HEADER);
        for (f, n, c) in rows {
            text.push_str(&format!("{f}\t{n}\t{c}\n"));
        }
        Table::parse(&text).expect("a table")
    }

    #[test]
    fn a_planted_violation_with_no_annotation_and_no_baseline_fails_with_its_file_and_line() {
        let r = reading(vec![
            bare_site("iso/x/src/a.rs", 7, "fs::rename("),
            excused("iso/x/src/a.rs", 9, "fs::rename("),
        ]);
        let v = verdict(&r, &[], None);
        assert_eq!(v.findings.len(), 1, "{:?}", v.findings);
        assert!(
            v.findings[0].starts_with("iso/x/src/a.rs:7: ")
                && v.findings[0].contains("// gate:fs::rename( allow:"),
            "{:?}",
            v.findings
        );
        assert_eq!(v.open.total(), 1, "the excused hit counts nowhere");
    }

    #[test]
    fn an_annotation_comes_before_an_allowance_so_an_allowance_that_nothing_takes_any_more_fails() {
        let r = reading(vec![excused("a.rs", 3, "x(")]);
        let allows = [Allow::exactly("a.rs", "x(", 1, "one site")];
        let v = verdict(&r, &allows, None);
        assert_eq!(v.findings.len(), 1, "{:?}", v.findings);
        assert!(
            v.findings[0].contains("a.rs holds 0 x x( where its allowance says 1"),
            "{:?}",
            v.findings
        );
        // the allowance of the old API still takes a hit nothing annotates
        let r = reading(vec![bare_site("a.rs", 3, "x(")]);
        assert!(verdict(&r, &allows, None).findings.is_empty());
    }

    #[test]
    fn an_annotation_without_a_reason_fails_the_gate_end_to_end() {
        let src = "fn f() {\n    // gate:fs::rename( allow:\n    std::fs::rename(a, b)?;\n}\n";
        let file = Code {
            rel: "iso/x/src/lib.rs".to_string(),
            path: Default::default(),
            source: src.to_string(),
            text: code(src),
        };
        let needle = Needle::text(
            "fs::rename(",
            &["std::fs::rename(a, b)?;"],
            &["rename_synced(a, b)?;"],
        );
        let r = read_files_for(&[file], &[needle]);
        let v = verdict(&r, &[], None);
        // the comment is no annotation (no reason): its own finding, and the hit stays bare
        assert_eq!(v.findings.len(), 2, "{:?}", v.findings);
        assert!(
            v.findings[0].starts_with("iso/x/src/lib.rs:2: ")
                && v.findings[0].contains("gives no reason"),
            "{:?}",
            v.findings
        );
        assert!(
            v.findings[1].starts_with("iso/x/src/lib.rs:3: "),
            "{:?}",
            v.findings
        );
    }

    #[test]
    fn a_count_at_its_baseline_holds_below_it_holds_with_a_note_and_above_it_fails() {
        let base = table(&[("a.rs", "x(", 2)]);
        let at = reading(vec![bare_site("a.rs", 1, "x("), bare_site("a.rs", 5, "x(")]);
        let v = verdict(&at, &[], Some(&base));
        assert!(v.findings.is_empty() && v.slack.is_empty(), "{v:?}");
        let below = reading(vec![bare_site("a.rs", 1, "x(")]);
        let v = verdict(&below, &[], Some(&base));
        assert!(v.findings.is_empty(), "a fall never fails: {v:?}");
        assert_eq!(v.slack.len(), 1);
        assert!(v.slack[0].contains("lower the baseline"), "{:?}", v.slack);
        let above = reading(vec![
            bare_site("a.rs", 1, "x("),
            bare_site("a.rs", 5, "x("),
            bare_site("a.rs", 8, "x("),
        ]);
        let v = verdict(&above, &[], Some(&base));
        // the summary, then every hit of the place with its file and line
        assert_eq!(v.findings.len(), 4, "{:?}", v.findings);
        assert!(v.findings[0].contains("a.rs: 3 x x( where the baseline holds 2"));
        assert!(v.findings[1].starts_with("a.rs:1: "), "{:?}", v.findings);
        assert!(v.findings[3].starts_with("a.rs:8: "), "{:?}", v.findings);
    }

    #[test]
    fn a_hit_in_a_file_the_baseline_has_no_row_for_fails_though_every_other_row_fell() {
        let base = table(&[("a.rs", "x(", 3)]);
        let r = reading(vec![
            bare_site("a.rs", 1, "x("),
            bare_site("new.rs", 4, "x("),
        ]);
        let v = verdict(&r, &[], Some(&base));
        assert_eq!(v.slack.len(), 1, "a.rs fell: {v:?}");
        assert_eq!(v.findings.len(), 2, "{:?}", v.findings);
        assert!(
            v.findings[0].contains("new.rs: 1 x x( where the baseline has no row"),
            "{:?}",
            v.findings
        );
        assert!(v.findings[1].starts_with("new.rs:4: "));
    }

    #[test]
    fn an_annotation_takes_a_hit_out_of_the_count_and_an_allowance_takes_one_before_the_baseline() {
        let base = table(&[("a.rs", "x(", 2), ("b.rs", "x(", 1)]);
        let r = reading(vec![
            bare_site("a.rs", 1, "x("),
            excused("a.rs", 5, "x("),
            bare_site("b.rs", 2, "x("),
            bare_site("b.rs", 3, "x("),
        ]);
        let allows = [Allow::exactly("b.rs", "x(", 1, "the old table")];
        let v = verdict(&r, &allows, Some(&base));
        // a.rs: 1 of 2 left (slack); b.rs: the allowance takes the first hit it meets (Allow::takes
        // matches by file and needle, so it takes both and says 2 where it allows 1)
        assert!(
            v.findings
                .iter()
                .any(|f| f.contains("b.rs holds 2 x x( where its allowance says 1")),
            "{:?}",
            v.findings
        );
        assert_eq!(v.open.count("a.rs", "x("), 1);
        assert_eq!(v.open.count("b.rs", "x("), 0, "taken by the allowance");
        assert!(v
            .slack
            .iter()
            .any(|s| s.starts_with("a.rs: 1 x x( where the baseline holds 2")));
    }

    #[test]
    fn the_mode_of_the_environment_is_a_truth_table() {
        let ok = |var, ci, az| Mode::parse(var, ci, az);
        assert_eq!(ok(None, None, None), Ok(Mode::Judge));
        assert_eq!(ok(Some(""), None, None), Ok(Mode::Judge));
        assert_eq!(ok(Some("write"), None, None), Ok(Mode::Write));
        assert_eq!(ok(Some("init"), None, None), Ok(Mode::Init));
        // CI only checks: a write is refused there, a plain judgement is not
        assert_eq!(ok(None, Some("true"), None), Ok(Mode::Judge));
        let err = ok(Some("write"), Some("true"), None).unwrap_err();
        assert!(err.contains("where CI runs"), "{err}");
        assert!(ok(Some("init"), None, Some("1")).is_err(), "AZ_CI too");
        // CI set to nothing, `0` or `false` is no CI (as runners and `UPDATE_PINS` read it)
        for off in ["", "0", "false"] {
            assert_eq!(
                ok(Some("write"), Some(off), None),
                Ok(Mode::Write),
                "{off:?}"
            );
        }
        // any other word names what it may be
        let err = ok(Some("1"), None, None).unwrap_err();
        assert!(err.contains("`write`") && err.contains("`init`"), "{err}");
    }

    #[test]
    fn a_baseline_path_must_end_in_baseline_tsv_and_stay_under_the_root() {
        for bad in [
            "",
            "/etc/x.baseline.tsv",
            "../x.baseline.tsv",
            "iso/gates/x.tsv",
        ] {
            assert!(path_problem(bad).is_some(), "{bad:?}");
        }
        assert!(path_problem(BASELINE).is_none());
        let r = reading(vec![bare_site("a.rs", 1, "x(")]);
        let out = judge_in(
            Path::new("/nonexistent"),
            &r,
            &[],
            Debt::Baseline("iso/gates/x.tsv"),
            Ok(Mode::Judge),
        );
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(out[0].contains("ends in .baseline.tsv"), "{out:?}");
    }

    /// A scratch repository with `a.rs` and `b.rs` and a committed baseline of `rows`.
    fn repo_with(rows: &[(&str, &str, usize)]) -> Repo {
        let repo = Repo::new("judgement");
        repo.write("a.rs", "fn a() {}\n");
        repo.write("b.rs", "fn b() {}\n");
        repo.write(BASELINE, &table(rows).render());
        repo.commit_all("a baseline");
        repo
    }

    fn on_disk(repo: &Repo) -> String {
        std::fs::read_to_string(repo.root.join(BASELINE)).expect("the baseline")
    }

    #[test]
    fn write_lowers_the_rows_that_fell_on_a_clean_tree_and_moves_nothing_else() {
        let repo = repo_with(&[("a.rs", "x(", 3), ("b.rs", "x(", 1)]);
        let r = reading(vec![
            bare_site("a.rs", 1, "x("),
            bare_site("a.rs", 2, "x("),
            bare_site("b.rs", 1, "x("),
        ]);
        let out = judge_in(
            &repo.root,
            &r,
            &[],
            Debt::Baseline(BASELINE),
            Ok(Mode::Write),
        );
        assert!(out.is_empty(), "{out:?}");
        assert_eq!(
            on_disk(&repo),
            table(&[("a.rs", "x(", 2), ("b.rs", "x(", 1)]).render()
        );
        // the next plain judgement reads the committed baseline (3), the code holds 2: it holds
        let out = judge_in(
            &repo.root,
            &r,
            &[],
            Debt::Baseline(BASELINE),
            Ok(Mode::Judge),
        );
        assert!(out.is_empty(), "{out:?}");
    }

    #[test]
    fn write_refuses_a_tree_that_differs_from_the_last_commit_and_writes_nothing() {
        let repo = repo_with(&[("a.rs", "x(", 3)]);
        // a neighbour's half edit of a file the gate reads
        repo.write("a.rs", "fn a() { half_done(); }\n");
        let r = reading(vec![bare_site("a.rs", 1, "x(")]);
        let before = on_disk(&repo);
        let out = judge_in(
            &repo.root,
            &r,
            &[],
            Debt::Baseline(BASELINE),
            Ok(Mode::Write),
        );
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(
            out[0].contains("differs from the last commit") && out[0].contains("a.rs"),
            "{out:?}"
        );
        assert_eq!(on_disk(&repo), before, "nothing was written");
    }

    #[test]
    fn write_refuses_a_rise_and_a_new_file_and_writes_nothing() {
        let repo = repo_with(&[("a.rs", "x(", 1)]);
        let before = on_disk(&repo);
        let rise = reading(vec![bare_site("a.rs", 1, "x("), bare_site("a.rs", 2, "x(")]);
        let out = judge_in(
            &repo.root,
            &rise,
            &[],
            Debt::Baseline(BASELINE),
            Ok(Mode::Write),
        );
        assert!(
            out.iter()
                .any(|f| f.contains("a.rs: 2 x x( where the baseline holds 1"))
                && out.iter().any(|f| f.contains("wrote nothing")),
            "{out:?}"
        );
        let new_file = reading(vec![bare_site("b.rs", 1, "x(")]);
        let out = judge_in(
            &repo.root,
            &new_file,
            &[],
            Debt::Baseline(BASELINE),
            Ok(Mode::Write),
        );
        assert!(
            out.iter()
                .any(|f| f.contains("b.rs: 1 x x( where the baseline has no row")),
            "{out:?}"
        );
        assert_eq!(on_disk(&repo), before, "nothing was written");
    }

    #[test]
    fn write_needs_a_git_work_tree() {
        let dir = Repo::plain("nogit");
        dir.write("a.rs", "fn a() {}\n");
        dir.write(BASELINE, &table(&[("a.rs", "x(", 3)]).render());
        let r = reading(vec![bare_site("a.rs", 1, "x(")]);
        let out = judge_in(
            &dir.root,
            &r,
            &[],
            Debt::Baseline(BASELINE),
            Ok(Mode::Write),
        );
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(out[0].contains("needs a git work tree"), "{out:?}");
    }

    #[test]
    fn init_creates_a_baseline_that_does_not_exist_and_refuses_one_that_does() {
        let repo = Repo::new("init");
        repo.write("a.rs", "fn a() {}\n");
        repo.commit_all("code");
        let r = reading(vec![bare_site("a.rs", 1, "x("), bare_site("a.rs", 2, "x(")]);
        // judging first: the baseline is missing, and every hit is bare
        let out = judge_in(
            &repo.root,
            &r,
            &[],
            Debt::Baseline(BASELINE),
            Ok(Mode::Judge),
        );
        assert!(out[0].contains("the baseline does not exist"), "{out:?}");
        assert_eq!(out.len(), 3, "the note and the two bare hits: {out:?}");
        let out = judge_in(
            &repo.root,
            &r,
            &[],
            Debt::Baseline(BASELINE),
            Ok(Mode::Init),
        );
        assert!(out.is_empty(), "{out:?}");
        assert_eq!(on_disk(&repo), table(&[("a.rs", "x(", 2)]).render());
        // the file is new (not committed yet): judged from the disk, and it holds
        let out = judge_in(
            &repo.root,
            &r,
            &[],
            Debt::Baseline(BASELINE),
            Ok(Mode::Judge),
        );
        assert!(out.is_empty(), "{out:?}");
        // a second init refuses, and so does a write while the new file is uncommitted
        let out = judge_in(
            &repo.root,
            &r,
            &[],
            Debt::Baseline(BASELINE),
            Ok(Mode::Init),
        );
        assert!(out[0].contains("the baseline exists"), "{out:?}");
        let out = judge_in(
            &repo.root,
            &r,
            &[],
            Debt::Baseline(BASELINE),
            Ok(Mode::Write),
        );
        assert!(out[0].contains("differs from the last commit"), "{out:?}");
    }

    #[test]
    fn init_of_a_gate_with_no_debt_writes_nothing() {
        let repo = Repo::new("initnone");
        repo.write("a.rs", "fn a() {}\n");
        repo.commit_all("code");
        let r = reading(vec![excused("a.rs", 1, "x(")]);
        let out = judge_in(
            &repo.root,
            &r,
            &[],
            Debt::Baseline(BASELINE),
            Ok(Mode::Init),
        );
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(out[0].contains("holds no debt"), "{out:?}");
        assert!(!repo.root.join(BASELINE).exists());
    }

    /// SCHEMA-MONEY2-26 for baselines: a raise nobody committed is not read.
    #[test]
    fn the_committed_baseline_is_judged_and_an_uncommitted_raise_of_it_is_not() {
        let repo = repo_with(&[("a.rs", "x(", 1)]);
        repo.write(BASELINE, &table(&[("a.rs", "x(", 5)]).render());
        let r = reading(vec![
            bare_site("a.rs", 1, "x("),
            bare_site("a.rs", 2, "x("),
            bare_site("a.rs", 3, "x("),
        ]);
        let out = judge_in(
            &repo.root,
            &r,
            &[],
            Debt::Baseline(BASELINE),
            Ok(Mode::Judge),
        );
        assert!(
            out.iter()
                .any(|f| f.contains("a.rs: 3 x x( where the baseline holds 1")),
            "the committed 1 judges, not the edited 5: {out:?}"
        );
    }

    #[test]
    fn a_bad_mode_and_a_malformed_baseline_fail_with_their_words() {
        let repo = repo_with(&[("a.rs", "x(", 1)]);
        let r = reading(vec![bare_site("a.rs", 1, "x(")]);
        let out = judge_in(
            &repo.root,
            &r,
            &[],
            Debt::Baseline(BASELINE),
            Err("GATE_BASELINE=bogus".to_string()),
        );
        assert_eq!(out, vec!["GATE_BASELINE=bogus".to_string()]);
        repo.write(BASELINE, "not a baseline\n");
        repo.commit_all("broken");
        let out = judge_in(
            &repo.root,
            &r,
            &[],
            Debt::Baseline(BASELINE),
            Ok(Mode::Judge),
        );
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(
            out[0].starts_with(&format!("{BASELINE}: line 1: ")),
            "{out:?}"
        );
        // a gate with no debt ignores the switch
        let out = judge_in(&repo.root, &r, &[], Debt::None, Err("bogus".to_string()));
        assert_eq!(out.len(), 1, "the bare hit only: {out:?}");
    }

    #[test]
    fn the_slack_of_the_environment_is_a_truth_table() {
        assert_eq!(Slack::parse(None), Ok(Slack::Note));
        assert_eq!(Slack::parse(Some("")), Ok(Slack::Note));
        assert_eq!(Slack::parse(Some("fail")), Ok(Slack::Fail));
        // a misspelt switch is no note: it names the word that is
        for word in ["1", "true", "Fail", "fail "] {
            let err = Slack::parse(Some(word)).unwrap_err();
            assert!(
                err.contains("`fail`") && err.contains(SLACK_ENV),
                "{word:?}: {err}"
            );
        }
    }

    /// X-DELTA-STRUCT-KIT-10. With `Allow::exactly` one site fewer than the count was a failure, so
    /// the commit that fixed a site lowered the number; with a baseline the same fall was a line on
    /// stderr that a passing `cargo test` never shows, and the headroom took the next site of the
    /// same file and needle. The code before this had no finding here at all, whatever the switch.
    #[test]
    fn x_delta_struct_kit_10_a_row_above_the_code_is_a_note_locally_and_a_finding_under_gate_slack_fail(
    ) {
        let repo = repo_with(&[("setup.rs", "secrets::set(", 4)]);
        let sites = |n: usize| {
            reading(
                (1..=n)
                    .map(|line| bare_site("setup.rs", line, "secrets::set("))
                    .collect(),
            )
        };
        let run = |r: &Reading, slack: Result<Slack, String>| {
            judge_with(
                &repo.root,
                r,
                &[],
                Debt::Baseline(BASELINE),
                Ok(Mode::Judge),
                slack,
            )
        };
        // one of the four sites was fixed and nobody ran GATE_BASELINE=write: locally a note ...
        assert!(run(&sites(3), Ok(Slack::Note)).is_empty(), "locally a note");
        // ... and a finding under GATE_SLACK=fail, with the row, the command and the file it rewrites
        let out = run(&sites(3), Ok(Slack::Fail));
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(
            out[0].contains("setup.rs: 3 x secrets::set( where the baseline holds 4"),
            "{out:?}"
        );
        assert!(
            out[0].contains("GATE_BASELINE=write cargo test -p") && out[0].contains(BASELINE),
            "{out:?}"
        );
        // a count at its row is no slack, and a rise is the finding it always was
        assert!(run(&sites(4), Ok(Slack::Fail)).is_empty());
        let out = run(&sites(5), Ok(Slack::Fail));
        assert!(
            out.iter()
                .any(|f| f.contains("5 x secrets::set( where the baseline holds 4")),
            "{out:?}"
        );
        // a word that is none fails a gate that holds a baseline, and a gate with no debt ignores it
        let out = run(&sites(4), Err("GATE_SLACK=bogus".to_string()));
        assert_eq!(out, vec!["GATE_SLACK=bogus".to_string()]);
        let out = judge_with(
            &repo.root,
            &sites(1),
            &[],
            Debt::None,
            Ok(Mode::Judge),
            Err("GATE_SLACK=bogus".to_string()),
        );
        assert_eq!(out.len(), 1, "the bare hit only: {out:?}");
    }

    /// `GATE_SLACK=fail` does not touch the writer: `GATE_BASELINE=write` is how a row is lowered
    /// and must still lower it under the switch.
    #[test]
    fn write_still_lowers_a_row_under_gate_slack_fail() {
        let repo = repo_with(&[("a.rs", "x(", 3)]);
        let r = reading(vec![bare_site("a.rs", 1, "x("), bare_site("a.rs", 2, "x(")]);
        let out = judge_with(
            &repo.root,
            &r,
            &[],
            Debt::Baseline(BASELINE),
            Ok(Mode::Write),
            Ok(Slack::Fail),
        );
        assert!(out.is_empty(), "{out:?}");
        assert_eq!(on_disk(&repo), table(&[("a.rs", "x(", 2)]).render());
    }
}
