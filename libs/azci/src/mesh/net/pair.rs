//! Joining a mesh: "machine xyz wants to join", and a person who compares two screens.
//!
//! A new machine (`azci join`) finds a serving machine on the local network, opens a connection on the protocol for machines that are no member
//! (`stranger.rs`) and sends a request. Nothing is typed and nothing is accepted by itself:
//!
//! ```text
//! joiner -> member   join       name, system, version (capped), public keys, COMMIT = hash(nonce_j)
//! member -> joiner   nonce      nonce_m, the member's name and id
//! joiner -> member   reveal     nonce_j, SIGNATURE of the transcript with the joiner's own signing key
//! both show          a code of six digits and the fingerprint of the joiner's keys
//! ... a person compares the two screens, then accepts on a member (the founder; others ask the founder) ...
//! member -> joiner   accepted   the list of members, signed by the owner, with the joiner in it, and the public keys of the owner
//! ```
//!
//! The transcript holds both ids, where iroh dials both machines, 32 bytes that only this connection gives (the exporter of its TLS) and both
//! nonces. The joiner commits to its nonce before it sees the member's, so neither side can steer the six digits: a machine in the middle has two
//! connections, so the two screens get different digits, except by luck (1 in a million per try). The
//! digits are the quick check. The fingerprint (80 bits of a hash of the joiner's id, which is the digest of its keys) is the strong one, and the
//! only one that survives a relay (below): compare it too.
//!
//! A member that is not the founder cannot accept. It forwards the request to the founder (`join-relay`) and the founder
//! shows it with the same code and fingerprint. The founder does not take them from the relay: it computes both again from
//! the data and from the joiner's own signature, so a relay that changes the code, the fingerprint, the keys or anything
//! the transcript covers is refused, and a relay that swaps the whole joiner for a machine of its own shows the founder a
//! fingerprint that is not the one on the joiner's screen.
//!
//! The keys of the owner come with the list, from a machine that has proved nothing yet. The person confirmed the short id of the network, which is
//! a digest of those keys, so the caller compares the two (`client::join_candidates`) before it believes the list.

use std::time::Duration;

use azlin_mesh::Id;
use azul_crypto::{
    ct::ct_eq,
    hash::{hash_role, HashRole},
    rng::OsRng,
    sig::VerifyKeys,
    Rng,
};
use iroh::{endpoint::Connection, EndpointId};
use serde_json::{json, Value};

