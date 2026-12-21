//! The copy proves itself: the source is read again and compared with what the repository holds, and
//! the answer is one report.
//!
//! For every item both sides give a digest over the same canonical text ([`Facts`]): number, title,
//! state, body, author, labels, assignees, milestone, lock, and with [`Depth::Full`] every comment,
//! review and code thread with its author and text. The copy is folded from the packs in the
//! repository, not from anything the copying run remembers.
//!
//! The files of the source are listed anew: the release files, the uploads the texts link, the files that
//! hang on items. Each must be in the copy with the size and the version the source names now (GitHub
//! gives the SHA-256 of a release file, and the copy's bytes are held to it; others an id that changes when a file is replaced), and its
//! blocks are read back and hashed. A file is not downloaded a second time.
//!
//! What a copy does not hold by design is not compared: reactions (counts only), edit history, the
//! time of an edit. An item that was changed on the forge after the copy differs; the report has both
//! times, so the reader sees which it is.

use std::collections::{BTreeMap, BTreeSet};

use azul_crypto::hash::{HashAlg, Hasher};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::drain::{identity, DrainContext};
use crate::error::ForgeError;
use crate::files::{release_key, FileIndex, LinkReason, Owner};
use crate::fold::{fold, Entity};
use crate::limits::{cap_text, MAX_BODY_LEN, MAX_TITLE_LEN};
use crate::model::{Comment, Item, ItemKind, ItemState, Release, Review, ReviewState, Side, Thread};
use crate::ops::{hex, EntityKind, PackHasher, MAX_NAME_LEN};
use crate::migrate_run::{or_empty, wanted, Halt, Line, Source, Want, Watch, MAX_RELEASES};
use crate::provider::{ItemFilter, Provider, SortBy, StateFilter};
use crate::store::{ShardKind, ShardRepo, ShardStore, StoreError};

/// The version of the report's shape.
pub const REPORT_FORMAT: u32 = 1;
/// The most differences a report names one by one; the counts are always complete.
pub const MAX_LISTED: usize = 10_000;
/// Pages of comments of one item.
const MAX_COMMENT_PAGES: u32 = 10_000;

/// How much of the source is read again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Depth {
    /// The list pages (about one request per fifty items): every item with its text, no comments.
    Lists,
    /// Every comment, review and thread too: as many requests as the copy itself.
    Full,
}

/// One kind of thing on both sides.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tally {
    pub source: u64,
    pub copy: u64,
    /// Same on both sides. A copy that holds a comment more, which was deleted on the source since, is
    /// counted here and is a finding.
    pub equal: u64,
}

impl Tally {
    /// Nothing is missing and nothing differs. The copy may hold more: what the forge has deleted.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.equal == self.source
    }
}

/// How an entry of the source and its copy differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Difference {
    /// In the source, not in the copy.
    Missing,
    /// In the copy, not in the source: deleted there since.
    OnlyInCopy,
    /// On both sides with other content.
    Differs,
    /// The source did not answer for it.
    Unread,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// `acme/shop#12`, `release v1.0`.
    pub what: String,
    pub difference: Difference,
    /// The parts that differ: `title`, `comments`, ...
    pub parts: Vec<String>,
    /// The digest of each side, when it has one.
    pub source: Option<String>,
    pub copy: Option<String>,
}

/// A file that is not in the copy, with the reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkLine {
    pub url: String,
    pub name: String,
    pub size: Option<u64>,
    /// `release v1.0`, `#12`, or the id of a person.
    pub of: String,
    /// [`crate::files::LinkReason::word`].
    pub reason: String,
    /// The source's own list names the file now, so it is there whatever the copy was told.
    pub listed: bool,
}

impl LinkLine {
    /// Whether the source has the file and the copy has not: what a person loses who deletes the
    /// source. A file that is gone there, or was never on that host, is no loss.
    #[must_use]
    pub fn is_a_loss(&self) -> bool {
        !self.of.starts_with("import:")
            && (self.listed || self.reason != LinkReason::Gone.word())
            && self.reason != LinkReason::Elsewhere.word()
    }
}

