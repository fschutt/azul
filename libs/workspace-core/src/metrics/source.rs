//! A source: one place the Workspace can measure. Every source sits behind the [`Source`] trait and
//! has a stand-in in `azlin-workspace-testbeds`, so the numbers can be tested without a server.
//!
//! A source never fails as a whole. It returns the samples it could take and a list of
//! [`Gap`]s for what it could not: a machine that did not answer (that is a sample too:
//! `server.reach.down`), or a number that only another place can know. The page says which gaps
//! there are, in words, and never draws a zero where it did not measure.

use std::sync::Arc;

use azlin_metrics::{Kind, Limits, Sample, Time};

use crate::words::Words;

/// Which part of the Workspace a source looks at. The words of a part are `azworkspace-part-<code>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Servers,
    Mail,
    Drive,
    Domains,
    Pages,
    Runners,
    /// What the watch of the servers found.
    Watch,
    Storage,
    Workspace,
}

impl Part {
    /// Every part, in the order the pages list them.
    pub const ALL: [Part; 9] = [Part::Servers, Part::Mail, Part::Drive, Part::Domains, Part::Pages, Part::Runners, Part::Watch, Part::Storage, Part::Workspace];

    /// A short stable name.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Part::Servers => "servers",
            Part::Mail => "mail",
            Part::Drive => "drive",
            Part::Domains => "domains",
            Part::Pages => "pages",
            Part::Runners => "runners",
            Part::Watch => "watch",
            Part::Storage => "storage",
            Part::Workspace => "workspace",
        }
    }

    /// The key of the words of the part.
    #[must_use]
    pub fn words_key(self) -> String {
        format!("azworkspace-part-{}", self.code())
    }
}

/// Why a number is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GapKind {
    /// The machine did not answer (or the command could not run).
    Unreachable,
    /// This number cannot be measured from here, or the thing is not set up.
    NotAvailable,
}

/// A number that is missing, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gap {
    pub part: Part,
    /// Which source (`server:srv-1`).
    pub source: String,
    /// Which number (`queue`, `certificate`, `dns`).
    pub what: String,
    pub kind: GapKind,
    pub why: Words,
}

impl Gap {
    /// A gap that says the thing cannot be measured.
    #[must_use]
    pub fn not_available(part: Part, source: &str, what: &str, why: Words) -> Gap {
        Gap { part, source: source.to_string(), what: what.to_string(), kind: GapKind::NotAvailable, why }
    }

    /// A gap that says the machine did not answer.
    #[must_use]
    pub fn unreachable(part: Part, source: &str, what: &str, why: Words) -> Gap {
        Gap { part, source: source.to_string(), what: what.to_string(), kind: GapKind::Unreachable, why }
    }
}

/// What one look at one source gave.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Collected {
    pub samples: Vec<Sample>,
    pub gaps: Vec<Gap>,
}

impl Collected {
    /// Adds a sample (one that is refused, a bad label for example, is left out).
    pub fn put(&mut self, limits: &Limits, name: &str, labels: &[(&str, &str)], kind: Kind, value: f64) {
        if let Ok(sample) = Sample::new(name, labels, kind, value, limits) {
            self.samples.push(sample);
        }
    }

    /// Adds another look.
    pub fn append(&mut self, other: Collected) {
        self.samples.extend(other.samples);
        self.gaps.extend(other.gaps);
    }
}

/// What every look is given: the time, and the caps.
#[derive(Clone, Debug)]
pub struct Context {
    pub now: Time,
    pub limits: Limits,
}

impl Context {
    /// A context at `now` with the standard caps.
    #[must_use]
    pub fn at(now: Time) -> Context {
        Context { now, limits: Limits::default() }
    }
}

/// One place that can be measured.
pub trait Source: Send + Sync {
    /// A stable name: `server:srv-1`, `domains`.
    fn id(&self) -> String;

    /// Which part of the Workspace it looks at.
    fn part(&self) -> Part;

    /// Looks once. It may take seconds (a command on a server), so the app calls it from a job.
    fn collect(&self, ctx: &Context) -> Collected;
}

/// Every source looked at, one after the other. The app runs sources in parallel with
/// [`collect_parallel`] when there are several.
#[must_use]
pub fn collect_all(sources: &[Arc<dyn Source>], ctx: &Context) -> Collected {
    let mut all = Collected::default();
    for source in sources {
        all.append(source.collect(ctx));
    }
    all
}

/// Every source looked at at the same time, one thread each (a server that does not answer must not
/// hold up the others). The answers are joined in the order of `sources`.
#[must_use]
pub fn collect_parallel(sources: &[Arc<dyn Source>], ctx: &Context) -> Collected {
    let mut all = Collected::default();
    std::thread::scope(|scope| {
        let handles: Vec<_> = sources.iter().map(|source| scope.spawn(move || source.collect(ctx))).collect();
        for (handle, source) in handles.into_iter().zip(sources) {
            match handle.join() {
                Ok(collected) => all.append(collected),
                Err(_) => all.gaps.push(Gap::not_available(source.part(), &source.id(), "all", Words::new("azworkspace-gap-source-failed"))),
            }
        }
    });
    all
}

/// `samples` with the label `key` set to `value` on every one (a label of that name is replaced). A
/// sample whose key the label would make invalid is left out.
#[must_use]
pub fn with_label(samples: Vec<Sample>, key: &str, value: &str, limits: &Limits) -> Vec<Sample> {
    samples
        .into_iter()
        .filter_map(|s| {
            let labelled = s.key.with_label(key, value, limits).ok()?;
            Some(Sample { key: labelled, kind: s.kind, value: s.value })
        })
        .collect()
}
