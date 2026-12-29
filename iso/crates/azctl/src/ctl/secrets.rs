//! The secrets repo (D26, D60): a private git repository (any remote, a local path or a USB stick) of
//! encrypted YAML files, one per concern and environment (`trial/cloudflare.yaml.age`,
//! `live/provider-dc1.yaml.age`, ...). Your identity lives in the OS keychain, its backup with you;
//! `ctl` keeps a local clone and works from it when the remote is unreachable. Its commits and
//! history are worked on in-process (ctl/git.rs); only the exchange with a remote (clone,
//! pull, push) runs the git program, which a store without a remote never needs.
//!
//! Files are sealed files ([`azlin_proto::sealed_file`]: P-384 with ML-KEM-1024). A repo from before
//! 2026-12-22 holds age files, which are read and written as such until every computer of the repo
//! has changed its identity ([`rotate_identity`]); the names keep their `.age`.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use age::secrecy::ExposeSecret;
use azlin_proto::keys::BoxKey;
use azlin_proto::master::{GenerationRow, MasterKey};
use azlin_proto::sealed_file::Recipients;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::command_spec;
use super::config::{self, config_dir, CtlConfig};
use super::git;
use super::keychain;
use super::look;
use super::operation::{require, Operation};
use super::out::{self, Action};
use super::target::{Target, TargetKind, Targets};

pub const IDENTITY_SECRET: &str = "secrets/age-identity";

/// The keychain entry that says the recovery key of the identity there was not handed over yet
/// (X-DELTA-OPS-CMD-3). `secrets init` writes it BEFORE the identity and clears it
/// ([`recovery_handed_over`]) only once the key reached the person (the CLI printed it, the window
/// showed it). A run that stops after the identity was stored (no repo configured, a clone that
/// fails, a recipients file that does not read) finds both on its next run and hands the key out
/// then: the key never exists only in an `Ok` value that a refusal threw away.
pub const RECOVERY_PENDING: &str = "secrets/age-identity-recovery-pending";

pub fn clone_dir(cfg: &CtlConfig) -> PathBuf {
    cfg.secrets
        .clone_dir
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| config_dir().join("secrets"))
}

/// The identity's text in the keychain: none when the keychain holds none.
///
/// # Errors
/// A keychain that could not be read (locked, a cancelled prompt): it is no keychain without an
/// identity, and a caller that makes one when there is none must not make it then (N-1).
fn read_identity() -> anyhow::Result<Option<String>> {
    match keychain::read(IDENTITY_SECRET) {
        keychain::Read::Found(s) => Ok(Some(s)),
        keychain::Read::Absent => Ok(None),
        keychain::Read::Failed(why) => Err(keychain::not_read("the age identity", &why)),
    }
}

/// What opens the store's files on this computer: a strong key, the age identity from before it, or
/// both. The keychain holds them in one entry, separated by a space.
#[derive(Clone)]
pub struct Identity {
    strong: Option<BoxKey>,
    older: Option<age::x25519::Identity>,
}

impl Identity {
    /// A new strong one.
    pub fn generate() -> Identity {
        Identity {
            strong: Some(BoxKey::generate()),
            older: None,
        }
    }

    /// The identity a keychain entry holds.
    ///
    /// # Errors
    /// The entry holds no key, or a part of it does not read as one.
    pub fn parse(s: &str) -> anyhow::Result<Identity> {
        let mut id = Identity {
            strong: None,
            older: None,
        };
        for part in s.split_whitespace() {
            if part.starts_with(azlin_proto::keys::STRONG) {
                id.strong = Some(
                    BoxKey::from_b64(part)
                        .map_err(|e| anyhow::anyhow!("the identity in the keychain: {e}"))?,
                );
            } else {
                id.older = Some(
                    part.parse::<age::x25519::Identity>()
                        .map_err(|e| anyhow::anyhow!("the age identity in the keychain: {e}"))?,
                );
            }
        }
        anyhow::ensure!(
            id.strong.is_some() || id.older.is_some(),
            "the identity in the keychain is empty"
        );
        Ok(id)
    }

    /// The keychain's entry, and what a person keeps on paper.
    pub(crate) fn text(&self) -> zeroize::Zeroizing<String> {
        let mut t = zeroize::Zeroizing::new(String::new());
        if let Some(k) = &self.strong {
            t.push_str(&k.to_b64());
        }
        if let Some(k) = &self.older {
            if !t.is_empty() {
                t.push(' ');
            }
            t.push_str(k.to_string().expose_secret());
        }
        t
    }

    /// The public key others add: the strong one where there is one.
    pub fn public(&self) -> String {
        match (&self.strong, &self.older) {
            (Some(k), _) => k.public_b64(),
            (None, Some(k)) => k.to_public().to_string(),
            (None, None) => String::new(),
        }
    }

    /// Whether `key` is one of its public keys.
    fn has_public(&self, key: &str) -> bool {
        self.strong.as_ref().is_some_and(|k| k.public_b64() == key)
            || self
                .older
                .as_ref()
                .is_some_and(|k| k.to_public().to_string() == key)
    }
}

/// What opens a file of the store.
pub trait Opens {
    fn strong(&self) -> Option<&BoxKey>;
    fn older(&self) -> Option<&age::x25519::Identity>;
}

impl Opens for Identity {
    fn strong(&self) -> Option<&BoxKey> {
        self.strong.as_ref()
    }
    fn older(&self) -> Option<&age::x25519::Identity> {
        self.older.as_ref()
    }
}

impl Opens for age::x25519::Identity {
    fn strong(&self) -> Option<&BoxKey> {
        None
    }
    fn older(&self) -> Option<&age::x25519::Identity> {
        Some(self)
    }
}

pub(crate) fn identity() -> anyhow::Result<Identity> {
    let s = read_identity()?.ok_or_else(|| {
        out::err(
            out::NOT_CONFIGURED,
            "no identity in the keychain: run `azctl secrets init`",
        )
    })?;
    Identity::parse(&s)
}

/// The lines of `.age-recipients`, one person each.
fn recipient_text(repo: &Path) -> anyhow::Result<String> {
    std::fs::read_to_string(repo.join(".age-recipients"))
        .map_err(|_| anyhow::anyhow!("no .age-recipients in {}", repo.display()))
}

/// The repo's `.age-recipients` before a recipient is added: empty when the file is not there (a
/// new repo). Any other failure (EACCES, EIO, bad UTF-8) is an error and nothing is written
/// (K5-7: read as empty, the file was overwritten with the one new key, every secret was
/// re-encrypted to it, committed and pushed, and every other recipient was locked out).
fn existing_recipients(rec: &Path) -> anyhow::Result<String> {
    match std::fs::read_to_string(rec) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(anyhow::anyhow!(
            "{}: {e}; nothing was changed",
            rec.display()
        )),
    }
}

/// The repo's recipients as written, each line checked: what a server seals its daily export of the
/// control database to (node.toml's `[offsite] recipients`).
pub fn recipient_lines(repo: &Path) -> anyhow::Result<Vec<String>> {
    let text = recipient_text(repo)?;
    Recipients::parse(text.lines())?;
    Ok(text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect())
}

/// `plain` for the repo's recipients: a sealed file, or an armored age file while one of them has
/// only an age key.
pub fn encrypt(repo: &Path, plain: &[u8]) -> anyhow::Result<Vec<u8>> {
    let to = Recipients::parse(recipient_text(repo)?.lines())?;
    anyhow::ensure!(!to.is_empty(), "no recipients");
    let sealed = to.seal(plain)?;
    if matches!(to, Recipients::Strong(_)) {
        return Ok(sealed);
    }
    let mut out = Vec::new();
    let mut armored =
        age::armor::ArmoredWriter::wrap_output(&mut out, age::armor::Format::AsciiArmor)?;
    armored.write_all(&sealed)?;
    armored.finish()?;
    Ok(out)
}

pub fn decrypt(data: &[u8]) -> anyhow::Result<Vec<u8>> {
    decrypt_with(&identity()?, data)
}

/// [`decrypt`] with the identity `id` instead of the keychain's.
pub fn decrypt_with(id: &impl Opens, data: &[u8]) -> anyhow::Result<Vec<u8>> {
    if azlin_proto::sealed_file::is_sealed_file(data) {
        let key = id.strong().ok_or_else(|| {
            anyhow::anyhow!(
                "this file is sealed to strong keys and this computer has only an age identity: `azctl secrets rotate identity`"
            )
        })?;
        return Ok(azlin_proto::sealed_file::open(key, data)?);
    }
    let older = id.older().ok_or_else(|| {
        anyhow::anyhow!(
            "an age file from before this identity: only the age key it was made for opens it"
        )
    })?;
    let armored = age::armor::ArmoredReader::new(data);
    let dec = age::Decryptor::new(armored).map_err(|e| anyhow::anyhow!("age: {e}"))?;
    let mut r = dec
        .decrypt(std::iter::once(older as &dyn age::Identity))
        .map_err(|e| anyhow::anyhow!("age: {e} (is this file encrypted to your identity?)"))?;
    let mut out = Vec::new();
    r.read_to_end(&mut out)?;
    Ok(out)
}

/// Names a secrets repo (a local path) that takes the place of the configured one: the local
/// environment points it at its own throwaway repo, so nothing it does reaches the operator's.
pub const REPO_ENV: &str = "AZLIN_SECRETS_REPO";

/// How a call of [`repo_with`] treats the store's remote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pull {
    /// The local copy as it is.
    Never,
    /// Brought up to date when it can be; a pull that fails is said and the local copy is used
    /// (D60: the store works offline).
    IfPossible,
    /// Brought up to date, or the call refuses: what makes a secret only when none is stored
    /// ([`set_if_absent`], [`update_required`]) is not told "none" by a copy that may be behind
    /// (X-DELTA-OPS-CMD-4, -5: a stale clone made a second set of issuer keys and a second
    /// off-site key over the first computer's).
    Required,
}

/// The local clone, cloning first when a remote is configured and, with `sync`, brought up to
/// date with it. A pull that fails is said and the local copy is used (D60: the store works
/// offline); a clone that fails is the error, since there is no local copy yet.
pub fn repo(cfg: &CtlConfig, sync: bool) -> anyhow::Result<PathBuf> {
    repo_with(cfg, if sync { Pull::IfPossible } else { Pull::Never })
}

/// [`repo`] with the pull said as a [`Pull`].
///
/// # Errors
/// No repo configured; a clone that fails; with [`Pull::Required`] a pull that fails.
pub fn repo_with(cfg: &CtlConfig, pull: Pull) -> anyhow::Result<PathBuf> {
    if let Some(dir) = crate::ctx::var_os(REPO_ENV) {
        let dir = PathBuf::from(dir);
        anyhow::ensure!(
            look::dir(&dir)?,
            "{REPO_ENV}: {} is no directory",
            dir.display()
        );
        return Ok(dir);
    }
    let dir = clone_dir(cfg);
    // a clone that cannot be looked at is neither made nor used in place: a store is cloned over
    // none, and a configured path is used in place only when the clone is not there
    if !look::present(&dir.join(".git"))? {
        match cfg.secrets.repo.as_deref() {
            Some(remote) if !remote_is_a_folder(remote) || look::present(&Path::new(remote).join("HEAD"))? => {
                std::fs::create_dir_all(dir.parent().unwrap_or(&dir))?;
                git::clone(remote, &dir).map_err(|e| {
                    anyhow::anyhow!("{e:#} (offline? `azctl secrets init --local` creates a repo without a remote)")
                })?;
            }
            Some(local) => {
                // a local path or a USB stick: use it in place
                return Ok(PathBuf::from(local));
            }
            None => return Err(out::err(out::NOT_CONFIGURED, "no secrets repo: `azctl config set secrets.repo <git-url|path>` or `azctl secrets init --local`")),
        }
    } else if pull != Pull::Never && cfg.secrets.repo.is_some() {
        if let Err(e) = git::pull(&dir) {
            if pull == Pull::Required {
                return Err(out::err(
                    out::FAILED,
                    format!(
                        "the secrets store could not be brought up to date with its remote ({e:#}): a secret is made only on an up to date copy, so nothing was made or changed"
                    ),
                ));
            }
            errln!(
                "warning: the secrets store was not brought up to date with its remote, so this works from the local copy in {}, which may be behind: {e:#}",
                dir.display()
            );
        }
    }
    Ok(dir)
}

/// Whether the configured remote names a folder of this machine (a work tree, a bare repository, a
/// USB stick) and not a URL. A remote is a URL or a path, and a URL is no path: a stat that fails
/// (a name too long for the file system, a NUL) is "not a folder", and the remote is then cloned,
/// which fails loudly when it was a folder. What a folder holds is asked three-way where it decides.
fn remote_is_a_folder(remote: &str) -> bool {
    azinit::util::present::dir(Path::new(remote)).unwrap_or(false)
}

/// Whether `path` (relative to the store, `/`-separated) is one of the files the store keeps:
/// its recipients, its README and the encrypted files. A commit adds these; any other file
/// beside them stays out unless the history holds it already (ctl/git.rs).
pub fn is_store_file(path: &str) -> bool {
    path == ".age-recipients" || path == "README.md" || path.ends_with(".age")
}

/// Makes `dir` a secrets repo's git repository (one already there stays), without a git program.
pub fn init_repo(dir: &Path) -> anyhow::Result<()> {
    git::init(dir)
}

/// Commits every change of the store's files in the repo, if there is any, without a git
/// program; true when it made a commit.
pub fn commit(repo: &Path, msg: &str) -> anyhow::Result<bool> {
    git::commit(repo, msg, &is_store_file)
}

fn commit_and_push(cfg: &CtlConfig, repo: &Path, msg: &str) -> anyhow::Result<()> {
    if !commit(repo, msg)? {
        return Ok(());
    }
    if cfg.secrets.repo.is_some() && git::has_remote(repo)? {
        if let Err(e) = git::push(repo) {
            errln!(
                "warning: the change is committed in the local copy {}, but did not reach the remote: {e:#}. It goes with the next change, or `git push` there sends it now",
                repo.display()
            );
        }
    }
    Ok(())
}

/// A private key a person keeps outside this computer: the backup of the secrets' age identity.
/// It comes back only in [`SecretsInit`], never as a line of a run's output; its Debug shows no
/// key, and its memory is wiped when it is dropped.
#[derive(Clone, PartialEq, Eq)]
pub struct RecoveryKey(zeroize::Zeroizing<String>);

impl RecoveryKey {
    /// A key read back from where it was handed over (`secrets init`'s `--json` document).
    pub fn new(text: impl Into<String>) -> RecoveryKey {
        RecoveryKey(zeroize::Zeroizing::new(text.into()))
    }

    /// The key's text ([`Identity`]), for the one place that shows or saves it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for RecoveryKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RecoveryKey(hidden)")
    }
}

/// What `secrets init` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretsInit {
    /// The identity's public key: the repo's recipient.
    pub public_key: String,
    /// The secrets repo's local folder.
    pub repo: String,
    /// A new identity's private key, which only this answer carries: the person keeps it on
    /// paper or a USB stick. None when the keychain held the identity already and its key was
    /// handed over; a key not handed over yet ([`RECOVERY_PENDING`]: an earlier run stopped
    /// after it stored the identity) comes back here again until [`recovery_handed_over`].
    pub recovery: Option<RecoveryKey>,
}

/// The identity in the keychain: none when the keychain holds none (and only then is a new one
/// made).
///
/// # Errors
/// A keychain that could not be read; one that does not read as an identity.
fn stored_identity() -> anyhow::Result<Option<Identity>> {
    read_identity()?.map(|s| Identity::parse(&s)).transpose()
}

/// `azctl secrets init [--local] --dry-run`: which identity and which repo, nothing made.
///
/// # Errors
/// No repo configured and not `--local` (`not_configured`); an identity in the keychain that
/// does not read.
pub fn init_plan(cfg: &CtlConfig, local: bool) -> anyhow::Result<Action> {
    let mut a = Action::new("secrets init", true, "a secrets store for this computer");
    let stored = stored_identity()?;
    a.steps.push(match &stored {
        Some(id) => format!(
            "use the identity in the keychain (public key {})",
            id.public()
        ),
        None => "make a new identity and keep it in the keychain; its private key is shown once, to keep outside this computer".to_string(),
    });
    if stored.is_some() && recovery_pending()? {
        a.steps.push(
            "show the private key of that identity: an earlier run made it and stopped before it was handed over (keep it outside this computer)"
                .to_string(),
        );
    }
    let dir = clone_dir(cfg);
    a.steps.push(match (cfg.secrets.repo.as_deref(), local) {
        (Some(remote), _) => format!(
            "lay out the secrets repo {remote} (its local copy in {})",
            dir.display()
        ),
        (None, true) => format!("make a secrets repo without a remote in {}", dir.display()),
        (None, false) => {
            return Err(out::err(
                out::NOT_CONFIGURED,
                "no secrets repo: `azctl config set secrets.repo <git-url|path>` or `azctl secrets init --local`",
            ))
        }
    });
    a.steps
        .push("an empty file for every secret of the trial and live environments".to_string());
    Ok(a)
}

/// Whether the recovery key of the identity in the keychain was not handed over yet
/// ([`RECOVERY_PENDING`]).
///
/// # Errors
/// A keychain that could not be read: whether the key was handed over is not known, and a run
/// that guesses either way loses it or shows it for nothing.
fn recovery_pending() -> anyhow::Result<bool> {
    keychain::holds_none(
        "the note that the recovery key was not handed over",
        keychain::read(RECOVERY_PENDING),
    )
    .map(|none| !none)
}

/// The recovery key of `id`: its private key, which is the keychain's secret itself.
fn recovery_key(id: &Identity) -> RecoveryKey {
    RecoveryKey(id.text())
}

/// The recovery key reached the person (the CLI printed it, the window showed it and they
/// confirmed): the next `secrets init` does not hand it out again.
///
/// # Errors
/// The keychain could not be read, or did not take the removal: the note stays and the key is
/// handed out once more by the next run.
pub fn recovery_handed_over() -> anyhow::Result<()> {
    // a removal names what it removes: the note is read first
    match keychain::seen(
        RECOVERY_PENDING,
        "the note that the recovery key was not handed over",
    )? {
        keychain::Seen::Found(_, note) => keychain::remove(&note).map_err(|e| {
            anyhow::anyhow!(
                "keychain: the note that the recovery key was not handed over stays ({e}): the next `secrets init` shows the key again"
            )
        }),
        keychain::Seen::Absent(_) => Ok(()),
    }
}

/// `azctl secrets init [--local]`: the age identity (in the keychain; a new one's private key
/// comes back in the answer to keep, never as a line of the run's output), the repo layout.
///
/// A new identity is stored FIRST, with the note that its key was not handed over
/// ([`RECOVERY_PENDING`], written before the identity: a stop between the two leaves a note and
/// no identity, which the next run takes for a keychain without one). Every step that can refuse
/// comes after; a refusal says what was kept, and the next run that gets through hands the key out
/// (X-DELTA-OPS-CMD-3: the key used to exist only in the `Ok` value, which a refusal after the
/// store threw away).
pub fn init(cfg: &mut CtlConfig, local: bool) -> anyhow::Result<SecretsInit> {
    let mut progress = out::Progress::new();
    let id = match keychain::seen(IDENTITY_SECRET, "the age identity")? {
        keychain::Seen::Found(stored, _) => {
            let id = Identity::parse(&stored)?;
            say!(
                "identity already in the keychain (public key {})",
                id.public()
            );
            id
        }
        keychain::Seen::Absent(none) => {
            let id = Identity::generate();
            // the note first (a stop between the two leaves a note and no identity), each of the
            // two written after a strict read of its own entry
            keychain::put(
                RECOVERY_PENDING,
                "the note that the recovery key was not handed over",
                "1",
            )?;
            keychain::create(none, IDENTITY_SECRET, &id.text())
                .map_err(|e| anyhow::anyhow!("keychain: {e}"))?;
            say!("new identity stored in the keychain");
            id
        }
    };
    // true for the identity this run just made (the note was written above) and for one an
    // earlier run left; a keychain that cannot say stops the run
    let pending = recovery_pending()?;
    if pending {
        progress.did(
            "an identity is kept in the keychain; its recovery key has not been handed over, and the next `secrets init` shows it",
        );
        progress.next("azctl secrets init");
    }
    let laid = (|| -> anyhow::Result<(PathBuf, String)> {
        let dir = clone_dir(cfg);
        if local && cfg.secrets.repo.is_none() {
            git::init(&dir)?;
        }
        let repo = repo(cfg, false)?;
        let pubkey = id.public();
        lay_out(&repo, &pubkey)?;
        commit_and_push(cfg, &repo, "secrets: init")?;
        Ok((repo, pubkey))
    })();
    let (repo, pubkey) = progress.check(laid)?;
    say!("secrets repo at {} (recipient {pubkey})", repo.display());
    Ok(SecretsInit {
        public_key: pubkey,
        repo: repo.display().to_string(),
        recovery: pending.then(|| recovery_key(&id)),
    })
}

