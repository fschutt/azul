//! The record of a shadow run: the same commit run by GitHub and by AzCI, and what differs.
//!
//! Only the record is built here. For a commit that GitHub has run, AzCI runs the same workflow and compares exit
//! codes, test counts, the files of the artifacts and the footprint. A difference is a bug of a workaround, and the diff
//! points at the workarounds the step ran with. A workaround is promoted from approximate to same only after shadow
//! runs on real workflows agree. The command that makes the record comes later.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

/// The format of the record. A reader refuses another number.
pub const FORMAT: u64 = 1;
/// More differences than this of one job are not listed in the text; the JSON has them all.
const MOST_SHOWN: usize = 50;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TestCounts {
    pub passed: u64,
    pub failed: u64,
    pub skipped: u64,
}

/// What a run cost: the same four numbers on both sides.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Footprint {
    pub wall_s: f64,
    pub cpu_s: f64,
    pub rss_peak_kb: u64,
    pub disk_bytes: u64,
}

/// What one side says of one job.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JobFacts {
    /// The exit code of each step, by the number of the step (from 0).
    pub exit_codes: BTreeMap<usize, i32>,
    pub tests: Option<TestCounts>,
    /// The files of each artifact, by the name of the artifact.
    pub artifacts: BTreeMap<String, BTreeSet<String>>,
    pub footprint: Option<Footprint>,
}

/// One difference.
#[derive(Clone, Debug, PartialEq)]
pub enum Diff {
    ExitCode { step: usize, github: Option<i32>, azci: Option<i32> },
    Tests { github: TestCounts, azci: TestCounts },
    /// An artifact one side has and the other has not.
    ArtifactMissing { artifact: String, on: Side },
    /// A file of an artifact that is on one side only.
    ArtifactFile { artifact: String, file: String, on: Side },
}

/// The side that has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    GitHub,
    AzCI,
}

impl Side {
    pub fn name(self) -> &'static str {
        match self {
            Side::GitHub => "github",
            Side::AzCI => "azci",
        }
    }
}

impl Diff {
    /// The step the difference is about, if it is about one: the workaround of that step is to blame.
    pub fn step(&self) -> Option<usize> {
        match self {
            Diff::ExitCode { step, .. } => Some(*step),
            _ => None,
        }
    }

    pub fn text(&self) -> String {
        let code = |c: &Option<i32>| c.map_or("none".to_string(), |c| c.to_string());
        match self {
            Diff::ExitCode { step, github, azci } => format!("step {}: exit code github {}, azci {}", step + 1, code(github), code(azci)),
            Diff::Tests { github, azci } => format!(
                "tests: github {} passed {} failed {} skipped, azci {} passed {} failed {} skipped",
                github.passed, github.failed, github.skipped, azci.passed, azci.failed, azci.skipped
            ),
            Diff::ArtifactMissing { artifact, on } => format!("artifact {artifact}: only {} has it", on.name()),
            Diff::ArtifactFile { artifact, file, on } => format!("artifact {artifact}: the file {file} is only on {}", on.name()),
        }
    }
}

/// The differences of the two sides. The footprint is not a difference: both are kept in the record.
pub fn diff(github: &JobFacts, azci: &JobFacts) -> Vec<Diff> {
    let mut out = Vec::new();
    let steps: BTreeSet<usize> = github.exit_codes.keys().chain(azci.exit_codes.keys()).copied().collect();
    for step in steps {
        let (g, a) = (github.exit_codes.get(&step).copied(), azci.exit_codes.get(&step).copied());
        if g != a {
            out.push(Diff::ExitCode { step, github: g, azci: a });
        }
    }
    if let (Some(g), Some(a)) = (github.tests, azci.tests) {
        if g != a {
            out.push(Diff::Tests { github: g, azci: a });
        }
    }
    let names: BTreeSet<&String> = github.artifacts.keys().chain(azci.artifacts.keys()).collect();
    for name in names {
        match (github.artifacts.get(name), azci.artifacts.get(name)) {
            (Some(_), None) => out.push(Diff::ArtifactMissing { artifact: name.clone(), on: Side::GitHub }),
            (None, Some(_)) => out.push(Diff::ArtifactMissing { artifact: name.clone(), on: Side::AzCI }),
            (Some(g), Some(a)) => {
                for file in g.difference(a) {
                    out.push(Diff::ArtifactFile { artifact: name.clone(), file: file.clone(), on: Side::GitHub });
                }
                for file in a.difference(g) {
                    out.push(Diff::ArtifactFile { artifact: name.clone(), file: file.clone(), on: Side::AzCI });
                }
            }
            (None, None) => {}
        }
    }
    out
}

/// One job of the record.
#[derive(Clone, Debug, PartialEq)]
pub struct JobCompare {
    pub job: String,
    pub github: JobFacts,
    pub azci: JobFacts,
    /// The workaround each step of the AzCI side ran with: `(step, id, keeps)`.
    pub workarounds: Vec<(usize, String, String)>,
    pub diffs: Vec<Diff>,
}

