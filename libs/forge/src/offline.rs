//! The offline provider: issues and pull requests read from the repository's OWN refs, through the
//! same [`Provider`] the host's answers go through. A person who copied a repository's issues
//! ([`crate::migrate`]) can leave the forge and the same lists and pages still work: the Issues and
//! Pull requests tabs show the copy, and the source strip says "Offline copy" and when the forge
//! was last read.
//!
//! What the refs keep: issues, pull requests, their comments, reviews and code threads. What they do
//! not keep is answered with [`ForgeError::NotFound`]: the files and the history of the code (the
//! local clone has them), the diffs of a change, the checks and the runs (the host's own). The UI
//! hides what [`Capabilities::offline`] says is not here.
//!
//! The copy is read once, when the provider is made. Nothing is written.

use std::collections::BTreeMap;

use crate::drain::DrainContext;
use crate::error::ForgeError;
use crate::filelinks::{copy_link, rewrite};
use crate::files::FileIndex;
use crate::fold::{fold, CommentView, Entity, ReviewView, ThreadView};
use crate::http::RateState;
use crate::identities::IdentityBook;
use crate::limits::Notes;
use crate::migrate::source_key;
use crate::model::{
    display_ref, Approvals, BranchEnd, ChangeInfo, Check, Comment, Commit, ForgeKind, Item,
    ItemKind, ItemState, Job, Label, Milestone, Reactions, RefEntry, Release, Repo, Review,
    ReviewState, Run, Thread, TreeEntry, User,
};
use crate::numbers::NumberTable;
use crate::ops::{id_text, EntityKind, OpRef, PackHasher, Target};
use crate::provider::{
    ChangedFile, CommitDetail, FileContent, ItemFilter, JobLog, Page, Provider, RepoPath, SortBy,
    StateFilter,
};
use crate::store::{ShardKind, ShardRepo, ShardStore, StoreError};

/// Items per page, as the host's lists have (so a page of the copy and a page of the host look alike).
pub const PER_PAGE: usize = 30;
/// Comments per page.
pub const COMMENTS_PER_PAGE: usize = 100;

/// The text of an op's id: `33.<hex of the digest>:<index>`. The same on every device.
#[must_use]
pub fn op_text(op: &OpRef) -> String {
    format!("{}:{}", id_text(&op.pack), op.index)
}

/// The Issues and Pull requests of a copy, ready to be read through [`Provider`].
#[derive(Debug, Clone)]
pub struct OfflineProvider {
    forge: ForgeKind,
    host: String,
    /// The items that have a number, by number.
    items: BTreeMap<(u8, u64), Entity>,
    people: IdentityBook,
    drained_ms: Option<i64>,
    notes: Notes,
    /// The repository on the forge and the copied files: a link to one of them is given as the
    /// file of the copy ([`crate::filelinks::copy_link`]).
    repo: RepoPath,
    files: FileIndex,
}

fn rank(kind: ItemKind) -> u8 {
    match kind {
        ItemKind::Issue => 0,
        ItemKind::Change => 1,
    }
}

fn item_kind(kind: EntityKind) -> ItemKind {
    match kind {
        EntityKind::Issue => ItemKind::Issue,
        EntityKind::Pull => ItemKind::Change,
    }
}

impl OfflineProvider {
    /// A provider over entities that were folded already. An entity with no number (not imported
    /// and not claimed on the numbers chain yet) is not listed and is counted in the notes; a
    /// deleted or incomplete one is left out.
    #[must_use]
    pub fn from_parts(
        forge: ForgeKind,
        host: &str,
        entities: Vec<Entity>,
        numbers: &NumberTable,
        people: IdentityBook,
        drained_ms: Option<i64>,
    ) -> OfflineProvider {
        let mut notes = Notes::default();
        let mut items = BTreeMap::new();
        let mut unnumbered = 0;
        for entity in entities {
            if entity.deleted || !entity.complete {
                continue;
            }
            match entity.number.or_else(|| numbers.number_of(&entity.id)) {
                Some(n) => {
                    items.insert((rank(item_kind(entity.kind)), n), entity);
                }
                None => unnumbered += 1,
            }
        }
        if unnumbered > 0 {
            notes.add("items without a number", 0, unnumbered);
        }
        OfflineProvider {
            forge,
            host: host.to_string(),
            items,
            people,
            drained_ms,
            notes,
            repo: RepoPath::new("", ""),
            files: FileIndex::default(),
        }
    }