/// Whether the line `l` of the recipients is the person whose key `pubkey` is.
fn names(l: &str, pubkey: &str) -> bool {
    !l.trim_start().starts_with('#') && l.split_whitespace().any(|k| k == pubkey)
}

/// The layout of a secrets repo: the environments' folders, `pubkey` among the recipients, the
/// README and the empty files of [`TEMPLATES`]. What is there already stays.
pub fn lay_out(repo: &Path, pubkey: &str) -> anyhow::Result<()> {
    for sub in ["trial", "live"] {
        std::fs::create_dir_all(repo.join(sub))?;
    }
    let rec = repo.join(".age-recipients");
    let existing = existing_recipients(&rec)?;
    if !existing.lines().any(|l| names(l, pubkey)) {
        let text = format!("{existing}{pubkey}\n");
        Recipients::parse(text.lines())?;
        replace(&rec, text.as_bytes())?;
    }
    if !look::entry(&repo.join("README.md"))? {
        replace(&repo.join("README.md"), b"# azlin secrets\n\nEncrypted YAML per environment (`trial/`, `live/`), edited with `azctl secrets edit`.\nRecipients: `.age-recipients`. Files: cloudflare.yaml, token-server.yaml, watcher.yaml, discord.yaml, release.yaml, and provider-<name>.yaml per provider (`azctl providers add`).\n")?;
    }
    for (sub, name, template) in TEMPLATES {
        let p = repo.join(sub).join(format!("{name}.age"));
        // a file that cannot be looked at is not "not made yet": the template would replace the
        // secrets it holds (ARCH30-3)
        if !look::entry(&p)? {
            replace(&p, &encrypt(repo, template.as_bytes())?)?;
        }
    }
    Ok(())
}

/// The files `secrets init` makes for an environment, empty: `(environment, file, YAML)`.
pub const TEMPLATES: [(&str, &str, &str); 5] = [
    ("trial", "cloudflare.yaml", "token: \"\"\naccount_id: \"\"\nzone_id: \"\"\n"),
    ("trial", "token-server.yaml", "token_master: \"\"\ncontrol_token: \"\"\nwebhook_secret: \"\"   # the payment provider's endpoint secret (x-provider-signature)\ncash_key: \"\"   # cash by post: the activation codes' MAC key (CONTRACT cash v1)\ncash_mail_to: ''   # cash by post: the operator's postal address, JSON in single quotes: {\"name\": .., \"lines\": [..]}, no hash sign\nturso_api_token: \"\"   # node tokens: a Turso Platform API token (the group, db:mint-token)\nturso_org: \"\"\nturso_database: \"\"\nacme_account_key: \"\"   # the nodes' certificates: the ACME account key (azctl cert setup stores it)\nchallenge_zone_token: \"\"   # Cloudflare token with DNS edit on the challenge zone only\nprovider_stripe_secret_key: \"\"   # Stripe: a restricted key (rk_test_ in trial, rk_live_ in live)\nprovider_stripe_webhook_secret: \"\"   # whsec_ of the endpoint /v1/webhook/stripe\nprovider_gocardless_secret_key: \"\"   # GoCardless: an access token (sandbox_ in trial, live_ in live)\nprovider_gocardless_webhook_secret: \"\"   # the endpoint secret of /v1/webhook/gocardless\nprovider_dlocal_secret_key: \"\"   # dLocal: the secret key (sandbox keys in trial, live keys in live)\nprovider_dlocal_webhook_secret: \"\"   # the same secret key: dLocal signs its notifications with it\nprovider_dlocal_login: \"\"   # dLocal's X-Login\nprovider_dlocal_trans_key: \"\"   # dLocal's X-Trans-Key\nprovider_ebanx_secret_key: \"\"   # EBANX: the integration key (sandbox in trial, live in live)\nprovider_ebanx_webhook_secret: \"\"   # a random token of 16+ characters; EBANX's notification URL is /v1/webhook/ebanx?token=<it>\nprovider_ebanx_jws_key: \"\"   # once EBANX takes signed requests: our 4096-bit RSA key on one line, the base64 of its PKCS#8 DER (openssl pkey -in ebanx-jws.pem -outform DER | base64)\nprovider_ebanx_jws_kid: \"\"   # the id EBANX gave the key's public half\nprovider_komoju_secret_key: \"\"   # KOMOJU: the secret key (a test merchant's in trial, the live merchant's in live)\nprovider_komoju_webhook_secret: \"\"   # the secret token of the webhook /v1/webhook/komoju\n"),
    ("trial", "discord.yaml", "webhook: \"\"\n"),
    ("trial", "watcher.yaml", "control_url: \"\"\ncontrol_token: \"\"   # a Turso token of this environment's database, 90 days: Turso's dashboard, or turso db tokens create <database> --expiration 90d (azctl jwt signs only for a local sqld)\ndiscord_webhook: \"\"\nalert_webhook: \"\"   # the second channel: a plain JSON webhook (ntfy, a Matrix hook, a mail relay)\nalert_second: \"fallback\"   # fallback: the second channels only when Discord did not take a notice; always\nalert_mail_from: \"\"\nalert_mail_to: \"\"   # e-mail through Cloudflare's send_email binding ALERT_MAIL (wrangler.toml)\nhealthchecks_ping: \"\"   # the dead-man switch; give healthchecks.io an e-mail integration too\n"),
    ("trial", "release.yaml", "r2_access_key: \"\"\nr2_secret_key: \"\"\nr2_endpoint: \"\"\nsigning_key: \"\"   # the CI key's copy for `release sign --offline` (D60)\n"),
];

fn file_path(repo: &Path, name: &str) -> PathBuf {
    let name = name.trim_end_matches(".age");
    repo.join(format!("{name}.age"))
}

/// A YAML value by path: `trial/cloudflare.token` -> file `trial/cloudflare.yaml.age`, key `token`.
pub fn get(cfg: &CtlConfig, path: &str) -> anyhow::Result<String> {
    let repo = repo(cfg, false)?;
    let (file, key) = path
        .rsplit_once('.')
        .ok_or_else(|| anyhow::anyhow!("secret paths look like trial/cloudflare.token"))?;
    let data = std::fs::read(file_path(&repo, &format!("{file}.yaml")))
        .map_err(|e| anyhow::anyhow!("{file}.yaml.age: {e}"))?;
    let plain = decrypt(&data)?;
    yaml_get(&String::from_utf8_lossy(&plain), key)
        .ok_or_else(|| anyhow::anyhow!("no `{key}` in {file}.yaml"))
}

/// The value of `key` in a flat YAML file: a double-quoted value with its escapes (`\"`, `\\`,
/// `\n`, `\t`, `\r`; any other backslash stays), a single-quoted one (`''` is a quote), or a plain
/// one, whose comment starts at a `#` after white space (a `#` inside a value is the value's).
pub fn yaml_get(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        if l.trim_start().starts_with('#') {
            return None;
        }
        let (k, v) = l.split_once(':')?;
        (k.trim() == key).then(|| yaml_value(v.trim_start()))
    })
}

/// One YAML scalar, its comment and its quotes taken off.
fn yaml_value(v: &str) -> String {
    let mut chars = v.chars();
    match chars.next() {
        Some('"') => {
            let mut out = String::new();
            while let Some(c) = chars.next() {
                match c {
                    '"' => break,
                    '\\' => match chars.next() {
                        Some('"') => out.push('"'),
                        Some('\\') => out.push('\\'),
                        Some('n') => out.push('\n'),
                        Some('t') => out.push('\t'),
                        Some('r') => out.push('\r'),
                        Some(other) => {
                            out.push('\\');
                            out.push(other);
                        }
                        None => out.push('\\'),
                    },
                    c => out.push(c),
                }
            }
            out
        }
        Some('\'') => {
            let mut out = String::new();
            let mut rest = chars.peekable();
            while let Some(c) = rest.next() {
                if c == '\'' {
                    if rest.peek() == Some(&'\'') {
                        rest.next();
                        out.push('\'');
                        continue;
                    }
                    break;
                }
                out.push(c);
            }
            out
        }
        _ => {
            let end = v
                .char_indices()
                .find(|&(i, c)| {
                    c == '#'
                        && v.get(..i)
                            .and_then(|before| before.chars().next_back())
                            .is_some_and(char::is_whitespace)
                })
                .map(|(i, _)| i)
                .unwrap_or(v.len());
            v.get(..end).unwrap_or(v).trim().to_string()
        }
    }
}

/// `value` as a double-quoted YAML scalar: backslashes, quotes and line ends escaped, so a value
/// never ends its line or the file.
fn yaml_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn yaml_set(text: &str, key: &str, value: &str) -> String {
    let line = format!("{key}: {}", yaml_quote(value));
    let mut found = false;
    let mut out: Vec<String> = text
        .lines()
        .map(|l| {
            let k = l.split(':').next().unwrap_or("").trim();
            if k == key {
                found = true;
                line.clone()
            } else {
                l.to_string()
            }
        })
        .collect();
    if !found {
        out.push(line);
    }
    out.join("\n") + "\n"
}

pub fn set(cfg: &CtlConfig, path: &str, value: &str) -> anyhow::Result<()> {
    put(cfg, path, Pull::IfPossible, |_| Ok(Some(value.to_string()))).map(|_| ())
}

/// [`set`] unless `path` holds a value already: true when it was set, false when a value was
/// there and nothing was changed. The file is read after the store was brought up to date (a pull
/// that fails refuses: [`Pull::Required`]), so a value another computer set meanwhile is never
/// written over (`paysetup::cash_key`: a new key would make every open activation code worthless).
pub fn set_if_absent(cfg: &CtlConfig, path: &str, value: &str) -> anyhow::Result<bool> {
    put(cfg, path, Pull::Required, |current| {
        Ok(match current {
            Some(v) if !v.trim().is_empty() => None,
            _ => Some(value.to_string()),
        })
    })
}

/// Changes the secret `path` to what `decide` makes of the value the store holds now, after the
/// store was brought up to date (a pull that fails refuses: [`Pull::Required`]); true when it
/// wrote. For the secrets that are a map of what earlier runs made (the issuer keys of every year):
/// `decide` adds what is missing to the value the (pulled) file holds, and an `Err` or `None`
/// writes nothing.
///
/// # Errors
/// The store cannot be brought up to date or opened; `decide` refuses; the write fails.
pub fn update_required(
    cfg: &CtlConfig,
    path: &str,
    decide: impl FnOnce(Option<&str>) -> anyhow::Result<Option<String>>,
) -> anyhow::Result<bool> {
    put(cfg, path, Pull::Required, decide)
}

/// The secret `path` as a three-way answer: [`keychain::Read::Found`] a value (not empty),
/// [`keychain::Read::Absent`] when there is no store configured, no such file, no such key or an
/// empty value, [`keychain::Read::Failed`] when the file is there and did not open (the store, the
/// read, the identity, the decryption). The local copy as it is: a creator that finds
/// [`keychain::Read::Absent`] makes the value through [`set_if_absent`], which reads again after the
/// pull. Not stored and not read are two states (X-DELTA-OPS-CMD-4, -5).
pub fn read(cfg: &CtlConfig, path: &str) -> keychain::Read<String> {
    let Some((file, key)) = path.rsplit_once('.') else {
        return keychain::Read::Failed(format!(
            "secret paths look like trial/cloudflare.token, not {path}"
        ));
    };
    let Some((env, name)) = file.split_once('/') else {
        return keychain::Read::Failed(format!(
            "secret paths look like trial/cloudflare.token, not {path}"
        ));
    };
    match super::workers::stored_file(cfg, env, name) {
        keychain::Read::Found(text) => {
            match yaml_get(&text, key).filter(|v| !v.trim().is_empty()) {
                Some(v) => keychain::Read::Found(v),
                None => keychain::Read::Absent,
            }
        }
        keychain::Read::Absent => keychain::Read::Absent,
        keychain::Read::Failed(why) => keychain::Read::Failed(why),
    }
}

/// The error of a step that stops because the secrets store could not say whether `what` is
/// there (`why`): nothing was made and nothing was changed.
pub fn store_not_read(what: &str, why: &str) -> anyhow::Error {
    out::err(
        out::FAILED,
        format!("{what} could not be read from the secrets store ({why}): nothing was changed"),
    )
}

/// Changes the secret `path` to what `decide` makes of the value the file holds now (after the
/// pull `pull` says); true when it wrote, false when `decide` kept what was there.
fn put(
    cfg: &CtlConfig,
    path: &str,
    pull: Pull,
    decide: impl FnOnce(Option<&str>) -> anyhow::Result<Option<String>>,
) -> anyhow::Result<bool> {
    let repo = repo_with(cfg, pull)?;
    let (file, key) = path
        .rsplit_once('.')
        .ok_or_else(|| anyhow::anyhow!("secret paths look like trial/cloudflare.token"))?;
    let p = file_path(&repo, &format!("{file}.yaml"));
    // none only for a file the file system says is not there: a stat that fails would be "no secrets
    // yet", and the file would be written again with this one key (ARCH30-3)
    let plain = match look::read_if_there(&p)? {
        Some(raw) => String::from_utf8_lossy(&decrypt(&raw)?).to_string(),
        None => String::new(),
    };
    let Some(value) = decide(yaml_get(&plain, key).as_deref())? else {
        return Ok(false);
    };
    // an environment's first secret makes its folder (CHAOSBLOCK28 cli: `providers add` in dev
    // failed with "secrets/dev/provider-dedicated.yaml.age: No such file or directory")
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    replace(
        &p,
        &encrypt(&repo, yaml_set(&plain, key, &value).as_bytes())?,
    )?;
    commit_and_push(cfg, &repo, &format!("secrets: set {path}"))?;
    Ok(true)
}

/// Sets each of `values` (`file.key`, value) in `env`'s files of the secrets store where its
/// value differs: each file opened and written once (a file or the environment's folder that is
/// not there yet is made), one commit for all of it. What the local stack keeps its test values
/// with. Never says a value.
///
/// # Errors
/// No secrets store, a name that is no `file.key`, a file that does not open or write.
pub fn fill(
    cfg: &CtlConfig,
    env: &str,
    values: &[(String, String)],
    msg: &str,
) -> anyhow::Result<bool> {
    let repo = repo(cfg, false)?;
    let mut files: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for (name, value) in values {
        let (file, key) = name
            .split_once('.')
            .ok_or_else(|| anyhow::anyhow!("{name:?} is no secret's name (file.key)"))?;
        files.entry(file).or_default().push((key, value.as_str()));
    }
    let mut changed = false;
    for (file, keys) in files {
        let p = file_path(&repo, &format!("{env}/{file}.yaml"));
        let before = match look::read_if_there(&p)? {
            Some(raw) => String::from_utf8_lossy(&decrypt(&raw)?).to_string(),
            None => String::new(),
        };
        let mut text = before.clone();
        for (key, value) in keys {
            if yaml_get(&text, key).as_deref() != Some(value) {
                text = yaml_set(&text, key, value);
            }
        }
        if text != before {
            if let Some(dir) = p.parent() {
                std::fs::create_dir_all(dir)?;
            }
            replace(&p, &encrypt(&repo, text.as_bytes())?)?;
            changed = true;
        }
    }
    if changed {
        commit(&repo, msg)?;
    }
    Ok(changed)
}

/// `azctl secrets edit trial/payment.yaml`: decrypt into a private temp file for `$EDITOR`, re-encrypt
/// on exit, shred the temp file.
pub fn edit(cfg: &CtlConfig, file: &str) -> anyhow::Result<()> {
    // the editor takes over the terminal; a run without one (the GUI's) has nothing to show it on
    if !crate::ctx::terminal() {
        return Err(super::out::err(
            super::out::USAGE,
            "secrets edit opens $EDITOR on a terminal: set single values with `secrets set` instead",
        ));
    }
    let repo = repo(cfg, true)?;
    let p = file_path(&repo, file);
    let plain = match look::read_if_there(&p)? {
        Some(raw) => decrypt(&raw)?,
        None => Vec::new(),
    };
    let tmp = tempfile::Builder::new()
        .prefix(".azlin-secret-")
        .suffix(".yaml")
        .tempfile_in(std::env::temp_dir())?;
    #[cfg(unix)]
    std::fs::set_permissions(
        tmp.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o600),
    )?;
    std::fs::write(tmp.path(), &plain)?;
    let editor = crate::ctx::var("EDITOR").unwrap_or_else(|_| "vi".into());
    let words: [std::ffi::OsString; 4] = [
        "-c".into(),
        format!("{editor} \"$1\"").into(),
        "sh".into(),
        tmp.path().into(),
    ];
    let no_limit = azlin_run_program::Time::NoLimit {
        because: "the person writes for as long as they want",
    };
    let ran = crate::ctx::program_of_the_person(
        azlin_run_program::Program::on_path("sh"),
        words,
        "the editor that the person chose, with their own settings",
        no_limit,
    )
    .input(azlin_run_program::Input::Ours)
    .out(azlin_run_program::Output::Ours)
    .err(azlin_run_program::Output::Ours)
    .run()?;
    let edited = std::fs::read(tmp.path())?;
    // overwrite before unlinking
    std::fs::write(tmp.path(), vec![0u8; edited.len()])?;
    drop(tmp);
    anyhow::ensure!(ran.went_well(), "the editor {}", ran.end);
    if edited == plain {
        say!("unchanged");
        return Ok(());
    }
    replace(&p, &encrypt(&repo, &edited)?)?;
    commit_and_push(cfg, &repo, &format!("secrets: edit {file}"))
}

/// Replaces a file of the store whole (written beside it, synced, renamed, the folder synced): an
/// interrupted write never leaves a torn encrypted file for the next commit to take.
fn replace(p: &std::path::Path, bytes: &[u8]) -> anyhow::Result<()> {
    azinit::util::durable::DurableFile::new(p)
        .replace(bytes)
        .map_err(|e| anyhow::anyhow!("{}: {e}", p.display()))
}

pub fn add_recipient(cfg: &CtlConfig, pubkey: &str) -> anyhow::Result<()> {
    let repo = repo(cfg, true)?;
    Recipients::parse(std::iter::once(pubkey))?;
    // every file opens before anything is written: one that does not leaves the repo as it was
    let mut opened = Vec::new();
    for entry in walk(&repo) {
        let plain = decrypt(&std::fs::read(&entry)?)
            .map_err(|e| anyhow::anyhow!("{}: {e:#}; nothing was changed", entry.display()))?;
        opened.push((entry, plain));
    }
    let rec = repo.join(".age-recipients");
    let existing = existing_recipients(&rec)?;
    if !existing.lines().any(|l| names(l, pubkey)) {
        let text = format!("{existing}{pubkey}\n");
        // a set no file can be written for is refused before the repo names it
        Recipients::parse(text.lines())?;
        replace(&rec, text.as_bytes())?;
    }
    // re-encrypt everything for the new set
    let mut n = 0;
    for (entry, plain) in &opened {
        replace(entry, &encrypt(&repo, plain)?)?;
        n += 1;
    }
    commit_and_push(
        cfg,
        &repo,
        &format!("secrets: add recipient ({n} files re-encrypted)"),
    )?;
    say!("{n} files re-encrypted for {pubkey}");
    Ok(())
}

/// `secrets remove-recipient`: the key leaves `.age-recipients` and every file is encrypted again
/// for the rest (B4-8). It refuses what would lock someone out for good: a key that is not a
/// recipient, the last recipient, and this computer's own identity (the files would no longer
/// open here). Every file opens before anything is written, as in [`add_recipient`].
///
/// What the key could read stays readable by it: the files in the repo's history and every export
/// already made. Removing it is not enough when it was lost or stolen - the secrets it opened are
/// rotated.
pub fn remove_recipient(cfg: &CtlConfig, pubkey: &str) -> anyhow::Result<()> {
    let repo = repo(cfg, true)?;
    let pubkey = pubkey.trim();
    Recipients::parse(std::iter::once(pubkey))?;
    let rec = repo.join(".age-recipients");
    let existing = existing_recipients(&rec)?;
    let is_key = |l: &&str| {
        let t = l.trim();
        !t.is_empty() && !t.starts_with('#')
    };
    let (gone, kept): (Vec<&str>, Vec<&str>) = existing
        .lines()
        .filter(is_key)
        .partition(|l| names(l, pubkey));
    if gone.is_empty() {
        return Err(out::err(
            out::NOT_FOUND,
            format!("{pubkey} is not a recipient of this secrets repo; nothing was changed"),
        ));
    }
    if kept.is_empty() {
        return Err(out::err(
            out::REFUSED,
            "it is the last recipient: the files would open for nobody; add the key that takes its place first (`azctl secrets add-recipient`). Nothing was changed",
        ));
    }
    let own = identity()?;
    if gone
        .iter()
        .flat_map(|l| l.split_whitespace())
        .any(|k| own.has_public(k))
    {
        return Err(out::err(
            out::REFUSED,
            "that is this computer's own key: the files would no longer open here. Remove it from a computer whose key stays (`azctl secrets remove-recipient`). Nothing was changed",
        ));
    }
    // every file opens before anything is written: one that does not leaves the repo as it was
    let mut opened = Vec::new();
    for entry in walk(&repo) {
        let plain = decrypt(&std::fs::read(&entry)?)
            .map_err(|e| anyhow::anyhow!("{}: {e:#}; nothing was changed", entry.display()))?;
        opened.push((entry, plain));
    }
    let text: String = existing
        .lines()
        .filter(|l| !names(l, pubkey))
        .map(|l| format!("{l}\n"))
        .collect();
    replace(&rec, text.as_bytes())?;
    let mut n = 0;
    for (entry, plain) in &opened {
        replace(entry, &encrypt(&repo, plain)?)?;
        n += 1;
    }
    commit_and_push(
        cfg,
        &repo,
        &format!("secrets: remove recipient ({n} files re-encrypted)"),
    )?;
    say!("{n} files re-encrypted without {pubkey}");
    say!("it still opens what it could read before: the repo's history and the exports already made; rotate the secrets it held");
    Ok(())
}