/// The one report of a move. It holds no secret and can be kept in the repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub format: u32,
    pub source: String,
    pub depth: Depth,
    /// UTC milliseconds.
    pub made_at_ms: i64,
    /// When the copy last read the source.
    pub copied_at_ms: Option<i64>,
    pub issues: Tally,
    pub changes: Tally,
    /// Comments, reviews and thread comments; zero with [`Depth::Lists`].
    pub texts: Tally,
    pub releases: Tally,
    /// Files: `source` is every file the source names and the copy knows of, `copy` those it holds,
    /// `equal` those whose bytes were read back and match what the source says of them now.
    pub files: Tally,
    pub file_bytes: u64,
    pub links: Vec<LinkLine>,
    pub findings: Vec<Finding>,
    /// Findings beyond [`MAX_LISTED`].
    pub more_findings: u64,
    /// One digest over all items and releases of each side, and over the address, size and version of
    /// each file. A copy that holds more than the source has another one.
    pub source_digest: String,
    pub copy_digest: String,
}

impl Report {
    /// Whether the copy holds everything the source has, files included, so that the source could go.
    /// Only a report of [`Depth::Full`] can say so.
    #[must_use]
    pub fn proves_the_copy(&self) -> bool {
        self.depth == Depth::Full && self.items_agree() && !self.links.iter().any(LinkLine::is_a_loss)
    }

    /// The same without the files that stayed links: [`Report::links`] is their list.
    #[must_use]
    pub fn items_agree(&self) -> bool {
        self.issues.complete()
            && self.changes.complete()
            && self.texts.complete()
            && self.releases.complete()
            && self.files.equal == self.files.copy
            && self.findings.iter().all(|f| f.difference == Difference::OnlyInCopy)
            && self.more_findings == 0
    }

    /// The bytes of the report file (JSON).
    ///
    /// # Errors
    ///
    /// [`ForgeError::Store`] when it cannot be written.
    pub fn to_json(&self) -> Result<Vec<u8>, ForgeError> {
        serde_json::to_vec_pretty(self)
            .map_err(|_| ForgeError::Store(String::from("the report could not be written")))
    }
}

/// What is compared of one item. The order of the parts in a list does not count: a host may list
/// comments of one second either way.
struct Facts {
    parts: BTreeMap<&'static str, Value>,
    texts: BTreeMap<String, u64>,
}

fn capped(text: &str, max: usize) -> String {
    cap_text(text, max).0
}

fn sorted(mut list: Vec<Value>) -> Value {
    list.sort_by_cached_key(Value::to_string);
    Value::Array(list)
}

fn names<'a>(list: impl Iterator<Item = &'a str>) -> Value {
    let set: BTreeSet<String> = list.map(|n| capped(n, MAX_NAME_LEN)).collect();
    json!(set)
}

fn state_word(state: ItemState) -> &'static str {
    match state {
        ItemState::Open => "open",
        ItemState::Closed => "closed",
        ItemState::Merged => "merged",
    }
}

fn verdict_word(state: ReviewState) -> &'static str {
    match state {
        ReviewState::Commented => "commented",
        ReviewState::Approved => "approved",
        ReviewState::ChangesRequested => "changes-requested",
        ReviewState::Dismissed => "dismissed",
        ReviewState::Pending => "pending",
    }
}

fn side_word(side: Side) -> &'static str {
    match side {
        Side::Old => "old",
        Side::New => "new",
    }
}

impl Facts {
    fn digest(&self, hasher: &dyn PackHasher) -> String {
        let text = json!(self.parts).to_string();
        crate::records::content_id(text.as_bytes(), hasher).map_or_else(|_| String::new(), |id| hex(&id.digest))
    }

