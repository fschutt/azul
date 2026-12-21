//! The neutral records of a forge: what the views read and what the drain writes.
//!
//! GitHub and GitLab differ in concept (pull request / merge request, review model, threads,
//! checks / pipelines, approvals). The model keeps both without loss: a field a host does not
//! have is `None` (never a made-up default), and what has no field of its own stays in `extra`.
//! No azul types; every text is bounded by the caps in [`crate::limits`] where it is built.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// What the model does not name, kept as the host sent it.
pub type Extra = BTreeMap<String, serde_json::Value>;

/// Which forge a record comes from. Later providers have their names now so no id changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ForgeKind {
    Github,
    Gitlab,
    Forgejo,
    Bitbucket,
}

/// An issue or a change (pull request on GitHub, merge request on GitLab).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ItemKind {
    #[default]
    Issue,
    Change,
}

/// How an item is shown by number: GitHub `#12` for both kinds; GitLab `#12` for an issue and
/// `!12` for a merge request (the two count separately).
#[must_use]
pub fn display_ref(forge: ForgeKind, kind: ItemKind, number: u64) -> String {
    match (forge, kind) {
        (ForgeKind::Gitlab, ItemKind::Change) => format!("!{number}"),
        _ => format!("#{number}"),
    }
}

/// A person (or a bot) as the forge names them.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct User {
    pub login: String,
    /// The forge's own id (a number or a node id), as text.
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub bot: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Label {
    pub name: String,
    /// Hex digits without `#`.
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Milestone {
    pub title: String,
    #[serde(default)]
    pub number: Option<u64>,
    /// UTC milliseconds.
    #[serde(default)]
    pub due_on: Option<i64>,
    #[serde(default)]
    pub open: bool,
}

/// Reaction counts by name (`+1`, `heart`, ...).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Reactions {
    pub counts: BTreeMap<String, u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ItemState {
    #[default]
    Open,
    Closed,
    Merged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MergeMethod {
    #[default]
    Merge,
    Squash,
    Rebase,
    FastForward,
}

/// Whether a change can be merged now, as far as the host says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MergeState {
    Clean,
    Blocked,
    Behind,
    Conflicts,
    ChecksFailing,
    Draft,
    #[default]
    Unknown,
}

/// A branch end of a change.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BranchEnd {
    pub name: String,
    pub sha: String,
    /// `owner/name` of the repository the branch lives in, when it is a fork.
    #[serde(default)]
    pub repo: Option<String>,
}