/// `secrets rotate identity`, this computer's part: a strong key beside the age identity in the
/// keychain, and beside its age key in the repo's recipients. The files stay age files while another
/// computer has not done it; the last one seals every file to the strong keys alone and takes the
/// age keys off the list. The age identity stays in the keychain: it opens the repo's history and the
/// exports from before.
///
/// The new key is kept, with the note that its text was not handed over, before the repo names it
/// (as in [`init`]). The change asked for again goes on where one stopped.
///
/// # Errors
/// No identity, a keychain that could not be read, a store that could not be brought up to date, a
/// file that does not open: nothing is written then.
pub fn rotate_identity(
    cfg: &CtlConfig,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<(Action, Option<RecoveryKey>)> {
    let own = identity()?;
    let repo = repo_with(
        cfg,
        if dry_run {
            Pull::IfPossible
        } else {
            Pull::Required
        },
    )?;
    let text = recipient_text(&repo)?;
    let was = Recipients::parse(text.lines())?;
    let mut a = Action::new(
        "secrets rotate",
        dry_run,
        "Change this computer's identity to P-384 with ML-KEM-1024",
    );
    a.details = json!({
        "name": "identity",
        "strong_here": own.strong.is_some(),
        "strong_files": matches!(was, Recipients::Strong(_)),
    });
    if own.strong.is_none() {
        a.steps.push(
            "make a strong key and keep it in the keychain beside the age identity; its text is shown once, to keep outside this computer"
                .into(),
        );
        a.steps
            .push("name its public key beside this computer's age key in the recipients".into());
    }
    let others = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter(|l| !l.split_whitespace().any(|k| own.has_public(k)))
        .filter(|l| !l.split_whitespace().any(azlin_proto::keys::is_strong))
        .count();
    a.steps.push(if others == 0 {
        "seal every file to the strong keys alone, and tell the servers".to_string()
    } else {
        format!("{others} other recipient(s) have only an age key: the files stay age files until each has done this")
    });
    a.warnings.push(
        "what was sealed to the age keys stays readable by them: the repo's history and older exports. The values in it are changed one by one (docs/CHANGE-SECRETS.md)"
            .into(),
    );
    if dry_run {
        return Ok((a, None));
    }
    let question = "change this computer's identity?";
    anyhow::ensure!(config::confirm(question, yes)?, "cancelled");
    // every file opens before anything is written
    let mut opened = Vec::new();
    for entry in walk(&repo) {
        let plain = decrypt_with(&own, &std::fs::read(&entry)?)
            .map_err(|e| anyhow::anyhow!("{}: {e:#}; nothing was changed", entry.display()))?;
        opened.push((entry, plain));
    }
    let id = if own.strong.is_some() {
        own
    } else {
        let id = Identity {
            strong: Identity::generate().strong,
            older: own.older,
        };
        keychain::put(
            RECOVERY_PENDING,
            "the note that the recovery key was not handed over",
            "1",
        )?;
        keychain::put(IDENTITY_SECRET, "the identity", &id.text())?;
        id
    };
    let strong = id.public();
    let mut lines: Vec<String> = Vec::new();
    for l in text.lines() {
        let mine =
            !l.trim_start().starts_with('#') && l.split_whitespace().any(|k| id.has_public(k));
        if mine && !names(l, &strong) {
            lines.push(format!("{} {strong}", l.trim()));
        } else {
            lines.push(l.to_string());
        }
    }
    anyhow::ensure!(
        lines.iter().any(|l| names(l, &strong)),
        "this computer is no recipient of the secrets repo: another one adds {strong} with `azctl secrets add-recipient`"
    );
    if let Recipients::Strong(_) = Recipients::parse(lines.iter().map(String::as_str))? {
        // everybody has one: the age keys leave the list
        for l in lines
            .iter_mut()
            .filter(|l| !l.trim_start().starts_with('#'))
        {
            *l = l
                .split_whitespace()
                .filter(|k| azlin_proto::keys::is_strong(k))
                .collect::<Vec<_>>()
                .join(" ");
        }
    }
    let new_text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    replace(&repo.join(".age-recipients"), new_text.as_bytes())?;
    for (entry, plain) in &opened {
        replace(entry, &encrypt(&repo, plain)?)?;
    }
    let strong_files = matches!(Recipients::parse(new_text.lines())?, Recipients::Strong(_));
    commit_and_push(
        cfg,
        &repo,
        &format!(
            "secrets: a new identity ({} files sealed again)",
            opened.len()
        ),
    )?;
    let handed = recovery_pending()?.then(|| recovery_key(&id));
    a.finish(json!({
        "public_key": strong,
        "files": opened.len(),
        "strong_files": strong_files,
        "waiting_for": others,
    }));
    Ok((a, handed))
}

/// The nodes' recipients row from the repo's `.age-recipients`: its lines joined by `,`,
/// each checked as a node checks it. The row is a copy of the repo's set - the one set the exports
/// are encrypted to (B4-8).
pub fn recipients_row(repo: &Path) -> anyhow::Result<String> {
    let lines = recipient_lines(repo)?;
    anyhow::ensure!(
        !lines.is_empty(),
        "the secrets repo names no recipient: the servers' exports would open for nobody"
    );
    Ok(lines.join(","))
}

/// Writes node_config's `backup_recipients` for `ctl`'s environment from the repo's recipients,
/// signed by the keychain's token master like every node_config row: the servers read it on their
/// next poll and encrypt their next export to it (B4-8). The row.
pub async fn publish_recipients(
    cfg: &CtlConfig,
    ctl: &super::control::Ctl,
) -> anyhow::Result<String> {
    let row = recipients_row(&repo(cfg, false)?)?;
    ctl.node_config_set(azinit::s3d::turso_export::RECIPIENTS_KEY, &row)
        .await?;
    Ok(row)
}

fn walk(repo: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for sub in ["trial", "live"] {
        if let Ok(rd) = std::fs::read_dir(repo.join(sub)) {
            out.extend(
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().map(|x| x == "age").unwrap_or(false)),
            );
        }
    }
    out.sort();
    out
}

/// The Worker secrets `secrets push token-server` installs: `(key in <env>/token-server.yaml,
/// Worker secret)`.
pub const TOKEN_SERVER_SECRETS: &[(&str, &str)] = &[
    ("token_master", "TOKEN_MASTER"),
    ("control_token", "CONTROL_TOKEN"),
    ("control_url", "CONTROL_URL"),
    ("issuer_keys", "ISSUER_KEYS"),
    // the payment provider's webhook secret (`token-webhook-secret`): without it the Worker
    // refuses every webhook (x-provider-signature, AZLINSEC17)
    ("webhook_secret", "WEBHOOK_SECRET"),
    // cash by post (CONTRACT cash v1): the activation codes' MAC key and the operator's postal
    // address (JSON); without both the Worker takes no cash
    ("cash_key", "CASH_KEY"),
    ("cash_mail_to", "CASH_MAIL_TO"),
    // the upkeep's node tokens (azlin_token::upkeep): a Platform API token scoped to the
    // environment's group and db:mint-token
    ("turso_api_token", "TURSO_API_TOKEN"),
    ("turso_org", "TURSO_ORG"),
    ("turso_database", "TURSO_DATABASE"),
    // the nodes' certificates (azlin_token::renew): the ACME account key `azctl cert setup`
    // stores here, and a Cloudflare token with DNS edit on the challenge zone only
    ("acme_account_key", "ACME_ACCOUNT_KEY"),
    ("challenge_zone_token", "CHALLENGE_ZONE_TOKEN"),
    // the payment providers (azlin_token::providers): each one's secret API key (Stripe a
    // restricted rk_ key) and webhook signing secret (two comma-separated while one is rolled);
    // trial holds the test keys, live the live keys, and the Worker refuses a key in the wrong
    // mode. Which providers run, in which mode, is the PROVIDERS var.
    ("provider_stripe_secret_key", "PROVIDER_STRIPE_SECRET_KEY"),
    (
        "provider_stripe_webhook_secret",
        "PROVIDER_STRIPE_WEBHOOK_SECRET",
    ),
    (
        "provider_gocardless_secret_key",
        "PROVIDER_GOCARDLESS_SECRET_KEY",
    ),
    (
        "provider_gocardless_webhook_secret",
        "PROVIDER_GOCARDLESS_WEBHOOK_SECRET",
    ),
    // dLocal signs every request with its secret key over its login, and sends a second key
    // with it; its notifications are signed with the same secret key
    ("provider_dlocal_secret_key", "PROVIDER_DLOCAL_SECRET_KEY"),
    (
        "provider_dlocal_webhook_secret",
        "PROVIDER_DLOCAL_WEBHOOK_SECRET",
    ),
    ("provider_dlocal_login", "PROVIDER_DLOCAL_LOGIN"),
    ("provider_dlocal_trans_key", "PROVIDER_DLOCAL_TRANS_KEY"),
    // EBANX takes its integration key in every request's body; its notification URL carries
    // our token (`?token=`), the webhook secret
    ("provider_ebanx_secret_key", "PROVIDER_EBANX_SECRET_KEY"),
    (
        "provider_ebanx_webhook_secret",
        "PROVIDER_EBANX_WEBHOOK_SECRET",
    ),
    // once EBANX moved the account to signed requests: our RSA key (PKCS#8 PEM) and the id
    // EBANX gave its public half; they replace the integration key in the body
    ("provider_ebanx_jws_key", "PROVIDER_EBANX_JWS_KEY"),
    ("provider_ebanx_jws_kid", "PROVIDER_EBANX_JWS_KID"),
    // KOMOJU authenticates with its secret key and signs its webhooks with the endpoint's token
    ("provider_komoju_secret_key", "PROVIDER_KOMOJU_SECRET_KEY"),
    (
        "provider_komoju_webhook_secret",
        "PROVIDER_KOMOJU_WEBHOOK_SECRET",
    ),
];

/// The watcher Worker's secrets: `(key in <env>/watcher.yaml, Worker secret)`. Every one is a
/// secret, the addresses too: a webhook URL or a ping URL is a capability.
pub const WATCHER_SECRETS: &[(&str, &str)] = &[
    ("control_url", "CONTROL_URL"),
    ("control_token", "CONTROL_TOKEN"),
    ("discord_webhook", "DISCORD_WEBHOOK"),
    ("alert_webhook", "ALERT_WEBHOOK"),
    ("alert_second", "ALERT_SECOND"),
    ("alert_mail_from", "ALERT_MAIL_FROM"),
    ("alert_mail_to", "ALERT_MAIL_TO"),
    ("healthchecks_ping", "HEALTHCHECKS_PING"),
];

/// What `secrets push <name>` installs: the secrets repo file, its keys and their Worker secrets,
/// and the Worker's folder under `iso/azworker/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PushTarget {
    /// The secrets repo file without `.yaml`, under `<env>/`.
    pub file: &'static str,
    /// Each key of the file and the Worker secret it becomes.
    pub secrets: &'static [(&'static str, &'static str)],
    /// The Worker's folder under `iso/azworker/`, whose `wrangler.toml` (built into azctl) names
    /// its script in each environment ([`worker_script`]).
    pub worker: &'static str,
}

/// The push target `name` (`token-server`, `watcher`).
pub fn push_target(name: &str) -> Option<PushTarget> {
    match name.trim() {
        "token-server" => Some(PushTarget {
            file: "token-server",
            secrets: TOKEN_SERVER_SECRETS,
            worker: "token",
        }),
        "watcher" => Some(PushTarget {
            file: super::alerts::WATCHER_FILE,
            secrets: WATCHER_SECRETS,
            worker: "watcher",
        }),
        _ => None,
    }
}

/// Turso's Platform API for node tokens (§4.9): `<env>/token-server.turso_api_token`,
/// `turso_org` and `turso_database`, all three or none.
pub fn turso_platform_from(
    api_token: Option<String>,
    org: Option<String>,
    database: Option<String>,
) -> Option<azlin_token::upkeep::TursoPlatform> {
    let given = |v: Option<String>| v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    Some(azlin_token::upkeep::TursoPlatform {
        api_token: given(api_token)?.into(),
        org: given(org)?,
        database: given(database)?,
        base: None,
    })
}

/// [`turso_platform_from`] of the environment's secrets.
pub fn turso_platform(cfg: &CtlConfig, env: &str) -> Option<azlin_token::upkeep::TursoPlatform> {
    let get = |k: &str| provider(cfg, env, "token-server", k);
    turso_platform_from(
        get("turso_api_token"),
        get("turso_org"),
        get("turso_database"),
    )
}

pub async fn push_token_server(cfg: &CtlConfig, env: &str, dry_run: bool) -> anyhow::Result<()> {
    let target = push_target("token-server")
        .ok_or_else(|| anyhow::anyhow!("no push target token-server"))?;
    // the rotation needs its own secret sent, not every optional one of the Worker: what was
    // skipped is said by `push`
    push(cfg, env, target, dry_run).await.map(|_| ())
}

/// The `wrangler.toml` of the Worker in `iso/azworker/<worker>/`, built into azctl so a push
/// needs no checkout of the source (the cloud services' deploy reads it too, `workers`).
pub(super) fn wrangler_text(worker: &str) -> Option<&'static str> {
    match worker {
        "token" => Some(include_str!("../../../../azworker/token/wrangler.toml")),
        "watcher" => Some(include_str!("../../../../azworker/watcher/wrangler.toml")),
        _ => None,
    }
}

/// The script name at Cloudflare of `worker` (`token`, `watcher`) in `env`: the `name` of its
/// `[env.<env>]` section. An environment without a section of its own is an error, not the
/// top-level name (that is live's script).
///
/// # Errors
/// An unknown Worker, a `wrangler.toml` that does not read, no section for `env`.
pub fn worker_script(worker: &str, env: &str) -> anyhow::Result<String> {
    let text = wrangler_text(worker).ok_or_else(|| anyhow::anyhow!("no Worker {worker}"))?;
    let doc: toml::Table = toml::from_str(text)
        .map_err(|e| anyhow::anyhow!("the {worker} Worker's wrangler.toml: {e}"))?;
    doc.get("env")
        .and_then(|e| e.get(env))
        .and_then(|s| s.get("name"))
        .and_then(|n| n.as_str())
        .map(str::to_string)
        .ok_or_else(|| {
            out::err(
                out::NOT_CONFIGURED,
                format!("the {worker} Worker has no settings for the environment {env} (no [env.{env}] in its wrangler.toml)"),
            )
        })
}

/// What a push of one Worker's secrets did (X-DELTA-OPS-CMD-23): which it sent, and which the
/// store holds no value for. Names only, never a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pushed {
    /// The Worker script the secrets went to.
    pub script: String,
    /// The secrets file of the push (`token-server`), under `<env>/`.
    pub file: String,
    /// The Worker secrets sent (a plan: the ones it would send).
    pub sent: Vec<String>,
    /// The Worker secrets the store holds no value for: not sent.
    pub skipped: Vec<String>,
}

impl Pushed {
    /// Whether the push covered every secret of its target. A run that skipped one finished, but
    /// not whole: it exits 1 ([`Action::degraded`]). The one decision for the command line's
    /// `secrets push` and the window's `golive worker push`.
    #[must_use]
    pub fn whole(&self) -> bool {
        self.skipped.is_empty()
    }

    /// The document `secrets push` answers with: what it sends as its steps, what it skipped as
    /// one warning. A plan stays a plan (exit 0, what it would skip is a warning); a run that
    /// skipped a secret is degraded.
    #[must_use]
    pub fn action(&self, env: &str, dry_run: bool) -> Action {
        let mut a = Action::new(
            "secrets push",
            dry_run,
            format!(
                "send {} secret(s) of {env}/{}.yaml to the Worker {}",
                self.sent.len(),
                self.file,
                self.script
            ),
        );
        a.steps = self.sent.iter().map(|v| format!("send {v}")).collect();
        if !self.whole() {
            a.warnings.push(format!(
                "not set in {env}/{}.yaml, not sent: {}",
                self.file,
                self.skipped.join(", ")
            ));
        }
        a.details = json!({ "script": self.script, "sent": self.sent, "skipped": self.skipped });
        a.finish(json!({ "sent": self.sent.len(), "skipped": self.skipped.len() }));
        if self.whole() || dry_run {
            a
        } else {
            a.degraded()
        }
    }
}

/// `azctl secrets push <target> --env <env>`: each secret of `target` from `<env>/<file>.yaml`
/// sent to the environment's Worker through Cloudflare's API (`PUT .../secrets`, one request
/// each, the value only in the request's body), with the environment's Cloudflare token and
/// account id from the secrets repo. `--dry-run` names the secrets and their sizes, never a
/// value. The watcher's Discord webhook may still sit in the older `<env>/discord.yaml`
/// (`webhook`). A secret the store holds no value for is skipped and said ([`Pushed`]).
pub async fn push(
    cfg: &CtlConfig,
    env: &str,
    target: PushTarget,
    dry_run: bool,
) -> anyhow::Result<Pushed> {
    if super::env::Env::of(env).is_dev() {
        return Err(out::err(
            out::REFUSED,
            "the local environment runs its own token server and watcher: nothing to send to Cloudflare",
        ));
    }
    let script = worker_script(target.worker, env)?;
    let repo = repo(cfg, true)?;
    let read = |file: &str| -> anyhow::Result<String> {
        let data = std::fs::read(file_path(&repo, &format!("{env}/{file}.yaml")))
            .map_err(|e| anyhow::anyhow!("{env}/{file}.yaml.age: {e}"))?;
        Ok(String::from_utf8_lossy(&decrypt(&data)?).to_string())
    };
    let plain = read(target.file)?;
    let older_discord = if target.file == super::alerts::WATCHER_FILE {
        read("discord")
            .ok()
            .and_then(|d| yaml_get(&d, "webhook"))
            .filter(|v| !v.is_empty())
    } else {
        None
    };
    let mut values: Vec<(&str, String)> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    for &(key, var) in target.secrets {
        let value = yaml_get(&plain, key).filter(|v| !v.is_empty()).or_else(|| {
            (var == "DISCORD_WEBHOOK")
                .then(|| older_discord.clone())
                .flatten()
        });
        match value {
            Some(v) => values.push((var, v)),
            None => {
                say!("{var}: not set in {env}/{}.yaml (skipped)", target.file);
                skipped.push(var.to_string());
            }
        }
    }
    let pushed = Pushed {
        script: script.clone(),
        file: target.file.to_string(),
        sent: values.iter().map(|(var, _)| (*var).to_string()).collect(),
        skipped,
    };
    if dry_run {
        for (var, v) in &values {
            say!("send {var} to the Worker {script}   ({} bytes)", v.len());
        }
        return Ok(pushed);
    }
    let account = provider(cfg, env, "cloudflare", "account_id").ok_or_else(|| {
        out::err(
            out::NOT_CONFIGURED,
            format!("Cloudflare's account id is not in the secrets repo: `azctl secrets set {env}/cloudflare.account_id <id>`"),
        )
    })?;
    let api = super::providers::Api::new(cfg.clone(), env.to_string(), false);
    send_secrets(&api, &account, &script, &values).await?;
    Ok(pushed)
}

/// Sends each of `values` (Worker secret, value) to the Worker `script` of `account`, one
/// request each; a failure halfway lists what was sent before it.
async fn send_secrets(
    api: &super::providers::Api,
    account: &str,
    script: &str,
    values: &[(&str, String)],
) -> anyhow::Result<()> {
    let path = format!("/accounts/{account}/workers/scripts/{script}/secrets");
    for (var, v) in values {
        api.call(
            &super::providers::cloudflare(),
            "PUT",
            &path,
            Some(json!({ "name": var, "text": v, "type": "secret_text" })),
        )
        .await
        .map_err(|e| api.halfway(e, "send the secrets again (`azctl secrets push`)"))?;
        say!("{var}: installed");
    }
    Ok(())
}

