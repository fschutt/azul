//! Check 7 of a node before an image goes live: a phone's approval (`azlin-activate-v1`), verified
//! by the node itself against an approver list (`azlin-approvers-v1`) that no single device and no
//! control-database writer can change (KEYVAULT25 5.5).
//!
//! The phone signs the activation statement with its approval key (ECDSA P-256 over SHA-256, DER),
//! after Face ID. An approver list `n+1` counts only with signatures of two different groups: the
//! current release key, the next release key, an approver of list `n`. List 1, the genesis, is
//! signed by both release keys. A node keeps the highest list it accepted beside its floors, walks
//! the chain from there, and never stops below the `approvers_min` of the image it installs.

use p256::ecdsa::signature::Verifier;

use crate::image::{Channel, ImageManifest};
use crate::keys::ed;
use crate::release::key_id;

/// The first line of an activation statement.
pub const ACTIVATE_FORMAT: &str = "azlin-activate-v1";
/// The first line of an approver list.
pub const APPROVERS_FORMAT: &str = "azlin-approvers-v1";
/// The domain of every signature over an approver list.
pub const APPROVERS_SIG_DOMAIN: &str = "azlin-approvers-sig-v1";

/// The statement's keys, in the order the phone writes them.
pub const KEYS: [&str; 17] = [
    "image_slug",
    "version",
    "arch",
    "channel",
    "floor",
    "manifest_sha256",
    "image_sig_key_id",
    "not_after",
    "nonce",
    "created",
    "expires",
    "requester",
    "approver",
    "approver_set",
    "method",
    "tier",
    "approved_at",
];

/// A parsed activation approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activation {
    /// Every `key=value` of the statement, in [`KEYS`] order.
    pub fields: Vec<(String, String)>,
    /// The bytes the phone signed: the statement up to the `sig=` line.
    pub signed: Vec<u8>,
    /// The DER signature.
    pub sig: Vec<u8>,
}

impl Activation {
    pub fn get(&self, key: &str) -> &str {
        self.fields
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .unwrap_or("")
    }

    fn int(&self, key: &str) -> Result<i64, String> {
        self.get(key)
            .parse()
            .map_err(|_| format!("approval: {key} is not a number"))
    }

    /// Parses an approval file: the format line, every key of [`KEYS`] once and in order, then
    /// `sig=<base64 DER>`, each line ending in a newline.
    pub fn parse(text: &str) -> Result<Activation, String> {
        let at = text
            .rfind("sig=")
            .filter(|i| *i == 0 || text.as_bytes().get(i - 1) == Some(&b'\n'))
            .ok_or("approval: no sig= line")?;
        let (signed, sig_line) = text.split_at(at);
        let sig_b64 = sig_line
            .strip_prefix("sig=")
            .and_then(|s| s.strip_suffix('\n'))
            .ok_or("approval: the sig= line ends the file with a newline")?;
        let sig = crate::b64_decode(sig_b64).ok_or("approval: sig= is not base64")?;
        let mut lines = signed.split_terminator('\n');
        if lines.next() != Some(ACTIVATE_FORMAT) {
            return Err(format!("approval: not {ACTIVATE_FORMAT}"));
        }
        let mut fields = Vec::new();
        for key in KEYS {
            let line = lines
                .next()
                .ok_or_else(|| format!("approval: {key}= is missing"))?;
            let value = line
                .strip_prefix(key)
                .and_then(|r| r.strip_prefix('='))
                .ok_or_else(|| format!("approval: {key}= expected, found {line:?}"))?;
            fields.push((key.to_string(), value.to_string()));
        }
        if lines.next().is_some() {
            return Err("approval: lines after approved_at".into());
        }
        Ok(Activation {
            fields,
            signed: signed.as_bytes().to_vec(),
            sig,
        })
    }
}

/// The keys the phone appends to the requester's part of a statement, in this order.
pub const PHONE_KEYS: [&str; 3] = ["method", "tier", "approved_at"];