    /// The same provider with the files of the copy of `repo`.
    #[must_use]
    pub fn with_files(mut self, repo: RepoPath, files: FileIndex) -> OfflineProvider {
        self.repo = repo;
        self.files = files;
        self
    }

    /// The files and the releases of the copy.
    #[must_use]
    pub fn files(&self) -> &FileIndex {
        &self.files
    }

    /// A text with its uploads named as files of the copy. The packs keep what the forge said.
    fn text(&self, raw: &str) -> String {
        if self.files.files.is_empty() {
            return raw.to_string();
        }
        rewrite(self.forge, &self.host, &self.repo, raw, &|url| self.files.copied(url))
    }

    fn shown(&self, mut item: Item) -> Item {
        item.body = self.text(&item.body);
        item
    }

    /// Reads the copy out of the store: every shard, the numbers, the people and the state of the
    /// source (for "last drained").
    ///
    /// # Errors
    ///
    /// What the repository says.
    pub fn load<R: ShardRepo>(
        store: &ShardStore<R>,
        hasher: &dyn PackHasher,
        ctx: &DrainContext,
    ) -> Result<OfflineProvider, StoreError> {
        let loaded = store.load(hasher, &[ShardKind::Issues, ShardKind::Pulls])?;
        let entities: Vec<Entity> = loaded
            .set
            .entities()
            .iter()
            .filter_map(|id| fold(&loaded.set, id))
            .collect();
        let numbers = store.numbers()?;
        let people = store.identities(hasher)?;
        let key = source_key(ctx);
        let drained = store
            .load_source_state(&key, hasher)?
            .state
            .map(|s| i64::try_from(s.at_ms).unwrap_or(i64::MAX));
        let mut provider = OfflineProvider::from_parts(
            ctx.forge,
            &ctx.host,
            entities,
            &numbers,
            people,
            drained,
        );
        provider.notes.0.extend(loaded.notes.0);
        Ok(provider.with_files(ctx.repo.clone(), store.file_index(hasher)?))
    }

    /// When the forge was last read into this copy (UTC milliseconds); `None` when never.
    #[must_use]
    pub fn drained_ms(&self) -> Option<i64> {
        self.drained_ms
    }

    /// How many items the copy lists, by kind: issues and pull requests.
    #[must_use]
    pub fn counts(&self) -> (usize, usize) {
        let issues = self.items.keys().filter(|(k, _)| *k == 0).count();
        (issues, self.items.len() - issues)
    }

    fn user(&self, id: &str) -> User {
        match self.people.get(id) {
            Some(p) => User {
                login: p.login.clone(),
                id: Some(id.to_string()),
                name: p.name.clone().filter(|n| !n.is_empty()),
                avatar_url: None,
                bot: matches!(p.kind, crate::identities::IdentityKind::Bot),
            },
            None => User {
                login: id.to_string(),
                id: Some(id.to_string()),
                ..User::default()
            },
        }
    }

    fn reactions(entity: &Entity, target: &Target) -> Reactions {
        let mut counts = BTreeMap::new();
        if let Some(by_name) = entity.reactions.get(target) {
            for (name, people) in by_name {
                let n = u32::try_from(people.len()).unwrap_or(u32::MAX);
                if n > 0 {
                    counts.insert(name.clone(), n);
                }
            }
        }
        Reactions { counts }
    }