impl JobCompare {
    pub fn new(job: &str, github: JobFacts, azci: JobFacts, workarounds: Vec<(usize, String, String)>) -> JobCompare {
        let diffs = diff(&github, &azci);
        JobCompare { job: job.to_string(), github, azci, workarounds, diffs }
    }

    pub fn agrees(&self) -> bool {
        self.diffs.is_empty()
    }

    /// The workarounds to blame for a difference: those of the step it is about, else all of the job.
    pub fn blame(&self, diff: &Diff) -> Vec<&str> {
        let of_step: Vec<&str> = match diff.step() {
            Some(step) => self.workarounds.iter().filter(|(s, _, _)| *s == step).map(|(_, id, _)| id.as_str()).collect(),
            None => Vec::new(),
        };
        if !of_step.is_empty() {
            return of_step;
        }
        let mut all: Vec<&str> = self.workarounds.iter().map(|(_, id, _)| id.as_str()).collect();
        all.sort_unstable();
        all.dedup();
        all
    }
}

/// The record of a shadow run.
#[derive(Clone, Debug, PartialEq)]
pub struct Compare {
    pub commit: String,
    pub workflow: String,
    /// The id of the run at GitHub.
    pub github_run: String,
    /// The id of the run of AzCI.
    pub azci_run: String,
    pub jobs: Vec<JobCompare>,
}

fn facts_json(f: &JobFacts) -> Value {
    json!({
        "exit_codes": f.exit_codes.iter().map(|(s, c)| (s.to_string(), Value::from(*c))).collect::<serde_json::Map<String, Value>>(),
        "tests": f.tests.map(|t| json!({"passed": t.passed, "failed": t.failed, "skipped": t.skipped})),
        "artifacts": f.artifacts.iter().map(|(n, files)| (n.clone(), Value::from(files.iter().cloned().collect::<Vec<_>>()))).collect::<serde_json::Map<String, Value>>(),
        "footprint": f.footprint.map(|p| json!({"wall_s": p.wall_s, "cpu_s": p.cpu_s, "rss_peak_kb": p.rss_peak_kb, "disk_bytes": p.disk_bytes})),
    })
}

fn diff_json(job: &JobCompare, d: &Diff) -> Value {
    let (kind, detail) = match d {
        Diff::ExitCode { step, github, azci } => ("exit_code", json!({"step": step, "github": github, "azci": azci})),
        Diff::Tests { github, azci } => (
            "tests",
            json!({
                "github": {"passed": github.passed, "failed": github.failed, "skipped": github.skipped},
                "azci": {"passed": azci.passed, "failed": azci.failed, "skipped": azci.skipped},
            }),
        ),
        Diff::ArtifactMissing { artifact, on } => ("artifact_missing", json!({"artifact": artifact, "on": on.name()})),
        Diff::ArtifactFile { artifact, file, on } => ("artifact_file", json!({"artifact": artifact, "file": file, "on": on.name()})),
    };
    json!({"kind": kind, "detail": detail, "text": d.text(), "blame": job.blame(d)})
}

impl Compare {
    pub fn json(&self) -> Value {
        json!({
            "format": FORMAT,
            "commit": self.commit,
            "workflow": self.workflow,
            "github_run": self.github_run,
            "azci_run": self.azci_run,
            "agree": self.jobs.iter().all(JobCompare::agrees),
            "jobs": self.jobs.iter().map(|j| json!({
                "job": j.job,
                "agree": j.agrees(),
                "github": facts_json(&j.github),
                "azci": facts_json(&j.azci),
                "workarounds": j.workarounds.iter().map(|(s, id, k)| json!({"step": s, "id": id, "keeps": k})).collect::<Vec<_>>(),
                "diffs": j.diffs.iter().map(|d| diff_json(j, d)).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
    }

    /// The jobs that differ, with the workarounds to blame.
    pub fn text(&self) -> String {
        let mut text = format!("{} on {}: github run {}, azci run {}\n", self.workflow, self.commit, self.github_run, self.azci_run);
        let differing: Vec<&JobCompare> = self.jobs.iter().filter(|j| !j.agrees()).collect();
        text.push_str(&format!("{} of {} jobs agree\n", self.jobs.len() - differing.len(), self.jobs.len()));
        for job in differing {
            text.push_str(&format!("  {}\n", job.job));
            for d in job.diffs.iter().take(MOST_SHOWN) {
                let blame = job.blame(d);
                let note = if blame.is_empty() { String::new() } else { format!(" (workarounds: {})", blame.join(", ")) };
                text.push_str(&format!("    {}{note}\n", d.text()));
            }
        }
        text
    }

    /// The format of a record that was written, when this AzCI can read it.
    pub fn format_of(value: &Value) -> Result<u64, String> {
        match value.get("format").and_then(Value::as_u64) {
            Some(FORMAT) => Ok(FORMAT),
            other => Err(format!("the record has format {other:?}, this AzCI reads format {FORMAT}")),
        }
    }
}

#[cfg(test)]
#[path = "shadow_test.rs"]
mod tests;
