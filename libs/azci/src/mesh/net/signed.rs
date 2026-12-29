//! A signed job: what the submitter asks of the box, and the box's checks of it.
//!
//! ```text
//! envelope  {"v":1,"body":"<hex of the JSON below>","sig":"<hex of the signature set>"}   (domain azci-mesh-job-v1, suite 3)
//! body      {"v":1,"signer":"<id>","target":"<id of the box>","tree":"sha384:..","spec":"<job spec text>",
//!            "nonce":"<hex>","issued":T,"expires":T}   (and "detach":true: the job goes on when the submitter goes away)
//! ```
//!
//! A message that follows or stops a job that was sent is signed the same way (domain azci-mesh-control-v1): it names the
//! job's code on the box and what is asked (`status`, `attach` from a byte of the log, `cancel`). The box answers it only
//! to the machine that sent the job.
//!
//! The public keys of the sender come beside the envelope, and count when their digest is the id that the list has for the member whom the LINK
//! proved (`link.rs`). The box checks, in this order: the signature of the body with those keys, the signer, that the job is for THIS box (a job signed for one box is no job for another), the
//! time (at most 10 minutes valid, 60 seconds of clock skew), and that the nonce is new (it is kept on disk, so a restart
//! of the box does not let a job in a second time). The tree hash covers the workflow's files too: a changed file is a
//! different job and needs a new signature. The spec names no secret; the
//! ones a job is given come sealed beside it, and the body names their digest.

use crate::fsio::write_private;
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use azul_crypto::vectors::decode_hex;
use serde_json::{json, Value};

use super::{
    blobs::valid_id,
    keys::{self, Identity, DOMAIN_CONTROL, DOMAIN_JOB, MAX_SIG_BYTES},
    limits::*,
    members::Member,
    seal::Sealed,
    util::{hex, s, unhex},
};

/// The most bytes of the text of a job. It is JSON, where a line break or a quote of the command has two bytes.
const MAX_SPEC_BYTES: usize = MAX_COMMAND_BYTES * 2 + 8192;
/// The most bytes of the body of a job, which has that text as a text of its own: `\"` has four bytes there.
const MAX_BODY_BYTES: usize = MAX_SPEC_BYTES * 2 + 8192;
/// The most bytes of the body of a message about a job.
const MAX_CONTROL_BYTES: usize = 4096;

/// What a job asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Body {
    pub signer: String,
    pub target: String,
    pub tree: String,
    pub spec: String,
    pub nonce: String,
    pub issued: u64,
    pub expires: u64,
    /// The box lets the job go on when the connection ends, and answers `attach` for it.
    pub detach: bool,
    /// The secrets that come sealed beside the job: the key they are sealed to and their digest (see `seal.rs`).
    pub sealed: Option<Sealed>,
}

impl Body {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut value = json!({
            "v": 1, "signer": self.signer, "target": self.target, "tree": self.tree, "spec": self.spec,
            "nonce": self.nonce, "issued": self.issued, "expires": self.expires,
        });
        if self.detach {
            value["detach"] = json!(true);
        }
        if let Some(sealed) = &self.sealed {
            value["sealed"] = json!({"key": sealed.key, "digest": sealed.digest});
        }
        serde_json::to_vec(&value).unwrap_or_default()
    }

    pub fn parse(bytes: &[u8]) -> Result<Body, String> {
        let value: Value = serde_json::from_slice(bytes).map_err(|e| format!("the body of the job is no JSON: {e}"))?;
        if value.get("v").and_then(Value::as_u64) != Some(1) {
            return Err("the job is of a version this AzCI does not read".to_string());
        }
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string).ok_or_else(|| format!("the job has no {key}"));
        let number = |key: &str| value.get(key).and_then(Value::as_u64).ok_or_else(|| format!("the job has no {key}"));
        Ok(Body {
            signer: text("signer")?,
            target: text("target")?,
            tree: text("tree")?,
            spec: text("spec")?,
            nonce: text("nonce")?,
            issued: number("issued")?,
            expires: number("expires")?,
            detach: value.get("detach").and_then(Value::as_bool).unwrap_or(false),
            sealed: match value.get("sealed") {
                None => None,
                Some(part) => Some(Sealed {
                    key: part.get("key").and_then(Value::as_str).ok_or("the secrets of the job name no key")?.to_string(),
                    digest: part.get("digest").and_then(Value::as_str).ok_or("the secrets of the job name no digest")?.to_string(),
                }),
            },
        })
    }
}