    /// Whether `copy` has all of this and only comments, reviews or discussions beyond it.
    fn only_more_in(&self, copy: &Facts) -> bool {
        let holds = |some: &Value, all: &Value| -> bool {
            let (Some(some), Some(all)) = (some.as_array(), all.as_array()) else {
                return false;
            };
            let mut left: BTreeMap<String, usize> = BTreeMap::new();
            for v in all {
                *left.entry(v.to_string()).or_default() += 1;
            }
            some.iter().all(|v| match left.get_mut(&v.to_string()) {
                Some(n) if *n > 0 => {
                    *n -= 1;
                    true
                }
                _ => false,
            })
        };
        // A discussion: the same place and state, and every comment of the source in it.
        let holds_threads = |some: &Value, all: &Value| -> bool {
            let mut left: Vec<&Value> = all.as_array().map(|l| l.iter().collect()).unwrap_or_default();
            some.as_array().is_some_and(|l| {
                l.iter().all(|t| {
                    let found = left.iter().position(|c| {
                        (0..5).all(|i| t.get(i) == c.get(i))
                            && t.get(5).zip(c.get(5)).is_some_and(|(s, c)| holds(s, c))
                    });
                    found.map(|i| left.swap_remove(i)).is_some()
                })
            })
        };
        self.parts.iter().all(|(name, value)| match copy.parts.get(name) {
            Some(have) if have == value => true,
            Some(have) if *name == "threads" => holds_threads(value, have),
            Some(have) if matches!(*name, "comments" | "reviews") => holds(value, have),
            _ => false,
        })
    }

    fn count(texts: &mut BTreeMap<String, u64>, value: &Value) {
        *texts.entry(value.to_string()).or_default() += 1;
    }

    /// What the forge says about an item, with the bounds the copy applies.
    fn of_source(ctx: &DrainContext, item: &Item, rest: Option<(&[Comment], &[Review], &[Thread])>) -> Facts {
        let who = |u: Option<&crate::model::User>| identity(&ctx.host, u);
        let mut parts: BTreeMap<&'static str, Value> = BTreeMap::new();
        parts.insert("title", json!(capped(&item.title, MAX_TITLE_LEN)));
        parts.insert("body", json!(capped(&item.body, MAX_BODY_LEN)));
        parts.insert("state", json!(state_word(item.state)));
        parts.insert("author", json!(who(item.author.as_ref())));
        parts.insert("created", json!(item.created_at.max(0)));
        parts.insert("labels", names(item.labels.iter().map(|l| l.name.as_str())));
        let assignees: Vec<String> = item.assignees.iter().map(|u| who(Some(u))).collect();
        parts.insert("assignees", names(assignees.iter().map(String::as_str)));
        parts.insert("milestone", json!(item.milestone.as_ref().map(|m| capped(&m.title, MAX_NAME_LEN))));
        parts.insert("locked", json!(item.locked));
        let mut texts = BTreeMap::new();
        if let Some((comments, reviews, threads)) = rest {
            let text = |c: &Comment| json!([who(c.author.as_ref()), capped(&c.body, MAX_BODY_LEN)]);
            let mut plain: Vec<Value> = comments.iter().map(text).collect();
            let mut on_code = Vec::new();
            for t in threads {
                match t.origin.as_ref().or(t.anchor.as_ref()).filter(|_| !t.comments.is_empty()) {
                    Some(a) => on_code.push(json!([
                        a.path, side_word(a.side), a.start_line, a.end_line, t.resolved == Some(true),
                        t.comments.iter().map(text).collect::<Vec<_>>(),
                    ])),
                    // The copy keeps a discussion without a place in the code as plain comments.
                    None => plain.extend(t.comments.iter().map(text)),
                }
                t.comments.iter().for_each(|c| Self::count(&mut texts, &text(c)));
            }
            comments.iter().for_each(|c| Self::count(&mut texts, &text(c)));
            let verdicts: Vec<Value> = reviews
                .iter()
                .filter(|r| r.state != ReviewState::Pending)
                .map(|r| json!([who(r.author.as_ref()), verdict_word(r.state), r.commit, capped(&r.body, MAX_BODY_LEN)]))
                .collect();
            verdicts.iter().for_each(|v| Self::count(&mut texts, v));
            parts.insert("comments", sorted(plain));
            parts.insert("reviews", sorted(verdicts));
            parts.insert("threads", sorted(on_code));
            if let Some(change) = &item.change {
                parts.insert(
                    "branches",
                    json!([capped(&change.base.name, MAX_NAME_LEN), capped(&change.head.name, MAX_NAME_LEN), change.draft]),
                );
            }
        }
        Facts { parts, texts }
    }

