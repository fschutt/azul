//! The migration of a repository's issues and pull requests into its own refs: the DRY RUN (what a
//! copy would read and what it costs; nothing is written) and the COPY (read the forge, write the
//! packs, the people and the state of the source). Picture 14.
//!
//! The copy can run again and again until the person leaves the forge: it only adds what is new and
//! changes what was edited ([`crate::drain`]). The state of the source ([`crate::sources`]) makes
//! the next run start where this one stopped.
//!
//! The hash function is a parameter. This crate holds none; the caller brings the one the
//! crypto crate gives ([`crate::ops::PackHasher`]).

use std::collections::BTreeSet;

use crate::drain::{
    drain_repo, estimate, DrainContext, DrainOptions, DrainReport, Estimate, RepoDrain, RepoState,
    Survey,
};
use crate::error::ForgeError;
use crate::fold::PackSet;
use crate::http::RateState;
use crate::identities::Identity;
use crate::limits::Notes;
use crate::model::{Item, ItemKind, ItemState};
use crate::ops::{PackHasher, Sealed};
use crate::provider::{ItemFilter, Provider, StateFilter};
use crate::sources::{SourceKey, SourceState};
use crate::store::{AppendReport, ShardKind, ShardRepo, ShardStore, StoreError};

/// The items of one kind by state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub total: u64,
    pub open: u64,
    pub closed: u64,
    /// Pull requests only.
    pub merged: u64,
}

impl Counts {
    fn add(&mut self, item: &Item) {
        self.total += 1;
        match item.state {
            ItemState::Open => self.open += 1,
            ItemState::Closed => self.closed += 1,
            ItemState::Merged => self.merged += 1,
        }
    }
}

/// What a copy would read, from the list pages and the release list alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DryRun {
    pub survey: Survey,
    pub issues: Counts,
    pub changes: Counts,
    /// The reactions on the items themselves (counts; who reacted is not copied).
    pub reactions: u64,
    /// The labels and milestones the items use, each once.
    pub labels: u64,
    pub milestones: u64,
    /// The people who wrote an item, each once.
    pub people: u64,
    /// Links to files in the descriptions of the items (images, uploads). They stay links.
    pub attachments: u64,
    pub releases: u64,
    pub release_files: u64,
    pub release_bytes: u64,
    pub estimate: Estimate,
    pub rate: RateState,
    /// The time of the read, UTC milliseconds.
    pub read_at_ms: i64,
    pub notes: Notes,
}

/// How many links to uploaded files a text holds: the hosts' own upload places.
#[must_use]
pub fn attachment_links(text: &str) -> u64 {
    static MARKS: [&str; 5] = [
        "/user-attachments/",
        "user-images.githubusercontent.com",
        "private-user-images.githubusercontent.com",
        "/uploads/",
        "/files/",
    ];
    MARKS.iter().map(|m| text.matches(m).count() as u64).sum()
}

/// Reads the list pages of the issues and the pull requests and the release list; writes nothing.
/// One request is about a hundred items.
///
/// # Errors
///
/// The provider's error on a list page. A release list that cannot be read is left out (the
/// numbers are zero and the copy does not need it).
pub fn dry_run(
    provider: &mut dyn Provider,
    ctx: &DrainContext,
    max_pages: usize,
    now_ms: i64,
) -> Result<DryRun, ForgeError> {
    let mut survey = Survey::default();
    let mut issues = Counts::default();
    let mut changes = Counts::default();
    let mut reactions = 0;
    let mut labels: BTreeSet<String> = BTreeSet::new();
    let mut milestones: BTreeSet<String> = BTreeSet::new();
    let mut people: BTreeSet<String> = BTreeSet::new();
    let mut attachments = 0;
    let filter = ItemFilter {
        state: StateFilter::All,
        ..ItemFilter::default()
    };
    let last = u32::try_from(max_pages).unwrap_or(u32::MAX);
    for kind in [ItemKind::Issue, ItemKind::Change] {
        for page in 1..=last {
            let list = provider.items(&ctx.repo, kind, &filter, page)?;
            survey.list_requests += 1;
            for item in &list.items {
                if kind == ItemKind::Change {
                    survey.changes += 1;
                    changes.add(item);
                } else {
                    survey.issues += 1;
                    issues.add(item);
                }
                survey.comments += u64::from(item.comment_count);
                survey.with_comments += u64::from(item.comment_count > 0);
                reactions += item
                    .reactions
                    .counts
                    .values()
                    .map(|n| u64::from(*n))
                    .sum::<u64>();
                labels.extend(item.labels.iter().map(|l| l.name.clone()));
                if let Some(m) = &item.milestone {
                    milestones.insert(m.title.clone());
                }
                if let Some(user) = &item.author {
                    people.insert(user.login.clone());
                }
                attachments += attachment_links(&item.body);
            }
            if !list.has_next {
                break;
            }
            if page == last {
                survey
                    .notes
                    .add("pages", max_pages as u64, max_pages as u64 + 1);
            }
        }
    }
    let (mut releases, mut release_files, mut release_bytes) = (0u64, 0u64, 0u64);
    for page in 1..=last {
        let Ok(list) = provider.releases(&ctx.repo, page) else {
            break;
        };
        for release in &list.items {
            releases += 1;
            release_files += release.assets.len() as u64;
            release_bytes = release_bytes.saturating_add(
                release
                    .assets
                    .iter()
                    .map(|a| a.size)
                    .fold(0, u64::saturating_add),
            );
        }
        if !list.has_next {
            break;
        }
    }
    let rate = provider.rate();
    let costs = estimate(&survey, &rate);
    let notes = survey.notes.clone();
    Ok(DryRun {
        survey,
        issues,
        changes,
        reactions,
        labels: labels.len() as u64,
        milestones: milestones.len() as u64,
        people: people.len() as u64,
        attachments,
        releases,
        release_files,
        release_bytes,
        estimate: costs,
        rate,
        read_at_ms: now_ms,
        notes,
    })
}

