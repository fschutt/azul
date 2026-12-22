//! GitHub's REST API for the release work on the owner's machine: the commit a release tag names
//! (the check that CI built what the tag says) and the artifact a CI run made (`image import-ci
//! --run`), downloaded and unpacked into the staging folder. No `gh` and no git: AzCtl does it
//! alone.
//!
//! The repository is the configuration's `ci.repo` (`owner/name`), else the GitHub remote of the
//! source checkout azctl runs in. The token is `ci/github-token` in this computer's key store,
//! the one the Setup page keeps for starting the build in CI (`AZLIN_SECRET_CI_GITHUB_TOKEN`
//! stands in for it): it needs read access to the repository's contents and Actions.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use super::config::CtlConfig;
use super::keychain;
use super::out;

/// GitHub's API.
pub const API: &str = "https://api.github.com";

/// The key store's name of the GitHub token.
pub const TOKEN_SECRET: &str = "ci/github-token";

/// The version of the REST API the requests are written for.
const API_VERSION: &str = "2022-11-28";

/// How long an artifact's download may take: a disk image is hundreds of megabytes.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(60 * 60);

/// The most bytes an artifact's download may be, when GitHub does not say how long it is (it
/// holds a kernel, an ISO and a disk image: some hundred megabytes). REVIEW28 C2-15.
pub const DOWNLOAD_MAX: u64 = 4 * 1024 * 1024 * 1024;

/// What a download may exceed the size GitHub lists for the artifact by.
const DOWNLOAD_SLACK: u64 = 1024 * 1024;

/// The most bytes the members of an artifact's ZIP may add up to.
pub const UNZIP_MAX: u64 = 8 * 1024 * 1024 * 1024;

/// How many times its own size a ZIP may unpack to: its members are compressed images and short
/// texts, a ratio past this is a bomb. A member stored whole is 1.
pub const UNZIP_RATIO: u64 = 20;

/// What an unpacking may exceed the ratio by (a ZIP of small texts).
const UNZIP_SLACK: u64 = 1024 * 1024;

/// One repository on GitHub, with the token that reads it.
pub struct GitHub {
    /// The API's address ([`API`]; a stand-in server in the tests).
    base: String,
    /// `owner/name`.
    repo: String,
    token: azlin_proto::Secret<String>,
    http: reqwest::Client,
}

/// An artifact of a CI run, as GitHub lists it.
#[derive(Debug, Clone, Deserialize)]
pub struct Artifact {
    pub id: u64,
    pub name: String,
    /// GitHub deleted its files (they are kept for a limited time).
    #[serde(default)]
    pub expired: bool,
    /// The size of its ZIP as GitHub lists it (`size_in_bytes`): what a download is held to.
    #[serde(default, rename = "size_in_bytes")]
    pub size: Option<azlin_proto::units::ByteSize>,
}

impl Artifact {
    /// The most bytes a download of this artifact may be: the size GitHub lists and a little more,
    /// else [`DOWNLOAD_MAX`], and never more than that.
    pub fn download_cap(&self) -> u64 {
        self.size
            .map_or(DOWNLOAD_MAX, |l| l.get().saturating_add(DOWNLOAD_SLACK))
            .min(DOWNLOAD_MAX)
    }
}

#[derive(Deserialize)]
struct ArtifactList {
    #[serde(default)]
    artifacts: Vec<Artifact>,
}

/// Whether `repo` names a GitHub repository: `owner/name`, each of letters, digits, `.`, `-`, `_`.
pub fn repo_name_ok(repo: &str) -> bool {
    let word = |w: &str| {
        !w.is_empty()
            && w.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    };
    repo.split_once('/')
        .is_some_and(|(o, n)| word(o) && word(n))
}

