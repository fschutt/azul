//! The decisions about the runners as a signed settings document, and the check a runner makes of
//! a job against it.
//!
//! The app writes the document into the team's drive folder. A runner reads it, takes the
//! signature first, and refuses a job that does not match. The app never sends a secret to a
//! runner by itself: a secret goes for one job, and only to a runner whose document lists the
//! secret's NAME. The document holds names, never values.
//!
//! The signature is made and checked by `azlin-crypto`, by role: this module names a domain and
//! a message, and takes the policy and the keys from its caller. The suite is the one of the
//! keys; the policy decides which suites are written and accepted. An unknown suite is a refusal
//! with its number, never skipped.
//!
//! The file is a [`SignedSettings`]: a plain header (kind `File`, no secret in it), the document
//! as base64 (so that the signed bytes are exactly the bytes in the file), and the signature
//! sets, each in the binary form of `azlin-crypto`. A stronger set later goes beside the first.

use azul_crypto::{
    policy::Policy,
    rng::Rng,
    sig::{self, KeyDirectory, Reason, SigSet, SigningKeys, Verdict},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

use crate::{
    admin_model::Workspace,
    record::{Header, Kind},
    runners::Duty,
    words::{Outcome, Words},
};

/// The layout version of the settings document.
pub const SETTINGS_FMT: u8 = 1;

/// The domain the signature is made under: it keeps a signature of this document from being used
/// for anything else.
pub const SETTINGS_DOMAIN: &str = "azlin-runner-settings-v1";

/// The most bytes of a document a runner reads: 1 MiB. A workspace at its caps stays far below.
pub const MAX_SETTINGS_BYTES: usize = 1024 * 1024;

/// What one runner is told: the same switches as the screens, with names in place of ids.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunnerRules {
    /// The id of the server that is the runner.
    pub runner: String,
    /// Its address.
    pub host: String,
    /// What it may do.
    pub duties: Vec<Duty>,
    /// The names of the secrets it may see. Never their values.
    pub secrets: Vec<String>,
    /// The names of the agents that may send runs here.
    pub agents: Vec<String>,
    /// Whether the team's computers may send heavy runs here.
    pub team_offload: bool,
    /// Whether it takes part in confidential compute.
    pub compute: bool,
    /// Whether compute runs only while it is idle.
    pub compute_idle_only: bool,
}

/// The whole document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsDoc {
    /// The layout version ([`SETTINGS_FMT`]).
    pub fmt_ver: u8,
    /// The revision of the runners' side of the workspace: a runner takes the newest.
    pub rev: u64,
    /// One entry per runner, by id.
    pub runners: Vec<RunnerRules>,
}

/// The file in the drive folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedSettings {
    /// The header every record starts with.
    pub header: Header,
    /// The document, in base64.
    pub document: String,
    /// The signature sets over the document, each in base64.
    pub signatures: Vec<String>,
}

/// The document of the workspace as it stands: every runner, with names.
#[must_use]
pub fn settings_doc(ws: &Workspace) -> SettingsDoc {
    let mut runners: Vec<RunnerRules> = ws
        .runner_servers()
        .into_iter()
        .map(|server| {
            let setting = ws.runners.setting(&server.id);
            let mut secrets: Vec<String> = setting.secrets.iter().filter_map(|id| ws.runners.secret(id)).map(|s| s.name.clone()).collect();
            secrets.sort();
            let mut agents: Vec<String> = setting.agents.iter().filter_map(|id| ws.runners.agent(id)).map(|a| a.name.clone()).collect();
            agents.sort();
            RunnerRules {
                runner: server.id.clone(),
                host: server.host.clone(),
                duties: setting.duties.clone(),
                secrets,
                agents,
                team_offload: setting.team_offload,
                compute: setting.compute.on,
                compute_idle_only: setting.compute.idle_only,
            }
        })
        .collect();
    runners.sort_by(|a, b| a.runner.cmp(&b.runner));
    SettingsDoc { fmt_ver: SETTINGS_FMT, rev: ws.runners.rev, runners }
}