use super::{
    keys::{self, Identity, DOMAIN_JOIN, MAX_SIG_BYTES},
    limits::MAX_ABOUT,
    members::{clean_name, Member, Role, View},
    stranger::{self, Asks, Net, Tells, MOST_ANSWERED},
    util::{hex, s, unhex},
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

pub fn unhex16(text: &str) -> Result<[u8; 16], String> {
    let bytes = unhex(text, 16)?;
    <[u8; 16]>::try_from(bytes.as_slice()).map_err(|_| "not 16 bytes".to_string())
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
    pub joiner_id: Id,
    pub member_id: Id,
    /// Where iroh dials the two: the connection proved it to the other side.
    pub joiner_dial: EndpointId,
    pub member_dial: EndpointId,
    /// What only this connection gives ([`stranger::bind_of`]).
    pub bind: [u8; 32],
    pub nonce_j: [u8; 16],
    pub nonce_m: [u8; 16],
}

impl Transcript {
    pub fn bytes(&self) -> Vec<u8> {
        // every part has a fixed length: there is one way to read this
        let mut out = b"azci-join-transcript-v2\0".to_vec();
        out.extend_from_slice(self.joiner_id.bytes());
        out.extend_from_slice(self.member_id.bytes());
        out.extend_from_slice(self.joiner_dial.as_bytes());
        out.extend_from_slice(self.member_dial.as_bytes());
        out.extend_from_slice(&self.bind);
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

/// The fingerprint of a machine: 80 bits of a hash of its id, `3f9a-0c11-77de-a402-9b5e`. The id is the digest of its keys.
pub fn fingerprint(id: &Id) -> String {
    let mut data = b"azci-fingerprint-v2\0".to_vec();
    data.extend_from_slice(id.bytes());
    let digest = hash_role(HashRole::Id, &data).bytes;
    groups(digest.get(..10).unwrap_or(&digest))
}

/// The fingerprint of the keys of an owner, for the person to write down.
pub fn owner_fingerprint(keys: &VerifyKeys) -> String {
    let mut data = b"azci-owner-fingerprint-v1\0".to_vec();
    data.extend_from_slice(&hash_role(HashRole::Id, &keys.to_bytes()).bytes);
    let digest = hash_role(HashRole::Id, &data).bytes;
    groups(digest.get(..10).unwrap_or(&digest))
}

/// A request to join, as a member holds it: what the machine said and its proof.
#[derive(Clone, Debug)]
pub struct Asking {
    pub about: About,
    /// The public keys of the machine. Its id is their digest.
    pub keys: VerifyKeys,
    pub joiner_dial: EndpointId,
    /// The member the machine talked to.
    pub member_id: Id,
    pub member_dial: EndpointId,
    pub bind: [u8; 32],
    pub nonce_j: [u8; 16],
    pub nonce_m: [u8; 16],
    /// The machine's signature of the transcript with its own signing key.
    pub sig: Vec<u8>,
}

impl Asking {
    pub fn joiner_id(&self) -> Id {
        Id::of(&self.keys)
    }

    pub fn transcript(&self) -> Transcript {
        Transcript {
            joiner_id: self.joiner_id(),
            member_id: self.member_id,
            joiner_dial: self.joiner_dial,
            member_dial: self.member_dial,
            bind: self.bind,
            nonce_j: self.nonce_j,
            nonce_m: self.nonce_m,
        }
    }

    /// Checks the machine's signature of the transcript with the keys it named.
    pub fn verify(&self) -> Result<(), String> {
        keys::verify(&self.keys, DOMAIN_JOIN, &self.transcript().bytes(), &self.sig).map_err(|why| format!("the request to join is not signed by the keys it names: {why}"))
    }

    /// The six digits as they are shown.
    pub fn code(&self) -> String {
        show_digits(&self.transcript().digits())
    }

    pub fn fingerprint(&self) -> String {
        fingerprint(&self.joiner_id())
    }

    /// The machine as a member of the list.
    pub fn member(&self) -> Member {
        Member { id: self.joiner_id(), name: self.about.name.clone(), role: Role::Member, dial: Some(self.joiner_dial) }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "about": self.about.json(), "keys": hex(&self.keys.to_bytes()), "jd": self.joiner_dial.to_string(), "mid": self.member_id.to_string(),
            "md": self.member_dial.to_string(), "bind": hex(&self.bind), "nj": hex(&self.nonce_j), "nm": hex(&self.nonce_m), "sig": hex(&self.sig),
        })
    }

    pub fn from_json(value: &Value) -> Result<Asking, String> {
        let text = |key: &str| value.get(key).and_then(Value::as_str).ok_or_else(|| format!("the request has no {key}"));
        let dial = |key: &str| text(key)?.parse::<EndpointId>().map_err(|why| format!("{key} of the request: {why}"));
        Ok(Asking {
            about: About::from_json(value.get("about").ok_or("the request says nothing about the machine")?),
            keys: keys::verify_keys_of(text("keys")?)?,
            joiner_dial: dial("jd")?,
            member_id: Id::parse(text("mid")?).ok_or("the request names no member")?,
            member_dial: dial("md")?,
            bind: super::util::unhex32(text("bind")?)?,
            nonce_j: unhex16(text("nj")?)?,
            nonce_m: unhex16(text("nm")?)?,
            sig: unhex(text("sig")?, MAX_SIG_BYTES)?,
        })
    }
}

/// The founder's reading of a relayed request. `sender` is the member that sent it, as the link proved it, with its place in the list.
/// The request must be the one the joiner made to that member, signed by the joiner's keys, and the code and the
/// fingerprint the relay names must be the ones the data gives.
pub fn read_relay(ask: &Value, code: &str, fp: &str, sender: &Member) -> Result<Asking, String> {
    let asking = Asking::from_json(ask)?;
    if !ct_eq(asking.member_id.bytes(), sender.id.bytes()) || sender.dial != Some(asking.member_dial) {
        return Err("the request was made to another machine than the one that forwards it".to_string());
    }
    asking.verify()?;
    if code != asking.code() || fp != asking.fingerprint() {
        return Err("the code or the fingerprint named by the relay is not the one of the request: the relay altered it".to_string());
    }
    Ok(asking)
}

/// Waits for the next message of a stream, at most `limit`.
async fn next(recv: &mut iroh::endpoint::RecvStream, limit: Duration, what: &str) -> Result<Tells, String> {
    match tokio::time::timeout(limit, stranger::receive(recv, MOST_ANSWERED)).await {
        Ok(message) => message,
        Err(_) => Err(format!("{what}: no answer within {} seconds", limit.as_secs())),
    }
}

/// What a joiner gets back.
#[derive(Debug)]
pub struct Joined {
    /// The list of the members, as signed.
    pub list: String,
    /// The keys of its owner, as the answering machine says. They count when their digest is the id of the network that the person confirmed.
    pub owner: VerifyKeys,
    /// The addresses the answering machine holds for the members.
    pub hints: Value,
    /// The id that the answering machine says it has. The list has to say the same.
    pub member: Id,
}

/// The joiner's half, on a connection to a serving machine. `network` is the network that the
/// person asked for: the machine answers only when it serves that network. `show` is told the member's name, the six digits and the
/// fingerprint of this machine as soon as they are known; `wait` is how long to wait for the person. `listen` is the UDP port
/// this machine serves on (the members dial it at the address they saw the request come from). The caller checks the list
/// ([`super::members::read_first`], [`check_joined`]).
pub async fn joiner_side(
    conn: &Connection,
    identity: &Identity,
    name: &str,
    network: Option<Net>,
    listen: Option<u16>,
    wait: Duration,
    show: &mut (dyn FnMut(&str, &str, &str) + Send),
) -> Result<Joined, String> {
    let (mut send, mut recv) = conn.open_bi().await.map_err(s)?;
    let nonce_j = nonce()?;
    let ask = Asks::Join { about: About::this_machine(name).json(), keys: identity.keys_hex(), commit: hex(&commit_of(&nonce_j)), net: network, listen };
    stranger::send(&mut send, &ask).await?;
    let (nonce_m, member_name, member) = match next(&mut recv, Duration::from_secs(30), "the machine").await? {
        Tells::Nonce { nonce, machine, id } => (unhex16(&nonce)?, clean_name(&machine), Id::parse(&id).ok_or("the machine told an id that is none")?),
        Tells::Refused { why } => return Err(format!("it does not take this request: {why}")),
        Tells::About { .. } | Tells::Accepted { .. } | Tells::NotKnown => return Err("the machine answered something other than a challenge".to_string()),
    };
    let transcript =
        Transcript { joiner_id: identity.id(), member_id: member, joiner_dial: identity.dial(), member_dial: conn.remote_id(), bind: stranger::bind_of(conn)?, nonce_j, nonce_m };
    let signature = keys::sign(identity, DOMAIN_JOIN, &transcript.bytes())?;
    stranger::send(&mut send, &Asks::Reveal { nonce: hex(&nonce_j), sig: hex(&signature) }).await?;
    // drop: a stream that is closed already shows at the next read
    let _ = send.finish();
    show(&member_name, &show_digits(&transcript.digits()), &fingerprint(&transcript.joiner_id));
    match next(&mut recv, wait, "nobody accepted").await? {
        Tells::Accepted { list, owner, hints } => Ok(Joined { list, owner: keys::verify_keys_of(&owner)?, hints, member }),
        Tells::Refused { why } => Err(format!("the request was not accepted: {why}")),
        Tells::About { .. } | Tells::Nonce { .. } | Tells::NotKnown => Err("the machine answered something other than an acceptance".to_string()),
    }
}

/// The member a joiner may trust the list for: it must list this machine, dialed where it is, and the machine that was asked (`asked`, which iroh proved
/// to be at `at`).
pub fn check_joined(view: &View, identity: &Identity, asked: &Id, at: EndpointId) -> Result<(), String> {
    if view.find(&identity.id()).and_then(|me| me.dial) != Some(identity.dial()) {
        return Err("the list of members does not have this machine with its keys".to_string());
    }
    if view.find(asked).and_then(|member| member.dial) != Some(at) {
        return Err("the machine that was asked is not in the list it gave".to_string());
    }
    Ok(())
}

#[cfg(test)]
#[path = "pair_test.rs"]
mod tests;
