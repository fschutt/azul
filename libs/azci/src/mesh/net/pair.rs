//! Joining a mesh: "machine xyz wants to join", and a person who compares two screens.
//!
//! A new machine (`azci join`) finds a serving machine on the local network, opens a connection to its id (iroh proves the
//! id) and sends a request. Nothing is typed and nothing is accepted by itself:
//!
//! ```text
//! joiner -> member   join          name, system, version (capped), public keys, COMMIT = hash(nonce_j)
//! member -> joiner   join-nonce    nonce_m, the member's name
//! joiner -> member   join-reveal   nonce_j, SIGNATURE of the transcript with the joiner's own signing key
//! both show          a code of six digits and the fingerprint of the joiner's keys
//! ... a person compares the two screens, then accepts on a member (the founder; others ask the founder) ...
//! member -> joiner   join-ok       the list of members, signed by the owner, with the joiner in it
//! ```
//!
//! The transcript holds both ids (the network proves them), the joiner's keys and both nonces. The joiner commits to its
//! nonce before it sees the member's, so neither side can steer the six digits: a machine in the middle that shows the
//! joiner one pair of keys and the member another gets different digits, except by luck (1 in a million per try). The
//! digits are the quick check. The fingerprint (80 bits of a hash of the joiner's id and keys) is the strong one, and the
//! only one that survives a relay (below): compare it too.
//!
//! A member that is not the founder cannot accept. It forwards the request to the founder (`join-relay`) and the founder
//! shows it with the same code and fingerprint. The founder does not take them from the relay: it computes both again from
//! the data and from the joiner's own signature, so a relay that changes the code, the fingerprint, the keys or anything
//! the transcript covers is refused, and a relay that swaps the whole joiner for a machine of its own shows the founder a
//! fingerprint that is not the one on the joiner's screen.
//!
//! The interface of this module, which moves into a shared crate later: `About`, `Transcript`, `Asking` (`verify`, `code`,
//! `fingerprint`, `device`, `to_json`, `from_json`), `commit_of`, `relay_message`, `read_relay`, `joiner_side`.

use std::time::Duration;

use azul_crypto::{
    ct::ct_eq,
    hash::{hash_role, HashRole},
    rng::OsRng,
    Rng,
};
use iroh::endpoint::Connection;
use serde_json::{json, Value};

use super::{
    devices::{clean_name, Device, ROLE_MEMBER},
    keys::{self, Identity, DOMAIN_JOIN, MAX_KEYS_BYTES, MAX_SIG_BYTES},
    limits::MAX_ABOUT,
    util::{hex, s, unhex},
    wire::{recv_json, send_json, text},
};

/// Letters, digits and a few signs of a text a machine says about itself, at most [`MAX_ABOUT`] characters; `?` for nothing.
fn plain(text: &str) -> String {
    let cleaned: String = text.chars().filter(|c| c.is_ascii_alphanumeric() || " ._+-".contains(*c)).take(MAX_ABOUT).collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() {
        "?".to_string()
    } else {
        cleaned
    }
}

/// What a machine says about itself in a request: capped and cleaned, whatever it sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct About {
    pub name: String,
    pub os: String,
    pub arch: String,
    pub azci: String,
}

impl About {
    pub fn this_machine(name: &str) -> About {
        About { name: clean_name(name), os: plain(std::env::consts::OS), arch: plain(std::env::consts::ARCH), azci: plain(env!("CARGO_PKG_VERSION")) }
    }

    pub fn from_json(value: &Value) -> About {
        let field = |key: &str| plain(value.get(key).and_then(Value::as_str).unwrap_or("?"));
        About { name: clean_name(value.get("name").and_then(Value::as_str).unwrap_or("machine")), os: field("os"), arch: field("arch"), azci: field("azci") }
    }

    pub fn json(&self) -> Value {
        json!({"name": self.name, "os": self.os, "arch": self.arch, "azci": self.azci})
    }
}