/// A body, signed by this device.
pub fn sign(identity: &Identity, body: &Body) -> Result<Value, String> {
    let bytes = body.to_bytes();
    let signature = keys::sign(identity, DOMAIN_JOB, &bytes)?;
    Ok(json!({"v": 1, "body": hex(&bytes), "sig": hex(&signature)}))
}

/// A body for `target`, valid for [`JOB_VALID_S`] seconds from `now`, with a new nonce.
pub fn new_body(identity: &Identity, target: &str, tree: &str, spec: &str, now: u64) -> Result<Body, String> {
    Ok(Body {
        signer: identity.id_text(),
        target: target.to_string(),
        tree: tree.to_string(),
        spec: spec.to_string(),
        nonce: hex(&super::pair::nonce()?),
        issued: now,
        expires: now + JOB_VALID_S,
        detach: false,
        sealed: None,
    })
}

/// What the box makes of an envelope. `member` is the sender as the link proved it and as the list has it, `keys_hex` are its public keys as it says,
/// `me` is the id of the box. Every refusal says why, in words the person can act on.
pub fn open(envelope: &Value, member: &Member, keys_hex: &str, me: &str, now: u64) -> Result<Body, String> {
    if envelope.get("v").and_then(Value::as_u64) != Some(1) {
        return Err("the job is of a version this AzCI does not read".to_string());
    }
    if !member.role.sends_jobs() {
        return Err(format!("the machine {} has the role {}, which may not send jobs", member.name, member.role));
    }
    let body_hex = envelope.get("body").and_then(Value::as_str).ok_or("the job has no body")?;
    let sig_hex = envelope.get("sig").and_then(Value::as_str).ok_or("the job has no signature")?;
    let body_bytes = unhex(body_hex, MAX_BODY_BYTES)?;
    let signature = unhex(sig_hex, MAX_SIG_BYTES)?;
    keys::verify(&keys::keys_of_id(&member.id, keys_hex)?, DOMAIN_JOB, &body_bytes, &signature)?;
    let body = Body::parse(&body_bytes)?;
    check_who("job", member, &body.signer, &body.target, me)?;
    if !valid_id(&body.tree) {
        return Err("the tree of the job is not a sha384".to_string());
    }
    if body.spec.len() > MAX_SPEC_BYTES {
        return Err(format!("the job's spec is over {MAX_SPEC_BYTES} bytes"));
    }
    check_when("job", &body.nonce, body.issued, body.expires, now)?;
    Ok(body)
}

/// The signer is the member at the other end of the link, and the message is for THIS box. `what` is the word the
/// refusal uses for the message (`job` or `message`).
fn check_who(what: &str, member: &Member, signer: &str, target: &str, me: &str) -> Result<(), String> {
    if signer != member.id_text() {
        return Err(format!("the {what} is signed by another machine than the one on this connection"));
    }
    if target != me {
        return Err(format!("the {what} is signed for another box"));
    }
    Ok(())
}

/// The nonce is well formed, and the message is valid at `now`.
fn check_when(what: &str, nonce: &str, issued: u64, expires: u64, now: u64) -> Result<(), String> {
    if nonce.len() < 16 || nonce.len() > 64 || decode_hex(nonce).is_none() {
        return Err(format!("the nonce of the {what} is not 8 to 32 bytes of hex"));
    }
    if expires <= issued || expires - issued > JOB_MAX_VALID_S {
        return Err(format!("the {what} is valid for {} seconds; at most {JOB_MAX_VALID_S} are allowed", expires.saturating_sub(issued)));
    }
    if issued > now + SKEW_S {
        return Err(format!("the {what} was signed {} seconds in the future: the clocks of the two machines differ", issued - now));
    }
    if expires < now {
        return Err(format!("the {what} expired {} seconds ago (it is valid {JOB_VALID_S} seconds; if the clocks of the two machines differ, set them)", now - expires));
    }
    Ok(())
}

