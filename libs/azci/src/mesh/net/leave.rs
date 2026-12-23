//! The message of a machine that leaves its network: it asks the machine that holds the owner key to take it out of the
//! list. The machine signs it with its own keys, so that machine reads it as the word of that member and no other. The public keys come beside
//! the message: the list names the member by their digest.
//!
//! ```text
//! envelope  {"v":1,"body":"<hex of the JSON below>","sig":"<hex of the signature set>"}   (domain azci-mesh-leave-v1)
//! body      {"v":1,"signer":"<id of the member>","net":"<id of the network>","issued":T}
//! ```

use azul_crypto::sig::VerifyKeys;
use serde_json::{json, Value};

use super::{
    keys::{self, Identity, DOMAIN_LEAVE, MAX_SIG_BYTES},
    limits::SKEW_S,
    members::Member,
    util::{hex, s, unhex},
};

/// How long a message of leaving is read as new: a leaving that was signed a day ago is not read as one.
pub const VALID_S: u64 = 600;
const MAX_BODY_BYTES: usize = 4096;

fn body(signer: &str, net: &str, issued: u64) -> Vec<u8> {
    serde_json::to_vec(&json!({"v": 1, "signer": signer, "net": net, "issued": issued})).unwrap_or_default()
}

/// The signed message of `identity` for the network with the id `net` (the full id of the list).
pub fn sign(identity: &Identity, net: &str, now: u64) -> Result<Value, String> {
    let body = body(&identity.id_text(), net, now);
    let signature = keys::sign(identity, DOMAIN_LEAVE, &body)?;
    Ok(json!({"v": 1, "body": hex(&body), "sig": hex(&signature)}))
}

/// Checks the message of `member` (whom the link proved), signed with `keys`, for the network `net`.
pub fn open(envelope: &Value, member: &Member, keys: &VerifyKeys, net: &str, now: u64) -> Result<(), String> {
    if envelope.get("v").and_then(Value::as_u64) != Some(1) {
        return Err("the message of leaving is of a version this AzCI cannot read".to_string());
    }
    let body_hex = envelope.get("body").and_then(Value::as_str).ok_or("the message of leaving has no body")?;
    let sig_hex = envelope.get("sig").and_then(Value::as_str).ok_or("the message of leaving has no signature")?;
    let body_bytes = unhex(body_hex, MAX_BODY_BYTES)?;
    let signature = unhex(sig_hex, MAX_SIG_BYTES)?;
    keys::verify(keys, DOMAIN_LEAVE, &body_bytes, &signature)?;
    let value: Value = serde_json::from_slice(&body_bytes).map_err(s)?;
    if value.get("signer").and_then(Value::as_str) != Some(member.id_text().as_str()) {
        return Err("the message of leaving is signed by another machine than the one on this connection".to_string());
    }
    if value.get("net").and_then(Value::as_str) != Some(net) {
        return Err("the message of leaving is for another network".to_string());
    }
    let issued = value.get("issued").and_then(Value::as_u64).ok_or("the message of leaving has no date")?;
    if issued > now + SKEW_S || now > issued + VALID_S {
        return Err("the message of leaving is not of this moment: the clocks of the two machines differ, or it is old".to_string());
    }
    Ok(())
}

#[cfg(test)]
#[path = "leave_test.rs"]
mod tests;