/// What a copy did.
#[derive(Debug, Clone)]
pub struct CopyOutcome {
    pub run: RepoDrain,
    /// What the shards took: files written, files they had, commits made.
    pub written: AppendReport,
    /// The people written to the identities ref.
    pub people_written: usize,
    /// The state that was saved.
    pub state: SourceState,
}

impl CopyOutcome {
    /// Items copied or checked, both kinds.
    #[must_use]
    pub fn items(&self) -> usize {
        self.run.issues.items + self.run.changes.items
    }

    /// Entities that were not there before, both kinds.
    #[must_use]
    pub fn created(&self) -> usize {
        self.run.issues.created + self.run.changes.created
    }

    /// Items that could not be copied, both kinds.
    #[must_use]
    pub fn failed(&self) -> usize {
        self.run.issues.failed.len() + self.run.changes.failed.len()
    }

    /// The first thing that stopped the run (the hourly quota, a lost connection).
    #[must_use]
    pub fn stopped(&self) -> Option<&ForgeError> {
        self.run
            .issues
            .stopped
            .as_ref()
            .or(self.run.changes.stopped.as_ref())
    }

    fn reports(&self) -> [&DrainReport; 2] {
        [&self.run.issues, &self.run.changes]
    }

    /// The packs the run made, in order.
    #[must_use]
    pub fn packs(&self) -> Vec<&Sealed> {
        self.reports().iter().flat_map(|r| r.packs.iter()).collect()
    }
}

/// The ref a source is kept under.
#[must_use]
pub fn source_key(ctx: &DrainContext) -> SourceKey {
    SourceKey {
        host: ctx.host.clone(),
        owner: ctx.repo.owner.clone(),
        repo: ctx.repo.name.clone(),
    }
}

/// Copies the issues and pull requests of `ctx` into `store`: loads what the shards hold and where
/// the source stopped, runs the drain, writes the new packs and the people, and saves the state.
///
/// The packs are written even when the run stopped on a limit; the state says where to go on.
///
/// # Errors
///
/// A source with no ref name, or what the repository says. Nothing the forge says is an error
/// here: it is in the outcome.
pub fn copy<R: ShardRepo>(
    provider: &mut dyn Provider,
    ctx: &DrainContext,
    store: &mut ShardStore<R>,
    hasher: &dyn PackHasher,
    options: &DrainOptions,
    now_ms: u64,
) -> Result<CopyOutcome, StoreError> {
    let key = source_key(ctx);
    key.ref_name()?;
    let before = store.load_source_state(&key, hasher)?.state;
    let mut set: PackSet = store
        .load(hasher, &[ShardKind::Issues, ShardKind::Pulls])?
        .set;
    let state = before.map_or_else(RepoState::default, |s| RepoState {
        issues: s.issues,
        changes: s.changes,
    });
    let run = drain_repo(provider, ctx, &mut set, hasher, state, options);
    let packs: Vec<Sealed> = run
        .issues
        .packs
        .iter()
        .chain(run.changes.packs.iter())
        .cloned()
        .collect();
    let written = store.append(&packs)?;
    let newest = [&run.issues.state, &run.changes.state]
        .iter()
        .filter_map(|s| s.watermark)
        .max()
        .map_or(now_ms, |w| u64::try_from(w).unwrap_or(now_ms));
    let people: Vec<Identity> = run
        .issues
        .people
        .iter()
        .chain(run.changes.people.iter())
        .map(|p| Identity::from_person(p, &ctx.host, newest))
        .collect();
    let (people_report, _cut) = store.save_identities(&people, hasher)?;
    let state = SourceState {
        issues: run.issues.state.clone(),
        changes: run.changes.state.clone(),
        at_ms: now_ms,
    };
    store.save_source_state(&key, &state, hasher)?;
    Ok(CopyOutcome {
        run,
        written,
        people_written: people_report.written,
        state,
    })
}

#[cfg(test)]
#[path = "migrate_test.rs"]
mod migrate_test;