/// What a signed message asks of a job that runs on the box.
pub static OPS: [&str; 3] = ["status", "attach", "cancel"];

/// A message about a job that was sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Control {
    pub signer: String,
    pub target: String,
    /// One of [`OPS`].
    pub op: String,
    /// The code of the job on the box.
    pub job: String,
    /// For `attach`: the byte of the log to begin at.
    pub offset: u64,
    /// For `attach`: the log comes once a second and compressed, not as it is written.
    pub pack: bool,
    pub nonce: String,
    pub issued: u64,
    pub expires: u64,
}

/// Whether `code` can be the code of a job: letters, digits and dashes, not too long.
pub fn valid_job_code(code: &str) -> bool {
    !code.is_empty() && code.len() <= MAX_JOB_CODE && code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl Control {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut value = json!({
            "v": 1, "signer": self.signer, "target": self.target, "op": self.op, "job": self.job, "offset": self.offset,
            "nonce": self.nonce, "issued": self.issued, "expires": self.expires,
        });
        if self.pack {
            value["pack"] = json!(true);
        }
        serde_json::to_vec(&value).unwrap_or_default()
    }

    pub fn parse(bytes: &[u8]) -> Result<Control, String> {
        let value: Value = serde_json::from_slice(bytes).map_err(|e| format!("the message is no JSON: {e}"))?;
        if value.get("v").and_then(Value::as_u64) != Some(1) {
            return Err("the message is of a version this AzCI does not read".to_string());
        }
        let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_string).ok_or_else(|| format!("the message has no {key}"));
        let number = |key: &str| value.get(key).and_then(Value::as_u64).ok_or_else(|| format!("the message has no {key}"));
        Ok(Control {
            signer: text("signer")?,
            target: text("target")?,
            op: text("op")?,
            job: text("job")?,
            offset: number("offset")?,
            pack: value.get("pack").and_then(Value::as_bool).unwrap_or(false),
            nonce: text("nonce")?,
            issued: number("issued")?,
            expires: number("expires")?,
        })
    }
}

/// A message for `target` that asks `op` of the job `job`, valid for [`JOB_VALID_S`] seconds from `now`, with a new nonce.
pub fn new_control(identity: &Identity, target: &str, op: &str, job: &str, offset: u64, now: u64) -> Result<Control, String> {
    Ok(Control {
        signer: identity.id_text(),
        target: target.to_string(),
        op: op.to_string(),
        job: job.to_string(),
        offset,
        pack: op == "attach",
        nonce: hex(&super::pair::nonce()?),
        issued: now,
        expires: now + JOB_VALID_S,
    })
}

/// A message, signed by this device.
pub fn sign_control(identity: &Identity, control: &Control) -> Result<Value, String> {
    let bytes = control.to_bytes();
    let signature = keys::sign(identity, DOMAIN_CONTROL, &bytes)?;
    Ok(json!({"v": 1, "body": hex(&bytes), "sig": hex(&signature)}))
}