/// 16 random bytes.
pub fn nonce() -> Result<[u8; 16], String> {
    let mut rng = OsRng;
    let mut bytes = [0u8; 16];
    rng.fill(&mut bytes).map_err(|_| "the system gave no randomness".to_string())?;
    Ok(bytes)
}

fn unhex16(text: &str) -> Result<[u8; 16], String> {
    let bytes = unhex(text, 16)?;
    <[u8; 16]>::try_from(bytes.as_slice()).map_err(|_| "not 16 bytes".to_string())
}

fn unhex32(text: &str) -> Result<[u8; 32], String> {
    super::util::unhex32(text)
}

/// The commitment to a nonce: the joiner sends this before it has seen the member's nonce.
pub fn commit_of(nonce: &[u8; 16]) -> Vec<u8> {
    let mut data = b"azci-join-commit-v1\0".to_vec();
    data.extend_from_slice(nonce);
    hash_role(HashRole::Transcript, &data).bytes
}

/// Everything both sides have said: what the signature and the six digits cover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transcript {
    pub joiner_id: [u8; 32],
    pub member_id: [u8; 32],
    pub joiner_keys: Vec<u8>,
    pub nonce_j: [u8; 16],
    pub nonce_m: [u8; 16],
}

impl Transcript {
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = b"azci-join-transcript-v1\0".to_vec();
        out.extend_from_slice(&self.joiner_id);
        out.extend_from_slice(&self.member_id);
        out.extend_from_slice(&hash_role(HashRole::Transcript, &self.joiner_keys).bytes);
        out.extend_from_slice(&self.nonce_j);
        out.extend_from_slice(&self.nonce_m);
        out
    }

    /// The six digits, `123456`.
    pub fn digits(&self) -> String {
        let digest = hash_role(HashRole::Transcript, &self.bytes()).bytes;
        let mut four = [0u8; 4];
        for (to, from) in four.iter_mut().zip(digest.iter()) {
            *to = *from;
        }
        format!("{:06}", u32::from_be_bytes(four) % 1_000_000)
    }
}

/// `123456` as `123 456`.
pub fn show_digits(digits: &str) -> String {
    match (digits.get(..3), digits.get(3..)) {
        (Some(a), Some(b)) => format!("{a} {b}"),
        _ => digits.to_string(),
    }
}

fn groups(bytes: &[u8]) -> String {
    let text = hex(bytes);
    let parts: Vec<&str> = text.as_bytes().chunks(4).filter_map(|c| std::str::from_utf8(c).ok()).collect();
    parts.join("-")
}

/// The fingerprint of a machine: 80 bits of a hash of its id on the network and its keys, `3f9a-0c11-77de-a402-9b5e`.
pub fn fingerprint(id: &[u8; 32], keys: &[u8]) -> String {
    let mut data = b"azci-fingerprint-v1\0".to_vec();
    data.extend_from_slice(id);
    data.extend_from_slice(&hash_role(HashRole::Id, keys).bytes);
    let digest = hash_role(HashRole::Id, &data).bytes;
    groups(digest.get(..10).unwrap_or(&digest))
}

/// The fingerprint of an owner key (the keys as the list names them, hex), for the person to write down.
pub fn owner_fingerprint(keys_hex: &str) -> String {
    let bytes = unhex(keys_hex, MAX_KEYS_BYTES).unwrap_or_default();
    let mut data = b"azci-owner-fingerprint-v1\0".to_vec();
    data.extend_from_slice(&hash_role(HashRole::Id, &bytes).bytes);
    let digest = hash_role(HashRole::Id, &data).bytes;
    groups(digest.get(..10).unwrap_or(&digest))
}

/// A request to join, as a member holds it: what the machine said and its proof.
#[derive(Clone, Debug)]
pub struct Asking {
    pub about: About,
    pub suite: u16,
    pub keys: Vec<u8>,
    pub joiner_id: [u8; 32],
    /// The member the machine talked to.
    pub member_id: [u8; 32],
    pub nonce_j: [u8; 16],
    pub nonce_m: [u8; 16],
    /// The machine's signature of the transcript with its own signing key.
    pub sig: Vec<u8>,
}