/// The GitHub repository a git remote's address names (`git@github.com:o/n.git`,
/// `https://github.com/o/n`, `ssh://git@github.com/o/n.git`, with or without a user and
/// password); none for another host.
pub fn repo_of_remote(remote: &str) -> Option<String> {
    let r = remote.trim().trim_end_matches('/');
    let path = match r.strip_prefix("git@github.com:") {
        Some(path) => path,
        None => {
            let (_, rest) = r.split_once("://")?;
            let (authority, path) = rest.split_once('/')?;
            let host = authority.rsplit('@').next()?;
            let host = host.split(':').next()?;
            if !host.eq_ignore_ascii_case("github.com") {
                return None;
            }
            path
        }
    };
    let path = path.trim_end_matches(".git");
    repo_name_ok(path).then(|| path.to_string())
}

/// The repository the release images are built in: `ci.repo`, else the GitHub remote `origin`
/// of the checkout whose `iso` folder is `source`.
///
/// # Errors
/// A `ci.repo` that names no GitHub repository.
pub fn repository(cfg: &CtlConfig, source: Option<&Path>) -> anyhow::Result<Option<String>> {
    if let Some(r) = cfg
        .ci
        .repo
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
    {
        if !repo_name_ok(r) {
            return Err(out::err(
                out::USAGE,
                format!("ci.repo {r:?} is no GitHub repository (owner/name)"),
            ));
        }
        return Ok(Some(r.to_string()));
    }
    Ok(source
        .and_then(|s| super::git::remote_url(s, "origin").ok().flatten())
        .and_then(|url| repo_of_remote(&url)))
}

/// Why a request did not reach GitHub.
fn no_answer(e: reqwest::Error) -> anyhow::Error {
    out::err(out::UNREACHABLE, format!("GitHub did not answer: {e}"))
}

