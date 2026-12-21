//! azlin-forge: the forge layer of AzDrive and AzCode, without azul types.
//!
//! A forge is a place that keeps repositories, issues, pull requests and CI runs: GitHub, GitLab,
//! Forgejo and Gitea. This crate holds what the apps share about them:
//!
//! - [`transport`]: ONE seam, [`transport::ApiTransport`], and its two implementations. The
//!   [`transport::HttpTransport`] sends the stored token over HTTPS through azlin-storage's
//!   `Transport`. The [`cli::CliTransport`] runs the user's own `gh api` or `glab api`: the CLI
//!   keeps the credential, this process never sees a token. A provider speaks to the seam and
//!   does not know which door answered.
//! - [`http`]: what every call needs - the rate state, the conditional requests (ETag), the
//!   pagination caps, and the classification of a failed answer (401, SSO, rate limit, scope).
//! - [`accounts`]: the account index (no secrets), the pins and probes, and the grants in the
//!   shared keyring, refreshed under the entry's lock.
//! - [`signin`]: adding an account that needs no registration: a pasted token (checked first,
//!   stored only when it works) or the user's own `gh` / `glab` login (no token read).
//! - [`oauth`]: the device flow and the browser sign-in with PKCE, dormant until a client id is
//!   configured, and the refresh of an OAuth grant.
//! - [`credential`] and [`gitconfig`]: git's credential protocol answered from the accounts, and the
//!   config lines that make git ask the helper (shown first, written only after a click).
//! - [`remote_url`] and [`mapping`]: what a git remote names, and which account serves it (one
//!   function for the app and the git credential helper; never a guess).
//! - [`connect`]: from a repository to a provider: the account the mapping chose, its first door
//!   that works (token over HTTPS, then the user's own CLI), or the anonymous public door.
//! - [`provider`] and [`github`]: what the views ask a forge for, one page at a time, and the
//!   GitHub REST API mapped to the model.
//! - [`standin`] (tests and the `testing` feature): a GitHub that answers from made-up data of one
//!   repository, for the provider's tests, the screenshot scenes and the end-to-end runs.
//! - [`model`]: the neutral records (issue, pull / merge request, comment, review, thread, check,
//!   run) that keep what GitHub and GitLab each have without loss.
//! - [`caps`]: what a host can do, as flags; the UI hides what a host cannot do.
//! - [`algs`] and [`hasher`]: the algorithm ids (`azlin-crypto`'s) and the content id of every hash the
//!   forge writes; the packs are hashed with `azlin-crypto` through one seam. Nothing here names an
//!   algorithm in a stored or wire format.
//! - [`ops`] and [`fold`]: the "azlin-ops" format, the metadata a repository keeps about its own
//!   issues and pull requests. An op pack is one canonical CBOR record, written once, with an id
//!   made by a hash that goes through a seam. [`fold::fold`] reads an issue from a SET of packs, in
//!   any arrival order: the merge of two sets is their union.
//! - [`drain`]: copies a forge's issues, pull requests, comments, reviews and threads into op
//!   packs through the neutral provider. A record is a birth pack that never changes plus a
//!   content pack that does, so two devices that drain the same forge never write one comment twice.
//! - [`store`]: the packs in a git repository, 256 shard refs per kind, each a set of immutable
//!   files; the merge of two tips is the union of their trees. Git is reached through one seam.
//! - [`numbers`]: `#412` for an item born here: claims on one linear chain that only a fast-forward
//!   push can extend, so two clients never hold one number.
//! - [`records`], [`identities`] and [`sources`]: immutable records under a union ref (named by the
//!   hash of their bytes, the newest by its own time wins): who an author id is, and where a drain of
//!   a forge stopped.
//! - [`migrate`]: the dry run (what a copy reads and costs) and the copy itself: read the forge,
//!   write the packs, the people and the state of the source. It can run again until the cut-over.
//! - [`migrate_run`]: the whole move in one call: items, releases, files; it keeps its work as it goes,
//!   waits for the host's limits ([`ratelimit`]) and starts again where it was killed.
//! - [`files`] and [`filelinks`]: release files, uploads and pictures in the repository's own store by
//!   the hash of their content, and which address in a text is such a file.
//! - [`redirect`]: where the download of a file may be sent on to.
//! - [`proof`]: the source read again and compared with the copy, as one report.
//! - [`gitlab`]: the GitLab REST API (v4) as a provider, with merge requests, discussions on code,
//!   approvals and pipelines mapped to the same neutral model. `standin::GitlabStandIn` serves the
//!   same synthetic repository in GitLab's shapes.
//! - [`forgejo`], [`forgejo_write`] and [`forgejo_extras`]: Forgejo and Gitea (Codeberg, self-hosted)
//!   through `/api/v1`. [`standin_forgejo`] serves a made-up repository in their shapes.
//! - [`offline`]: the copy read back through the same [`provider::Provider`] the host's answers go
//!   through, so the Issues and Pull requests tabs work after the person left the forge.
//! - [`gitrepo`]: that seam on a desktop: the user's own `git`, plumbing commands only, started
//!   through the same spawner as `gh` (a compare-and-swap on every ref, no shell, no prompt).
//! - [`write`], [`github_write`] and [`gitlab_write`]: what a signed-in person changes on a forge
//!   (comment, close, merge, review, labels, re-run), checked before anything is sent and sent once.
//! - [`extras`] and [`ssh_keys`]: the inbox, search, files a run left behind, branch protection,
//!   releases, the GitHub App installations, and the SSH keys of the account.
//! - [`signing`]: a signature set beside a pack (a sidecar file, so the pack's id never changes), the
//!   keys and the accept list under `refs/azlin/policy`, and the standing of each pack (unsigned,
//!   verified, classical only, unverified with a reason). The algorithms are `azlin-crypto`'s.
//! - [`sealed`]: a pack kept as a hybrid post-quantum envelope for chosen readers, so a repository
//!   wider than an issue's readers does not show the title or the text.
//! - [`remap`], [`local`], [`local_history`] and [`origin`]: where a review comment went after the
//!   code moved, the check-out of a pull request and the history of a local clone through the user's
//!   `git`, and the address of the remote a folder was cloned from.
//!
//! Secrets: a token is a [`secret::Secret`] (its `Debug` is `***`) and lives in the keyring the
//! Azlin apps share; nothing in this crate puts one in a log, a panic, a URL or a file, and no
//! token goes on a command line. Blocking calls belong to worker threads, never to a UI callback.
//!
//! The words a person reads (sentences of the account dialog, the views) belong to the UI crate;
//! this crate returns typed errors ([`error::ForgeError`]) with stable codes. No global state:
//! every piece of state is owned by a struct the caller holds.