    fn comment(&self, entity: &Entity, view: &CommentView) -> Comment {
        let at = i64::try_from(view.lamport).unwrap_or(i64::MAX);
        Comment {
            id: op_text(&view.id),
            author: Some(self.user(&view.author)),
            body: self.text(&view.body),
            created_at: at,
            updated_at: at,
            reactions: Self::reactions(entity, &Target::Op(view.id.clone())),
            in_reply_to: None,
            url: None,
            extra: crate::model::Extra::new(),
        }
    }

    fn review(&self, view: &ReviewView) -> Review {
        Review {
            id: op_text(&view.id),
            author: Some(self.user(&view.author)),
            state: view.state,
            body: self.text(&view.body),
            submitted_at: i64::try_from(view.lamport).ok(),
            commit: view.commit.clone(),
            extra: crate::model::Extra::new(),
        }
    }

    fn thread(&self, entity: &Entity, view: &ThreadView) -> Thread {
        Thread {
            id: op_text(&view.id),
            anchor: Some(view.anchor.clone()),
            origin: Some(view.anchor.clone()),
            resolved: Some(view.resolved),
            outdated: None,
            comments: view
                .comments
                .iter()
                .filter(|c| !c.deleted)
                .map(|c| self.comment(entity, c))
                .collect(),
        }
    }

    fn item_of(&self, number: u64, entity: &Entity) -> Item {
        let kind = item_kind(entity.kind);
        let reviews: Vec<Review> = entity
            .reviews
            .iter()
            .filter(|r| !r.deleted)
            .map(|r| self.review(r))
            .collect();
        let approved: Vec<User> = reviews
            .iter()
            .filter(|r| r.state == ReviewState::Approved)
            .filter_map(|r| r.author.clone())
            .collect();
        let change = entity.pull.as_ref().map(|pull| ChangeInfo {
            draft: pull.draft,
            head: BranchEnd {
                name: pull.head.clone(),
                sha: pull.head_sha.clone().unwrap_or_default(),
                repo: None,
            },
            base: BranchEnd {
                name: pull.base.clone(),
                sha: String::new(),
                repo: None,
            },
            approvals: Approvals {
                count: u32::try_from(approved.len()).unwrap_or(u32::MAX),
                required: None,
                by: approved,
            },
            reviews,
            ..ChangeInfo::default()
        });
        let updated = entity.lamport_max.max(entity.created);
        Item {
            kind,
            number,
            display_ref: display_ref(self.forge, kind, number),
            title: entity.title.clone(),
            state: entity.state,
            author: Some(self.user(&entity.author)),
            labels: entity
                .labels
                .iter()
                .map(|name| Label {
                    name: name.clone(),
                    color: None,
                    description: None,
                })
                .collect(),
            assignees: entity.assignees.iter().map(|a| self.user(a)).collect(),
            milestone: entity.milestone.as_ref().map(|title| Milestone {
                title: title.clone(),
                ..Milestone::default()
            }),
            created_at: i64::try_from(entity.created).unwrap_or(i64::MAX),
            updated_at: i64::try_from(updated).unwrap_or(i64::MAX),
            closed_at: None,
            body: entity.body.clone(),
            comment_count: u32::try_from(entity.comments.iter().filter(|c| !c.deleted).count())
                .unwrap_or(u32::MAX),
            locked: entity.locked,
            url: String::new(),
            reactions: Self::reactions(entity, &Target::Body),
            change,
            extra: crate::model::Extra::new(),
        }
    }

    fn find(&self, kind: ItemKind, number: u64) -> Result<&Entity, ForgeError> {
        self.items
            .get(&(rank(kind), number))
            .ok_or(ForgeError::NotFound)
    }
}

/// How many entries come before page `page` (counted from 1; 0 reads as 1).
fn skipped(page: u32, per_page: usize) -> usize {
    usize::try_from(page.max(1) - 1)
        .unwrap_or(usize::MAX)
        .saturating_mul(per_page)
}

fn state_matches(state: ItemState, wanted: StateFilter) -> bool {
    match wanted {
        StateFilter::All => true,
        StateFilter::Open => state == ItemState::Open,
        StateFilter::Closed => state != ItemState::Open,
    }
}