/// The requester's part of a statement: the format line and every key of [`KEYS`] before
/// [`PHONE_KEYS`], from `fields` (what azctl sends and the phone shows).
pub fn request_text(fields: &[(&str, String)]) -> String {
    let mut s = format!("{ACTIVATE_FORMAT}\n");
    for key in &KEYS[..KEYS.len() - PHONE_KEYS.len()] {
        let v = fields
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        s.push_str(&format!("{key}={v}\n"));
    }
    s
}

/// `request` (a [`request_text`]) completed by the phone: how it checked its owner, the tier,
/// and when. These are the bytes it signs.
pub fn complete(request: &str, method: &str, tier: &str, approved_at: i64) -> String {
    format!("{request}method={method}\ntier={tier}\napproved_at={approved_at}\n")
}

/// The approval file: the signed statement, then `sig=<base64 DER>`.
pub fn activation_file(signed: &str, der: &[u8]) -> String {
    format!("{signed}sig={}\n", crate::b64(der))
}

/// The statement for `fields` in [`KEYS`] order, unsigned (what the phone signs).
pub fn statement(fields: &[(&str, String)]) -> String {
    let mut s = format!("{ACTIVATE_FORMAT}\n");
    for key in KEYS {
        let v = fields
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        s.push_str(&format!("{key}={v}\n"));
    }
    s
}

/// One approver of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approver {
    /// The phone's device id.
    pub device_id: String,
    /// Its approval key: a SEC1 P-256 public key.
    pub public_key: Vec<u8>,
    /// When it was added (unix seconds).
    pub added: i64,
    /// A name for people.
    pub name: String,
}

impl Approver {
    /// Its line in an `azlin-approvers-v1` document.
    pub fn line(&self) -> String {
        format!(
            "approver={} p256-ecdsa {} {} {}\n",
            self.device_id,
            crate::b64(&self.public_key),
            self.added,
            self.name
        )
    }
}

/// The `azlin-approvers-v1` document of list `seq` on top of the list whose document hashes to
/// `prev_sha256` (none for the genesis), naming `approvers` in this order.
pub fn approvers_document(seq: u64, prev_sha256: Option<&str>, approvers: &[Approver]) -> String {
    let mut doc = format!(
        "{APPROVERS_FORMAT}\nseq={seq}\nprev_sha256={}\n",
        prev_sha256.unwrap_or("none")
    );
    for a in approvers {
        doc.push_str(&a.line());
    }
    doc
}

/// An approver list, as accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApproverSet {
    pub seq: u64,
    /// The SHA-256 of the previous list's document; None for the genesis.
    pub prev_sha256: Option<String>,
    pub approvers: Vec<Approver>,
    /// The document as stored, which the next list's `prev_sha256` names.
    pub doc: String,
}

impl ApproverSet {
    /// The SHA-256 of the document, in hex.
    pub fn sha256(&self) -> String {
        crate::hex(&crate::sha256(self.doc.as_bytes()))
    }