/// `secrets list`: the files of the secrets repo and when each last changed (its git history).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListDoc {
    pub repo: String,
    pub files: Vec<RepoFile>,
    /// Why the history could not be read, when it could not: then no file has a `changed_at`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history_error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RepoFile {
    pub path: String,
    pub env: String,
    /// When the newest commit that changed it was made; none for a file no commit holds yet.
    pub changed_at: Option<i64>,
}

/// The store's encrypted files with when each last changed, and why the history could not be
/// read when it could not (the files are listed all the same, without their dates).
fn repo_files(repo: &Path) -> (Vec<RepoFile>, Option<String>) {
    let rels: Vec<PathBuf> = walk(repo)
        .into_iter()
        .map(|p| p.strip_prefix(repo).unwrap_or(&p).to_path_buf())
        .collect();
    let names: Vec<String> = rels.iter().map(|r| git::to_slashes(r)).collect();
    let (changes, error) = match git::last_changes(repo, &names) {
        Ok(c) => (c, None),
        Err(e) => (
            BTreeMap::new(),
            Some(format!(
                "the history of the secrets store could not be read: {e:#}"
            )),
        ),
    };
    let files = rels
        .iter()
        .zip(&names)
        .map(|(rel, name)| RepoFile {
            path: rel.display().to_string(),
            env: rel
                .components()
                .next()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .unwrap_or_default(),
            changed_at: changes.get(name).copied(),
        })
        .collect();
    (files, error)
}

pub fn list_doc(cfg: &CtlConfig) -> anyhow::Result<ListDoc> {
    let repo = repo(cfg, false)?;
    let (files, history_error) = repo_files(&repo);
    Ok(ListDoc {
        repo: repo.display().to_string(),
        files,
        history_error,
    })
}

pub fn list_text(doc: &ListDoc) -> String {
    let mut out = String::new();
    for f in &doc.files {
        out.push_str(&f.path);
        out.push('\n');
    }
    if let Some(e) = &doc.history_error {
        out.push_str(&format!("({e})\n"));
    }
    out
}

// ---- secrets status ------------------------------------------------------------------------------------

/// `secrets status`: the presence and age of everything azctl can rotate or must renew, never a value.
#[derive(Debug, Clone, Serialize)]
pub struct StatusDoc {
    pub keychain: String,
    pub repo: Option<String>,
    /// Why there is no repo; beside a repo, why its history could not be read (the files then
    /// have no `changed_at`).
    pub repo_error: Option<String>,
    pub token_master: TokenMaster,
    /// `master_generations` as the chain judges them (§4.9).
    pub generations: Vec<GenerationState>,
    pub jwt_seed: Present,
    pub node_admin_tokens: Vec<NodeToken>,
    /// What each node trusts (its `/admin/status` `master_trust`).
    pub node_trust: Vec<NodeTrust>,
    pub block_secrets: Vec<BlockSecrets>,
    pub issuer_keys: Vec<IssuerKey>,
    pub issuer_year: i64,
    /// Whether every tier has an issuer key for `issuer_year`; false when the tiers could not be
    /// told ([`StatusDoc::issuer_tiers_error`]): unknown is not complete.
    pub issuer_year_complete: bool,
    /// Why the tiers that need an issuer key could not be told: the signed price ladders do not
    /// verify with this environment's key chain (`refused`). The rest of the status stands: it is
    /// the diagnostic that shows why (the generations, the node tokens, the chain); only
    /// `secrets issuer-keys` fails on it (SCHEMA-MONEY2-19).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issuer_tiers_error: Option<String>,
    pub access_keys: AccessKeys,
    pub repo_files: Vec<RepoFile>,
    /// Every node's Turso token: when the one in use ends, and the renewal sealed for it (§4.9).
    pub node_tokens: Vec<NodeTokenState>,
}

/// A node's Turso token (§4.9 "Node Turso tokens"): the end of the one it uses (its heartbeat's
/// `token_until`, RCONTROL17 RC7) and of the newest renewal sealed for it in `node_tokens`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct NodeTokenState {
    pub node: String,
    pub in_use_until: Option<i64>,
    pub next_until: Option<i64>,
    /// Whole days left of the token in use (else of the sealed one).
    pub days_left: Option<i64>,
}