/// Approvals as a count: GitHub derives it from reviews, GitLab keeps rules.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Approvals {
    pub count: u32,
    #[serde(default)]
    pub required: Option<u32>,
    #[serde(default)]
    pub by: Vec<User>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewState {
    #[default]
    Commented,
    Approved,
    ChangesRequested,
    Dismissed,
    Pending,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Review {
    pub id: String,
    #[serde(default)]
    pub author: Option<User>,
    pub state: ReviewState,
    #[serde(default)]
    pub body: String,
    /// UTC milliseconds.
    #[serde(default)]
    pub submitted_at: Option<i64>,
    /// The commit the review looked at.
    #[serde(default)]
    pub commit: Option<String>,
    /// What the host sent that has no field here (a GitLab approval's rule, for one).
    #[serde(default)]
    pub extra: Extra,
}

impl Review {
    /// A GitLab approval as a review with `state: Approved`; the original record stays in `extra`
    /// so nothing is lost and nothing is shown that the host does not have.
    #[must_use]
    pub fn from_approval(id: &str, by: User, at: Option<i64>, original: serde_json::Value) -> Review {
        let mut extra = Extra::new();
        extra.insert(String::from("gitlab_approval"), original);
        Review {
            id: id.to_string(),
            author: Some(by),
            state: ReviewState::Approved,
            body: String::new(),
            submitted_at: at,
            commit: None,
            extra,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Side {
    Old,
    #[default]
    New,
}

/// Where a review comment sits in code: one revision of the change.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Anchor {
    pub commit: String,
    pub path: String,
    pub side: Side,
    #[serde(default)]
    pub start_line: Option<u32>,
    #[serde(default)]
    pub end_line: Option<u32>,
    /// The text of the lines, so the anchor can be found again after the code moved.
    #[serde(default)]
    pub context: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Comment {
    pub id: String,
    #[serde(default)]
    pub author: Option<User>,
    pub body: String,
    /// UTC milliseconds.
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub reactions: Reactions,
    #[serde(default)]
    pub in_reply_to: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub extra: Extra,
}

/// A discussion on code. `resolved` and `outdated` are `None` where the host does not say.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Thread {
    pub id: String,
    /// Where the thread is NOW, for the diff being read (the line moves when the code does).
    #[serde(default)]
    pub anchor: Option<Anchor>,
    /// Where the first comment was made: the commit and lines of that day, which never change.
    /// The drain writes this one, so two imports of the same thread are the same record.
    #[serde(default)]
    pub origin: Option<Anchor>,
    #[serde(default)]
    pub resolved: Option<bool>,
    #[serde(default)]
    pub outdated: Option<bool>,
    #[serde(default)]
    pub comments: Vec<Comment>,
}

/// What is only on a change.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ChangeInfo {
    #[serde(default)]
    pub draft: bool,
    pub head: BranchEnd,
    pub base: BranchEnd,
    #[serde(default)]
    pub mergeable: Option<bool>,
    #[serde(default)]
    pub merge_state: MergeState,
    #[serde(default)]
    pub additions: Option<u32>,
    #[serde(default)]
    pub deletions: Option<u32>,
    #[serde(default)]
    pub changed_files: Option<u32>,
    /// How many commits the change holds, when the host says.
    #[serde(default)]
    pub commits: Option<u32>,
    #[serde(default)]
    pub requested_reviewers: Vec<User>,
    #[serde(default)]
    pub reviews: Vec<Review>,
    #[serde(default)]
    pub approvals: Approvals,
    /// Auto-merge is on, with this method.
    #[serde(default)]
    pub auto_merge: Option<MergeMethod>,
    #[serde(default)]
    pub merged_by: Option<User>,
}

/// An issue or a change: the fields they share, and `change` for the ones only a change has.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Item {
    pub kind: ItemKind,
    pub number: u64,
    /// `#12` or `!12` ([`display_ref`]).
    pub display_ref: String,
    pub title: String,
    pub state: ItemState,
    #[serde(default)]
    pub author: Option<User>,
    #[serde(default)]
    pub labels: Vec<Label>,
    #[serde(default)]
    pub assignees: Vec<User>,
    #[serde(default)]
    pub milestone: Option<Milestone>,
    /// UTC milliseconds.
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub closed_at: Option<i64>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub comment_count: u32,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub reactions: Reactions,
    #[serde(default)]
    pub change: Option<ChangeInfo>,
    #[serde(default)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CheckState {
    #[default]
    Queued,
    InProgress,
    Success,
    Failure,
    Neutral,
    Skipped,
    Cancelled,
    TimedOut,
    ActionRequired,
}

impl CheckState {
    /// Whether the thing is over.
    #[must_use]
    pub fn is_done(self) -> bool {
        !matches!(self, CheckState::Queued | CheckState::InProgress)
    }
}

/// One check on a commit (a status, a check run, an external status).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub state: CheckState,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub started_at: Option<i64>,
    #[serde(default)]
    pub completed_at: Option<i64>,
    #[serde(default)]
    pub summary: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RunKind {
    #[default]
    Workflow,
    Pipeline,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Step {
    pub name: String,
    pub state: CheckState,
    pub number: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub name: String,
    pub state: CheckState,
    #[serde(default)]
    pub started_at: Option<i64>,
    #[serde(default)]
    pub completed_at: Option<i64>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub runner: Option<String>,
    #[serde(default)]
    pub steps: Vec<Step>,
    /// The stage a GitLab job belongs to (`build`, `test`); `None` on GitHub, which has none.
    #[serde(default)]
    pub stage: Option<String>,
}

/// A GitLab stage; a GitHub run has one implicit stage. The UI shows stages only when there are
/// several.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Stage {
    pub name: String,
    pub jobs: Vec<Job>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Run {
    pub id: String,
    pub kind: RunKind,
    pub name: String,
    #[serde(default)]
    pub number: Option<u64>,
    pub state: CheckState,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub sha: Option<String>,
    /// What started it (`push`, `pull_request`, `schedule`, ...).
    #[serde(default)]
    pub event: String,
    #[serde(default)]
    pub actor: Option<User>,
    pub created_at: i64,
    #[serde(default)]
    pub started_at: Option<i64>,
    pub updated_at: i64,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub stages: Vec<Stage>,
    #[serde(default)]
    pub extra: Extra,
}

impl Run {
    /// What a list shows as the run's title: the title of the commit or pull request it is for
    /// when the host said it (GitHub's `display_title`), else the workflow's name.
    #[must_use]
    pub fn title(&self) -> &str {
        self.extra
            .get("display_title")
            .and_then(serde_json::Value::as_str)
            .filter(|t| !t.is_empty())
            .unwrap_or(&self.name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Asset {
    /// As the host sent it. [`crate::filelinks::plain_name`] makes it one to save under.
    pub name: String,
    pub size: u64,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Release {
    pub tag: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub created_at: Option<i64>,
    #[serde(default)]
    pub published_at: Option<i64>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

/// What this account may do in a repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Permissions {
    pub admin: bool,
    pub push: bool,
    pub pull: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Repo {
    pub host: String,
    /// The namespace path (`acme`, or `group/subgroup` on GitLab).
    pub owner: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub default_branch: String,
    #[serde(default)]
    pub private: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub fork: bool,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub clone_https: String,
    #[serde(default)]
    pub clone_ssh: String,
    #[serde(default)]
    pub stars: u32,
    #[serde(default)]
    pub forks: u32,
    #[serde(default)]
    pub open_issues: u32,
    #[serde(default)]
    pub topics: Vec<String>,
    #[serde(default)]
    pub license: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub updated_at: Option<i64>,
    #[serde(default)]
    pub permissions: Permissions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RefKind {
    #[default]
    Branch,
    Tag,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RefEntry {
    pub name: String,
    pub kind: RefKind,
    pub sha: String,
    #[serde(default)]
    pub protected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Commit {
    pub sha: String,
    pub message: String,
    #[serde(default)]
    pub author: Option<User>,
    /// The name in the commit itself (it may be no account).
    #[serde(default)]
    pub author_name: String,
    /// UTC milliseconds.
    pub committed_at: i64,
    #[serde(default)]
    pub parents: Vec<String>,
    #[serde(default)]
    pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TreeKind {
    #[default]
    File,
    Dir,
    Symlink,
    Submodule,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TreeEntry {
    pub path: String,
    pub kind: TreeKind,
    pub sha: String,
    #[serde(default)]
    pub size: Option<u64>,
}

#[cfg(test)]
#[path = "model_test.rs"]
mod model_test;