    /// Parses an `azlin-approvers-v1` document:
    /// `seq=<n>`, `prev_sha256=<hex or none>`, then `approver=<device id> p256-ecdsa <base64 SEC1
    /// key> <added> <name>` lines.
    pub fn parse(doc: &str) -> Result<ApproverSet, String> {
        let mut lines = doc.split_terminator('\n');
        if lines.next() != Some(APPROVERS_FORMAT) || !doc.ends_with('\n') {
            return Err(format!("approver list: not {APPROVERS_FORMAT}"));
        }
        let seq: u64 = lines
            .next()
            .and_then(|l| l.strip_prefix("seq="))
            .and_then(|v| v.parse().ok())
            .filter(|s| *s >= 1)
            .ok_or("approver list: seq=<n> from 1")?;
        let prev = lines
            .next()
            .and_then(|l| l.strip_prefix("prev_sha256="))
            .ok_or("approver list: prev_sha256= is missing")?;
        let prev_sha256 = match (seq, prev) {
            (1, "none") => None,
            (s, p) if s > 1 && p.len() == 64 && p.bytes().all(|b| b.is_ascii_hexdigit()) => {
                Some(p.to_ascii_lowercase())
            }
            _ => return Err("approver list: the genesis has prev_sha256=none, every later list the previous one's hash".into()),
        };
        let mut approvers = Vec::new();
        for line in lines {
            let rest = line
                .strip_prefix("approver=")
                .ok_or_else(|| format!("approver list: {line:?} is not an approver= line"))?;
            let mut p = rest.splitn(5, ' ');
            let (Some(id), Some(scheme), Some(key), Some(added)) =
                (p.next(), p.next(), p.next(), p.next())
            else {
                return Err(format!("approver list: {line:?}"));
            };
            if scheme != "p256-ecdsa" {
                return Err(format!(
                    "approver list: {id}: scheme {scheme}, not p256-ecdsa"
                ));
            }
            let public_key =
                crate::b64_decode(key).ok_or_else(|| format!("approver list: {id}: key"))?;
            p256::ecdsa::VerifyingKey::from_sec1_bytes(&public_key)
                .map_err(|_| format!("approver list: {id}: not a P-256 public key"))?;
            if id.is_empty() || approvers.iter().any(|a: &Approver| a.device_id == id) {
                return Err(format!("approver list: device {id:?} empty or twice"));
            }
            approvers.push(Approver {
                device_id: id.to_string(),
                public_key,
                added: added
                    .parse()
                    .map_err(|_| format!("approver list: {id}: added"))?,
                name: p.next().unwrap_or("").to_string(),
            });
        }
        Ok(ApproverSet {
            seq,
            prev_sha256,
            approvers,
            doc: doc.to_string(),
        })
    }

    fn approver(&self, device_id: &str) -> Option<&Approver> {
        self.approvers.iter().find(|a| a.device_id == device_id)
    }
}

/// What a signature over an approver list covers.
pub fn approvers_message(doc: &str) -> Vec<u8> {
    let mut m = format!("{APPROVERS_SIG_DOMAIN}\n").into_bytes();
    m.extend_from_slice(doc.as_bytes());
    m
}

/// A release key's signature line over an approver list: `release <key id> <base64>`.
pub fn sign_approvers_release(key: &ed25519_dalek::SigningKey, doc: &str) -> String {
    let pubkey = crate::b64(key.verifying_key().as_bytes());
    format!(
        "release {} {}\n",
        key_id(&pubkey),
        ed::sign_b64(key, &approvers_message(doc))
    )
}

/// An approver's signature line over an approver list: `approver <device id> <base64 DER>`.
pub fn sign_approvers_device(key: &p256::ecdsa::SigningKey, device_id: &str, doc: &str) -> String {
    use p256::ecdsa::signature::Signer;
    let sig: p256::ecdsa::Signature = key.sign(&approvers_message(doc));
    approver_sig_line(device_id, sig.to_der().as_bytes())
}

/// The signature line of an approver whose key made `der` over [`approvers_message`].
pub fn approver_sig_line(device_id: &str, der: &[u8]) -> String {
    format!("approver {device_id} {}\n", crate::b64(der))
}

/// Whether `der` is an ECDSA P-256 signature of `msg` by the SEC1 key `public_key`.
pub fn p256_verify(public_key: &[u8], msg: &[u8], der: &[u8]) -> bool {
    let Ok(vk) = p256::ecdsa::VerifyingKey::from_sec1_bytes(public_key) else {
        return false;
    };
    let Ok(sig) = p256::ecdsa::Signature::from_der(der) else {
        return false;
    };
    vk.verify(msg, &sig).is_ok()
}

/// How many different groups signed `doc`: the release keys among `release_keys` that signed
/// (each a group, at most the current and the next), plus one when an approver of `previous`
/// signed. Two approvers are one group.
pub fn groups(
    doc: &str,
    sigs: &str,
    release_keys: &[String],
    previous: Option<&ApproverSet>,
) -> usize {
    let msg = approvers_message(doc);
    let mut release_ids: Vec<String> = Vec::new();
    let mut approver = false;
    for line in sigs.lines() {
        let mut p = line.split_whitespace();
        match (p.next(), p.next(), p.next(), p.next()) {
            (Some("release"), Some(kid), Some(sig), None) => {
                let ok = release_keys
                    .iter()
                    .find(|k| key_id(k) == kid)
                    .is_some_and(|k| ed::verify_b64(k, &msg, sig).is_ok());
                if ok && !release_ids.iter().any(|r| r == kid) {
                    release_ids.push(kid.to_string());
                }
            }
            (Some("approver"), Some(id), Some(sig), None) => {
                let ok = previous
                    .and_then(|prev| prev.approver(id))
                    .zip(crate::b64_decode(sig))
                    .is_some_and(|(a, der)| p256_verify(&a.public_key, &msg, &der));
                approver |= ok;
            }
            _ => {}
        }
    }
    release_ids.len().min(2) + usize::from(approver)
}