    /// The same from the packs.
    fn of_copy(entity: &Entity, full: bool) -> Facts {
        let mut parts: BTreeMap<&'static str, Value> = BTreeMap::new();
        parts.insert("title", json!(entity.title));
        parts.insert("body", json!(entity.body));
        parts.insert("state", json!(state_word(entity.state)));
        parts.insert("author", json!(entity.author));
        parts.insert("created", json!(entity.created));
        parts.insert("labels", names(entity.labels.iter().map(String::as_str)));
        parts.insert("assignees", names(entity.assignees.iter().map(String::as_str)));
        parts.insert("milestone", json!(entity.milestone));
        parts.insert("locked", json!(entity.locked));
        let mut texts = BTreeMap::new();
        if full {
            let text = |c: &crate::fold::CommentView| json!([c.author, c.body]);
            let plain: Vec<Value> = entity.comments.iter().filter(|c| !c.deleted).map(text).collect();
            plain.iter().for_each(|v| Self::count(&mut texts, v));
            let mut on_code = Vec::new();
            for t in &entity.threads {
                let said: Vec<Value> = t.comments.iter().filter(|c| !c.deleted).map(text).collect();
                said.iter().for_each(|v| Self::count(&mut texts, v));
                let a = &t.anchor;
                on_code.push(json!([a.path, side_word(a.side), a.start_line, a.end_line, t.resolved, said]));
            }
            let verdicts: Vec<Value> = entity
                .reviews
                .iter()
                .filter(|r| !r.deleted)
                .map(|r| json!([r.author, verdict_word(r.state), r.commit, r.body]))
                .collect();
            verdicts.iter().for_each(|v| Self::count(&mut texts, v));
            parts.insert("comments", sorted(plain));
            parts.insert("reviews", sorted(verdicts));
            parts.insert("threads", sorted(on_code));
            if let Some(pull) = &entity.pull {
                parts.insert("branches", json!([pull.base, pull.head, pull.draft]));
            }
        }
        Facts { parts, texts }
    }
}

/// Digests of one side, added up in a fixed order.
#[derive(Default)]
struct Sum(BTreeMap<String, String>);

impl Sum {
    fn add(&mut self, what: &str, digest: &str) {
        self.0.insert(what.to_string(), digest.to_string());
    }

    fn digest(&self, hasher: &dyn PackHasher) -> String {
        let text = json!(self.0).to_string();
        crate::records::content_id(text.as_bytes(), hasher).map_or_else(|_| String::new(), |id| hex(&id.digest))
    }
}

struct Writer<'a> {
    report: Report,
    hasher: &'a dyn PackHasher,
    source: Sum,
    copy: Sum,
}

impl Writer<'_> {
    fn finding(&mut self, finding: Finding) {
        if self.report.findings.len() < MAX_LISTED {
            self.report.findings.push(finding);
        } else {
            self.report.more_findings += 1;
        }
    }

    fn compare(&mut self, what: &str, source: Option<&Facts>, copy: Option<&Facts>) -> bool {
        let left = source.map(|f| f.digest(self.hasher));
        let right = copy.map(|f| f.digest(self.hasher));
        if let Some(d) = &left {
            self.source.add(what, d);
        }
        if let Some(d) = &right {
            self.copy.add(what, d);
        }
        if left.is_some() && left == right {
            return true;
        }
        let more = match (source, copy) {
            (Some(s), Some(c)) => s.only_more_in(c),
            _ => false,
        };
        let difference = match (&left, &right) {
            (Some(_), None) => Difference::Missing,
            (None, _) => Difference::OnlyInCopy,
            _ if more => Difference::OnlyInCopy,
            _ => Difference::Differs,
        };
        let parts = match (source, copy) {
            (Some(s), Some(c)) => s
                .parts
                .iter()
                .filter(|(name, value)| c.parts.get(*name) != Some(value))
                .map(|(name, _)| (*name).to_string())
                .collect(),
            _ => Vec::new(),
        };
        self.finding(Finding {
            what: what.to_string(),
            difference,
            parts,
            source: left,
            copy: right,
        });
        more
    }
}

/// A release without the counters a host changes by itself, as text.
fn release_facts(release: &Release) -> Facts {
    let files: Vec<Value> = release.assets.iter().map(|a| json!([a.name, a.size, a.url])).collect();
    Facts {
        parts: BTreeMap::from([
            ("name", json!(release.name)),
            ("text", json!(release.body)),
            ("marks", json!([release.draft, release.prerelease])),
            ("files", sorted(files)),
        ]),
        texts: BTreeMap::new(),
    }
}