/// What the box makes of a signed message about a job: the checks of [`open`], and an operation and a code it knows.
pub fn open_control(envelope: &Value, member: &Member, keys_hex: &str, me: &str, now: u64) -> Result<Control, String> {
    if envelope.get("v").and_then(Value::as_u64) != Some(1) {
        return Err("the message is of a version this AzCI does not read".to_string());
    }
    if !member.role.sends_jobs() {
        return Err(format!("the machine {} has the role {}, which may not control jobs", member.name, member.role));
    }
    let body_hex = envelope.get("body").and_then(Value::as_str).ok_or("the message has no body")?;
    let sig_hex = envelope.get("sig").and_then(Value::as_str).ok_or("the message has no signature")?;
    let body_bytes = unhex(body_hex, MAX_CONTROL_BYTES)?;
    let signature = unhex(sig_hex, MAX_SIG_BYTES)?;
    keys::verify(&keys::keys_of_id(&member.id, keys_hex)?, DOMAIN_CONTROL, &body_bytes, &signature)?;
    let control = Control::parse(&body_bytes)?;
    check_who("message", member, &control.signer, &control.target, me)?;
    if !OPS.contains(&control.op.as_str()) {
        return Err(format!("the message asks {:?}, which a box does not know (it knows {})", control.op, OPS.join(", ")));
    }
    if !valid_job_code(&control.job) {
        return Err(format!("{:?} is not the code of a job (letters, digits and dashes, at most {MAX_JOB_CODE})", control.job));
    }
    check_when("message", &control.nonce, control.issued, control.expires, now)?;
    Ok(control)
}

/// The machine that sent each job, as `<code> <device id>` lines of a file: only that machine may follow or stop the job. The
/// newest [`MAX_SENDERS`] jobs are kept.
pub struct Senders {
    file: PathBuf,
    lines: usize,
}

impl Senders {
    pub fn load(file: &Path) -> Senders {
        let lines = fs::read_to_string(file).map_or(0, |text| text.lines().count());
        Senders { file: file.to_path_buf(), lines }
    }

    /// Notes that `device` sent the job `code`. A full file is cut to the newest jobs and the ones that `goes_on` names: a job that runs keeps
    /// its sender, however many came after it.
    pub fn note(&mut self, code: &str, device: &str, goes_on: &dyn Fn(&str) -> bool) -> Result<(), String> {
        if !valid_job_code(code) || device.contains(char::is_whitespace) {
            return Err(format!("{code:?} cannot be noted as a job"));
        }
        if self.lines >= MAX_SENDERS * 2 {
            let text = fs::read_to_string(&self.file).map_err(|e| format!("{}: {e}", self.file.display()))?;
            let all: Vec<&str> = text.lines().collect();
            let (old, new) = all.split_at(all.len().saturating_sub(MAX_SENDERS));
            let running = old.iter().filter(|line| line.split_once(' ').is_some_and(|(code, _)| goes_on(code)));
            let kept: Vec<&str> = running.chain(new).copied().collect();
            let mut text = kept.join("\n");
            text.push('\n');
            write_private(&self.file, text.as_bytes())?;
            self.lines = kept.len();
        }
        if let Some(parent) = self.file.parent() {
            crate::private::make_folder(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let mut file = fs::OpenOptions::new().create(true).append(true).open(&self.file).map_err(|e| format!("{}: {e}", self.file.display()))?;
        file.write_all(format!("{code} {device}\n").as_bytes()).map_err(s)?;
        self.lines += 1;
        Ok(())
    }

    /// Every job of the file with its sender, the newest last.
    pub fn all(&self) -> Result<Vec<(String, String)>, String> {
        let text = match fs::read_to_string(&self.file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("{}: {e}", self.file.display())),
        };
        Ok(text.lines().filter_map(|line| line.split_once(' ')).map(|(code, device)| (code.to_string(), device.to_string())).collect())
    }

    /// The id of the device that sent the job `code`.
    pub fn of(&self, code: &str) -> Option<String> {
        let text = fs::read_to_string(&self.file).ok()?;
        text.lines().rev().find_map(|line| line.split_once(' ').filter(|(c, _)| *c == code).map(|(_, device)| device.to_string()))
    }
}

/// The nonces a box has seen and when they run out. They are kept in a file, so that a box that was restarted still
/// refuses a job it ran.
pub struct Nonces {
    file: PathBuf,
    /// Each nonce with the time it runs out and the machine that sent it (empty for a line of the first file format).
    seen: HashMap<String, (u64, String)>,
    /// The most nonces of one machine the box remembers.
    per_member: usize,
    /// How many nonces of `seen` each machine holds, so that the quota of a machine is read in one step.
    counts: HashMap<String, usize>,
    /// The first time at which a nonce of `seen` is past its skew. A prune up to that time leaves the table as it is.
    lapse: u64,
}

impl Nonces {
    pub fn load(file: &Path, now: u64) -> Nonces {
        Nonces::load_with(file, now, MAX_NONCES_PER_MEMBER)
    }