/// One stored approver list: `approver_sets(seq, doc, sigs)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListRow {
    pub seq: u64,
    pub doc: String,
    pub sigs: String,
}

/// The newest approver list a node can accept: from `held` (the list it accepted before, or the
/// genesis when it holds none) along `rows`, each list on top of the previous by hash and signed
/// by two different groups. It never goes below `held`, and an answer below `approvers_min` (a
/// chain cut short, or a node that holds an old one) is an error.
pub fn walk_chain(
    held: Option<&ApproverSet>,
    rows: &[ListRow],
    release_keys: &[String],
    approvers_min: u64,
) -> Result<ApproverSet, String> {
    let row = |seq: u64| rows.iter().find(|r| r.seq == seq);
    let mut cur = match held {
        Some(h) => h.clone(),
        None => {
            let g = row(1).ok_or("no genesis approver list (seq 1)")?;
            let set = ApproverSet::parse(&g.doc)?;
            if set.seq != 1 || groups(&g.doc, &g.sigs, release_keys, None) < 2 {
                return Err("the genesis approver list is not signed by both release keys".into());
            }
            set
        }
    };
    let mut stopped = None;
    while let Some(next) = row(cur.seq + 1) {
        let set = match ApproverSet::parse(&next.doc) {
            Ok(s) if s.seq == next.seq => s,
            Ok(_) | Err(_) => {
                stopped = Some(format!("list {} does not read", next.seq));
                break;
            }
        };
        if set.prev_sha256.as_deref() != Some(cur.sha256().as_str()) {
            stopped = Some(format!(
                "list {} is not on top of list {}",
                set.seq, cur.seq
            ));
            break;
        }
        if groups(&next.doc, &next.sigs, release_keys, Some(&cur)) < 2 {
            stopped = Some(format!(
                "list {} lacks signatures of two different groups",
                set.seq
            ));
            break;
        }
        cur = set;
    }
    if cur.seq < approvers_min {
        return Err(format!(
            "the approver chain stops at list {} (the image needs {approvers_min}){}",
            cur.seq,
            stopped.map(|s| format!(": {s}")).unwrap_or_default()
        ));
    }
    Ok(cur)
}

/// Check 7: one of `approvals` (the `image_approvals` rows of the image) names this exact image
/// (slug, version, arch, channel, floor, the SHA-256 of `manifest_bytes`, the signing key
/// `sig_key_id`), is not past its `not_after` at `now`, was given with a biometric at the strong
/// tier, and is signed by an approver of `approvers`, the node's current list. The approver's id.
pub fn check_activation(
    approvals: &[String],
    manifest_bytes: &[u8],
    m: &ImageManifest,
    sig_key_id: &str,
    approvers: &ApproverSet,
    now: i64,
) -> Result<String, String> {
    if approvals.is_empty() {
        return Err(format!(
            "check 7: {} {} has no phone approval: a release image goes live only with one",
            m.image_slug, m.version
        ));
    }
    let manifest_sha256 = ImageManifest::sha256_of(manifest_bytes);
    let mut why = Vec::new();
    for text in approvals {
        match check_one(text, &manifest_sha256, m, sig_key_id, approvers, now) {
            Ok(id) => return Ok(id),
            Err(e) => why.push(e),
        }
    }
    Err(format!("check 7: no approval holds: {}", why.join("; ")))
}