/// GitHub's own explanation of a failed answer (its `message`), else the status.
async fn message(r: reqwest::Response) -> String {
    let status = r.status();
    let body = azinit::util::http::bytes_capped(r, azinit::util::http::ANSWER_MAX)
        .await
        .unwrap_or_default();
    serde_json::from_slice::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| {
            v.get("message")
                .and_then(|m| m.as_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| status.to_string())
}

impl GitHub {
    /// The API at `base` for `repo` (`owner/name`) with `token`.
    pub fn new(base: &str, repo: &str, token: &str, http: reqwest::Client) -> GitHub {
        GitHub {
            base: base.trim_end_matches('/').to_string(),
            repo: repo.to_string(),
            token: token.into(),
            http,
        }
    }

    /// The repository of `cfg` (or of the checkout at `source`) with this computer's token.
    ///
    /// # Errors
    /// No repository, or no token (`not_configured`, naming what to set).
    pub fn from_config(cfg: &CtlConfig, source: Option<&Path>) -> anyhow::Result<GitHub> {
        let repo = repository(cfg, source)?.ok_or_else(|| {
            out::err(
                out::NOT_CONFIGURED,
                "no GitHub repository for the release images: `azctl config set ci.repo <owner/name>` \
                 (a checkout of the source whose origin is on GitHub names it too)",
            )
        })?;
        // gate:keychain::get_lenient( allow: read to use: none, or a key store that cannot be read (said), is the not_configured error that names where to put the token, and nothing is made or written from it [X-DELTA-STRUCT-KIT-9]
        let token = keychain::get_lenient(TOKEN_SECRET)
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .ok_or_else(|| {
                out::err(
                    out::NOT_CONFIGURED,
                    format!(
                        "no GitHub token on this computer: keep one that may read {repo}'s contents and Actions as \
                         `{TOKEN_SECRET}` in its key store (the Setup page does), or set {}",
                        keychain::env_name(TOKEN_SECRET)
                    ),
                )
            })?;
        Ok(GitHub::new(API, &repo, &token, super::http::shared()))
    }

    /// [`GitHub::from_config`] with the configuration on disk and the checkout azctl runs in,
    /// if it runs in one.
    pub fn configured() -> anyhow::Result<GitHub> {
        let cfg = CtlConfig::load()?;
        let source = super::build::iso_dir().ok();
        GitHub::from_config(&cfg, source.as_deref())
    }

    fn get(&self, path: &str, accept: &str) -> reqwest::RequestBuilder {
        self.http
            .get(format!("{}{path}", self.base))
            .bearer_auth(self.token.expose())
            .header("accept", accept)
            .header("x-github-api-version", API_VERSION)
    }

    /// The error of an answer that is neither the one asked for nor a "not there".
    async fn refused(&self, what: &str, r: reqwest::Response) -> anyhow::Error {
        let status = r.status().as_u16();
        let why = message(r).await;
        if matches!(status, 401 | 403) {
            out::err(
                out::DENIED,
                format!(
                    "GitHub refused the token for {what} of {}: {why}",
                    self.repo
                ),
            )
        } else {
            anyhow::anyhow!(
                "GitHub answered {status} for {what} of {}: {why}",
                self.repo
            )
        }
    }

    /// Fine when GitHub shows the repository to the token; for a private one it may not read,
    /// GitHub answers 404 to everything, which says nothing about a tag or a run.
    async fn shows_repository(&self) -> anyhow::Result<()> {
        let r = self
            .get(
                &format!("/repos/{}", self.repo),
                "application/vnd.github+json",
            )
            .send()
            .await
            .map_err(no_answer)?;
        match r.status().as_u16() {
            200 => Ok(()),
            404 => Err(out::err(
                out::NOT_FOUND,
                format!(
                    "GitHub does not show the repository {} to this token: it does not exist, or the token may not read it",
                    self.repo
                ),
            )),
            _ => Err(self.refused("the repository", r).await),
        }
    }

    /// The commit the tag `tag` names; none when the repository has no such tag.
    ///
    /// # Errors
    /// GitHub out of reach, refusing the token, not showing the repository.
    pub async fn tag_commit(&self, tag: &str) -> anyhow::Result<Option<String>> {
        let plain = !tag.is_empty()
            && tag
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
        if !plain {
            return Err(out::err(out::USAGE, format!("{tag:?} is no release tag")));
        }
        let r = self
            .get(
                &format!("/repos/{}/commits/tags/{tag}", self.repo),
                "application/vnd.github.sha",
            )
            .send()
            .await
            .map_err(no_answer)?;
        match r.status().as_u16() {
            200 => {
                let sha = azinit::util::http::text_capped(r, azinit::util::http::ANSWER_MAX)
                    .await
                    .map_err(|e| out::err(out::UNREACHABLE, format!("GitHub did not answer: {e}")))?
                    .trim()
                    .to_string();
                anyhow::ensure!(
                    sha.len() >= 40 && sha.chars().all(|c| c.is_ascii_hexdigit()),
                    "GitHub answered {sha:?} for the commit of the tag {tag}"
                );
                Ok(Some(sha))
            }
            // "No commit found for SHA: tags/<tag>" is a 422; a 404 may also mean "not yours"
            404 | 422 => {
                self.shows_repository().await?;
                Ok(None)
            }
            _ => Err(self.refused(&format!("the tag {tag}"), r).await),
        }
    }

    /// Starts the workflow `workflow` (a file of `.github/workflows`) on the repository's default
    /// branch with `tag` and `profile` as its inputs: the release images' build in CI.
    ///
    /// # Errors
    /// A workflow that is no file name, GitHub out of reach, not showing the repository, refusing
    /// the token or the start (its own words).
    pub async fn start_build(
        &self,
        workflow: &str,
        tag: &str,
        profile: &str,
    ) -> anyhow::Result<()> {
        let file = !workflow.is_empty()
            && workflow
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
        if !file {
            return Err(out::err(
                out::USAGE,
                format!("{workflow:?} is no workflow file"),
            ));
        }
        let r = self
            .get(
                &format!("/repos/{}", self.repo),
                "application/vnd.github+json",
            )
            .send()
            .await
            .map_err(no_answer)?;
        if r.status().as_u16() != 200 {
            self.shows_repository().await?;
            return Err(self.refused("the repository", r).await);
        }
        let info: serde_json::Value =
            azinit::util::http::json_capped(r, azinit::util::http::ANSWER_MAX)
                .await
                .map_err(|e| out::err(out::UNREACHABLE, format!("GitHub did not answer: {e}")))?;
        let branch = info["default_branch"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("GitHub named no default branch of {}", self.repo))?
            .to_string();
        let r = self
            .http
            .post(format!(
                "{}/repos/{}/actions/workflows/{workflow}/dispatches",
                self.base, self.repo
            ))
            .bearer_auth(self.token.expose())
            .header("accept", "application/vnd.github+json")
            .header("x-github-api-version", API_VERSION)
            .json(
                &serde_json::json!({ "ref": branch, "inputs": { "tag": tag, "profile": profile } }),
            )
            .send()
            .await
            .map_err(no_answer)?;
        if r.status().is_success() {
            return Ok(());
        }
        let status = r.status().as_u16();
        let why = message(r).await;
        Err(out::err(
            if matches!(status, 401 | 403) {
                out::DENIED
            } else {
                out::REFUSED
            },
            format!(
                "GitHub did not start the build of {tag} in {}: {why}",
                self.repo
            ),
        ))
    }

    /// The artifact `name` of the CI run `run`.
    ///
    /// # Errors
    /// No such run or artifact (`not_found`), an expired one (`refused`), GitHub refusing.
    pub async fn run_artifact(&self, run: &str, name: &str) -> anyhow::Result<Artifact> {
        if run.is_empty() || !run.chars().all(|c| c.is_ascii_digit()) {
            return Err(out::err(
                out::USAGE,
                format!("{run:?} is no CI run (its number)"),
            ));
        }
        let r = self
            .get(
                &format!("/repos/{}/actions/runs/{run}/artifacts", self.repo),
                "application/vnd.github+json",
            )
            .query(&[("name", name)])
            .send()
            .await
            .map_err(no_answer)?;
        match r.status().as_u16() {
            200 => {}
            404 => {
                self.shows_repository().await?;
                return Err(out::err(
                    out::NOT_FOUND,
                    format!("GitHub knows no CI run {run} in {}", self.repo),
                ));
            }
            _ => {
                return Err(self
                    .refused(&format!("the artifacts of run {run}"), r)
                    .await)
            }
        }
        let list: ArtifactList = azinit::util::http::json_capped(r, azinit::util::http::ANSWER_MAX)
            .await
            .map_err(|e| anyhow::anyhow!("GitHub's list of the artifacts of run {run}: {e}"))?;
        let found = list.artifacts.into_iter().find(|a| a.name == name).ok_or_else(|| {
            out::err(
                out::NOT_FOUND,
                format!("CI run {run} has no artifact {name}: has it finished, and are the image line and version right?"),
            )
        })?;
        if found.expired {
            return Err(out::err(
                out::REFUSED,
                format!("the artifact {name} of CI run {run} has expired (GitHub keeps them for a limited time): run the build again"),
            ));
        }
        Ok(found)
    }

    /// Downloads `artifact` and unpacks it into the folder `to`: its files, nothing else.
    ///
    /// # Errors
    /// GitHub refusing, the download breaking off, a ZIP that does not read or holds a file
    /// that would land outside `to`.
    pub async fn download_artifact(
        &self,
        artifact: &Artifact,
        to: &Path,
    ) -> anyhow::Result<Vec<PathBuf>> {
        let what = format!("the artifact {}", artifact.name);
        let mut r = self
            .get(
                &format!("/repos/{}/actions/artifacts/{}/zip", self.repo, artifact.id),
                "application/vnd.github+json",
            )
            .timeout(DOWNLOAD_TIMEOUT)
            .send()
            .await
            .map_err(no_answer)?;
        if !r.status().is_success() {
            return Err(self.refused(&what, r).await);
        }
        std::fs::create_dir_all(to)?;
        let zip_path = to.join(format!(".artifact-{}.zip", artifact.id));
        let fetched = save_body(
            &mut r,
            &zip_path,
            &what,
            azlin_proto::units::ByteSize::new(artifact.download_cap()),
        )
        .await
        .and_then(|()| unzip(&zip_path, to));
        let _ = std::fs::remove_file(&zip_path);
        fetched
    }
}

/// Writes the body of `r` (`what`, for an error) to the file `path` as it arrives, at most `cap`
/// bytes of it: an answer that is longer (or says it is) is refused, and the file is the caller's
/// to remove (REVIEW28 C2-15: a hostile run's artifact filled the disk before any check ran).
async fn save_body(
    r: &mut reqwest::Response,
    path: &Path,
    what: &str,
    cap: azlin_proto::units::ByteSize,
) -> anyhow::Result<()> {
    let cap = cap.get();
    let too_long = || {
        out::err(
            out::REFUSED,
            format!(
                "{what} is longer than the {cap} bytes it may be: refused, nothing was unpacked"
            ),
        )
    };
    if r.content_length().is_some_and(|n| n > cap) {
        return Err(too_long());
    }
    let mut file = std::fs::File::create(path)?;
    let mut got: u64 = 0;
    while let Some(chunk) = r
        .chunk()
        .await
        .map_err(|e| anyhow::anyhow!("the download of {what} broke off: {e}"))?
    {
        got = got.saturating_add(chunk.len() as u64);
        if got > cap {
            return Err(too_long());
        }
        file.write_all(&chunk)?;
    }
    file.flush()?;
    Ok(())
}

/// Unpacks the ZIP at `zip_path` into the folder `to`. Every member's name is checked before a
/// byte is written: one that would land outside `to` (`../x`, an absolute path) or a link is
/// refused, and then nothing is unpacked. So is a ZIP whose members add up to more than
/// [`UNZIP_MAX`] or to more than [`UNZIP_RATIO`] times its own size (a bomb), by the sizes it
/// declares before and by the bytes that arrive as each member is written.
pub fn unzip(zip_path: &Path, to: &Path) -> anyhow::Result<Vec<PathBuf>> {
    unzip_capped(zip_path, to, UNZIP_MAX, UNZIP_RATIO)
}

/// [`unzip`] with the caps given.
pub fn unzip_capped(
    zip_path: &Path,
    to: &Path,
    max_total: u64,
    max_ratio: u64,
) -> anyhow::Result<Vec<PathBuf>> {
    let file = std::fs::File::open(zip_path)?;
    let zip_len = file.metadata()?.len();
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| anyhow::anyhow!("{} is no ZIP file that reads: {e}", zip_path.display()))?;
    // what the members may add up to: the absolute cap, or the ratio over the ZIP's own size
    let budget = max_total.min(
        zip_len
            .saturating_mul(max_ratio)
            .saturating_add(UNZIP_SLACK),
    );
    let mut members = Vec::new();
    let mut declared: u64 = 0;
    for i in 0..archive.len() {
        let m = archive.by_index(i)?;
        let name = m.name()?.into_owned();
        if m.is_symlink() {
            anyhow::bail!("the artifact holds a link, {name}: refused");
        }
        let rel = m.enclosed_name().ok_or_else(|| {
            anyhow::anyhow!(
                "the artifact holds {name}, which would land outside {}: refused",
                to.display()
            )
        })?;
        declared = declared.saturating_add(m.size());
        if declared > budget {
            anyhow::bail!(
                "the artifact unpacks to more than {budget} bytes ({max_ratio} times its own {zip_len}, at most {max_total}): refused, nothing was unpacked"
            );
        }
        if !m.is_dir() {
            members.push((i, rel));
        }
    }
    let mut written: Vec<PathBuf> = Vec::new();
    let mut total: u64 = 0;
    let unpacked = (|| -> anyhow::Result<()> {
        for (i, rel) in members {
            let mut m = archive.by_index(i)?;
            let dest = to.join(rel);
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut out = std::fs::File::create(&dest)?;
            written.push(dest);
            // what the member really holds, whatever its header said: one byte past the budget
            // is the end of it
            let room = budget.saturating_sub(total);
            let copied = std::io::copy(
                &mut std::io::Read::take(&mut m, room.saturating_add(1)),
                &mut out,
            )?;
            total = total.saturating_add(copied);
            if copied > room {
                anyhow::bail!(
                    "a member of the artifact unpacks to more than the {budget} bytes it may add up to: refused"
                );
            }
        }
        Ok(())
    })();
    if let Err(e) = unpacked {
        // nothing of a refused ZIP stays
        for f in &written {
            let _ = std::fs::remove_file(f);
        }
        return Err(e);
    }
    Ok(written)
}

#[cfg(test)]
#[path = "github_tests.rs"]
mod tests;
