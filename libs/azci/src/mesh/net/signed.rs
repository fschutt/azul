//! A signed job: what the submitter asks of the box, and the box's checks of it.
//!
//! ```text
//! envelope  {"v":1,"body":"<hex of the JSON below>","sig":"<hex of the signature set>"}   (domain azci-mesh-job-v1, suite 3)
//! body      {"v":1,"signer":"<id>","target":"<id of the box>","tree":"sha384:..","spec":"<job spec text>",
//!            "nonce":"<hex>","issued":T,"expires":T}
//! ```
//!
//! The box checks, in this order: the signature of the body with the keys of the member that the CONNECTION belongs to (the
//! id that iroh proved), the signer, that the job is for THIS box (a job signed for one box is no job for another), the
//! time (at most 10 minutes valid, 60 seconds of clock skew), and that the nonce is new (it is kept on disk, so a restart
//! of the box does not let a job in a second time). The tree hash covers the workflow's files too: a changed file is a
//! different job and needs a new signature. The spec names no secret and the box gets none.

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
    devices::{Device, ROLE_FOUNDER, ROLE_MEMBER},
    keys::{self, Identity, DOMAIN_JOB, MAX_SIG_BYTES},
    limits::*,
    util::{hex, now_s, s, unhex, write_private},
};

/// The most bytes of the body of a job.
const MAX_BODY_BYTES: usize = MAX_COMMAND_BYTES * 2 + 8192;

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
}

impl Body {
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "v": 1, "signer": self.signer, "target": self.target, "tree": self.tree, "spec": self.spec,
            "nonce": self.nonce, "issued": self.issued, "expires": self.expires,
        }))
        .unwrap_or_default()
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
        signer: identity.id_hex(),
        target: target.to_string(),
        tree: tree.to_string(),
        spec: spec.to_string(),
        nonce: hex(&super::pair::nonce()?),
        issued: now,
        expires: now + JOB_VALID_S,
    })
}

/// What the box makes of an envelope. `device` is the entry of the list for the connection's id (`remote`), `me` the id of
/// the box. Every refusal says why, in words the person can act on.
pub fn open(envelope: &Value, device: &Device, me: &str, remote: &str, now: u64) -> Result<Body, String> {
    if envelope.get("v").and_then(Value::as_u64) != Some(1) {
        return Err("the job is of a version this AzCI does not read".to_string());
    }
    if device.role != ROLE_MEMBER && device.role != ROLE_FOUNDER {
        return Err(format!("the device {} has the role {}, which may not send jobs", device.name, device.role));
    }
    let body_hex = envelope.get("body").and_then(Value::as_str).ok_or("the job has no body")?;
    let sig_hex = envelope.get("sig").and_then(Value::as_str).ok_or("the job has no signature")?;
    let body_bytes = unhex(body_hex, MAX_BODY_BYTES)?;
    let signature = unhex(sig_hex, MAX_SIG_BYTES)?;
    keys::verify(&device.verify_keys()?, DOMAIN_JOB, &body_bytes, &signature)?;
    let body = Body::parse(&body_bytes)?;
    if body.signer != device.id || body.signer != remote {
        return Err("the job is signed by another device than the one on this connection".to_string());
    }
    if body.target != me {
        return Err("the job is signed for another box".to_string());
    }
    if !valid_id(&body.tree) {
        return Err("the tree of the job is not a sha384".to_string());
    }
    if body.spec.len() > MAX_COMMAND_BYTES + 4096 {
        return Err(format!("the job's spec is over {MAX_COMMAND_BYTES} bytes"));
    }
    if body.nonce.len() < 16 || body.nonce.len() > 64 || decode_hex(&body.nonce).is_none() {
        return Err("the nonce of the job is not 8 to 32 bytes of hex".to_string());
    }
    if body.expires <= body.issued || body.expires - body.issued > JOB_MAX_VALID_S {
        return Err(format!("the job is valid for {} seconds; at most {JOB_MAX_VALID_S} are allowed", body.expires.saturating_sub(body.issued)));
    }
    if body.issued > now + SKEW_S {
        return Err(format!("the job was signed {} seconds in the future: the clocks of the two machines differ", body.issued - now));
    }
    if body.expires < now {
        return Err(format!("the job expired {} seconds ago (it is valid {JOB_VALID_S} seconds; if the clocks of the two machines differ, set them)", now - body.expires));
    }
    Ok(body)
}

/// The nonces a box has seen and when they run out. They are kept in a file, so that a box that was restarted still
/// refuses a job it ran.
pub struct Nonces {
    file: PathBuf,
    seen: HashMap<String, u64>,
}

impl Nonces {
    pub fn load(file: &Path, now: u64) -> Nonces {
        let mut seen = HashMap::new();
        let mut dropped = false;
        if let Ok(text) = fs::read_to_string(file) {
            for line in text.lines() {
                let Some((expires, nonce)) = line.split_once(' ') else { continue };
                match expires.parse::<u64>() {
                    Ok(expires) if expires + SKEW_S >= now && seen.len() < MAX_NONCES => {
                        seen.insert(nonce.to_string(), expires);
                    }
                    _ => dropped = true,
                }
            }
        }
        let nonces = Nonces { file: file.to_path_buf(), seen };
        if dropped {
            let _ = nonces.rewrite();
        }
        nonces
    }

    fn rewrite(&self) -> Result<(), String> {
        let mut text = String::new();
        for (nonce, expires) in &self.seen {
            text.push_str(&format!("{expires} {nonce}\n"));
        }
        write_private(&self.file, text.as_bytes())
    }

    /// Takes the nonce of a job. An error: it was seen already, or the memory is full.
    pub fn take(&mut self, nonce: &str, expires: u64, now: u64) -> Result<(), String> {
        if self.seen.contains_key(nonce) {
            return Err("this job was sent before (its nonce was seen): a job runs once".to_string());
        }
        if self.seen.len() >= MAX_NONCES {
            self.seen.retain(|_, e| *e + SKEW_S >= now);
            if self.seen.len() >= MAX_NONCES {
                return Err(format!("the box remembers {MAX_NONCES} jobs of the last minutes and takes no more now"));
            }
            let _ = self.rewrite();
        }
        if let Some(parent) = self.file.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let mut line = format!("{expires} {nonce}\n");
        let mut file = fs::OpenOptions::new().create(true).append(true).open(&self.file).map_err(|e| format!("{}: {e}", self.file.display()))?;
        file.write_all(std::mem::take(&mut line).as_bytes()).map_err(s)?;
        self.seen.insert(nonce.to_string(), expires);
        Ok(())
    }
}

/// Seconds since 1970 by this machine's clock; the tests give their own.
pub fn clock() -> u64 {
    now_s()
}

#[cfg(test)]
#[path = "signed_test.rs"]
mod tests;