impl Asking {
    pub fn transcript(&self) -> Transcript {
        Transcript { joiner_id: self.joiner_id, member_id: self.member_id, joiner_keys: self.keys.clone(), nonce_j: self.nonce_j, nonce_m: self.nonce_m }
    }

    /// Checks the machine's signature of the transcript with the keys it named.
    pub fn verify(&self) -> Result<(), String> {
        let keys = keys::verify_keys_of(self.suite, &hex(&self.keys))?;
        keys::verify(&keys, DOMAIN_JOIN, &self.transcript().bytes(), &self.sig).map_err(|why| format!("the request to join is not signed by the keys it names: {why}"))
    }

    /// The six digits as they are shown.
    pub fn code(&self) -> String {
        show_digits(&self.transcript().digits())
    }

    pub fn fingerprint(&self) -> String {
        fingerprint(&self.joiner_id, &self.keys)
    }

    pub fn joiner_hex(&self) -> String {
        hex(&self.joiner_id)
    }

    /// The machine as a member of the list.
    pub fn device(&self) -> Device {
        Device { id: self.joiner_hex(), name: self.about.name.clone(), role: ROLE_MEMBER.to_string(), suite: self.suite, keys: hex(&self.keys) }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "about": self.about.json(), "suite": self.suite, "keys": hex(&self.keys), "jid": hex(&self.joiner_id), "mid": hex(&self.member_id),
            "nj": hex(&self.nonce_j), "nm": hex(&self.nonce_m), "sig": hex(&self.sig),
        })
    }

    pub fn from_json(value: &Value) -> Result<Asking, String> {
        let suite = value.get("suite").and_then(Value::as_u64).and_then(|n| u16::try_from(n).ok()).ok_or("the request has no suite")?;
        Ok(Asking {
            about: About::from_json(value.get("about").ok_or("the request says nothing about the machine")?),
            suite,
            keys: unhex(text(value, "keys")?, MAX_KEYS_BYTES)?,
            joiner_id: unhex32(text(value, "jid")?)?,
            member_id: unhex32(text(value, "mid")?)?,
            nonce_j: unhex16(text(value, "nj")?)?,
            nonce_m: unhex16(text(value, "nm")?)?,
            sig: unhex(text(value, "sig")?, MAX_SIG_BYTES)?,
        })
    }
}

/// What a member sends the founder about a request: the request, and the code and the fingerprint as the member shows them.
pub fn relay_message(asking: &Asking) -> Value {
    json!({"t": "join-relay", "v": 1, "ask": asking.to_json(), "code": asking.code(), "fp": asking.fingerprint()})
}

/// The founder's reading of a relayed request. `sender` is the id of the member that sent it (the network proved it).
/// The request must be the one the joiner made to that member, signed by the joiner's keys, and the code and the
/// fingerprint the relay names must be the ones the data gives.
pub fn read_relay(message: &Value, sender: &[u8; 32]) -> Result<Asking, String> {
    let asking = Asking::from_json(message.get("ask").ok_or("a relay without a request")?)?;
    if !ct_eq(&asking.member_id, sender) {
        return Err("the request was made to another machine than the one that forwards it".to_string());
    }
    asking.verify()?;
    let code = text(message, "code")?;
    let fp = text(message, "fp")?;
    if code != asking.code() || fp != asking.fingerprint() {
        return Err("the code or the fingerprint named by the relay is not the one of the request: the relay altered it".to_string());
    }
    Ok(asking)
}

/// Waits for the next message of a stream, at most `limit`.
async fn next(recv: &mut iroh::endpoint::RecvStream, limit: Duration, what: &str) -> Result<Value, String> {
    match tokio::time::timeout(limit, recv_json(recv)).await {
        Ok(message) => message,
        Err(_) => Err(format!("{what}: no answer within {} seconds", limit.as_secs())),
    }
}