/// The bytes that are signed: the document as JSON, its members in the order of the struct, its
/// lists sorted.
#[must_use]
pub fn doc_bytes(doc: &SettingsDoc) -> Vec<u8> {
    serde_json::to_vec(doc).unwrap_or_default()
}

fn crypto_words(error: &azul_crypto::CryptoError) -> Words {
    Words::new("azworkspace-runners-sign-failed").arg("why", error.code())
}

/// The document of the workspace, signed.
///
/// # Errors
///
/// The policy refuses to write under the suite of the keys, or the document is over its cap, or
/// the random source failed (`azworkspace-runners-sign-failed`, with the code of the reason).
pub fn sign_settings(ws: &Workspace, policy: &Policy, keys: &SigningKeys, rng: &mut dyn Rng) -> Outcome<SignedSettings> {
    sign_document(&doc_bytes(&settings_doc(ws)), SETTINGS_FMT, SETTINGS_DOMAIN, policy, keys, rng)
}

/// Signs `bytes` under `domain` and returns the file: the bytes as base64 and the signature set.
/// The one place that makes a [`SignedSettings`]. The settings of the runners and the groups use it,
/// each with a domain of its own.
///
/// # Errors
///
/// The document is over its cap (`azworkspace-runners-settings-too-big`), the policy refuses to
/// write under the suite of the keys, or the random source failed (`azworkspace-runners-sign-failed`).
pub(crate) fn sign_document(bytes: &[u8], fmt_ver: u8, domain: &str, policy: &Policy, keys: &SigningKeys, rng: &mut dyn Rng) -> Outcome<SignedSettings> {
    if bytes.len() > MAX_SETTINGS_BYTES {
        return Err(Words::new("azworkspace-runners-settings-too-big").arg("max", MAX_SETTINGS_BYTES));
    }
    let set = sig::sign(policy, keys, domain, bytes, rng).map_err(|e| crypto_words(&e))?;
    Ok(SignedSettings { header: Header::plain(Kind::File, fmt_ver), document: STANDARD.encode(bytes), signatures: vec![STANDARD.encode(set.to_bytes())] })
}

/// A second signature beside the first: a stronger suite later, the first stays.
///
/// # Errors
///
/// As [`sign_settings`], and the document in the file is not the one of `ws` (it changed since).
pub fn countersign_settings(signed: &SignedSettings, ws: &Workspace, policy: &Policy, keys: &SigningKeys, rng: &mut dyn Rng) -> Outcome<SignedSettings> {
    let now = doc_bytes(&settings_doc(ws));
    if STANDARD.decode(&signed.document).ok().as_deref() != Some(now.as_slice()) {
        return Err(Words::new("azworkspace-runners-settings-changed"));
    }
    let mut more = sign_settings(ws, policy, keys, rng)?;
    let mut out = signed.clone();
    out.signatures.append(&mut more.signatures);
    Ok(out)
}

fn reason_code(reason: Reason) -> &'static str {
    match reason {
        Reason::NoSignature => "no-signature",
        Reason::UnknownSuite => "unknown-suite",
        Reason::NotAccepted => "not-accepted",
        Reason::MissingComponent => "missing-component",
        Reason::NoVerifier => "no-verifier",
        Reason::TooLarge => "too-large",
        Reason::UnknownKey => "unknown-key",
        Reason::BadSignature => "bad-signature",
    }
}

/// Reads a file of settings: the signature is checked first, and only a document with a verified
/// signature is returned.
///
/// # Errors
///
/// The file is not what it says (`azworkspace-runners-settings-bad`), too big, of a newer layout
/// (`-settings-too-new`), or no signature set verifies (`-settings-unverified`, with the reason).
pub fn open_settings(signed: &SignedSettings, policy: &Policy, directory: &dyn KeyDirectory) -> Outcome<SettingsDoc> {
    let bytes = open_document(signed, SETTINGS_DOMAIN, policy, directory)?;
    let doc: SettingsDoc = serde_json::from_slice(&bytes).map_err(|_| Words::new("azworkspace-runners-settings-bad"))?;
    if doc.fmt_ver == 0 || doc.fmt_ver > SETTINGS_FMT {
        return Err(Words::new("azworkspace-runners-settings-too-new").arg("version", doc.fmt_ver).arg("newest", SETTINGS_FMT));
    }
    Ok(doc)
}