/// [`NodeTokenState`] of every node: `sealed` is `select node_id, max(not_after) as not_after
/// from node_tokens group by node_id`, `status` is `select node_id, token_until from node_status`.
pub fn node_tokens_of(
    nodes: &[(i64, String)],
    sealed: &azlin_proto::hrana::Rows,
    status: &azlin_proto::hrana::Rows,
    now: i64,
) -> Vec<NodeTokenState> {
    let find = |rows: &azlin_proto::hrana::Rows, id: i64, col: &str| {
        rows.iter()
            .find(|r| r.i64("node_id") == id)
            .and_then(|r| r.opt_i64(col))
    };
    nodes
        .iter()
        .map(|(id, name)| {
            let in_use_until = find(status, *id, "token_until");
            let next_until = find(sealed, *id, "not_after");
            NodeTokenState {
                node: name.clone(),
                days_left: in_use_until
                    .or(next_until)
                    .map(|end| end.saturating_sub(now).div_euclid(86_400)),
                in_use_until,
                next_until,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct TokenMaster {
    pub present: bool,
    pub rotated_at: Option<i64>,
    /// The keychain's generation.
    pub generation: Option<u32>,
    /// An unfinished rotation left the next master in the keychain.
    pub pending: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Present {
    pub present: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct NodeToken {
    pub node: String,
    pub present: bool,
    /// An unfinished admin-token rotation left a second token.
    pub pending: bool,
}

/// What one node trusts of the token-master generations.
#[derive(Debug, Clone, Serialize)]
pub struct NodeTrust {
    pub node: String,
    /// `legacy` | `tofu` | `pinned` | `anchored`; none when the node did not answer.
    pub mode: Option<String>,
    pub trusted: Vec<u32>,
    pub newest: Option<u32>,
    pub refused: Vec<azlin_proto::master::Refusal>,
    pub error: Option<String>,
}

/// A node's `/admin/status` `master_trust`.
pub fn node_trust_from(node: &str, t: &azlin_proto::admin_doc::MasterTrustStatus) -> NodeTrust {
    // the wire word of the mode (`anchored`), as the GUI and the text show it
    let mode = serde_json::to_value(t.mode)
        .ok()
        .and_then(|m| m.as_str().map(String::from));
    NodeTrust {
        node: node.to_string(),
        mode,
        trusted: t.trusted.clone(),
        newest: t.newest,
        refused: t.refused.clone(),
        error: None,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct BlockSecrets {
    pub block: String,
    /// Epoch numbers (the generation stripped from the words).
    pub epochs: Vec<i64>,
    /// The generations with sealed rows.
    pub generations: Vec<i64>,
    pub valid_until: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct IssuerKey {
    pub tier: String,
    pub year: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct AccessKeys {
    pub active: i64,
    pub expiring_14d: Vec<ExpiringKey>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExpiringKey {
    pub id: String,
    pub bucket: String,
    pub expires_at: i64,
}

/// Whether every tier of `tiers` has an issuer key for `year` among `rows` (`(tier, year)`).
pub fn issuer_year_complete(rows: &[(String, i64)], tiers: &[&str], year: i64) -> bool {
    tiers
        .iter()
        .all(|t| rows.iter().any(|(tier, y)| tier == t && *y == year))
}

/// The current UTC year.
fn this_year() -> i64 {
    azlin_proto::time::civil_from_days(azinit::util::now().div_euclid(86_400)).0
}

pub async fn status_doc(cfg: &CtlConfig, env: &str) -> anyhow::Result<StatusDoc> {
    let ops = super::ops::Ops::new(cfg.clone(), env.to_string())?;
    let ctl = &ops.ctl;
    let t = azinit::util::now();
    let num = |r: &std::collections::BTreeMap<String, String>, c: &str| -> Option<i64> {
        r.get(c).and_then(|x| x.parse().ok())
    };
    let rotated_at = ctl
        .rows(
            "select max(at) as at from rollout_log where action = 'secrets-rotate' and detail = 'token-master'",
            vec![],
        )
        .await?
        .first()
        .and_then(|r| num(r, "at"));
    let nodes = ctl.nodes(None).await?;
    // a database from before the columns shows no ends
    let sealed = ctl
        .client
        .query(
            "select node_id, max(not_after) as not_after from node_tokens group by node_id",
            vec![],
        )
        .await
        .unwrap_or_default();
    let in_use = ctl
        .client
        .query("select node_id, token_until from node_status", vec![])
        .await
        .unwrap_or_default();
    let ids: Vec<(i64, String)> = nodes.iter().map(|n| (n.id, n.name.clone())).collect();
    let node_tokens = node_tokens_of(&ids, &sealed, &in_use, t);
    let node_admin_tokens = nodes
        .iter()
        .map(|n| NodeToken {
            node: n.name.clone(),
            present: ops.admin_token(n).is_some(),
            pending: super::node_admin::pending_token(env, &n.name).is_some(),
        })
        .collect();
    let mut node_trust = Vec::new();
    for n in &nodes {
        // a status that does not read is the node's error, never "trusts nothing"
        node_trust.push(match ops.node_status(n).await {
            Ok(v) => node_trust_from(&n.name, &v.master_trust),
            Err(e) => NodeTrust {
                node: n.name.clone(),
                mode: None,
                trusted: Vec::new(),
                newest: None,
                refused: Vec::new(),
                error: Some(e),
            },
        });
    }
    // what the keychain holds, from the public halves: a status unlocks no key
    let (master, next) = ctl.master_pins();
    // a table that is there and does not read stops the status, and so does a database that lacks
    // the table (`Ctl::generations` refuses, X-AR3-N6: the chain is not "empty" there)
    let gens = ctl.generations().await?;
    let overlap = azlin_proto::master::DEFAULT_OVERLAP_SECS.to_i64();
    let generations = generation_states(&gens, t, overlap);
    let pending = !super::env::Env::of(env).is_dev() && next.is_some();
    let mut block_secrets = Vec::new();
    for b in ctl.blocks().await? {
        let rows = ctl
            .rows(
                "select epoch, not_after from block_secrets where block_id = ? order by epoch",
                azlin_proto::args![b.id],
            )
            .await?;
        let words: Vec<i64> = rows.iter().filter_map(|r| num(r, "epoch")).collect();
        let (epochs, generations) = epochs_and_generations(&words);
        block_secrets.push(BlockSecrets {
            block: b.name.clone(),
            epochs,
            generations,
            valid_until: rows.iter().filter_map(|r| num(r, "not_after")).max(),
        });
    }
    let issuer_keys: Vec<IssuerKey> = ctl
        .rows(
            "select tier, year from issuer_keys order by year desc, tier",
            vec![],
        )
        .await
        .unwrap_or_default()
        .iter()
        .map(|r| IssuerKey {
            tier: r.get("tier").cloned().unwrap_or_default(),
            year: num(r, "year").unwrap_or(0),
        })
        .collect();
    let year = this_year();
    let pairs: Vec<(String, i64)> = issuer_keys
        .iter()
        .map(|k| (k.tier.clone(), k.year))
        .collect();
    // the tiers of the signed ladders: each needs an issuer key for the year. A refusal (the
    // ladders do not verify with this environment's key chain) is a field of the status, not the
    // end of it; a book that could not be read stops it, as every other read does
    let (tier_ids, issuer_tiers_error) = match super::prices::ladder_tier_ids(ctl, env).await {
        Ok(ids) => (ids, None),
        Err(e) if out::kind_of(&e) == out::REFUSED => (Vec::new(), Some(format!("{e:#}"))),
        Err(e) => return Err(e),
    };
    let tiers: Vec<&str> = tier_ids.iter().map(String::as_str).collect();
    let active = ctl
        .rows(
            "select count(*) as n from access_keys where revoked_at is null and expires_at > ?",
            azlin_proto::args![t],
        )
        .await?
        .first()
        .and_then(|r| num(r, "n"))
        .unwrap_or(0);
    let expiring_14d = ctl
        .rows(
            "select id, bucket, expires_at from access_keys where revoked_at is null and expires_at > ? and expires_at < ? order by expires_at",
            azlin_proto::args![t, t + 14 * 86_400],
        )
        .await?
        .iter()
        .map(|r| ExpiringKey {
            id: r.get("id").cloned().unwrap_or_default(),
            bucket: r.get("bucket").cloned().unwrap_or_default(),
            expires_at: num(r, "expires_at").unwrap_or(0),
        })
        .collect();
    // the local environment's own repo comes through `REPO_ENV`, which its callers set first
    let (repo_dir, repo_error, files) = match repo(cfg, false) {
        Ok(r) => {
            // a history that does not read leaves the repo shown, with the reason beside it
            let (files, history_error) = repo_files(&r);
            (Some(r.display().to_string()), history_error, files)
        }
        Err(e) => (None, Some(e.to_string()), Vec::new()),
    };
    Ok(StatusDoc {
        keychain: keychain::describe(),
        repo: repo_dir,
        repo_error,
        token_master: TokenMaster {
            present: master.is_some(),
            rotated_at,
            generation: master.as_ref().map(|m| m.gen),
            pending,
        },
        generations,
        jwt_seed: Present {
            present: keychain::public(&config::secret_name(env, "jwt-seed")).is_some(),
        },
        node_admin_tokens,
        node_tokens,
        node_trust,
        block_secrets,
        issuer_year_complete: issuer_tiers_error.is_none()
            && issuer_year_complete(&pairs, &tiers, year),
        issuer_tiers_error,
        issuer_keys,
        issuer_year: year,
        access_keys: AccessKeys {
            active,
            expiring_14d,
        },
        repo_files: files,
    })
}

pub fn status_text(d: &StatusDoc) -> String {
    let when = |t: Option<i64>| {
        t.map(azlin_proto::time::rfc3339)
            .unwrap_or_else(|| "never".into())
    };
    let mut out = format!("keychain: {}\n", d.keychain);
    out.push_str(&format!(
        "secrets repo: {}\n",
        d.repo
            .clone()
            .or_else(|| d.repo_error.clone())
            .unwrap_or_default()
    ));
    if let (Some(_), Some(e)) = (&d.repo, &d.repo_error) {
        out.push_str(&format!("  ({e})\n"));
    }
    out.push_str(&format!(
        "token master: {}, last rotated {}\n",
        match d.token_master.generation {
            Some(g) => format!("generation {g}"),
            None => "MISSING".to_string(),
        },
        when(d.token_master.rotated_at)
    ));
    if d.token_master.pending {
        out.push_str("  an unfinished rotation: `azctl secrets rotate token-master` finishes it\n");
    }
    for g in &d.generations {
        let by = g
            .vouched_by
            .map(|v| format!("vouched for by {v}"))
            .unwrap_or_else(|| "root".to_string());
        out.push_str(&format!(
            "  generation {} key {} {by}, active since {}: {}\n",
            g.gen,
            g.key_id,
            when(Some(g.activated_at)),
            g.state
        ));
    }
    for n in &d.node_trust {
        let line = match (&n.mode, &n.error) {
            (Some(mode), _) => format!("{mode}, trusts {:?}", n.trusted),
            (None, Some(e)) => format!("unknown ({e})"),
            (None, None) => "a release without generations".to_string(),
        };
        out.push_str(&format!("node {} token-master trust: {line}\n", n.node));
    }
    out.push_str(&format!(
        "jwt seed: {}\n",
        if d.jwt_seed.present {
            "present"
        } else {
            "missing (Turso Cloud mints its own tokens)"
        }
    ));
    for n in &d.node_admin_tokens {
        out.push_str(&format!(
            "node {} admin token: {}{}\n",
            n.node,
            if n.present { "present" } else { "MISSING" },
            if n.pending {
                " (and a pending one: `secrets rotate node-admin` finishes it)"
            } else {
                ""
            }
        ));
    }
    for b in &d.block_secrets {
        out.push_str(&format!(
            "block {} secrets: epochs {:?}, generations {:?}, valid until {}\n",
            b.block,
            b.epochs,
            b.generations,
            when(b.valid_until)
        ));
    }
    out.push_str(&format!(
        "issuer keys: {} ({} {})\n",
        d.issuer_keys
            .iter()
            .map(|k| format!("{}/{}", k.tier, k.year))
            .collect::<Vec<_>>()
            .join(", "),
        d.issuer_year,
        match (&d.issuer_tiers_error, d.issuer_year_complete) {
            (Some(_), _) => "UNKNOWN: the tiers cannot be told",
            (None, true) => "complete",
            (None, false) => "INCOMPLETE: `azctl secrets issuer-keys`",
        }
    ));
    if let Some(why) = &d.issuer_tiers_error {
        out.push_str(&format!("  {why}\n"));
    }
    out.push_str(&format!(
        "long-lived S3 keys: {} active, {} expiring within 14 days\n",
        d.access_keys.active,
        d.access_keys.expiring_14d.len()
    ));
    for f in &d.repo_files {
        out.push_str(&format!("  {} (changed {})\n", f.path, when(f.changed_at)));
    }
    out
}

// ---- token-master generations (§4.9 "Generations") ----------------------------------------------------

/// One `master_generations` row as `secrets status` shows it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct GenerationState {
    pub gen: u32,
    /// The first 8 hex characters of SHA-256 of the generation's public key.
    pub key_id: String,
    pub vouched_by: Option<u32>,
    /// None for the root; whether the vouch verifies under the voucher's key.
    pub vouch_ok: Option<bool>,
    pub activated_at: i64,
    /// The next generation's activation + the overlap; none for the newest.
    pub retires_at: Option<i64>,
    /// `active` | `retiring` | `retired` | `refused`.
    pub state: String,
}

/// The generations as the chain from the oldest root judges them (what a node trusting on first
/// use would accept), at `now` with the nodes' overlap.
pub fn generation_states(rows: &[GenerationRow], now: i64, overlap: i64) -> Vec<GenerationState> {
    let trust = azlin_proto::master::evaluate(&[], &[], rows);
    let mut sorted: Vec<&GenerationRow> = rows.iter().collect();
    sorted.sort_by_key(|r| r.gen);
    sorted
        .iter()
        .map(|r| {
            let voucher = r.vouched_by.and_then(|v| rows.iter().find(|x| x.gen == v));
            let vouch_ok = r
                .vouched_by
                .map(|_| voucher.is_some_and(|v| r.vouch_verifies(&v.pubkey)));
            let trusted = trust.pin(r.gen).is_some_and(|p| p.pubkey == r.pubkey);
            let retires_at = if trusted {
                trust.retires_at(r.gen, overlap)
            } else {
                None
            };
            let state = match (trusted, retires_at) {
                (false, _) => "refused",
                (true, None) => "active",
                (true, Some(end)) if now < end => "retiring",
                (true, Some(_)) => "retired",
            };
            GenerationState {
                gen: r.gen,
                key_id: azlin_proto::master::key_id(&r.pubkey),
                vouched_by: r.vouched_by,
                vouch_ok,
                activated_at: r.activated_at,
                retires_at,
                state: state.to_string(),
            }
        })
        .collect()
}

/// The epoch numbers and the generations of a block's `block_secrets` words, each sorted, no repeats.
pub fn epochs_and_generations(words: &[i64]) -> (Vec<i64>, Vec<i64>) {
    let word = |w: &i64| *w as u32;
    let mut epochs: Vec<i64> = words
        .iter()
        .map(|w| azlin_proto::creds::word_epoch(word(w)) as i64)
        .collect();
    let mut gens: Vec<i64> = words
        .iter()
        .map(|w| azlin_proto::creds::word_gen(word(w)) as i64)
        .collect();
    epochs.sort_unstable();
    epochs.dedup();
    gens.sort_unstable();
    gens.dedup();
    (epochs, gens)
}

/// What a token-master rotation's plan is made of.
#[derive(Debug, Clone)]
pub struct RotationFacts<'a> {
    pub env: &'a str,
    pub dev: bool,
    /// The keychain's generation (the next is one more).
    pub from_gen: u32,
    pub blocks: Vec<String>,
    /// The epochs the new generation gets secrets for (the current and the next).
    pub epochs: Vec<i64>,
    /// Active long-lived keys, re-signed by the new generation.
    pub access_keys: i64,
    /// A new master an interrupted run left in the keychain.
    pub pending: Option<u32>,
    /// No generation published yet: the run publishes the keychain's master as the root first.
    pub transition: bool,
    pub dry_run: bool,
}

/// The overlap in words (`13 h`).
fn overlap_words() -> String {
    azinit::util::human_secs(azlin_proto::master::DEFAULT_OVERLAP_SECS.to_i64())
}

/// The plan of `secrets rotate token-master` (the run follows it step by step).
pub fn rotation_plan(f: &RotationFacts<'_>) -> Action {
    let (from, to, env) = (f.from_gen, f.from_gen + 1, f.env);
    let summary = format!("Rotate the token master of {env}: generation {from} -> {to}");
    let mut a = Action::destructive(
        "secrets rotate",
        f.dry_run,
        summary,
        Targets::one(Target::own(
            TargetKind::Key,
            format!("the token master of {env}: generation {from} is retired for generation {to}"),
        )),
    );
    let blocks = f.blocks.join(", ");
    let epochs: Vec<String> = f.epochs.iter().map(|e| e.to_string()).collect();
    let epochs = epochs.join(" and ");
    let overlap = overlap_words();
    a.steps.push(format!(
        "make token-master generation {to} and its signing key"
    ));
    if f.transition {
        a.steps.push(format!(
            "publish generation {from} as the root first: the current epochs of {blocks} re-sealed and signed, the long-lived keys signed"
        ));
    }
    if f.dev {
        a.steps.push(format!(
            "give the dev token server generations {to} and {from} (its state file) and restart it: it keeps minting with {from} until {to} is active"
        ));
    } else {
        a.steps.push(format!(
            "keep generation {to} in the keychain ({env}/token-master-next) and, with {from}, in the secrets repo ({env}/token-server.token_master)"
        ));
        a.steps.push(format!(
            "install both in the token server (`secrets push token-server`): it keeps minting with {from} until {to} is active; a failed push stops here, nothing changed"
        ));
    }
    a.steps.push(format!(
        "activate generation {to} in one Turso transaction: its sealed and signed secrets for epochs {epochs} of {blocks}, the {} long-lived key(s) re-signed, its master_generations row vouched for by generation {from}",
        f.access_keys
    ));
    a.steps.push(format!(
        "the nodes accept generation {to} at their next poll (a node that meets one of its keys first polls at once); the token server mints with it from then on"
    ));
    let again = super::control::sign_again_secs(f.dev).get();
    a.steps.push(format!(
        "sign every row again {again} s after the activation, and MAC the token server's: a token-server write that began before it carries generation {from}, which still works then"
    ));
    a.steps.push(format!(
        "generation {from} keeps working for the overlap ({overlap} unless a node's [dev] setting is shorter), then the nodes drop it"
    ));
    let store = if f.dev {
        "the dev state".to_string()
    } else {
        format!("the keychain ({env}/token-master)")
    };
    a.steps.push(format!(
        "keep generation {to} as the current master in {store}"
    ));
    if let Some(p) = f.pending {
        a.warnings.push(format!(
            "an unfinished rotation left generation {p} in the keychain ({env}/token-master-next): this run replaces it"
        ));
    }
    a.warnings.push(format!(
        "credentials of generation {from} stop working {overlap} after the activation; devices refresh every 6 h, long before"
    ));
    if !f.dev {
        a.warnings
            .push(format!("the push sends them to Cloudflare with {env}/cloudflare.token and account_id from the secrets repo"));
    }
    let token_server = if f.dev {
        "restart (dev)"
    } else {
        "push (secrets push token-server)"
    };
    a.details = json!({
        "name": "token-master",
        "blocks": f.blocks,
        "epochs": f.epochs,
        "generation": {"from": from, "to": to},
        "overlap_secs": azlin_proto::master::DEFAULT_OVERLAP_SECS.to_i64(),
        "access_keys": f.access_keys,
        "token_server": token_server,
    });
    a
}

// ---- rotation ------------------------------------------------------------------------------------------

/// `azctl secrets rotate token-master [--dry-run]` (iso/STATUS.md §4.4 "Generations"): generation `g+1`
/// of the token master, given to the token server first, then activated in one Turso transaction
/// vouched for by `g`; effective within a node poll, `g` keeps working for the overlap. Provider keys
/// are rotated at the provider and stored with `secrets set`; `secrets rotate node-admin` rotates a
/// node's admin token (`node_admin`).
pub async fn rotate(
    cfg: &CtlConfig,
    env: &str,
    name: &str,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let (dev, ctl) = rotation_ctl(cfg, env, name)?;
    rotate_on(cfg, env, &ctl, dev, yes, dry_run).await
}

/// [`rotate`] under the lease of the run that calls it (`op`: none for a plan): `secrets rotate`
/// takes the lease of its row by its admission, before its arm runs, so the run reads the
/// generations under it.
pub async fn rotate_admitted(
    cfg: &CtlConfig,
    env: &str,
    name: &str,
    yes: bool,
    dry_run: bool,
    op: Option<&Operation>,
) -> anyhow::Result<Action> {
    let (dev, ctl) = rotation_ctl(cfg, env, name)?;
    rotate_on_held(cfg, env, &ctl, dev, yes, dry_run, op).await
}

/// What a rotation of `name` runs on: whether it is the dev environment's, and the control
/// database of the environment. Only the token master is rotated here; any other name is a refusal.
fn rotation_ctl(
    cfg: &CtlConfig,
    env: &str,
    name: &str,
) -> anyhow::Result<(bool, super::control::Ctl)> {
    if name != "token-master" {
        return Err(out::err(
            out::REFUSED,
            format!("{name}: rotate it at the provider, then `azctl secrets set {env}/<file>.<key> <value>`"),
        ));
    }
    let dev = super::env::Env::of(env).is_dev();
    let ctl = if dev {
        super::dev::dev_ctl(&super::dev::load_dev()?)
    } else {
        super::control::Ctl::connect(cfg, env)?
    };
    Ok((dev, ctl))
}

/// [`rotate`] of the token master on `ctl`, the environment's Turso. A run that is no arm's (the
/// chaos harness, a test) takes the lease of the row `secrets rotate` by
/// [`command_spec::within`]; a plan holds none.
pub(super) async fn rotate_on(
    cfg: &CtlConfig,
    env: &str,
    ctl: &super::control::Ctl,
    dev: bool,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    command_spec::within(ctl, "secrets rotate", "", dry_run, |admitted| async move {
        rotate_on_held(cfg, env, ctl, dev, yes, dry_run, admitted.op()).await
    })
    .await
}

/// [`rotate_on`] under the lease of the run that calls it (`op`: none for a plan).
pub(super) async fn rotate_on_held(
    cfg: &CtlConfig,
    env: &str,
    ctl: &super::control::Ctl,
    dev: bool,
    yes: bool,
    dry_run: bool,
    op: Option<&Operation>,
) -> anyhow::Result<Action> {
    let current = ctl.token_master()?;
    let gens = ctl.generations().await?;
    // read three ways: a keychain that could not say whether a rotation was interrupted must not
    // start a second one beside a master Turso may already name (C1-2)
    let pending = if dev {
        None
    } else {
        ctl.token_master_next_read()?
    };
    // an interrupted run: the new master is active in Turso already, only the keychain lags
    let resumed = pending.as_ref().filter(|n| is_active(&gens, n));
    if let Some(next) = resumed {
        return finish_interrupted(env, ctl, &current, next, &gens, yes, dry_run, op).await;
    }
    let blocks = ctl.blocks().await?;
    let names: Vec<String> = blocks.iter().map(|b| b.name.clone()).collect();
    let epoch = azlin_proto::creds::epoch_of(azinit::util::now());
    let epochs = [epoch, epoch + 1];
    let active_keys = ctl
        .rows(
            "select count(*) as n from access_keys where revoked_at is null and expires_at > ?",
            azlin_proto::args![azinit::util::now()],
        )
        .await?
        .first()
        .and_then(|r| r.get("n").and_then(|n| n.parse().ok()))
        .unwrap_or(0);
    let a = rotation_plan(&RotationFacts {
        env,
        dev,
        from_gen: current.gen,
        blocks: names,
        epochs: epochs.iter().map(|e| *e as i64).collect(),
        access_keys: active_keys,
        pending: pending.as_ref().map(|p| p.gen),
        transition: gens.is_empty(),
        dry_run,
    });
    if dry_run {
        return Ok(a);
    }
    let question = format!(
        "rotate the token master of {env} (generation {} -> {})?",
        current.gen,
        current.gen + 1
    );
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    // one rotation at a time (ARCH27 K2-9): two at once would leave the token server on one
    // run's master and Turso on the other's, and every new credential refused fleet-wide; and none
    // beside a rollout, which signs every row with the keychain's generation (ARCH28 RF22). The
    // lease is the row's, taken by the admission before this function read the generations: a
    // rotation that read them first could rotate from a master another run had just retired
    let op = require(op)?;
    rotate_held(cfg, env, ctl, op, &current, &blocks, &epochs, dev, a).await
}

/// [`rotate`] under its lease, from its step 0.
#[allow(clippy::too_many_arguments)]
async fn rotate_held(
    cfg: &CtlConfig,
    env: &str,
    ctl: &super::control::Ctl,
    op: &Operation,
    current: &MasterKey,
    blocks: &[azlin_proto::control::Block],
    epochs: &[u32],
    dev: bool,
    mut a: Action,
) -> anyhow::Result<Action> {
    // 0. the root (the first run with generations), and Turso's chain ends in the keychain's
    if let Some(note) = ctl.ensure_generations(current).await? {
        say!("{note}");
    }
    // 1. the new master
    let next = MasterKey::generate(current.gen + 1);
    let both = MasterKey::list_string(&[next.clone(), current.clone()]);
    op.checkpoint()?;
    // 2. the token server first: it holds both and keeps minting the active one
    let token_server = if dev {
        super::config::write_private(
            &super::dev::state_dir().join("token-master"),
            both.as_bytes(),
        )?;
        crate::ctx::set_var("AZLIN_SECRET_DEV_TOKEN_MASTER", &both);
        if super::dev::restart_token().await? {
            "restarted"
        } else {
            "none (dev up --no-token)"
        }
    } else {
        let pending_name = config::secret_name(env, "token-master-next");
        keep(&pending_name, &next.entry())?;
        set(cfg, &format!("{env}/token-server.token_master"), &both)?;
        push_token_server(cfg, env, false).await.map_err(|e| {
            out::err(
                out::FAILED,
                format!(
                    "the push to the token server failed, so nothing changed for the nodes and the token server keeps minting with generation {} ({e:#}); run the rotation again",
                    current.gen
                ),
            )
        })?;
        "pushed"
    };
    // 3. the activation: one transaction, and only while the lease is this run's
    op.checkpoint()?;
    let activated_at = azinit::util::now();
    let resigned = ctl
        .activate_generation(current, &next, blocks, epochs, activated_at, op.held())
        .await?;
    say!(
        "generation {} active at {}; {resigned} long-lived key(s) re-signed",
        next.gen,
        azlin_proto::time::rfc3339(activated_at)
    );
    // 4. the keychain (dev: the state file holds both already)
    if !dev {
        keep(
            &config::secret_name(env, "token-master"),
            &masters_after(&next, current),
        )?;
        drop_pending_master(env);
    }
    if let Some(w) = ctl
        .log_done("ctl", "secrets-rotate", Some("token-master"))
        .await
    {
        a.warnings.push(w);
    }
    let sealed: Vec<Value> = blocks
        .iter()
        .map(|b| json!({"block": b.name, "epochs": epochs}))
        .collect();
    a.finish(json!({
        "blocks": sealed,
        "generation": next.gen,
        "activated_at": activated_at,
        "old_generation_until": activated_at + azlin_proto::master::DEFAULT_OVERLAP_SECS.to_i64(),
        "access_keys_resigned": resigned,
        "token_server": token_server,
    }));
    Ok(a)
}

/// What the keychain keeps as `<env>/token-master` once `next` is active: `next` first and the
/// generation before it beside it (C1-2, ARCH28 RF36). A token-server write that began before the
/// activation lands with the old generation's signature after the signing passes, and only a
/// computer that still holds that generation can sign it again while the nodes still accept it;
/// the next rotation writes `[N+2, N+1]` and the old one goes with it.
fn masters_after(next: &MasterKey, current: &MasterKey) -> String {
    if current.gen < next.gen {
        MasterKey::list_string(&[next.clone(), current.clone()])
    } else {
        next.entry()
    }
}

/// `value` into the keychain as `name`, after a strict read of it: a keychain that cannot say
/// stops the step with nothing written.
fn keep(name: &str, value: &str) -> anyhow::Result<()> {
    keychain::put(name, &format!("the secret {name}"), value).map(|_| ())
}

/// The note of a rotation that is over goes (`<env>/token-master-next`): the pending master is read
/// first, and a keychain that cannot say, or will not take the removal, leaves it (said).
fn drop_pending_master(env: &str) {
    let name = config::secret_name(env, "token-master-next");
    match keychain::seen(&name, "the pending token master") {
        Ok(keychain::Seen::Found(_, pending)) => {
            if let Err(e) = keychain::remove(&pending) {
                say!("the pending token master stays in the keychain ({e})");
            }
        }
        Ok(keychain::Seen::Absent(_)) => {}
        Err(e) => say!("the pending token master stays in the keychain ({e:#})"),
    }
}

/// Whether `m` is a generation `master_generations` names, with its key.
fn is_active(gens: &[GenerationRow], m: &MasterKey) -> bool {
    let key = m.public_b64();
    gens.iter().any(|g| g.gen == m.gen && g.pubkey == key)
}

/// An interrupted rotation whose generation is active in Turso already: the keychain lags, and so
/// may the signing the activation owes. The activation's transaction is in, but its passes (every
/// other row the nodes trust signed by the new generation, the token server's rows MAC'd, once
/// more a minute later) run after it; a run that ended between left every `blocks`, `nodes`,
/// `buckets` and `node_config` row signed by the old generation. Finishing only stored the new
/// master, which then could not take them: after the overlap (13 h) every node refused those rows
/// and the cluster stopped loading buckets (REVIEW28 C1-2). Now it runs the passes first
/// ([`super::control::Ctl::finish_activation`], at once if the minute has passed), under the
/// rotation's lease, and only then stores the new master (the old one beside it, [`masters_after`])
/// and drops `-next`: a failure leaves `-next` in place, so the run can be made again.
async fn finish_interrupted(
    env: &str,
    ctl: &super::control::Ctl,
    current: &MasterKey,
    next: &MasterKey,
    gens: &[GenerationRow],
    yes: bool,
    dry_run: bool,
    op: Option<&Operation>,
) -> anyhow::Result<Action> {
    let newest = gens.iter().map(|g| g.gen).max().unwrap_or(0);
    if newest > next.gen {
        return Err(out::err(
            out::REFUSED,
            format!(
                "Turso's newest token-master generation is {newest}, newer than the {} this interrupted rotation made: another machine rotated meanwhile; nothing was changed (`azctl secrets status`)",
                next.gen
            ),
        ));
    }
    let summary = format!(
        "Finish the rotation of {env}: generation {} is active; sign what it owes and store it in the keychain",
        next.gen
    );
    let mut a = Action::new("secrets rotate", dry_run, summary);
    a.steps.push(format!(
        "sign every row the nodes trust with generation {} and MAC the token server's rows again (the interrupted run may not have reached them; rows generation {} signed are taken), now, and once more {} s after the activation if that time has not passed",
        next.gen,
        current.gen,
        super::control::sign_again_secs(false).get()
    ));
    a.steps.push(format!(
        "keep generation {} as {env}/token-master (generation {} beside it while the nodes accept it) and drop {env}/token-master-next",
        next.gen, current.gen
    ));
    a.details = json!({
        "name": "token-master",
        "blocks": [],
        "epochs": [],
        "generation": {"from": next.gen.saturating_sub(1), "to": next.gen},
        "overlap_secs": azlin_proto::master::DEFAULT_OVERLAP_SECS.to_i64(),
        "access_keys": 0,
        "token_server": "unchanged",
        "resumed": true,
    });
    if dry_run {
        return Ok(a);
    }
    let question = format!(
        "sign what generation {} owes and store it in the keychain?",
        next.gen
    );
    anyhow::ensure!(config::confirm(&question, yes)?, "cancelled");
    let op = require(op)?;
    let left = finish_held(env, ctl, op, current, next, gens).await?;
    if let Some(w) = ctl
        .log_done("ctl", "secrets-rotate", Some("token-master"))
        .await
    {
        a.warnings.push(w);
    }
    a.finish(json!({"generation": next.gen, "resumed": true, "rows_left": left}));
    Ok(a)
}

/// The signing an interrupted activation owes and the keychain's hand-over, under the lease:
/// how many rows no held master signed (a Turso writer's, refused by the nodes).
async fn finish_held(
    env: &str,
    ctl: &super::control::Ctl,
    op: &Operation,
    current: &MasterKey,
    next: &MasterKey,
    gens: &[GenerationRow],
) -> anyhow::Result<usize> {
    let row = gens.iter().find(|g| g.gen == next.gen).ok_or_else(|| {
        out::err(
            out::REFUSED,
            format!(
                "Turso names no generation {}: nothing was changed",
                next.gen
            ),
        )
    })?;
    op.checkpoint()?;
    let held = ctl.held_for_activation(current, next)?;
    let late = ctl
        .finish_activation(
            &held,
            next,
            azlin_proto::units::UnixSecs::new(row.activated_at),
        )
        .await?;
    op.checkpoint()?;
    // only now: the new master is the keychain's current one
    keep(
        &config::secret_name(env, "token-master"),
        &masters_after(next, current),
    )?;
    drop_pending_master(env);
    Ok(late.left + late.token_rows.left)
}

/// `azctl secrets issuer-keys [--year YYYY] [--dry-run]`: the blind-RSA issuer keys of every tier
/// for `year` (default: this year), added to what the token server has: the secrets repo's
/// `<env>/token-server.issuer_keys` (push it with `secrets push token-server`), or in dev the dev
/// token server's state, which it reads at its restart. The keys of the earlier years stay for the
/// tokens they signed; no private key is ever printed.
///
/// What the store holds is read three ways ([`read`]): a map that did not read (a cancelled prompt
/// on the age identity, a file that does not decrypt) stops the run, it is never "no keys yet".
/// The write adds only the ids the (pulled) file lacks and writes nothing when none is missing, so
/// a copy that was behind, or a key another computer made meanwhile, is never written over: an
/// issuer key lost is every token it signed worthless (X-DELTA-OPS-CMD-4).
pub async fn issuer_keys(
    cfg: &CtlConfig,
    env: &str,
    year: Option<i64>,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let dev = super::env::Env::of(env).is_dev();
    issuer_keys_with(cfg, env, year, dry_run, &|| new_issuer_pem(dev)).await
}

/// A new blind-RSA issuer key as its PEM: 4,096 bits, or the short one of a development server.
fn new_issuer_pem(dev: bool) -> anyhow::Result<String> {
    use azlin_token::blind::Issuer;
    let made = if dev {
        Issuer::generate_dev()
    } else {
        Issuer::generate()
    };
    let issuer = made.map_err(|e| anyhow::anyhow!("{e}"))?;
    issuer.to_pem().map_err(|e| anyhow::anyhow!("{e}"))
}

/// [`issuer_keys`] with the key maker `make`: the tests make no 2048-bit keys.
async fn issuer_keys_with(
    cfg: &CtlConfig,
    env: &str,
    year: Option<i64>,
    dry_run: bool,
    make: &dyn Fn() -> anyhow::Result<String>,
) -> anyhow::Result<Action> {
    let year = year.unwrap_or_else(this_year);
    let dev = super::env::Env::of(env).is_dev();
    let token_json = super::dev::state_dir().join("token").join("token.json");
    let stored = format!("{env}/token-server.issuer_keys");
    let (mut state, store) = if dev {
        super::dev::load_dev()?;
        let v: Value = std::fs::read(&token_json)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .ok_or_else(|| {
                out::err(
                    out::NOT_CONFIGURED,
                    format!(
                        "no dev token server state at {} (`dev up` without --no-token)",
                        token_json.display()
                    ),
                )
            })?;
        (v, "the dev token server".to_string())
    } else {
        let keys = match read(cfg, &stored) {
            keychain::Read::Found(v) => serde_json::from_str::<Value>(&v)
                .map_err(|e| anyhow::anyhow!("{stored} is not JSON: {e}"))?,
            keychain::Read::Absent => json!({}),
            keychain::Read::Failed(why) => {
                return Err(store_not_read("the stored issuer keys", &why))
            }
        };
        (
            json!({ "issuer_keys": keys }),
            format!("the secrets repo ({stored})"),
        )
    };
    let mut have: BTreeMap<String, String> = state["issuer_keys"]
        .as_object()
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default();
    // every tier of the signed ladders (offline: every tier a seed names)
    let tier_ids = match super::control::Ctl::connect(cfg, env) {
        Ok(ctl) => super::prices::ladder_tier_ids(&ctl, env).await?,
        Err(_) => azlin_token::tiers::known_tier_ids(),
    };
    let tiers: Vec<&str> = tier_ids.iter().map(String::as_str).collect();
    let wanted: Vec<String> = tiers.iter().map(|t| format!("{t}/{year}")).collect();
    let new: Vec<String> = wanted
        .iter()
        .filter(|id| !have.contains_key(*id))
        .cloned()
        .collect();
    let kept: Vec<String> = wanted
        .iter()
        .filter(|id| have.contains_key(*id))
        .cloned()
        .collect();
    let mut a = Action::new(
        "secrets issuer-keys",
        dry_run,
        format!(
            "Issuer keys for {year}: {} new, {} kept, in {store}",
            new.len(),
            kept.len()
        ),
    );
    for id in &new {
        a.steps
            .push(format!("generate the blind-RSA issuer key {id}"));
    }
    if dev {
        a.steps.push(format!(
            "set the dev token server's year to {year} and restart it"
        ));
    } else {
        a.steps.push(format!(
            "store the keys in {store}; install them with `azctl secrets push token-server`"
        ));
    }
    if new.is_empty() {
        a.warnings
            .push(format!("every tier has a key for {year} already"));
    }
    a.details = json!({
        "year": year, "tiers": tiers, "new": new, "kept": kept, "store": store,
    });
    if dry_run {
        return Ok(a);
    }
    let mut made: BTreeMap<String, String> = BTreeMap::new();
    for id in &new {
        made.insert(id.clone(), make()?);
    }
    if dev {
        have.extend(made);
        state["issuer_keys"] = json!(have);
        state["year"] = json!(year);
        super::config::write_private(&token_json, &serde_json::to_vec_pretty(&state)?)?;
        if super::dev::restart_token().await? {
            say!("dev token server restarted with the {year} keys");
        }
        a.finish(json!({ "new": new }));
    } else {
        // the store is brought up to date and the map read again under it: the ids it lacks are
        // added to what it holds, and what it holds is never replaced by this run's view
        let added = std::cell::RefCell::new(Vec::<String>::new());
        let wrote = update_required(cfg, &stored, |current| {
            let mut map = match current.map(str::trim).filter(|c| !c.is_empty()) {
                None => serde_json::Map::new(),
                Some(text) => match serde_json::from_str::<Value>(text) {
                    Ok(Value::Object(m)) => m,
                    _ => {
                        return Err(anyhow::anyhow!(
                            "{stored} is not a JSON object of issuer keys: nothing was changed"
                        ))
                    }
                },
            };
            for (id, pem) in &made {
                if !map.contains_key(id) {
                    map.insert(id.clone(), json!(pem));
                    added.borrow_mut().push(id.clone());
                }
            }
            if added.borrow().is_empty() {
                return Ok(None);
            }
            Ok(Some(serde_json::to_string(&map)?))
        })?;
        if wrote {
            say!("stored; install them with `azctl secrets push token-server --env {env}`");
        } else if !new.is_empty() {
            a.warnings.push(format!(
                "another computer stored the keys for {year} meanwhile: they stay, and none of this run's was written"
            ));
        }
        a.finish(json!({ "new": added.into_inner() }));
    }
    Ok(a)
}

/// A provider secret for `ctl` commands: `AZLIN_SECRET_<ENV>_<FILE>_<KEY>` outside live (CI, the
/// tests), then the secrets repo. Live reads only its secrets repo (K10-4).
pub fn provider(cfg: &CtlConfig, env: &str, file: &str, key: &str) -> Option<String> {
    let var = format!(
        "AZLIN_SECRET_{}_{}_{}",
        env.to_ascii_uppercase(),
        file.to_ascii_uppercase().replace('-', "_"),
        key.to_ascii_uppercase()
    );
    if !super::env::Env::of(env).is_live() {
        if let Ok(v) = crate::ctx::var(&var) {
            return Some(v);
        }
    }
    get(cfg, &format!("{env}/{file}.{key}"))
        .ok()
        .filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::super::test_io::Captured;
    use super::*;

    /// K5-7: a `.age-recipients` that exists but does not read (here: not UTF-8; EACCES and EIO
    /// alike) stops the layout before anything is written. Before the fix it read as empty, the
    /// file was overwritten with the one new key, and every secret was then encrypted to it alone.
    #[test]
    fn k5_7_unreadable_recipients_are_never_overwritten_with_one_key() {
        let repo = tempfile::tempdir().unwrap();
        let rec = repo.path().join(".age-recipients");
        let others = b"age1others\n\xff\xfe\n".to_vec();
        std::fs::write(&rec, &others).unwrap();
        let new_key = age::x25519::Identity::generate().to_public().to_string();
        let r = lay_out(repo.path(), &new_key);
        let e = r.expect_err("K5-7: unreadable recipients were taken as none");
        assert!(e.to_string().contains("nothing was changed"), "{e:#}");
        assert_eq!(
            std::fs::read(&rec).unwrap(),
            others,
            "K5-7: the recipients file was written over"
        );
        // a repo without the file is a new one: the key is its first recipient
        let fresh = tempfile::tempdir().unwrap();
        assert_eq!(
            existing_recipients(&fresh.path().join(".age-recipients")).unwrap(),
            "",
            "setup: absent is a new repo"
        );
    }

    #[test]
    fn no_template_is_a_provider_s_whose_secrets_come_with_the_provider() {
        for (_, file, text) in TEMPLATES {
            assert!(
                !file.starts_with("provider-"),
                "{file}: `providers add` makes a provider's file"
            );
            assert!(
                !text.contains("failover_zone_id"),
                "the failover zone is the DNS provider's zone_id: {file}"
            );
        }
    }

    /// The `[vars]` names of a Worker's wrangler.toml, and each `[env.<name>]`'s.
    fn worker_vars(worker: &str) -> (BTreeSet<String>, Vec<(String, BTreeSet<String>)>) {
        let iso = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        let path = iso.join("azworker").join(worker).join("wrangler.toml");
        let text = std::fs::read_to_string(&path).expect("wrangler.toml");
        let doc: toml::Table = toml::from_str(&text).expect("TOML");
        let names = |v: Option<&toml::Value>| -> BTreeSet<String> {
            v.and_then(toml::Value::as_table)
                .map(|t| t.keys().cloned().collect())
                .unwrap_or_default()
        };
        let envs: Vec<(String, BTreeSet<String>)> = doc
            .get("env")
            .and_then(toml::Value::as_table)
            .map(|t| {
                t.iter()
                    .map(|(name, env)| (name.clone(), names(env.get("vars"))))
                    .collect()
            })
            .unwrap_or_default();
        (names(doc.get("vars")), envs)
    }

    #[test]
    fn every_environment_of_the_workers_names_every_var_since_wrangler_does_not_inherit_them() {
        for worker in ["token", "watcher"] {
            let (top, envs) = worker_vars(worker);
            assert!(!top.is_empty(), "{worker}: no [vars]");
            assert!(!envs.is_empty(), "{worker}: no [env.*]");
            for (name, vars) in envs {
                assert_eq!(vars, top, "{worker}: the vars of [env.{name}]");
            }
        }
    }

    #[test]
    fn the_watcher_secrets_come_from_watcher_yaml_and_no_worker_has_a_secret_among_its_vars() {
        let vars: Vec<&str> = WATCHER_SECRETS.iter().map(|(_, v)| *v).collect();
        for v in [
            "CONTROL_URL",
            "CONTROL_TOKEN",
            "DISCORD_WEBHOOK",
            "ALERT_WEBHOOK",
            "ALERT_SECOND",
            "ALERT_MAIL_FROM",
            "ALERT_MAIL_TO",
            "HEALTHCHECKS_PING",
        ] {
            assert!(vars.contains(&v), "{v}: {vars:?}");
        }
        let template = TEMPLATES
            .iter()
            .find(|(_, f, _)| *f == "watcher.yaml")
            .map(|(_, _, t)| *t)
            .unwrap_or_default();
        for (key, _) in WATCHER_SECRETS {
            assert!(
                template.contains(&format!("{key}:")),
                "watcher.yaml names {key}: {template}"
            );
        }
        // the Workers runtime hands vars and secrets over alike: a secret in [vars] would be
        // plain text in wrangler.toml and the dashboard
        for (worker, secrets) in [
            ("watcher", WATCHER_SECRETS),
            ("token", TOKEN_SERVER_SECRETS),
        ] {
            let (top, envs) = worker_vars(worker);
            for set in std::iter::once(&top).chain(envs.iter().map(|(_, v)| v)) {
                for (_, var) in secrets {
                    assert!(!set.contains(*var), "{worker}: {var} is a [vars] entry");
                }
            }
        }
    }

    /// EBANX takes requests signed with our private key (JWS) in place of the integration key in
    /// the body: the key and the id EBANX gave its public half are pushed with the token server's
    /// other provider secrets, and the template names both.
    #[test]
    fn the_token_server_gets_ebanx_s_jws_key_and_its_id_as_secrets() {
        let template = TEMPLATES
            .iter()
            .find(|(_, f, _)| *f == "token-server.yaml")
            .map(|(_, _, t)| *t)
            .unwrap_or_default();
        for (key, var) in [
            ("provider_ebanx_jws_key", "PROVIDER_EBANX_JWS_KEY"),
            ("provider_ebanx_jws_kid", "PROVIDER_EBANX_JWS_KID"),
        ] {
            assert!(
                TOKEN_SERVER_SECRETS.contains(&(key, var)),
                "{key} -> {var}: {TOKEN_SERVER_SECRETS:?}"
            );
            assert!(template.contains(&format!("{key}:")), "{template}");
        }
    }

    #[test]
    fn the_token_server_gets_the_acme_account_key_and_the_challenge_zone_token_as_secrets() {
        for (key, var) in [
            ("acme_account_key", "ACME_ACCOUNT_KEY"),
            ("challenge_zone_token", "CHALLENGE_ZONE_TOKEN"),
        ] {
            assert!(
                TOKEN_SERVER_SECRETS.contains(&(key, var)),
                "{key} -> {var}: {TOKEN_SERVER_SECRETS:?}"
            );
            let template = TEMPLATES
                .iter()
                .find(|(_, f, _)| *f == "token-server.yaml")
                .map(|(_, _, t)| *t)
                .unwrap_or_default();
            assert!(template.contains(&format!("{key}:")), "{template}");
        }
        // the zone's name and id are no secrets: vars, in every environment
        let (top, _) = worker_vars("token");
        for v in [
            "CHALLENGE_ZONE",
            "CHALLENGE_ZONE_ID",
            "ACME_DIRECTORY",
            "CHALLENGE_DNS_API",
        ] {
            assert!(top.contains(v), "{v}: {top:?}");
        }
    }

    #[test]
    fn secrets_push_knows_both_workers_and_pushes_from_their_folders() {
        let iso = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        for (name, worker, file) in [
            ("token-server", "token", "token-server"),
            ("watcher", "watcher", "watcher"),
        ] {
            let t = push_target(name).expect(name);
            assert_eq!((t.worker, t.file), (worker, file));
            let dir = iso.join("azworker").join(t.worker);
            assert!(dir.join("wrangler.toml").is_file(), "{}", dir.display());
        }
        assert_eq!(
            push_target("token-server").map(|t| t.secrets),
            Some(TOKEN_SERVER_SECRETS)
        );
        assert!(push_target("meet").is_none());
    }

    /// A run whose configuration and keychain live in `dir` (the encrypted file keychain, never
    /// the computer's) and whose PATH holds no program at all.
    fn run_without_programs(dir: &Path) -> crate::Io {
        let empty = dir.join("no-programs");
        std::fs::create_dir_all(&empty).unwrap();
        crate::Io::new(std::io::sink(), std::io::sink())
            .with_var("AZLIN_CONFIG_DIR", dir.join("config"))
            .with_var("AZLIN_KEYCHAIN", "file")
            .with_var("AZLIN_KEYCHAIN_PASSPHRASE", "a passphrase of the test")
            .with_var("PATH", empty)
    }

    /// CHAOSBLOCK28 cli: the first secret of an environment without a folder in the store yet
    /// (`providers add` in dev) is written, its folder made.
    #[test]
    fn the_first_secret_of_an_environment_makes_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (_run, _entered) = crate::ctx::begin(run_without_programs(dir.path()));
        let mut cfg = CtlConfig::default();
        let made = init(&mut cfg, true).expect("secrets init --local");
        let env_dir = Path::new(&made.repo).join("fresh");
        assert!(!env_dir.exists());
        set(&cfg, "fresh/provider-dedicated.user", "suite").expect("secrets set");
        assert_eq!(get(&cfg, "fresh/provider-dedicated.user").unwrap(), "suite");
        assert!(env_dir.join("provider-dedicated.yaml.age").is_file());
    }

    #[test]
    fn a_local_store_is_made_changed_and_listed_with_its_dates_without_a_git_program() {
        let dir = tempfile::tempdir().unwrap();
        let (_run, _entered) = crate::ctx::begin(run_without_programs(dir.path()));
        let mut cfg = CtlConfig::default();
        let made = init(&mut cfg, true).expect("secrets init --local");
        assert!(Path::new(&made.repo).join(".git").is_dir());
        set(&cfg, "trial/cloudflare.token", "a-token").expect("secrets set");
        assert_eq!(get(&cfg, "trial/cloudflare.token").unwrap(), "a-token");
        let doc = list_doc(&cfg).unwrap();
        assert_eq!(doc.history_error, None);
        let changed = |name: &str| {
            doc.files
                .iter()
                .find(|f| f.path.replace('\\', "/") == name)
                .and_then(|f| f.changed_at)
        };
        assert!(
            changed("trial/cloudflare.yaml.age").is_some(),
            "{:?}",
            doc.files
        );
        assert!(
            changed("trial/watcher.yaml.age").is_some(),
            "{:?}",
            doc.files
        );
        // nothing changed: no second commit, the same dates
        assert!(!commit(Path::new(&made.repo), "again").unwrap());
    }

    /// The local stack keeps its test values with a fill: what differs is set (a folder and
    /// files made as needed) and committed, and a fill that finds every value there changes and
    /// commits nothing.
    #[test]
    fn a_fill_sets_what_differs_and_a_second_one_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (_run, _entered) = crate::ctx::begin(run_without_programs(dir.path()));
        let mut cfg = CtlConfig::default();
        let made = init(&mut cfg, true).expect("secrets init --local");
        let values = |token: &str| -> Vec<(String, String)> {
            [
                ("offsite.url", "http://127.0.0.1:8797/"),
                ("watcher.control_url", "http://127.0.0.1:8080"),
                ("watcher.control_token", token),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
        };
        assert!(
            fill(&cfg, "dev", &values("token-1"), "secrets: fill").expect("filled"),
            "the environment's folder and files are new"
        );
        assert_eq!(get(&cfg, "dev/watcher.control_token").unwrap(), "token-1");
        assert_eq!(
            get(&cfg, "dev/offsite.url").unwrap(),
            "http://127.0.0.1:8797/"
        );
        assert!(
            !commit(Path::new(&made.repo), "after the fill").unwrap(),
            "the fill committed what it wrote"
        );
        assert!(
            !fill(&cfg, "dev", &values("token-1"), "secrets: again").expect("filled"),
            "every value is there already"
        );
        assert!(fill(&cfg, "dev", &values("token-2"), "secrets: a new token").expect("filled"));
        assert_eq!(get(&cfg, "dev/watcher.control_token").unwrap(), "token-2");
        assert_eq!(
            get(&cfg, "dev/watcher.control_url").unwrap(),
            "http://127.0.0.1:8080",
            "the file's other values stay"
        );
        assert!(fill(
            &cfg,
            "dev",
            &[("token".to_string(), "x".to_string())],
            "bad"
        )
        .is_err());
    }

    #[test]
    fn a_store_whose_history_does_not_read_is_listed_with_the_reason_and_no_dates() {
        let dir = tempfile::tempdir().unwrap();
        let (_run, _entered) = crate::ctx::begin(run_without_programs(dir.path()));
        // a store in place on a stick that is a plain folder, not a git repository
        let stick = dir.path().join("stick");
        std::fs::create_dir_all(stick.join("trial")).unwrap();
        std::fs::write(stick.join("trial").join("provider-dc1.yaml.age"), "x").unwrap();
        let mut cfg = CtlConfig::default();
        cfg.secrets.repo = Some(stick.display().to_string());
        let doc = list_doc(&cfg).unwrap();
        assert_eq!(doc.files.len(), 1);
        assert_eq!(doc.files[0].changed_at, None);
        let why = doc
            .history_error
            .clone()
            .expect("the reason the dates are missing");
        assert!(why.contains(&stick.display().to_string()), "{why}");
        assert!(list_text(&doc).contains(&why), "the text says it too");
    }

    #[test]
    fn a_failed_pull_says_that_the_local_copy_is_used_and_names_what_failed() {
        let dir = tempfile::tempdir().unwrap();
        let err = Captured::default();
        let empty = dir.path().join("no-programs");
        std::fs::create_dir_all(&empty).unwrap();
        let io = crate::Io::new(std::io::sink(), err.clone())
            .with_var("AZLIN_CONFIG_DIR", dir.path().join("config"))
            .with_var("PATH", &empty);
        let (_run, _entered) = crate::ctx::begin(io);
        let mut cfg = CtlConfig::default();
        cfg.secrets.repo = Some("https://git.example.invalid/secrets.git".into());
        git::init(&clone_dir(&cfg)).unwrap();
        let used = repo(&cfg, true).expect("the local copy is used");
        assert_eq!(used, clone_dir(&cfg));
        let said = err.text();
        assert!(said.contains("local copy"), "{said}");
        // with no git anywhere the reason names the program; with one, git's own answer
        let git_somewhere = super::super::tools::find(super::super::tools::Program::Git).is_some();
        if !git_somewhere {
            assert!(said.contains("git is not installed"), "{said}");
        }
    }

    /// A trial store holding two of the token server's secrets, in a run whose Cloudflare API is
    /// `api` (a stand-in server) with the account `acc1` and the token `cf-token`.
    fn store_for_push(dir: &Path, api: &str, out: &Captured) -> (CtlConfig, crate::ctx::Entered) {
        let empty = dir.join("no-programs");
        std::fs::create_dir_all(&empty).unwrap();
        let io = crate::Io::new(out.clone(), out.clone())
            .with_var("AZLIN_CONFIG_DIR", dir.join("config"))
            .with_var("AZLIN_KEYCHAIN", "file")
            .with_var("AZLIN_KEYCHAIN_PASSPHRASE", "a passphrase of the test")
            .with_var("PATH", empty)
            .with_var("AZLIN_PROVIDER_API", api)
            .with_var("AZLIN_SECRET_TRIAL_CLOUDFLARE_TOKEN", "cf-token")
            .with_var("AZLIN_SECRET_TRIAL_CLOUDFLARE_ACCOUNT_ID", "acc1");
        let (_run, entered) = crate::ctx::begin(io);
        let mut cfg = CtlConfig::default();
        init(&mut cfg, true).expect("secrets init --local");
        set(
            &cfg,
            "trial/token-server.webhook_secret",
            "whsec_never_printed",
        )
        .unwrap();
        set(&cfg, "trial/token-server.cash_key", "cash_never_printed").unwrap();
        (cfg, entered)
    }

    #[tokio::test]
    async fn secrets_push_sends_each_stored_secret_to_the_environments_worker_through_cloudflares_api(
    ) {
        use super::super::stub_http::{Reply, Seen, StubServer};
        let server = StubServer::start(|_: &Seen| {
            Reply::json(
                200,
                json!({"success": true, "errors": [], "result": {"name": "x", "type": "secret_text"}}),
            )
        });
        let dir = tempfile::tempdir().unwrap();
        let out = Captured::default();
        let (cfg, _entered) = store_for_push(dir.path(), &server.base, &out);
        let target = push_target("token-server").unwrap();
        push(&cfg, "trial", target, false)
            .await
            .expect("secrets push token-server --env trial");
        let seen = server.seen();
        assert_eq!(seen.len(), 2, "one request per stored secret: {seen:?}");
        for (r, (name, value)) in seen.iter().zip([
            ("WEBHOOK_SECRET", "whsec_never_printed"),
            ("CASH_KEY", "cash_never_printed"),
        ]) {
            assert_eq!(r.method, "PUT");
            assert_eq!(
                r.path,
                "/cloudflare/accounts/acc1/workers/scripts/azlin-token-trial/secrets"
            );
            assert_eq!(r.header("authorization"), Some("Bearer cf-token"));
            assert_eq!(
                r.json(),
                json!({"name": name, "text": value, "type": "secret_text"})
            );
        }
        let said = out.text();
        assert!(
            !said.contains("never_printed"),
            "a value reached the run's output: {said}"
        );
        assert!(said.contains("WEBHOOK_SECRET"), "{said}");
    }

    #[tokio::test]
    async fn a_push_cloudflare_refuses_halfway_names_what_it_had_sent() {
        use super::super::stub_http::{Reply, Seen, StubServer};
        let server = StubServer::start(|r: &Seen| {
            if r.json()["name"] == "CASH_KEY" {
                Reply::json(
                    403,
                    json!({"success": false, "errors": [{"code": 10000, "message": "Authentication error"}]}),
                )
            } else {
                Reply::json(200, json!({"success": true, "errors": [], "result": {}}))
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let out = Captured::default();
        let (cfg, _entered) = store_for_push(dir.path(), &server.base, &out);
        let e = push(&cfg, "trial", push_target("token-server").unwrap(), false)
            .await
            .expect_err("refused");
        let body = super::super::out::error_body(&e).error;
        assert_eq!(body.kind, super::super::out::DENIED);
        assert_eq!(body.completed.len(), 1, "{:?}", body.completed);
        assert!(
            body.completed[0].contains("WEBHOOK_SECRET"),
            "{:?}",
            body.completed
        );
        assert!(!format!("{e:#}").contains("never_printed"));
    }

    #[test]
    fn the_worker_of_each_environment_is_the_script_its_built_in_wrangler_settings_name() {
        assert_eq!(
            worker_script("token", "trial").unwrap(),
            "azlin-token-trial"
        );
        assert_eq!(worker_script("token", "live").unwrap(), "azlin-token");
        assert_eq!(
            worker_script("watcher", "trial").unwrap(),
            "azlin-watcher-trial"
        );
        assert_eq!(worker_script("watcher", "live").unwrap(), "azlin-watcher");
        // an environment without a section of its own would get the top-level (live) script
        let e = worker_script("token", "staging").expect_err("no section");
        let body = super::super::out::error_body(&e).error;
        assert_eq!(body.kind, super::super::out::NOT_CONFIGURED);
        assert!(body.message.contains("staging"), "{}", body.message);
    }

    #[tokio::test]
    async fn the_local_environment_has_nothing_to_send_to_cloudflare() {
        let e = push(
            &CtlConfig::default(),
            "dev",
            push_target("watcher").unwrap(),
            false,
        )
        .await
        .expect_err("refused");
        assert_eq!(
            super::super::out::error_body(&e).error.kind,
            super::super::out::REFUSED
        );
    }

    #[test]
    fn the_built_in_wrangler_settings_of_a_push_are_the_workers_own_files() {
        let iso = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        for worker in ["token", "watcher"] {
            let on_disk =
                std::fs::read_to_string(iso.join("azworker").join(worker).join("wrangler.toml"))
                    .unwrap();
            assert_eq!(wrangler_text(worker), Some(on_disk.as_str()), "{worker}");
        }
        assert_eq!(wrangler_text("meet"), None);
    }

    /// ARCH28 AR3-2 N-1: `secrets init` read the identity with `keychain::get`, which says none
    /// for a keychain that could not be read (locked, a cancelled prompt). It then made a new age
    /// identity and stored it over the one there; the repo's files stayed encrypted to the old
    /// one. A keychain that cannot say stops the init with its reason, and what is stored stays.
    #[test]
    fn x_ar3_n1_secrets_init_stops_when_the_keychain_cannot_say_whether_an_identity_is_stored() {
        use super::super::keychain::tests::{run_with, Counting, LOCKED};
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
        let mut cfg = CtlConfig::default();
        // the keychain holds none: the init makes one, and hands its recovery key out once
        let first =
            init(&mut cfg, true).expect("secrets init on a keychain that holds no identity");
        assert!(
            first.recovery.is_some(),
            "a new identity comes with its recovery key"
        );
        let kept = store.held(IDENTITY_SECRET).expect("the identity is stored");
        // the key reached the person (X-DELTA-OPS-CMD-3: until then every init hands it out again)
        recovery_handed_over().expect("handed over");
        let writes = store.writes();

        store.lock_up(true);
        let again = init(&mut cfg, true);
        let e = again.expect_err(
            "N-1: a keychain that could not be read was taken for one without an identity",
        );
        let said = format!("{e:#}");
        assert!(
            said.contains(LOCKED),
            "the keychain's reason is the error's: {said}"
        );
        assert_eq!(
            super::super::out::kind_of(&e),
            super::super::out::FAILED,
            "the window gets failed, with the reason"
        );
        assert_eq!(
            store.held(IDENTITY_SECRET).as_deref(),
            Some(kept.as_str()),
            "N-1: the stored identity was written over"
        );
        assert_eq!(store.writes(), writes, "nothing was written");

        // the keychain answers again: it holds the identity, and the init makes no new one
        store.lock_up(false);
        let third = init(&mut cfg, true).expect("secrets init on a keychain that holds one");
        assert!(
            third.recovery.is_none(),
            "no new identity, no new recovery key"
        );
        assert_eq!(third.public_key, first.public_key);
        assert_eq!(
            store.writes(),
            writes,
            "the identity was found, not made again"
        );
    }

    /// N-1, the plan: it promised "make a new identity" for a keychain that could not say.
    #[test]
    fn x_ar3_n1_the_plan_does_not_promise_a_new_identity_when_the_keychain_cannot_say() {
        use super::super::keychain::tests::{run_with, Counting, LOCKED};
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
        let cfg = CtlConfig::default();
        let plan = init_plan(&cfg, true).expect("the plan on a keychain that holds none");
        assert!(
            plan.steps[0].contains("make a new identity"),
            "{:?}",
            plan.steps
        );
        store.lock_up(true);
        let e = init_plan(&cfg, true).expect_err(
            "N-1: the plan said a new identity is made, for a keychain that cannot say",
        );
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
    }

    /// N-1: every read of the identity (decrypting a file) says why when the keychain cannot be
    /// read, not "run `azctl secrets init`", which is what sends a person into N-1.
    #[test]
    fn x_ar3_n1_a_decryption_says_the_keychain_could_not_be_read_not_that_no_identity_is_stored() {
        use super::super::keychain::tests::{run_with, Counting, LOCKED};
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
        let mut cfg = CtlConfig::default();
        init(&mut cfg, true).expect("secrets init");
        set(&cfg, "trial/cloudflare.token", "a-token").expect("secrets set");
        store.lock_up(true);
        let e = get(&cfg, "trial/cloudflare.token").expect_err("the identity cannot be read");
        let said = format!("{e:#}");
        assert!(said.contains(LOCKED), "{said}");
        assert!(!said.contains("secrets init"), "{said}");
        assert_eq!(
            super::super::out::kind_of(&e),
            super::super::out::FAILED,
            "{said}"
        );
        store.lock_up(false);
        assert_eq!(get(&cfg, "trial/cloudflare.token").unwrap(), "a-token");
        // a keychain that holds no identity at all is the other answer
        let empty = std::sync::Arc::new(Counting::default());
        let (_run2, _entered2) = crate::ctx::begin(run_with(&empty, dir.path()));
        let e = get(&cfg, "trial/cloudflare.token").expect_err("no identity here");
        assert_eq!(
            super::super::out::kind_of(&e),
            super::super::out::NOT_CONFIGURED
        );
        assert!(format!("{e:#}").contains("secrets init"), "{e:#}");
    }

    /// X-DELTA-OPS-CMD-3: `secrets init` stored the new age identity before every step that can
    /// refuse, and the recovery key existed only in the `Ok` value. Here the repo is not configured
    /// (a fresh computer, no `--local`): the identity is stored, the repo refuses, and the key was
    /// gone - the next `secrets init --local` answered "the keychain holds the identity already"
    /// with no key. Now the refusal says what was kept and the next run hands the key out.
    #[test]
    fn x_delta_ops_cmd_3_a_refusal_after_the_identity_is_stored_hands_the_key_out_at_the_next_init()
    {
        use super::super::keychain::tests::{run_with, Counting};
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
        let mut cfg = CtlConfig::default();
        let e = init(&mut cfg, false).expect_err("no secrets repo and not --local");
        assert_eq!(
            super::super::out::kind_of(&e),
            super::super::out::NOT_CONFIGURED,
            "the refusal keeps its kind: {e:#}"
        );
        let stored = store
            .held(IDENTITY_SECRET)
            .expect("the identity is kept before the step that refused");
        assert!(
            store.held(RECOVERY_PENDING).is_some(),
            "the key is noted as not handed over"
        );
        let body = super::super::out::error_body(&e).error;
        assert!(
            body.completed.iter().any(|c| c.contains("recovery key")),
            "the refusal says what was kept: {:?}",
            body.completed
        );
        assert_eq!(body.next.as_deref(), Some("azctl secrets init"));
        assert!(
            !format!("{e:#}").contains(stored.trim()),
            "the refusal carries no key"
        );

        let later = init(&mut cfg, true).expect("secrets init --local after the refusal");
        let key = later
            .recovery
            .as_ref()
            .expect("X-DELTA-OPS-CMD-3: the recovery key was thrown away with the refusal");
        assert_eq!(
            key.expose(),
            stored.trim(),
            "it is the stored identity's key"
        );
        // not handed over yet (nobody confirmed it): handed out again
        let again = init(&mut cfg, true).expect("again");
        assert!(
            again.recovery.is_some(),
            "the key stays until it was handed over"
        );
        recovery_handed_over().expect("the note goes");
        assert!(store.held(RECOVERY_PENDING).is_none());
        let last = init(&mut cfg, true).expect("after the hand-over");
        assert!(last.recovery.is_none(), "handed over: not shown again");
        assert_eq!(last.public_key, later.public_key);
    }

    /// X-DELTA-OPS-CMD-3, the typed call: the window gets the key in the answer and the next call
    /// does not hand it out again; a window that was refused (no repo) gets it with the next
    /// answer that works.
    #[test]
    fn x_delta_ops_cmd_3_the_typed_call_hands_the_key_out_once_after_a_refusal() {
        use super::super::keychain::tests::{run_with, Counting};
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let f = super::super::api::secrets_init(run_with(&store, dir.path()), Some("trial"), false)
            .expect_err("no secrets repo");
        assert_eq!(f.kind, super::super::api::kinds::NOT_CONFIGURED, "{f:?}");
        assert!(
            !f.completed.is_empty(),
            "the window is told what was kept: {f:?}"
        );
        let ok = super::super::api::secrets_init(run_with(&store, dir.path()), Some("trial"), true)
            .expect("local");
        assert!(
            ok.recovery.is_some(),
            "the key reaches the window with the first answer"
        );
        let next =
            super::super::api::secrets_init(run_with(&store, dir.path()), Some("trial"), true)
                .expect("again");
        assert!(next.recovery.is_none(), "the answer was the hand-over");
    }

    /// X-DELTA-OPS-CMD-3: a stop between the note and the identity (the note is written first)
    /// leaves a note and no identity; the next run makes the identity and hands its key out, the
    /// note is not an identity.
    #[test]
    fn x_delta_ops_cmd_3_a_note_without_an_identity_is_a_keychain_without_one() {
        use super::super::keychain::tests::{run_with, Counting};
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        super::super::keychain::KeyStore::set(&*store, RECOVERY_PENDING, "1").unwrap();
        let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
        let mut cfg = CtlConfig::default();
        let done = init(&mut cfg, true).expect("secrets init --local");
        assert!(done.recovery.is_some());
        assert!(store.held(IDENTITY_SECRET).is_some());
    }

    /// X-DELTA-OPS-CMD-3: the note is written BEFORE the identity. A keychain that took the note
    /// and not the identity leaves a note and no identity (a keychain without one); one that
    /// would take the identity first and fail on the note would leave an identity whose key is
    /// never handed out.
    #[test]
    fn x_delta_ops_cmd_3_the_note_is_written_before_the_identity() {
        use super::super::keychain::tests::{run_with, Counting, REFUSED_WRITE};
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
        let mut cfg = CtlConfig::default();
        store.refuse_writes_of(Some(IDENTITY_SECRET));
        let e = init(&mut cfg, true).expect_err("the keychain takes no identity");
        assert!(format!("{e:#}").contains(REFUSED_WRITE), "{e:#}");
        assert!(store.held(IDENTITY_SECRET).is_none());
        assert!(
            store.held(RECOVERY_PENDING).is_some(),
            "the note comes first: an identity stored without it would never be handed out"
        );
        store.refuse_writes_of(None);
        let done = init(&mut cfg, true).expect("the keychain takes it now");
        assert!(done.recovery.is_some());
    }

    /// X-DELTA-OPS-CMD-3: a keychain that cannot say whether the key was handed over stops the init
    /// and its plan, with the reason: a guess either loses the key or shows it for nothing.
    #[test]
    fn x_delta_ops_cmd_3_a_note_that_cannot_be_read_stops_the_init_and_the_plan() {
        use super::super::keychain::tests::{run_with, Counting, LOCKED};
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
        let mut cfg = CtlConfig::default();
        init(&mut cfg, true).expect("secrets init --local");
        recovery_handed_over().expect("handed over");
        let writes = store.writes();
        store.lock_up_item(Some(RECOVERY_PENDING));
        let e = init(&mut cfg, true).expect_err("the note cannot be read");
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
        let e = init_plan(&cfg, true).expect_err("the plan cannot say either");
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
        assert_eq!(store.writes(), writes, "nothing was written");
        store.lock_up_item(None);
        assert!(init(&mut cfg, true).unwrap().recovery.is_none());
    }

    /// The plan of an init that has a key to hand out says so.
    #[test]
    fn x_delta_ops_cmd_3_the_plan_names_a_recovery_key_that_is_still_to_be_handed_over() {
        use super::super::keychain::tests::{run_with, Counting};
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
        let mut cfg = CtlConfig::default();
        init(&mut cfg, true).expect("secrets init --local");
        let plan = init_plan(&cfg, true).expect("plan");
        assert!(
            plan.steps
                .iter()
                .any(|s| s.contains("private key of that identity")),
            "{:?}",
            plan.steps
        );
        recovery_handed_over().unwrap();
        let plan = init_plan(&cfg, true).expect("plan");
        assert!(
            !plan
                .steps
                .iter()
                .any(|s| s.contains("private key of that identity")),
            "{:?}",
            plan.steps
        );
    }

    /// REVIEW28 C6-20: `secrets::set` wrote over a value another computer had set meanwhile (the
    /// local clone was behind and `set` pulls); `set_if_absent` reads the file after the pull and
    /// writes only where nothing is stored.
    #[test]
    fn c6_20_set_if_absent_writes_only_where_nothing_is_stored() {
        use super::super::keychain::tests::{run_with, Counting};
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
        let mut cfg = CtlConfig::default();
        init(&mut cfg, true).expect("secrets init --local");
        let path = "trial/token-server.cash_key";
        // the template holds the key empty: that is nothing stored
        assert_eq!(get(&cfg, path).unwrap(), "");
        assert!(set_if_absent(&cfg, path, "first").unwrap());
        assert_eq!(get(&cfg, path).unwrap(), "first");
        assert!(
            !set_if_absent(&cfg, path, "second").unwrap(),
            "C6-20: a stored value was written over"
        );
        assert_eq!(get(&cfg, path).unwrap(), "first");
        // a file or a folder that is not there yet is made
        assert!(set_if_absent(&cfg, "fresh/provider-x.user", "suite").unwrap());
        assert_eq!(get(&cfg, "fresh/provider-x.user").unwrap(), "suite");
        // set still replaces
        set(&cfg, path, "third").unwrap();
        assert_eq!(get(&cfg, path).unwrap(), "third");
    }

    /// AR3-2 N-4 (`secrets.rs:1195`): `secrets status` took a `master_generations` that did not
    /// read for "no generations", and showed the chain empty. A table that is there and does not
    /// read stops the status, and so does a database that lacks it (X-AR3-N6).
    #[test]
    fn x_ar3_n4_secrets_status_stops_when_master_generations_cannot_be_read() {
        let dir = tempfile::tempdir().unwrap();
        super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
            ctl.apply_schema().await.unwrap();
            // the table is there and cannot be read (an integer overflow at the first row)
            for sql in [
                "drop table master_generations",
                "create view master_generations as select abs(-9223372036854775807 - 1) as gen",
            ] {
                ctl.client.execute(sql, vec![]).await.unwrap();
            }
            crate::ctx::set_var("AZLIN_TURSO_URL", &ctl.url);
            let e = status_doc(&CtlConfig::default(), "trial")
                .await
                .expect_err("N-4: the generations that did not read were shown as none");
            assert!(format!("{e:#}").contains("overflow"), "{e:#}");
        });
    }

    /// A trial store with its identity in `store`, and the issuer keys of 2025 in it.
    const OLD_KEYS: &str = r#"{"6TB/2025":"OLD-PEM"}"#;

    fn store_with_old_keys(
        dir: &Path,
        store: &std::sync::Arc<super::super::keychain::tests::Counting>,
    ) -> (CtlConfig, crate::ctx::Entered) {
        let (_run, entered) =
            crate::ctx::begin(super::super::keychain::tests::run_with(store, dir));
        let mut cfg = CtlConfig::default();
        init(&mut cfg, true).expect("secrets init --local");
        recovery_handed_over().expect("handed over");
        set(&cfg, "trial/token-server.issuer_keys", OLD_KEYS).expect("the 2025 keys");
        (cfg, entered)
    }

    fn stored_keys(cfg: &CtlConfig) -> serde_json::Map<String, Value> {
        let text = get(cfg, "trial/token-server.issuer_keys").expect("the stored map");
        match serde_json::from_str::<Value>(&text).expect("JSON") {
            Value::Object(m) => m,
            other => panic!("not an object: {other}"),
        }
    }

    /// X-DELTA-OPS-CMD-4, scenario b: the read of the stored issuer keys failed once (a cancelled
    /// prompt on the age identity) and the one inside the write worked. `issuer-keys` took the
    /// failure for "none yet", made every tier of the year again and wrote that map over the file:
    /// the earlier years' private keys were gone from the store's HEAD. Now the failed read stops
    /// the run, before a key is made.
    #[tokio::test]
    async fn x_delta_ops_cmd_4_a_stored_map_that_did_not_read_is_not_none_yet() {
        use super::super::keychain::tests::{Counting, LOCKED};
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (cfg, _entered) = store_with_old_keys(dir.path(), &store);
        let file = file_path(&clone_dir(&cfg), "trial/token-server.yaml");
        let before = std::fs::read(&file).unwrap();
        store.fail_next_reads(1);
        let e = issuer_keys_with(&cfg, "trial", Some(2026), false, &|| {
            panic!("a key was made on a map that did not read")
        })
        .await
        .expect_err("X-DELTA-OPS-CMD-4: a failed read was taken for none yet");
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
        assert_eq!(super::super::out::kind_of(&e), super::super::out::FAILED);
        assert_eq!(
            std::fs::read(&file).unwrap(),
            before,
            "the stored file was written over"
        );
        // the plan stops the same way: it must not say "every tier is new" for a map it could not read
        store.fail_next_reads(1);
        issuer_keys_with(&cfg, "trial", Some(2026), true, &|| unreachable!())
            .await
            .expect_err("the plan on a map that did not read");
        // and the read works again
        let a = issuer_keys_with(&cfg, "trial", Some(2026), true, &|| unreachable!())
            .await
            .expect("the plan");
        assert!(a.dry_run && !a.steps.is_empty());
        assert!(stored_keys(&cfg).contains_key("6TB/2025"));
    }

    /// X-DELTA-OPS-CMD-4, scenario a: a key another computer stored while this run made its own
    /// (the clone was behind, or the other computer pushed in between). The write used to put this
    /// run's whole map over the file, the other computer's key gone; it now adds only the ids the
    /// file lacks when it is written.
    #[tokio::test]
    async fn x_delta_ops_cmd_4_the_write_adds_only_ids_the_stored_file_lacks() {
        use super::super::keychain::tests::Counting;
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (cfg, _entered) = store_with_old_keys(dir.path(), &store);
        let tiers = azlin_token::tiers::known_tier_ids();
        let theirs = format!("{}/2026", tiers[0]);
        let made = std::cell::Cell::new(0usize);
        let make = || {
            if made.get() == 0 {
                // the other computer's run lands while this one makes its keys
                let other = json!({"6TB/2025": "OLD-PEM", theirs.as_str(): "THEIR-PEM"});
                set(&cfg, "trial/token-server.issuer_keys", &other.to_string())?;
            }
            made.set(made.get() + 1);
            Ok(format!("NEW-PEM-{}", made.get()))
        };
        let a = issuer_keys_with(&cfg, "trial", Some(2026), false, &make)
            .await
            .expect("issuer-keys");
        let now = stored_keys(&cfg);
        assert_eq!(now["6TB/2025"], "OLD-PEM", "an earlier year's key is gone");
        assert_eq!(
            now[theirs.as_str()],
            "THEIR-PEM",
            "X-DELTA-OPS-CMD-4: the key another computer stored was written over"
        );
        for t in &tiers[1..] {
            let id = format!("{t}/2026");
            assert!(
                now.get(&id)
                    .and_then(Value::as_str)
                    .is_some_and(|k| k.starts_with("NEW-PEM")),
                "{id} was not stored: {now:?}"
            );
        }
        let new = a.result["new"].as_array().expect("new");
        assert!(
            !new.iter().any(|n| n == theirs.as_str()),
            "the key that stayed is not reported as new: {new:?}"
        );
        assert_eq!(new.len(), tiers.len() - 1);
    }

    /// X-DELTA-OPS-CMD-4: nothing to add writes nothing (it used to re-encrypt and commit the file
    /// it found complete).
    #[tokio::test]
    async fn x_delta_ops_cmd_4_a_year_that_is_complete_writes_nothing() {
        use super::super::keychain::tests::Counting;
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (cfg, _entered) = store_with_old_keys(dir.path(), &store);
        let tiers = azlin_token::tiers::known_tier_ids();
        let all: serde_json::Map<String, Value> = tiers
            .iter()
            .map(|t| (format!("{t}/2026"), json!("HAVE-PEM")))
            .collect();
        set(
            &cfg,
            "trial/token-server.issuer_keys",
            &Value::Object(all).to_string(),
        )
        .unwrap();
        let file = file_path(&clone_dir(&cfg), "trial/token-server.yaml");
        let before = std::fs::read(&file).unwrap();
        let a = issuer_keys_with(&cfg, "trial", Some(2026), false, &|| {
            panic!("a key was made for a year that is complete")
        })
        .await
        .expect("issuer-keys");
        assert!(
            a.warnings.iter().any(|w| w.contains("already")),
            "{:?}",
            a.warnings
        );
        assert_eq!(
            std::fs::read(&file).unwrap(),
            before,
            "the complete file was rewritten"
        );
    }

    /// X-DELTA-OPS-CMD-4: a stored value that is no JSON object is not replaced either.
    #[tokio::test]
    async fn x_delta_ops_cmd_4_a_stored_value_that_is_no_map_is_kept() {
        use super::super::keychain::tests::Counting;
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (cfg, _entered) = store_with_old_keys(dir.path(), &store);
        set(&cfg, "trial/token-server.issuer_keys", "[1, 2]").unwrap();
        let e = issuer_keys_with(&cfg, "trial", Some(2026), false, &|| Ok("PEM".into()))
            .await
            .expect_err("a list is no map of keys");
        assert!(format!("{e:#}").contains("JSON"), "{e:#}");
        assert_eq!(
            get(&cfg, "trial/token-server.issuer_keys").unwrap(),
            "[1, 2]"
        );
    }

    /// `read` tells a secret that is not stored from one that did not read.
    #[test]
    fn x_delta_ops_cmd_4_read_tells_not_stored_from_not_read() {
        use super::super::keychain::tests::{Counting, LOCKED};
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (cfg, _entered) = store_with_old_keys(dir.path(), &store);
        let found = |p: &str| matches!(read(&cfg, p), keychain::Read::Found(_));
        assert!(found("trial/token-server.issuer_keys"));
        // not stored: an empty value, a key the file does not name, a file that is not there
        assert!(matches!(
            read(&cfg, "trial/token-server.cash_key"),
            keychain::Read::Absent
        ));
        assert!(matches!(
            read(&cfg, "trial/token-server.no_such_key"),
            keychain::Read::Absent
        ));
        assert!(matches!(
            read(&cfg, "trial/no-such-file.key"),
            keychain::Read::Absent
        ));
        // not read: the identity cannot be had
        store.lock_up(true);
        match read(&cfg, "trial/token-server.issuer_keys") {
            keychain::Read::Failed(why) => assert!(why.contains(LOCKED), "{why}"),
            other => panic!("a store that did not open was read as {other:?}"),
        }
        // a name that is no path is a failure, never "absent"
        assert!(matches!(read(&cfg, "nodots"), keychain::Read::Failed(_)));
    }

    /// X-DELTA-OPS-CMD-4, -5: a secret that is made only when none is stored is not made on a
    /// copy that could not be brought up to date with its remote. `set` goes on offline.
    #[test]
    fn x_delta_ops_cmd_4_a_creator_refuses_when_the_store_cannot_be_brought_up_to_date() {
        use super::super::keychain::tests::Counting;
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (mut cfg, _entered) = store_with_old_keys(dir.path(), &store);
        // a remote that cannot be reached, and no git program to ask it
        cfg.secrets.repo = Some("https://git.example.invalid/secrets.git".into());
        let file = file_path(&clone_dir(&cfg), "trial/offsite.yaml");
        let e = set_if_absent(&cfg, "trial/offsite.key", "KEY")
            .expect_err("a creator on a copy that may be behind");
        assert!(format!("{e:#}").contains("brought up to date"), "{e:#}");
        assert_eq!(super::super::out::kind_of(&e), super::super::out::FAILED);
        assert!(
            !file.exists(),
            "the key was stored on a copy that may be behind"
        );
        let e = update_required(&cfg, "trial/token-server.issuer_keys", |_| {
            Ok(Some("{}".into()))
        })
        .expect_err("update_required refuses too");
        assert!(format!("{e:#}").contains("brought up to date"), "{e:#}");
        assert_eq!(
            get(&cfg, "trial/token-server.issuer_keys").unwrap(),
            OLD_KEYS
        );
        // the plain set still works offline, as the store always has
        set(&cfg, "trial/offsite.key", "KEY").expect("set works from the local copy");
        assert_eq!(get(&cfg, "trial/offsite.key").unwrap(), "KEY");
    }

    // ---- the recipients of the repo and of the servers' export (REVIEW28 B4-8) ------------------

    /// This computer's own recipient: the public half of the identity in `store`.
    fn own_recipient(store: &super::super::keychain::tests::Counting) -> String {
        let held = store.held(IDENTITY_SECRET).expect("the identity");
        Identity::parse(&held).expect("an identity").public()
    }

    fn recipients_now(cfg: &CtlConfig) -> Vec<String> {
        recipient_lines(&clone_dir(cfg)).expect("the repo's recipients")
    }

    /// B4-8: a recipient added to the repo opens the files, and `remove-recipient` takes it out
    /// again: the files are encrypted for the rest alone (the removed key no longer opens what is
    /// written now), and the row the servers read is the repo's set after each change.
    #[test]
    fn b4_8_remove_recipient_encrypts_for_the_rest_and_the_row_is_the_repos_set() {
        use super::super::keychain::tests::Counting;
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (cfg, _entered) = store_with_old_keys(dir.path(), &store);
        let own = own_recipient(&store);
        let other = Identity::generate();
        let file = file_path(&clone_dir(&cfg), "trial/token-server.yaml");
        add_recipient(&cfg, &other.public()).expect("add");
        assert_eq!(recipients_now(&cfg), vec![own.clone(), other.public()]);
        assert_eq!(
            recipients_row(&clone_dir(&cfg)).unwrap(),
            format!("{own},{}", other.public()),
            "the row is the repo's set, in its order"
        );
        let opened =
            decrypt_with(&other, &std::fs::read(&file).unwrap()).expect("the new key opens");
        assert!(String::from_utf8_lossy(&opened).contains("OLD-PEM"));
        remove_recipient(&cfg, &other.public()).expect("remove");
        assert_eq!(recipients_now(&cfg), vec![own.clone()]);
        assert_eq!(recipients_row(&clone_dir(&cfg)).unwrap(), own);
        assert!(
            decrypt_with(&other, &std::fs::read(&file).unwrap()).is_err(),
            "the removed key opens what was written after its removal"
        );
        assert_eq!(
            get(&cfg, "trial/token-server.issuer_keys").unwrap(),
            OLD_KEYS
        );
    }

    /// B4-8: `remove-recipient` refuses what locks someone out for good - a key that is not a
    /// recipient, the last recipient, this computer's own key - and a repo with a file that does not
    /// open; each leaves the recipients and every file as they were.
    #[test]
    fn b4_8_remove_recipient_refuses_what_would_lock_someone_out() {
        use super::super::keychain::tests::Counting;
        use super::super::out::{kind_of, NOT_FOUND, REFUSED};
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (cfg, _entered) = store_with_old_keys(dir.path(), &store);
        let own = own_recipient(&store);
        let repo = clone_dir(&cfg);
        let file = file_path(&repo, "trial/token-server.yaml");
        let snapshot = || {
            (
                std::fs::read(repo.join(".age-recipients")).unwrap(),
                std::fs::read(&file).unwrap(),
            )
        };
        let before = snapshot();
        // not a recipient
        let stranger = Identity::generate().public();
        let e = remove_recipient(&cfg, &stranger).expect_err("not a recipient");
        assert_eq!(kind_of(&e), NOT_FOUND, "{e:#}");
        // not a key at all
        assert!(remove_recipient(&cfg, "age1notakey").is_err());
        // the last recipient
        let e = remove_recipient(&cfg, &own).expect_err("the last recipient");
        assert_eq!(kind_of(&e), REFUSED, "{e:#}");
        assert!(format!("{e:#}").contains("last recipient"), "{e:#}");
        assert_eq!(snapshot(), before, "refusals change nothing");
        // this computer's own key, while another recipient stays
        let other = Identity::generate();
        add_recipient(&cfg, &other.public()).unwrap();
        let before = snapshot();
        let e = remove_recipient(&cfg, &own).expect_err("this computer's own key");
        assert_eq!(kind_of(&e), REFUSED, "{e:#}");
        assert!(format!("{e:#}").contains("own key"), "{e:#}");
        assert_eq!(snapshot(), before);
        // a file that does not open: nothing is written
        let broken = repo.join("trial").join("broken.age");
        std::fs::write(&broken, b"not an age file").unwrap();
        let e = remove_recipient(&cfg, &other.public()).expect_err("a file that does not open");
        assert!(format!("{e:#}").contains("nothing was changed"), "{e:#}");
        assert_eq!(snapshot(), before, "the recipients file is not rewritten");
    }

    /// A repo from before the strong form, with two computers: each changes its identity once. In
    /// between both open everything; at the end the files are sealed to the strong keys alone, and
    /// each computer still opens what was made before.
    #[test]
    fn two_computers_change_their_identities_one_after_the_other() {
        use super::super::keychain::tests::{run_with, Counting};
        let shared = tempfile::tempdir().unwrap();
        let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let ages: Vec<age::x25519::Identity> =
            (0..2).map(|_| age::x25519::Identity::generate()).collect();
        let stores: Vec<std::sync::Arc<Counting>> = (0..2).map(|_| Default::default()).collect();
        let repo = shared.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        init_repo(&repo).unwrap();
        let mut cfg = CtlConfig::default();
        cfg.secrets.repo = Some(repo.display().to_string());
        for ((dir, store), id) in [&one, &two].iter().zip(&stores).zip(&ages) {
            let (_run, _in) = crate::ctx::begin(run_with(store, dir.path()));
            keychain::put(
                IDENTITY_SECRET,
                "the identity",
                id.to_string().expose_secret(),
            )
            .unwrap();
        }
        for id in &ages {
            let rec = repo.join(".age-recipients");
            let was = existing_recipients(&rec).unwrap();
            std::fs::write(&rec, format!("{was}{}\n", id.to_public())).unwrap();
        }
        let file = file_path(&repo, "trial/cloudflare.yaml");
        {
            let (_run, _in) = crate::ctx::begin(run_with(&stores[0], one.path()));
            lay_out(&repo, &ages[0].to_public().to_string()).unwrap();
            set(&cfg, "trial/cloudflare.token", "a-token").unwrap();
        }
        let first = std::fs::read(&file).unwrap();
        assert!(first.starts_with(b"-----BEGIN AGE"));

        let change = |n: usize, dir: &Path| {
            let (_run, _in) = crate::ctx::begin(run_with(&stores[n], dir));
            // the plan changes nothing
            let held = stores[n].held(IDENTITY_SECRET);
            let (plan, none) = rotate_identity(&cfg, true, true).unwrap();
            assert!(plan.dry_run && none.is_none());
            assert_eq!(stores[n].held(IDENTITY_SECRET), held);
            let (a, key) = rotate_identity(&cfg, true, false).unwrap();
            let key = key.expect("the new key is handed out to keep on paper");
            assert_eq!(key.expose(), stores[n].held(IDENTITY_SECRET).unwrap());
            recovery_handed_over().unwrap();
            assert_eq!(get(&cfg, "trial/cloudflare.token").unwrap(), "a-token");
            // what was made before still opens here
            assert!(decrypt(&first).is_ok());
            a
        };
        let a = change(0, one.path());
        assert_eq!(a.result["strong_files"], false);
        assert!(std::fs::read(&file).unwrap().starts_with(b"-----BEGIN AGE"));
        {
            let (_run, _in) = crate::ctx::begin(run_with(&stores[1], two.path()));
            assert_eq!(get(&cfg, "trial/cloudflare.token").unwrap(), "a-token");
        }
        let b = change(1, two.path());
        assert_eq!(b.result["strong_files"], true);
        let sealed = std::fs::read(&file).unwrap();
        assert!(azlin_proto::sealed_file::is_sealed_file(&sealed));
        for id in &ages {
            assert!(decrypt_with(id, &sealed).is_err(), "no age key opens it");
        }
        let lines = recipient_lines(&repo).unwrap();
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|l| !l.contains("age1")), "{lines:?}");
        // the first computer again: it opens, and the change has nothing left to do
        let (_run, _in) = crate::ctx::begin(run_with(&stores[0], one.path()));
        assert_eq!(get(&cfg, "trial/cloudflare.token").unwrap(), "a-token");
        let held = stores[0].held(IDENTITY_SECRET);
        let (again, none) = rotate_identity(&cfg, true, false).unwrap();
        assert!(again.done && none.is_none(), "no second key is made");
        assert_eq!(stores[0].held(IDENTITY_SECRET), held);
    }

    /// A strong key beside a computer that has only an age key: no file would open for both.
    #[test]
    fn a_new_strong_recipient_waits_until_the_others_have_changed() {
        let repo = tempfile::tempdir().unwrap();
        let older = age::x25519::Identity::generate().to_public().to_string();
        lay_out(repo.path(), &older).unwrap();
        let before = std::fs::read(repo.path().join(".age-recipients")).unwrap();
        let e = lay_out(repo.path(), &Identity::generate().public()).unwrap_err();
        assert!(e.to_string().contains("rotate identity"), "{e}");
        assert_eq!(
            std::fs::read(repo.path().join(".age-recipients")).unwrap(),
            before
        );
    }

    /// B4-8: the row is built from a repo that names recipients, each as a node checks it.
    #[test]
    fn b4_8_the_row_needs_recipients_that_parse() {
        let repo = tempfile::tempdir().unwrap();
        let rec = repo.path().join(".age-recipients");
        std::fs::write(&rec, "").unwrap();
        let e = recipients_row(repo.path()).expect_err("no recipient");
        assert!(format!("{e:#}").contains("no recipient"), "{e:#}");
        let id = age::x25519::Identity::generate().to_public().to_string();
        std::fs::write(&rec, format!("# the owner\n{id}\n\n")).unwrap();
        assert_eq!(recipients_row(repo.path()).unwrap(), id);
        std::fs::write(&rec, format!("{id}\nage1notakey\n")).unwrap();
        assert!(recipients_row(repo.path()).is_err());
    }

    // ---- X-DELTA-OPS-CMD-23: a push that skipped a secret is not a whole run -------------------------

    /// `secrets push` said "(skipped)" for each secret the store holds no value for and ended
    /// `Ok(())` with no document and exit 0. The shared helper returns what it sent and what it
    /// skipped; the document says so, a plan only warns (exit 0), a run that skipped a secret is
    /// degraded (exit 1), and one that sent them all is not. Through `push` itself, on a store with
    /// two of the token server's secrets in it.
    #[tokio::test]
    async fn x_delta_ops_cmd_23_a_push_says_what_it_sent_and_what_it_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let (_run, _entered) = crate::ctx::begin(run_without_programs(dir.path()));
        let mut cfg = CtlConfig::default();
        init(&mut cfg, true).expect("secrets init --local");
        set(&cfg, "trial/token-server.control_token", "ct_1").unwrap();
        set(&cfg, "trial/token-server.webhook_secret", "whsec_1").unwrap();
        let target = push_target("token-server").unwrap();
        let pushed = push(&cfg, "trial", target, true).await.expect("a plan");
        assert_eq!(pushed.sent, ["CONTROL_TOKEN", "WEBHOOK_SECRET"]);
        assert_eq!(pushed.file, "token-server");
        for var in ["TOKEN_MASTER", "CONTROL_URL", "PROVIDER_STRIPE_SECRET_KEY"] {
            assert!(
                pushed.skipped.iter().any(|v| v == var),
                "{var}: {:?}",
                pushed.skipped
            );
        }
        assert!(!pushed.whole());
        assert_eq!(
            pushed.sent.len() + pushed.skipped.len(),
            TOKEN_SERVER_SECRETS.len(),
            "every secret of the target is sent or skipped"
        );
        // a push that covered everything is whole, and exits 0
        let all = Pushed {
            skipped: Vec::new(),
            ..pushed.clone()
        };
        assert!(all.whole());
        let a = all.action("trial", false);
        assert!(a.done && a.warnings.is_empty(), "{a:?}");
        assert!(!crate::ctl::out::degraded());
        assert_eq!(crate::ctl::out::exit_for(0), 0);
        // the plan of one that skips warns, once, with the names, and exits 0
        let plan = pushed.action("trial", true);
        assert!(plan.dry_run && !plan.done, "{plan:?}");
        assert_eq!(plan.steps, ["send CONTROL_TOKEN", "send WEBHOOK_SECRET"]);
        assert_eq!(plan.warnings.len(), 1, "{:?}", plan.warnings);
        assert!(
            plan.warnings[0].contains("TOKEN_MASTER") && plan.warnings[0].contains("not sent"),
            "{:?}",
            plan.warnings
        );
        assert!(
            !crate::ctl::out::degraded(),
            "a plan that skips is no failure"
        );
        // the run that skipped them finished, not whole: exit 1
        let run = pushed.action("trial", false);
        assert!(run.done && run.degraded, "{run:?}");
        assert_eq!(run.warnings, plan.warnings);
        assert!(crate::ctl::out::degraded());
        assert_eq!(crate::ctl::out::exit_for(0), 1);
    }

    /// The command line: `secrets push --json --dry-run` answers with the action document (the
    /// row said it does and the arm printed `{"exit":0}`), its steps the secrets it would send and
    /// its warning the ones the store holds no value for; the plan exits 0.
    #[test]
    fn x_delta_ops_cmd_23_secrets_push_answers_with_an_action_document() {
        let dir = tempfile::tempdir().unwrap();
        let run = |args: &[&str]| {
            let (stdout, stderr) = (Captured::default(), Captured::default());
            let empty = dir.path().join("no-programs");
            std::fs::create_dir_all(&empty).unwrap();
            let io = crate::Io::new(stdout.clone(), stderr.clone())
                .with_var("AZLIN_CONFIG_DIR", dir.path().join("config"))
                .with_var("AZLIN_KEYCHAIN", "file")
                .with_var("AZLIN_KEYCHAIN_PASSPHRASE", "a passphrase of the test")
                .with_var("PATH", empty);
            let argv: Vec<String> = std::iter::once("ctl")
                .chain(args.iter().copied())
                .map(String::from)
                .collect();
            (crate::run(argv, io), stdout.text(), stderr.text())
        };
        let (code, out, err) = run(&["--env", "trial", "secrets", "init", "--local"]);
        assert_eq!(code, 0, "{out} {err}");
        let (code, out, err) = run(&[
            "--env",
            "trial",
            "secrets",
            "set",
            "trial/token-server.webhook_secret",
            "whsec_1",
        ]);
        assert_eq!(code, 0, "{out} {err}");
        let (code, out, err) = run(&[
            "--env",
            "trial",
            "--json",
            "secrets",
            "push",
            "token-server",
            "--dry-run",
        ]);
        assert_eq!(code, 0, "a plan exits 0: {out} {err}");
        let doc: serde_json::Value = serde_json::from_str(out.trim())
            .unwrap_or_else(|e| panic!("one document on stdout ({e}): {out:?}"));
        assert_eq!(doc["action"], "secrets push", "{doc}");
        assert_eq!(doc["dry_run"], true, "{doc}");
        assert_eq!(
            doc["steps"],
            serde_json::json!(["send WEBHOOK_SECRET"]),
            "{doc}"
        );
        let warning = doc["warnings"][0].as_str().unwrap_or_default();
        assert!(
            warning.contains("TOKEN_MASTER") && warning.contains("not sent"),
            "{doc}"
        );
        assert!(!out.contains("whsec_1"), "never a value: {out}");
    }

    /// ARCH29 C4 (W4b): `recovery_handed_over` removes the note through the proof of what it read: a
    /// keychain that cannot read it keeps the note (the key is handed out again), where the blind
    /// delete removed it whatever the keychain said.
    #[test]
    fn arch29_c4_the_recovery_note_is_removed_only_after_it_was_read() {
        use super::super::keychain::tests::{run_with, Counting, LOCKED};
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(Counting::default());
        let (_run, _entered) = crate::ctx::begin(run_with(&store, dir.path()));
        let mut cfg = CtlConfig::default();
        init(&mut cfg, true).expect("a new identity and its note");
        assert!(store.held(RECOVERY_PENDING).is_some(), "the note is kept");
        store.lock_up_item(Some(RECOVERY_PENDING));
        let e = recovery_handed_over().expect_err("the note did not read");
        assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
        assert!(
            store.held(RECOVERY_PENDING).is_some(),
            "the note stays, so the key is handed out again"
        );
        store.lock_up_item(None);
        recovery_handed_over().expect("handed over");
        assert!(store.held(RECOVERY_PENDING).is_none());
    }
}