    /// As `load`, with `per_member` as the quota of one machine.
    pub fn load_with(file: &Path, now: u64, per_member: usize) -> Nonces {
        let mut nonces = Nonces { file: file.to_path_buf(), seen: HashMap::new(), per_member, counts: HashMap::new(), lapse: u64::MAX };
        let mut dropped = false;
        if let Ok(text) = fs::read_to_string(file) {
            for line in text.lines() {
                let Some((expires, rest)) = line.split_once(' ') else { continue };
                let (nonce, member) = rest.split_once(' ').unwrap_or((rest, ""));
                match expires.parse::<u64>() {
                    Ok(expires) if expires.saturating_add(SKEW_S) >= now && nonces.seen.len() < MAX_NONCES => nonces.insert(nonce, expires, member),
                    _ => dropped = true,
                }
            }
        }
        if dropped {
            let _ = nonces.rewrite();
        }
        nonces
    }

    fn rewrite(&self) -> Result<(), String> {
        let mut text = String::new();
        for (nonce, (expires, member)) in &self.seen {
            text.push_str(&format!("{expires} {nonce} {member}\n"));
        }
        write_private(&self.file, text.as_bytes())
    }

    /// Puts a nonce in the table and in the count of its machine.
    fn insert(&mut self, nonce: &str, expires: u64, member: &str) {
        if let Some((_, replaced)) = self.seen.insert(nonce.to_string(), (expires, member.to_string())) {
            if let Some(count) = self.counts.get_mut(&replaced) {
                *count = count.saturating_sub(1);
            }
        }
        *self.counts.entry(member.to_string()).or_insert(0) += 1;
        self.lapse = self.lapse.min(expires.saturating_add(SKEW_S));
    }

    /// Lets go of the nonces that have run out. The answer says whether the table changed.
    fn prune(&mut self, now: u64) -> bool {
        if now <= self.lapse {
            return false;
        }
        let size = self.seen.len();
        self.seen.retain(|_, (e, _)| e.saturating_add(SKEW_S) >= now);
        self.counts.clear();
        self.lapse = u64::MAX;
        for (expires, member) in self.seen.values() {
            *self.counts.entry(member.clone()).or_insert(0) += 1;
            self.lapse = self.lapse.min(expires.saturating_add(SKEW_S));
        }
        self.seen.len() < size
    }

    /// Takes the nonce of a job or a message of the machine `member`. An error: it was seen already, the machine has used
    /// its quota, or the memory is full.
    pub fn take(&mut self, nonce: &str, expires: u64, now: u64, member: &str) -> Result<(), String> {
        if self.seen.contains_key(nonce) {
            return Err("this job was sent before (its nonce was seen): a job runs once".to_string());
        }
        let held = |nonces: &Nonces| nonces.counts.get(member).copied().unwrap_or(0);
        if held(self) >= self.per_member || self.seen.len() >= MAX_NONCES {
            if self.prune(now) {
                let _ = self.rewrite();
            }
            if held(self) >= self.per_member {
                return Err(format!("the box remembers {} jobs and messages of this machine in the last minutes, the most it takes from one machine", self.per_member));
            }
            if self.seen.len() >= MAX_NONCES {
                return Err(format!("the box remembers {MAX_NONCES} jobs of the last minutes and takes no more now"));
            }
        }
        if let Some(parent) = self.file.parent() {
            crate::private::make_folder(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let line = format!("{expires} {nonce} {member}\n");
        let mut file = fs::OpenOptions::new().create(true).append(true).open(&self.file).map_err(|e| format!("{}: {e}", self.file.display()))?;
        file.write_all(line.as_bytes()).map_err(s)?;
        self.insert(nonce, expires, member);
        Ok(())
    }
}

#[cfg(test)]
#[path = "signed_test.rs"]
mod tests;