fn check_one(
    text: &str,
    manifest_sha256: &str,
    m: &ImageManifest,
    sig_key_id: &str,
    approvers: &ApproverSet,
    now: i64,
) -> Result<String, String> {
    let a = Activation::parse(text)?;
    let floor = m.floor.as_deref().unwrap_or("");
    for (key, want) in [
        ("image_slug", m.image_slug.as_str()),
        ("version", m.version.as_str()),
        ("arch", m.arch.as_str()),
        ("channel", m.channel.as_str()),
        ("floor", floor),
        ("manifest_sha256", manifest_sha256),
        ("image_sig_key_id", sig_key_id),
    ] {
        if a.get(key) != want {
            return Err(format!(
                "{key} is {:?}, the image's is {want:?}",
                a.get(key)
            ));
        }
    }
    if m.channel != Channel::Release {
        return Err("an approval is for release images".into());
    }
    if now > a.int("not_after")? {
        return Err(format!("expired at {} (not_after)", a.get("not_after")));
    }
    let approver = approvers.approver(a.get("approver")).ok_or_else(|| {
        format!(
            "{} is not in approver list {}",
            a.get("approver"),
            approvers.seq
        )
    })?;
    if !matches!(a.get("method"), "face" | "fingerprint") || a.get("tier") != "strong" {
        return Err(format!(
            "method {} at tier {}: a biometric at the strong tier",
            a.get("method"),
            a.get("tier")
        ));
    }
    if !p256_verify(&approver.public_key, &a.signed, &a.sig) {
        return Err(format!("the signature is not {}'s", approver.device_id));
    }
    Ok(approver.device_id.clone())
}

/// Signs a statement as the phone does (tests and the GUI's fixtures): the statement, then
/// `sig=<base64 DER>`.
pub fn sign_activation(key: &p256::ecdsa::SigningKey, unsigned: &str) -> String {
    use p256::ecdsa::signature::Signer;
    let sig: p256::ecdsa::Signature = key.sign(unsigned.as_bytes());
    activation_file(unsigned, sig.to_der().as_bytes())
}

/// An approval key from 32 bytes (the stand-in phone of the tests and the GUI's fixtures; a real
/// phone's key never leaves its Secure Enclave).
pub fn approval_key_from_seed(seed: [u8; 32]) -> Result<p256::ecdsa::SigningKey, String> {
    p256::ecdsa::SigningKey::from_slice(&seed).map_err(|e| e.to_string())
}

/// The approvals of a file that holds several, one after the other: each starts with the format
/// line and ends with its `sig=` line.
pub fn split_approvals(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.split_inclusive('\n') {
        if line.trim_end() == ACTIVATE_FORMAT || out.is_empty() {
            out.push(String::new());
        }
        if let Some(cur) = out.last_mut() {
            cur.push_str(line);
        }
    }
    out.retain(|a| !a.trim().is_empty());
    out
}