/// Reads the source again and compares it with the copy in `store`. It waits for limits, opens the account
/// again when its token ran out, and stops when `watch` says so, as [`crate::migrate_run::migrate`] does.
///
/// # Errors
///
/// `Ok(Err(..))` when the source stops answering; `Err` for what the repository says.
#[allow(clippy::too_many_lines)]
pub fn prove<R: ShardRepo>(
    source: &mut dyn Source,
    ctx: &DrainContext,
    store: &ShardStore<R>,
    hasher: &dyn PackHasher,
    depth: Depth,
    watch: &dyn Watch,
) -> Result<Result<Report, ForgeError>, StoreError> {
    let set = store.load(hasher, &[ShardKind::Issues, ShardKind::Pulls])?.set;
    let mut entities: BTreeMap<(bool, u64), Entity> = set
        .entities()
        .iter()
        .filter_map(|id| fold(&set, id))
        .filter(|e| !e.deleted)
        .filter_map(|e| e.number.map(|n| ((e.kind == EntityKind::Pull, n), e)))
        .collect();
    let index = store.file_index(hasher)?;
    let copied_at = store
        .load_source_state(&crate::migrate::source_key(ctx), hasher)?
        .state
        .map(|s| i64::try_from(s.at_ms).unwrap_or(i64::MAX));
    let mut w = Writer {
        report: Report {
            format: REPORT_FORMAT,
            source: format!("{}/{}", ctx.host, ctx.repo.full()),
            depth,
            made_at_ms: watch.now_ms(),
            copied_at_ms: copied_at,
            issues: Tally::default(),
            changes: Tally::default(),
            texts: Tally::default(),
            releases: Tally::default(),
            files: Tally::default(),
            file_bytes: 0,
            links: Vec::new(),
            findings: Vec::new(),
            more_findings: 0,
            source_digest: String::new(),
            copy_digest: String::new(),
        },
        hasher,
        source: Sum::default(),
        copy: Sum::default(),
    };
    let mut line = Line::new(source, watch);
    // Only the source can fail here: the line does not touch the repository.
    macro_rules! ask {
        ($call:expr) => {
            match line.ask($call) {
                Ok(value) => Ok(value),
                Err(Halt::Forge(e)) => Err(e),
                Err(Halt::Store(e)) => return Err(e),
            }
        };
    }
    // A source that is gone, hidden or misspelt has no items: that must not read as "all there".
    if let Err(e) = ask!(|p| p.repo(&ctx.repo)) {
        return Ok(Err(e));
    }
    let filter = ItemFilter {
        state: StateFilter::All,
        sort: SortBy::Created,
        ascending: true,
        ..ItemFilter::default()
    };
    let full = depth == Depth::Full;
    for kind in [ItemKind::Issue, ItemKind::Change] {
        let mut tally = Tally::default();
        let mut seen: BTreeSet<u64> = BTreeSet::new();
        for page in 1..=u32::MAX {
            let list = match ask!(|p| p.items(&ctx.repo, kind, &filter, page)) {
                Ok(list) => list,
                // The kind is switched off.
                Err(ForgeError::NotFound | ForgeError::Status { status: 410, .. }) if page == 1 => break,
                Err(e) => return Ok(Err(e)),
            };
            for summary in list.items {
                // Oldest first: an item that comes twice was pushed over a page by a delete.
                if !seen.insert(summary.number) {
                    continue;
                }
                let what = ctx.key(kind, summary.number);
                tally.source += 1;
                let copy = entities
                    .remove(&(kind == ItemKind::Change, summary.number))
                    .map(|e| Facts::of_copy(&e, full));
                tally.copy += u64::from(copy.is_some());
                let source = if full {
                    match ask!(|p| read_all(p, ctx, kind, &summary)) {
                        Ok(facts) => facts,
                        Err(e) if crate::drain::stops_the_run(&e) => return Ok(Err(e)),
                        Err(_) => {
                            w.finding(Finding {
                                what,
                                difference: Difference::Unread,
                                parts: Vec::new(),
                                source: None,
                                copy: copy.map(|c| c.digest(hasher)),
                            });
                            continue;
                        }
                    }
                } else {
                    Facts::of_source(ctx, &summary, None)
                };
                let none = BTreeMap::new();
                let have = copy.as_ref().map_or(&none, |c| &c.texts);
                w.report.texts.source += source.texts.values().sum::<u64>();
                w.report.texts.copy += have.values().sum::<u64>();
                w.report.texts.equal += source
                    .texts
                    .iter()
                    .map(|(text, n)| (*n).min(have.get(text).copied().unwrap_or(0)))
                    .sum::<u64>();
                tally.equal += u64::from(w.compare(&what, Some(&source), copy.as_ref()));
            }
            if !list.has_next {
                break;
            }
        }
        match kind {
            ItemKind::Issue => w.report.issues = tally,
            ItemKind::Change => w.report.changes = tally,
        }
    }
    for ((pull, number), entity) in entities {
        let kind = if pull { ItemKind::Change } else { ItemKind::Issue };
        let tally = if pull { &mut w.report.changes } else { &mut w.report.issues };
        tally.copy += 1;
        w.compare(&ctx.key(kind, number), None, Some(&Facts::of_copy(&entity, full)));
    }
    let mut releases = index.releases.clone();
    let mut all_releases: Vec<Release> = Vec::new();
    let mut versions: BTreeMap<String, String> = BTreeMap::new();
    for page in 1..=u32::MAX {
        // The version is taken with the page: an account that is opened again has read no page.
        let answer = ask!(|p| {
            let list = or_empty(page, p.releases(&ctx.repo, page))?;
            let assets = list.items.iter().flat_map(|r| &r.assets);
            let named: Vec<(String, String)> =
                assets.filter_map(|a| Some((a.url.clone(), p.file_version(&a.url)?))).collect();
            Ok((list, named))
        });
        let (list, named) = match answer {
            Ok(answer) => answer,
            Err(e) => return Ok(Err(e)),
        };
        if all_releases.len() > MAX_RELEASES {
            return Ok(Err(ForgeError::Limit(String::from("the source names more releases than a copy keeps"))));
        }
        versions.extend(named);
        all_releases.extend(list.items.iter().cloned());
        for release in &list.items {
            let copy = releases.remove(&release_key(release));
            w.report.releases.source += 1;
            w.report.releases.copy += u64::from(copy.is_some());
            let same = w.compare(
                &format!("release {}", release.tag),
                Some(&release_facts(release)),
                copy.as_ref().map(release_facts).as_ref(),
            );
            w.report.releases.equal += u64::from(same);
        }
        if !list.has_next {
            break;
        }
    }
    for (tag, release) in &releases {
        w.report.releases.copy += 1;
        w.compare(&format!("release {tag}"), None, Some(&release_facts(release)));
    }
    let attached = match line.attached(&ctx.repo, u32::MAX) {
        Ok(list) => list,
        Err(Halt::Forge(e)) => return Ok(Err(e)),
        Err(Halt::Store(e)) => return Err(e),
    };
    let (named, cut) = wanted(ctx, &set, &all_releases, attached, &index, false);
    w.report.more_findings += cut as u64;
    let named: BTreeMap<String, (Want, Option<String>)> = named
        .into_iter()
        .map(|f| {
            let version = versions.get(&f.url).cloned();
            (f.url.clone(), (f, version))
        })
        .collect();
    prove_files(store, &index, &named, &mut w)?;
    w.report.source_digest = w.source.digest(hasher);
    w.report.copy_digest = w.copy.digest(hasher);
    Ok(Ok(w.report))
}