fn names(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

impl Provider for OfflineProvider {
    fn repo(&mut self, repo: &RepoPath) -> Result<Repo, ForgeError> {
        let open = self
            .items
            .iter()
            .filter(|((k, _), e)| *k == 0 && e.state == ItemState::Open)
            .count();
        Ok(Repo {
            host: self.host.clone(),
            owner: repo.owner.clone(),
            name: repo.name.clone(),
            open_issues: u32::try_from(open).unwrap_or(u32::MAX),
            ..Repo::default()
        })
    }

    fn refs(&mut self, _repo: &RepoPath) -> Result<Vec<RefEntry>, ForgeError> {
        Err(ForgeError::NotFound)
    }

    fn tree(
        &mut self,
        _repo: &RepoPath,
        _rev: &str,
        _path: &str,
    ) -> Result<Vec<TreeEntry>, ForgeError> {
        Err(ForgeError::NotFound)
    }

    fn file(
        &mut self,
        _repo: &RepoPath,
        _rev: &str,
        _path: &str,
    ) -> Result<FileContent, ForgeError> {
        Err(ForgeError::NotFound)
    }

    fn languages(&mut self, _repo: &RepoPath) -> Result<Vec<(String, u64)>, ForgeError> {
        Err(ForgeError::NotFound)
    }

    fn releases(&mut self, _repo: &RepoPath, page: u32) -> Result<Page<Release>, ForgeError> {
        if self.files.releases.is_empty() {
            return Err(ForgeError::NotFound);
        }
        let mut all: Vec<&Release> = self.files.releases.values().collect();
        all.sort_by_key(|r| std::cmp::Reverse((r.published_at.or(r.created_at), &r.tag)));
        let from = skipped(page, PER_PAGE);
        let items = all.iter().skip(from).take(PER_PAGE).map(|r| {
            let mut release = (*r).clone();
            release.body = self.text(&release.body);
            for asset in &mut release.assets {
                if let Some((id, name)) = self.files.copied(&asset.url) {
                    asset.url = copy_link(&id, &name);
                }
            }
            release
        });
        Ok(Page {
            items: items.collect(),
            has_next: all.len() > from.saturating_add(PER_PAGE),
        })
    }

    fn commits(
        &mut self,
        _repo: &RepoPath,
        _rev: &str,
        _path: Option<&str>,
        _page: u32,
    ) -> Result<Page<Commit>, ForgeError> {
        Err(ForgeError::NotFound)
    }

    fn commit(&mut self, _repo: &RepoPath, _sha: &str) -> Result<CommitDetail, ForgeError> {
        Err(ForgeError::NotFound)
    }

    fn change_commits(
        &mut self,
        _repo: &RepoPath,
        _number: u64,
        _page: u32,
    ) -> Result<Page<Commit>, ForgeError> {
        Err(ForgeError::NotFound)
    }

    fn commit_count(&mut self, _repo: &RepoPath, _rev: &str) -> Result<Option<u64>, ForgeError> {
        Ok(None)
    }

    fn items(
        &mut self,
        _repo: &RepoPath,
        kind: ItemKind,
        filter: &ItemFilter,
        page: u32,
    ) -> Result<Page<Item>, ForgeError> {
        let wanted = rank(kind);
        let mut all: Vec<Item> =
            self.items
                .iter()
                .filter(|((k, _), _)| *k == wanted)
                .map(|((_, n), e)| self.item_of(*n, e))
                .filter(|item| state_matches(item.state, filter.state))
                .filter(|item| {
                    filter
                        .labels
                        .iter()
                        .all(|want| item.labels.iter().any(|l| names(&l.name, want)))
                })
                .filter(|item| {
                    filter.author.as_ref().is_none_or(|who| {
                        item.author.as_ref().is_some_and(|a| names(&a.login, who))
                    })
                })
                .filter(|item| {
                    filter
                        .assignee
                        .as_ref()
                        .is_none_or(|who| item.assignees.iter().any(|a| names(&a.login, who)))
                })
                .collect();
        match filter.sort {
            SortBy::Updated => all.sort_by_key(|i| (i.updated_at, i.number)),
            SortBy::Created => all.sort_by_key(|i| (i.created_at, i.number)),
            SortBy::Comments => all.sort_by_key(|i| (i.comment_count, i.number)),
        }
        if !filter.ascending {
            all.reverse();
        }
        let from = skipped(page, PER_PAGE);
        let has_next = all.len() > from.saturating_add(PER_PAGE);
        let items = all
            .into_iter()
            .skip(from)
            .take(PER_PAGE)
            .map(|i| self.shown(i))
            .collect();
        Ok(Page { items, has_next })
    }

    fn item(&mut self, _repo: &RepoPath, kind: ItemKind, number: u64) -> Result<Item, ForgeError> {
        let entity = self.find(kind, number)?;
        Ok(self.shown(self.item_of(number, entity)))
    }

    fn comments(
        &mut self,
        _repo: &RepoPath,
        kind: ItemKind,
        number: u64,
        page: u32,
    ) -> Result<Page<Comment>, ForgeError> {
        let entity = self.find(kind, number)?;
        let mut views: Vec<&CommentView> = entity.comments.iter().filter(|c| !c.deleted).collect();
        views.sort_by_key(|c| (c.lamport, op_text(&c.id)));
        let from = skipped(page, COMMENTS_PER_PAGE);
        let has_next = views.len() > from.saturating_add(COMMENTS_PER_PAGE);
        let items = views
            .into_iter()
            .skip(from)
            .take(COMMENTS_PER_PAGE)
            .map(|v| self.comment(entity, v))
            .collect();
        Ok(Page { items, has_next })
    }

    fn change_files(
        &mut self,
        _repo: &RepoPath,
        _number: u64,
        _page: u32,
    ) -> Result<Page<ChangedFile>, ForgeError> {
        Err(ForgeError::NotFound)
    }

    fn reviews(&mut self, _repo: &RepoPath, number: u64) -> Result<Vec<Review>, ForgeError> {
        let entity = self.find(ItemKind::Change, number)?;
        let mut views: Vec<&ReviewView> = entity.reviews.iter().filter(|r| !r.deleted).collect();
        views.sort_by_key(|r| (r.lamport, op_text(&r.id)));
        Ok(views.into_iter().map(|v| self.review(v)).collect())
    }

    fn threads(&mut self, _repo: &RepoPath, number: u64) -> Result<Vec<Thread>, ForgeError> {
        let entity = self.find(ItemKind::Change, number)?;
        Ok(entity
            .threads
            .iter()
            .filter(|t| !t.deleted)
            .map(|t| self.thread(entity, t))
            .collect())
    }

    fn checks(&mut self, _repo: &RepoPath, _sha: &str) -> Result<Vec<Check>, ForgeError> {
        Err(ForgeError::NotFound)
    }

    fn runs(
        &mut self,
        _repo: &RepoPath,
        _branch: Option<&str>,
        _page: u32,
    ) -> Result<Page<Run>, ForgeError> {
        Err(ForgeError::NotFound)
    }

    fn run_jobs(&mut self, _repo: &RepoPath, _run_id: &str) -> Result<Vec<Job>, ForgeError> {
        Err(ForgeError::NotFound)
    }

    fn job_log(&mut self, _repo: &RepoPath, _job_id: &str) -> Result<JobLog, ForgeError> {
        Err(ForgeError::NotFound)
    }

    fn notes(&self) -> Notes {
        self.notes.clone()
    }

    fn rate(&self) -> RateState {
        RateState::default()
    }
}

#[cfg(test)]
#[path = "offline_test.rs"]
mod offline_test;

#[cfg(test)]
#[path = "offline_git_test.rs"]
mod offline_git_test;