/// What a joiner gets back: the list of members, as signed, and the addresses the answering machine holds for them.
#[derive(Debug)]
pub struct Joined {
    pub list: Value,
    pub hints: Value,
}

/// The joiner's half, on a connection to a serving machine. `network` is the name and the short id of the network that the
/// person asked for: the machine answers only when it serves that network. `show` is told the member's name, the six digits and the
/// fingerprint of this machine as soon as they are known; `wait` is how long to wait for the person. `listen` is the UDP port
/// this machine serves on (the members dial it at the address they saw the request come from). Returns the list of members, as
/// signed, and the addresses of the members; the caller checks the list (`devices::accept`, `check_joined`).
pub async fn joiner_side(
    conn: &Connection,
    identity: &Identity,
    name: &str,
    network: Option<(&str, &str)>,
    listen: Option<u16>,
    wait: Duration,
    show: &mut (dyn FnMut(&str, &str, &str) + Send),
) -> Result<Joined, String> {
    let (mut send, mut recv) = conn.open_bi().await.map_err(s)?;
    let about = About::this_machine(name);
    let nonce_j = nonce()?;
    let my_keys = identity.verify.to_bytes();
    send_json(
        &mut send,
        &json!({
            "t": "join", "v": 1, "name": about.name, "os": about.os, "arch": about.arch, "azci": about.azci,
            "suite": identity.verify.suite.0, "keys": hex(&my_keys), "commit": hex(&commit_of(&nonce_j)),
            "net": network.map(|(name, id)| json!({"name": name, "id": id})), "listen": listen,
        }),
    )
    .await?;
    let challenge = next(&mut recv, Duration::from_secs(30), "the machine").await?;
    match text(&challenge, "t")? {
        "join-nonce" => {}
        "join-no" => return Err(format!("it does not take this request: {}", text(&challenge, "why").unwrap_or("no reason given"))),
        _ => return Err("the machine answered something other than a challenge".to_string()),
    }
    let nonce_m = unhex16(text(&challenge, "nm")?)?;
    let member_name = clean_name(text(&challenge, "member").unwrap_or("machine"));
    let transcript = Transcript { joiner_id: *identity.id().as_bytes(), member_id: *conn.remote_id().as_bytes(), joiner_keys: my_keys, nonce_j, nonce_m };
    let signature = keys::sign(identity, DOMAIN_JOIN, &transcript.bytes())?;
    send_json(&mut send, &json!({"t": "join-reveal", "nj": hex(&nonce_j), "sig": hex(&signature)})).await?;
    let _ = send.finish();
    show(&member_name, &show_digits(&transcript.digits()), &fingerprint(&transcript.joiner_id, &transcript.joiner_keys));
    let answer = next(&mut recv, wait, "nobody accepted").await?;
    match text(&answer, "t")? {
        "join-ok" => {
            let list = answer.get("list").cloned().ok_or_else(|| "the answer has no list of members".to_string())?;
            Ok(Joined { list, hints: answer.get("hints").cloned().unwrap_or(Value::Null) })
        }
        "join-no" => Err(format!("the request was not accepted: {}", text(&answer, "why").unwrap_or("no reason given"))),
        _ => Err("the machine answered something other than an acceptance".to_string()),
    }
}

/// The member a joiner may trust the list for: it must list this machine with these keys, and the machine that was asked.
pub fn check_joined(list: &super::devices::List, identity: &Identity, asked_id: &str) -> Result<(), String> {
    match list.find(&identity.id_hex()) {
        Some(me) if me.keys == hex(&identity.verify.to_bytes()) && me.suite == identity.verify.suite.0 => {}
        _ => return Err("the list of members does not have this machine with its keys".to_string()),
    }
    if list.find(asked_id).is_none() {
        return Err("the machine that was asked is not in the list it gave".to_string());
    }
    Ok(())
}

#[cfg(test)]
#[path = "pair_test.rs"]
mod tests;