/// Everything about one item, as the copy reads it.
fn read_all(
    provider: &mut dyn Provider,
    ctx: &DrainContext,
    kind: ItemKind,
    summary: &Item,
) -> Result<Facts, ForgeError> {
    let number = summary.number;
    let item = match kind {
        ItemKind::Change => provider.item(&ctx.repo, kind, number)?,
        ItemKind::Issue => summary.clone(),
    };
    let mut comments = Vec::new();
    if item.comment_count > 0 {
        for page in 1..=MAX_COMMENT_PAGES {
            let list = provider.comments(&ctx.repo, kind, number, page)?;
            comments.extend(list.items);
            if !list.has_next {
                break;
            }
            if page == MAX_COMMENT_PAGES {
                return Err(ForgeError::Limit(String::from("a conversation is longer than the proof reads")));
            }
        }
    }
    let (reviews, threads) = match kind {
        ItemKind::Change => (provider.reviews(&ctx.repo, number)?, provider.threads(&ctx.repo, number)?),
        ItemKind::Issue => (Vec::new(), Vec::new()),
    };
    Ok(Facts::of_source(ctx, &item, Some((&comments, &reviews, &threads))))
}

fn owner_text(owner: &Owner) -> String {
    match owner {
        Owner::Release(tag) => format!("release {tag}"),
        Owner::Item(number) => format!("#{number}"),
        Owner::Person(id) => id.clone(),
    }
}