#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod accounts;
pub mod algs;
pub mod caps;
pub mod cli;
pub mod connect;
pub mod credential;
pub mod diff;
pub mod drain;
pub mod error;
pub mod extras;
pub mod filelinks;
pub mod files;
pub mod fold;
pub mod forgejo;
pub mod forgejo_extras;
pub mod forgejo_write;
pub mod gitconfig;
pub mod github;
pub mod github_extras;
pub mod github_write;
pub mod gitlab;
pub mod gitlab_extras;
pub mod gitlab_write;
pub mod gitrepo;
pub mod hasher;
pub mod http;
pub mod identities;
pub mod limits;
pub mod local;
pub mod local_history;
pub mod link;
pub mod mapping;
pub mod migrate;
pub mod migrate_run;
pub mod model;
pub mod numbers;
pub mod oauth;
pub mod offline;
pub mod origin;
pub mod ops;
pub mod proof;
pub mod provider;
pub mod ratelimit;
pub mod records;
pub mod redirect;
pub mod remap;
pub mod remote_url;
pub mod sealed;
pub mod secret;
pub mod signin;
pub mod signing;
pub mod sources;
pub mod ssh_keys;
#[cfg(any(test, feature = "testing"))]
pub mod standin;
#[cfg(any(test, feature = "testing"))]
pub mod standin_forgejo;
pub mod store;
#[cfg(any(test, feature = "testing"))]
pub mod testkit;
pub mod time;
pub mod transport;
pub mod urlenc;
pub mod write;

#[cfg(test)]
#[path = "live_test.rs"]
mod live_test;

#[cfg(test)]
#[path = "forgejo_live_test.rs"]
mod forgejo_live_test;