/// The bytes of a signed file whose signature set verifies under `domain`, and only those. The one
/// place that reads a [`SignedSettings`]: the signature is checked before the document is parsed.
///
/// # Errors
///
/// The file is not what it says (`azworkspace-runners-settings-bad`), too big
/// (`-settings-too-big`), or no signature set verifies (`-settings-unverified`, with the reason).
pub(crate) fn open_document(signed: &SignedSettings, domain: &str, policy: &Policy, directory: &dyn KeyDirectory) -> Outcome<Vec<u8>> {
    let bad = || Words::new("azworkspace-runners-settings-bad");
    if signed.header.kind()? != Kind::File {
        return Err(bad());
    }
    if signed.document.len() / 4 * 3 > MAX_SETTINGS_BYTES + 3 {
        return Err(Words::new("azworkspace-runners-settings-too-big").arg("max", MAX_SETTINGS_BYTES));
    }
    let bytes = STANDARD.decode(&signed.document).map_err(|_| bad())?;
    let mut sets = Vec::new();
    for text in &signed.signatures {
        let raw = STANDARD.decode(text).map_err(|_| bad())?;
        sets.push(SigSet::from_bytes(&raw, &policy.limits).map_err(|_| bad())?);
    }
    match sig::verify_any(policy, directory, domain, &bytes, &sets) {
        Verdict::Verified(_) => Ok(bytes),
        Verdict::Unverified(failure) => Err(Words::new("azworkspace-runners-settings-unverified").arg("why", reason_code(failure.reason))),
    }
}

/// What a job is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobKind {
    /// A build.
    Build,
    /// A test run.
    Test,
    /// A sealed job of another team (confidential compute).
    Compute,
}

/// What a job asks of a runner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobAsk {
    /// What kind of job.
    pub kind: JobKind,
    /// The name of the agent that sends it, when an agent does.
    pub agent: Option<String>,
    /// The names of the secrets it asks for.
    pub secrets: Vec<String>,
    /// Whether it comes from a team computer that offloads a heavy run.
    pub offloaded: bool,
}

/// What a runner does with a job.
///
/// # Errors
///
/// The refusal, in words: no such runner in the document (`-job-unknown-runner`), the duty is not
/// allowed (`-job-no-build`, `-job-no-test`), compute is off (`-job-compute-off`) or asks for a secret
/// (`-job-compute-secret`), team computers may not send here (`-job-offload`), the agent may not
/// (`-job-agent`), a secret is not one this runner may see (`-job-secret`).
pub fn runner_decides(doc: &SettingsDoc, runner: &str, ask: &JobAsk) -> Outcome<()> {
    let rules = doc.runners.iter().find(|r| r.runner == runner).ok_or_else(|| Words::new("azworkspace-runners-job-unknown-runner"))?;
    match ask.kind {
        JobKind::Build | JobKind::Test => {
            let (duty, refusal) = if ask.kind == JobKind::Build { (Duty::Build, "azworkspace-runners-job-no-build") } else { (Duty::Test, "azworkspace-runners-job-no-test") };
            if !rules.duties.contains(&duty) {
                return Err(Words::new(refusal));
            }
        }
        JobKind::Compute => {
            if !rules.compute {
                return Err(Words::new("azworkspace-runners-job-compute-off"));
            }
            if !ask.secrets.is_empty() {
                return Err(Words::new("azworkspace-runners-job-compute-secret"));
            }
        }
    }
    if ask.offloaded && !rules.team_offload {
        return Err(Words::new("azworkspace-runners-job-offload"));
    }
    if let Some(agent) = &ask.agent {
        if !rules.agents.contains(agent) {
            return Err(Words::new("azworkspace-runners-job-agent").arg("name", agent));
        }
    }
    if let Some(name) = ask.secrets.iter().find(|name| !rules.secrets.contains(name)) {
        return Err(Words::new("azworkspace-runners-job-secret").arg("name", name));
    }
    Ok(())
}

#[cfg(test)]
#[path = "runner_settings_test.rs"]
mod runner_settings_test;