/// The SEC1 public key of an approval key, in base64 (an approver line's key).
pub fn approver_public_key(key: &p256::ecdsa::SigningKey) -> String {
    crate::b64(key.verifying_key().to_encoded_point(false).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::{Artifact, CoveredProfile, FORMAT};

    fn release_key(n: u8) -> (ed25519_dalek::SigningKey, String) {
        let k = ed25519_dalek::SigningKey::from_bytes(&[n; 32]);
        let p = crate::b64(k.verifying_key().as_bytes());
        (k, p)
    }

    fn phone(n: u8) -> p256::ecdsa::SigningKey {
        p256::ecdsa::SigningKey::from_slice(&[n; 32]).unwrap()
    }

    fn list(
        seq: u64,
        prev: Option<&ApproverSet>,
        phones: &[(&str, &p256::ecdsa::SigningKey)],
    ) -> String {
        let mut d = format!(
            "{APPROVERS_FORMAT}\nseq={seq}\nprev_sha256={}\n",
            prev.map(|p| p.sha256()).unwrap_or_else(|| "none".into())
        );
        for (id, k) in phones {
            d.push_str(&format!(
                "approver={id} p256-ecdsa {} 1792000000 the owner's phone\n",
                approver_public_key(k)
            ));
        }
        d
    }

    fn manifest() -> ImageManifest {
        ImageManifest {
            format: FORMAT.into(),
            image_slug: "generic-x86-v1".into(),
            version: "v1.2.0".into(),
            arch: "x86".into(),
            cpu_baseline: "v1".into(),
            commit: "c0ffee".into(),
            source_date_epoch: 1,
            inputs: Default::default(),
            channel: Channel::Release,
            approvers_min: 1,
            floor: Some("v1.1.0".into()),
            min_from: Some("v1.0.0".into()),
            drivers: vec![],
            firmware: vec![],
            profiles: vec![CoveredProfile {
                slug: "qemu-x86-v1-virtio".into(),
                devices_sha256: "0".repeat(64),
            }],
            artifacts: vec![Artifact::of("kernel", b"kernel")],
        }
    }

    fn approval(
        m: &ImageManifest,
        bytes: &[u8],
        kid: &str,
        approver: &str,
        key: &p256::ecdsa::SigningKey,
    ) -> String {
        approval_by(m, bytes, kid, approver, key, "face", "strong")
    }

    /// [`approval`] made with `method` at `tier`, signed by the approver's own key.
    fn approval_by(
        m: &ImageManifest,
        bytes: &[u8],
        kid: &str,
        approver: &str,
        key: &p256::ecdsa::SigningKey,
        method: &str,
        tier: &str,
    ) -> String {
        let unsigned = statement(&[
            ("image_slug", m.image_slug.clone()),
            ("version", m.version.clone()),
            ("arch", m.arch.clone()),
            ("channel", "release".into()),
            ("floor", m.floor.clone().unwrap_or_default()),
            ("manifest_sha256", ImageManifest::sha256_of(bytes)),
            ("image_sig_key_id", kid.into()),
            ("not_after", "2000".into()),
            ("nonce", "ab".repeat(32)),
            ("created", "1000".into()),
            ("expires", "1120".into()),
            ("requester", "mac-1".into()),
            ("approver", approver.into()),
            ("approver_set", "1".into()),
            ("method", method.into()),
            ("tier", tier.into()),
            ("approved_at", "1010".into()),
        ]);
        sign_activation(key, &unsigned)
    }

    fn genesis(phones: &[(&str, &p256::ecdsa::SigningKey)]) -> (ListRow, Vec<String>) {
        let (cur, cur_pk) = release_key(1);
        let (next, next_pk) = release_key(2);
        let doc = list(1, None, phones);
        let sigs = format!(
            "{}{}",
            sign_approvers_release(&cur, &doc),
            sign_approvers_release(&next, &doc)
        );
        (ListRow { seq: 1, doc, sigs }, vec![cur_pk, next_pk])
    }

    #[test]
    fn a_node_takes_an_approval_of_this_exact_image_from_its_approver() {
        let p = phone(7);
        let (g, keys) = genesis(&[("phone-1", &p)]);
        let set = walk_chain(None, &[g], &keys, 1).unwrap();
        let m = manifest();
        let bytes = m.to_bytes();
        let a = approval(&m, &bytes, "5c1e0000", "phone-1", &p);
        assert_eq!(
            check_activation(std::slice::from_ref(&a), &bytes, &m, "5c1e0000", &set, 1500),
            Ok("phone-1".into())
        );
        // the same approval for another manifest, key, time or phone does not hold
        let mut other = m.clone();
        other.version = "v1.2.1".into();
        assert!(check_activation(
            std::slice::from_ref(&a),
            &other.to_bytes(),
            &other,
            "5c1e0000",
            &set,
            1500
        )
        .is_err());
        assert!(
            check_activation(std::slice::from_ref(&a), &bytes, &m, "99999999", &set, 1500).is_err()
        );
        assert!(
            check_activation(std::slice::from_ref(&a), &bytes, &m, "5c1e0000", &set, 2001).is_err(),
            "past not_after"
        );
        let forged = approval(&m, &bytes, "5c1e0000", "phone-1", &phone(8));
        assert!(check_activation(&[forged], &bytes, &m, "5c1e0000", &set, 1500).is_err());
        let touch = a.replace("method=face", "method=passcode");
        assert!(check_activation(&[touch], &bytes, &m, "5c1e0000", &set, 1500).is_err());
    }

    /// TESTREVIEW27 (approval.rs:668): the edited statement also broke its signature, so the
    /// biometric rule was never what refused it. Signed whole by the approver's own key, an
    /// approval by passcode, or by a biometric at a weaker tier, is refused by that rule; a
    /// fingerprint at the strong tier is taken.
    #[test]
    fn only_a_biometric_at_the_strong_tier_approves_even_when_signed() {
        let p = phone(7);
        let (g, keys) = genesis(&[("phone-1", &p)]);
        let set = walk_chain(None, &[g], &keys, 1).unwrap();
        let m = manifest();
        let bytes = m.to_bytes();
        let check = |method: &str, tier: &str| {
            let a = approval_by(&m, &bytes, "5c1e0000", "phone-1", &p, method, tier);
            check_activation(&[a], &bytes, &m, "5c1e0000", &set, 1500)
        };
        assert_eq!(check("fingerprint", "strong"), Ok("phone-1".into()));
        for (method, tier) in [
            ("passcode", "knowledge"),
            ("passcode", "strong"),
            ("face", "weak"),
            ("fingerprint", "knowledge"),
        ] {
            let why = check(method, tier).unwrap_err();
            assert!(
                why.contains("a biometric at the strong tier"),
                "{method}/{tier}: {why}"
            );
        }
    }

    #[test]
    fn a_node_refuses_an_image_without_a_phone_approval() {
        let p = phone(7);
        let (g, keys) = genesis(&[("phone-1", &p)]);
        let set = walk_chain(None, &[g], &keys, 1).unwrap();
        let m = manifest();
        let why = check_activation(&[], &m.to_bytes(), &m, "5c1e0000", &set, 1500).unwrap_err();
        assert!(why.starts_with("check 7"), "{why}");
    }

    #[test]
    fn an_approval_from_a_removed_phone_is_refused() {
        let (old, new) = (phone(7), phone(9));
        let (g, keys) = genesis(&[("phone-1", &old)]);
        let set1 = ApproverSet::parse(&g.doc).unwrap();
        let (cur, _) = release_key(1);
        let (next, _) = release_key(2);
        let doc2 = list(2, Some(&set1), &[("phone-2", &new)]);
        let sigs2 = format!(
            "{}{}",
            sign_approvers_release(&cur, &doc2),
            sign_approvers_release(&next, &doc2)
        );
        let set = walk_chain(
            None,
            &[
                g,
                ListRow {
                    seq: 2,
                    doc: doc2,
                    sigs: sigs2,
                },
            ],
            &keys,
            1,
        )
        .unwrap();
        assert_eq!(set.seq, 2);
        let m = manifest();
        let bytes = m.to_bytes();
        let a = approval(&m, &bytes, "5c1e0000", "phone-1", &old);
        assert!(check_activation(&[a], &bytes, &m, "5c1e0000", &set, 1500).is_err());
    }

    #[test]
    fn an_approver_list_needs_two_different_groups() {
        let (p1, p2) = (phone(7), phone(9));
        let (g, keys) = genesis(&[("phone-1", &p1)]);
        let set1 = ApproverSet::parse(&g.doc).unwrap();
        let (cur, _) = release_key(1);
        let doc2 = list(2, Some(&set1), &[("phone-1", &p1), ("phone-2", &p2)]);
        // the Mac and the current phone: groups 1 and 3
        let ok = format!(
            "{}{}",
            sign_approvers_release(&cur, &doc2),
            sign_approvers_device(&p1, "phone-1", &doc2)
        );
        assert_eq!(groups(&doc2, &ok, &keys, Some(&set1)), 2);
        // the release key twice, or an approver not in the previous list, is one group
        let twice = format!(
            "{}{}",
            sign_approvers_release(&cur, &doc2),
            sign_approvers_release(&cur, &doc2)
        );
        assert_eq!(groups(&doc2, &twice, &keys, Some(&set1)), 1);
        let newcomer = format!(
            "{}{}",
            sign_approvers_release(&cur, &doc2),
            sign_approvers_device(&p2, "phone-2", &doc2)
        );
        assert_eq!(groups(&doc2, &newcomer, &keys, Some(&set1)), 1);
        let rows = [
            g.clone(),
            ListRow {
                seq: 2,
                doc: doc2.clone(),
                sigs: twice,
            },
        ];
        assert_eq!(
            walk_chain(None, &rows, &keys, 1).unwrap().seq,
            1,
            "list 2 is not taken"
        );
        let rows = [
            g,
            ListRow {
                seq: 2,
                doc: doc2,
                sigs: ok,
            },
        ];
        assert_eq!(walk_chain(None, &rows, &keys, 1).unwrap().seq, 2);
    }

    #[test]
    fn a_fresh_node_refuses_a_chain_that_stops_below_the_manifests_approvers_min() {
        let p = phone(7);
        let (g, keys) = genesis(&[("phone-1", &p)]);
        let why = walk_chain(None, std::slice::from_ref(&g), &keys, 2).unwrap_err();
        assert!(why.contains("stops at list 1"), "{why}");
        // a genesis signed by one release key only is no genesis
        let (cur, _) = release_key(1);
        let one = ListRow {
            seq: 1,
            doc: g.doc.clone(),
            sigs: sign_approvers_release(&cur, &g.doc),
        };
        assert!(walk_chain(None, &[one], &keys, 1).is_err());
        // a node never goes below the list it holds
        let held = ApproverSet::parse(&list(
            5,
            Some(&ApproverSet::parse(&g.doc).unwrap()),
            &[("phone-1", &p)],
        ))
        .unwrap();
        assert_eq!(walk_chain(Some(&held), &[g], &keys, 1).unwrap().seq, 5);
    }

    #[test]
    fn several_approvals_in_one_file_come_apart_whole() {
        let m = manifest();
        let bytes = m.to_bytes();
        let a = approval(&m, &bytes, "5c1e0000", "phone-1", &phone(7));
        let b = approval(&m, &bytes, "5c1e0000", "phone-2", &phone(9));
        assert_eq!(split_approvals(&format!("{a}{b}")), [a.clone(), b]);
        assert_eq!(split_approvals(&a), [a]);
        assert!(split_approvals("").is_empty());
    }

    #[test]
    fn a_statement_with_its_lines_out_of_order_does_not_parse() {
        let m = manifest();
        let bytes = m.to_bytes();
        let a = approval(&m, &bytes, "5c1e0000", "phone-1", &phone(7));
        assert!(Activation::parse(&a).is_ok());
        let swapped = a.replace("version=v1.2.0\narch=x86\n", "arch=x86\nversion=v1.2.0\n");
        assert!(Activation::parse(&swapped).is_err());
        assert!(Activation::parse(a.trim_end()).is_err(), "no final newline");
        assert!(Activation::parse(&a.replace("azlin-activate-v1", "azlin-activate-v2")).is_err());
    }

    #[test]
    fn the_requesters_part_completed_by_the_phone_is_the_whole_statement() {
        let fields: Vec<(&str, String)> = KEYS
            .iter()
            .map(|k| {
                let v = match *k {
                    "method" => "face".to_string(),
                    "tier" => "strong".to_string(),
                    "approved_at" => "1010".to_string(),
                    other => format!("{other}-value"),
                };
                (*k, v)
            })
            .collect();
        let request = request_text(&fields);
        assert!(
            !request.contains("method="),
            "the phone appends its own lines"
        );
        assert_eq!(
            complete(&request, "face", "strong", 1010),
            statement(&fields)
        );
        let key = approval_key_from_seed([7; 32]).unwrap();
        assert_eq!(
            sign_activation(&key, &statement(&fields)),
            {
                use p256::ecdsa::signature::Signer;
                let sig: p256::ecdsa::Signature = key.sign(statement(&fields).as_bytes());
                activation_file(&statement(&fields), sig.to_der().as_bytes())
            },
            "RFC 6979 signatures are deterministic, so both ways give the same file"
        );
    }
}