/// Compares the files the source names (with the version it gives each now) with the records of the copy,
/// and reads every copied file back.
fn prove_files<R: ShardRepo>(
    store: &ShardStore<R>,
    index: &FileIndex,
    named: &BTreeMap<String, (Want, Option<String>)>,
    w: &mut Writer<'_>,
) -> Result<(), StoreError> {
    // The size and the version as text: what both sides know of a file without its bytes.
    let known = |size: Option<u64>, version: Option<&String>| json!([size, version]).to_string();
    for (url, (want, version)) in named {
        // An address the texts name and the host has no file for is no content of the source.
        let no_file = index
            .get(url)
            .is_some_and(|r| match r.state {
                Err(LinkReason::Gone) => !want.listed,
                Err(LinkReason::Elsewhere) => true,
                _ => false,
            });
        if !no_file {
            w.source.add(url, &known(want.announced, version.as_ref()));
        }
        if index.get(url).is_none() {
            w.report.files.source += 1;
            w.report.links.push(LinkLine {
                url: url.clone(),
                name: want.name.clone(),
                size: want.announced,
                of: owner_text(&want.owner),
                reason: LinkReason::NotYet.word().to_string(),
                listed: want.listed,
            });
        }
    }
    for record in index.files.values() {
        w.report.files.source += 1;
        let content = match &record.state {
            Ok(content) => content,
            Err(reason) => {
                w.report.links.push(LinkLine {
                    url: record.url.clone(),
                    name: record.name.clone(),
                    size: record.announced,
                    of: owner_text(&record.owner),
                    reason: reason.word().to_string(),
                    listed: named.get(&record.url).is_some_and(|(w, _)| w.listed),
                });
                continue;
            }
        };
        w.report.files.copy += 1;
        let source = named.get(&record.url);
        let size = source.and_then(|(f, _)| f.announced);
        let version = source.and_then(|(_, v)| v.as_ref());
        // A file the source does not name any more is kept, and is no difference.
        if source.is_some() {
            w.copy.add(&record.url, &known(size.map(|_| content.size), version.and(record.version.as_ref())));
        }
        let same = size.or(record.announced).is_none_or(|s| s == content.size)
            && version.is_none_or(|v| record.version.as_ref() == Some(v));
        // GitHub names the hash of a release file: then the bytes themselves are compared with the source.
        let wanted = version.and_then(|v| v.strip_prefix("sha256:")).map(str::to_ascii_lowercase);
        let mut sha = Hasher::new(HashAlg::Sha256);
        let read = store.read_file(content, w.hasher, &mut |bytes| {
            if wanted.is_some() {
                sha.update(bytes);
            }
            Ok(())
        });
        let right = wanted.is_none_or(|h| h == hex(&sha.finalize().bytes));
        let part = match read {
            Ok(()) if same && !right => "bytes",
            Ok(()) if same => {
                w.report.files.equal += 1;
                w.report.file_bytes = w.report.file_bytes.saturating_add(content.size);
                continue;
            }
            // The source has another file at this address now.
            Ok(()) => "version",
            Err(StoreError::Missing(_) | StoreError::Conflict(_)) => "bytes",
            Err(e) => return Err(e),
        };
        w.finding(Finding {
            what: record.url.clone(),
            difference: Difference::Differs,
            parts: vec![String::from(part)],
            source: version.cloned(),
            copy: Some(hex(&content.id.digest)),
        });
    }
    Ok(())
}

#[cfg(test)]
#[path = "proof_test.rs"]
mod proof_test;
