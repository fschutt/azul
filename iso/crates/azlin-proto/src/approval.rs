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

use crate::image::{Channel, ImageManifest, Trust};
use crate::relkey::{self, ReleaseKey};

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
pub fn sign_approvers_release(key: &ReleaseKey, doc: &str) -> String {
    format!(
        "release {} {}\n",
        key.key_id(),
        key.sign(&approvers_message(doc))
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
                let ok = relkey::verify_by_id(release_keys, kid, &msg, sig).is_ok();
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

/// The approver list a program was built with, by its number and the hash of its document
/// (`AZLIN_APPROVERS_ANCHOR`, beside the release keys and as trusted as they are; one for each
/// control database, comma-separated). The first list is signed by the two release keys of its time,
/// so after a rotation of the keys nothing that starts from it holds any more: a new image starts
/// from this list instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anchor {
    pub seq: u64,
    pub sha256: String,
    /// The hash of list 1 of the same chain: which control database the anchor is for.
    pub first: String,
}

impl Anchor {
    /// `<seq>:<sha256 of the list>:<sha256 of list 1>`.
    ///
    /// # Errors
    /// What is wrong with it.
    pub fn parse(text: &str) -> Result<Anchor, String> {
        let wrong = || {
            format!("{text:?} is not an approver list (<number>:<its SHA-256>:<SHA-256 of list 1>)")
        };
        let hash = |h: Option<&str>| {
            h.filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_ascii_lowercase)
                .ok_or_else(wrong)
        };
        let mut parts = text.trim().split(':');
        let seq = parts.next().and_then(|s| s.parse().ok());
        let seq: u64 = seq.filter(|s| *s >= 1).ok_or_else(wrong)?;
        let (sha256, first) = (hash(parts.next())?, hash(parts.next())?);
        if parts.next().is_some() || (seq == 1 && sha256 != first) {
            return Err(wrong());
        }
        Ok(Anchor { seq, sha256, first })
    }

    /// The anchor of `set`, the newest list of `rows`; none without a list 1.
    #[must_use]
    pub fn of(rows: &[ListRow], set: &ApproverSet) -> Option<Anchor> {
        Some(Anchor {
            seq: set.seq,
            sha256: set.sha256(),
            first: first_list(rows)?,
        })
    }

    /// As [`Anchor::parse`] reads it.
    #[must_use]
    pub fn text(&self) -> String {
        format!("{}:{}:{}", self.seq, self.sha256, self.first)
    }

    /// The ones compiled in. One that does not read is left out: without any the chain starts from
    /// list 1, which both release keys must have signed. The build stops at such a text.
    #[must_use]
    pub fn compiled(text: Option<&str>) -> Vec<Anchor> {
        text.unwrap_or("")
            .split(',')
            .filter_map(|t| Anchor::parse(t).ok())
            .collect()
    }

    /// Its list among `rows`.
    fn find(&self, rows: &[ListRow]) -> Option<ApproverSet> {
        rows.iter()
            .filter(|r| r.seq == self.seq)
            .find_map(|r| ApproverSet::parse(&r.doc).ok())
            .filter(|s| s.seq == self.seq && s.sha256() == self.sha256)
    }
}

/// The hash of list 1 of `rows`.
fn first_list(rows: &[ListRow]) -> Option<String> {
    let first = rows.iter().find(|r| r.seq == 1)?;
    Some(crate::hex(&crate::sha256(first.doc.as_bytes())))
}

/// Whether `set` comes after `held` in one chain: followed back through `rows`, from hash to hash.
fn comes_after(set: &ApproverSet, held: &ApproverSet, rows: &[ListRow]) -> bool {
    let mut cur = set.clone();
    while cur.seq > held.seq.saturating_add(1) {
        let before = rows
            .iter()
            .filter(|r| r.seq + 1 == cur.seq)
            .find_map(|r| ApproverSet::parse(&r.doc).ok())
            .filter(|p| p.seq + 1 == cur.seq && cur.prev_sha256 == Some(p.sha256()));
        match before {
            Some(p) => cur = p,
            None => return false,
        }
    }
    cur.seq == held.seq + 1 && cur.prev_sha256 == Some(held.sha256())
}

impl Trust {
    /// What a build with these two values trusts.
    #[must_use]
    pub fn compiled(release_keys: Option<&str>, anchors: Option<&str>) -> Trust {
        let keys = release_keys.unwrap_or("").split(',');
        Trust {
            release_keys: relkey::release_only(keys.map(|k| k.trim().to_string()).collect()),
            approver_lists: Anchor::compiled(anchors).iter().map(Anchor::text).collect(),
        }
    }

    /// Whether a server that runs this image and holds no list accepts the newest of `rows`.
    ///
    /// # Errors
    /// Where its chain stops: such a server takes approvals of an old list only, or of none.
    pub fn follows(&self, rows: &[ListRow]) -> Result<(), String> {
        let anchors = Anchor::compiled(Some(&self.approver_lists.join(",")));
        let newest = rows.iter().map(|r| r.seq).max().unwrap_or(0);
        walk_chain(None, &anchors, rows, &self.release_keys, newest).map(|_| ())
    }
}

/// The newest approver list a node can accept: from the higher of `held` (the list it accepted
/// before) and the one of `anchors` for this control database (the lists its image was built with), or
/// with neither from the genesis, along
/// `rows`, each list on top of the previous by hash and signed by two different groups. It never goes
/// below `held`, and an answer below `approvers_min` (a chain cut short, or a node that holds an old
/// one) is an error.
pub fn walk_chain(
    held: Option<&ApproverSet>,
    anchors: &[Anchor],
    rows: &[ListRow],
    release_keys: &[String],
    approvers_min: u64,
) -> Result<ApproverSet, String> {
    let row = |seq: u64| rows.iter().find(|r| r.seq == seq);
    // of the compiled lists, the newest one of this control database (the one with this list 1)
    let first = first_list(rows).unwrap_or_default();
    let ours = anchors
        .iter()
        .filter(|a| a.first == first)
        .max_by_key(|a| a.seq);
    let built_with = ours.and_then(|a| a.find(rows));
    if let (None, Some(a), None) = (held, ours, &built_with) {
        // an older list instead would let somebody approve again who was taken off it
        return Err(format!(
            "approver list {}, which this program was built with, is not there",
            a.seq
        ));
    }
    let start = match (held, built_with) {
        (Some(h), Some(a)) if h.seq < a.seq && comes_after(&a, h, rows) => Some(a),
        (Some(h), _) => Some(h.clone()),
        (None, a) => a,
    };
    let mut cur = match start {
        Some(set) => set,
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
    // two pairs hold, and nothing between them: a person's phone for a release image that a release
    // key signed, and a stand-in for a phone (tier `test`) for a dev image that a test key signed
    let test = a.get("tier") == "test";
    match (m.channel, relkey::is_test_id(sig_key_id), test) {
        (Channel::Release, false, false) | (Channel::Dev, true, true) => {}
        (_, _, true) => {
            return Err("a test stand-in approves dev images of a test key only".into());
        }
        _ => return Err("an approval is for release images".into()),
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
    if !matches!(a.get("method"), "face" | "fingerprint") || !(test || a.get("tier") == "strong") {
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

    fn release_key(n: u8) -> (ReleaseKey, String) {
        relkey::fixture(relkey::Purpose::Release, n)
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
            trust: None,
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
        let set = walk_chain(None, &[], &[g], &keys, 1).unwrap();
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
        let set = walk_chain(None, &[], &[g], &keys, 1).unwrap();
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
        let set = walk_chain(None, &[], &[g], &keys, 1).unwrap();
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
            &[],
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
            walk_chain(None, &[], &rows, &keys, 1).unwrap().seq,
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
        assert_eq!(walk_chain(None, &[], &rows, &keys, 1).unwrap().seq, 2);
    }

    #[test]
    fn a_fresh_node_refuses_a_chain_that_stops_below_the_manifests_approvers_min() {
        let p = phone(7);
        let (g, keys) = genesis(&[("phone-1", &p)]);
        let why = walk_chain(None, &[], std::slice::from_ref(&g), &keys, 2).unwrap_err();
        assert!(why.contains("stops at list 1"), "{why}");
        // a genesis signed by one release key only is no genesis
        let (cur, _) = release_key(1);
        let one = ListRow {
            seq: 1,
            doc: g.doc.clone(),
            sigs: sign_approvers_release(&cur, &g.doc),
        };
        assert!(walk_chain(None, &[], &[one], &keys, 1).is_err());
        // a node never goes below the list it holds
        let held = ApproverSet::parse(&list(
            5,
            Some(&ApproverSet::parse(&g.doc).unwrap()),
            &[("phone-1", &p)],
        ))
        .unwrap();
        assert_eq!(walk_chain(Some(&held), &[], &[g], &keys, 1).unwrap().seq, 5);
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

    /// Check 7 and the stand-in: tier `test` holds for a dev image of a test key, and never for a
    /// release image, also when it is signed by an approver of the list; a person's phone does not
    /// speak for a dev image.
    #[test]
    fn a_stand_in_never_approves_a_release_image() {
        let p1 = phone(1);
        let (row, keys) = genesis(&[("phone-1", &p1)]);
        let set = walk_chain(None, &[], &[row], &keys, 1).unwrap();
        let approve = |m: &ImageManifest, kid: &str, tier: &str| {
            let bytes = m.to_bytes();
            let fields = [
                ("image_slug", m.image_slug.clone()),
                ("version", m.version.clone()),
                ("arch", m.arch.clone()),
                ("channel", m.channel.as_str().to_string()),
                ("floor", m.floor.clone().unwrap_or_default()),
                ("manifest_sha256", ImageManifest::sha256_of(&bytes)),
                ("image_sig_key_id", kid.to_string()),
                ("not_after", "2000".into()),
                ("nonce", "n".into()),
                ("created", "1".into()),
                ("expires", "2".into()),
                ("requester", "mac".into()),
                ("approver", "phone-1".into()),
                ("approver_set", "1".into()),
                ("method", "fingerprint".into()),
                ("tier", tier.into()),
                ("approved_at", "1".into()),
            ];
            let text = sign_activation(&p1, &statement(&fields));
            check_activation(&[text], &bytes, m, kid, &set, 1000)
        };
        let release = manifest();
        let mut dev = release.clone();
        dev.channel = Channel::Dev;
        assert!(approve(&release, "ab", "strong").is_ok());
        assert!(approve(&dev, "test-ab", "test").is_ok());
        for (m, kid, tier) in [
            (&release, "ab", "test"),
            (&release, "test-ab", "test"),
            (&dev, "ab", "test"),
            (&dev, "test-ab", "strong"),
            (&dev, "ab", "strong"),
        ] {
            let why = approve(m, kid, tier).unwrap_err();
            assert!(why.contains("check 7"), "{kid} {tier}: {why}");
        }
    }

    /// A rotation of the release keys: list 1 and the lists after it were signed with the old pair,
    /// so an image with the new pair starts from the list it was built with, and goes on from there.
    #[test]
    fn the_approver_list_survives_a_rotation_of_the_release_keys() {
        let (p1, p2) = (phone(1), phone(2));
        let (g, before) = genesis(&[("phone-1", &p1)]);
        let ((old, _), (next, next_pk), (_, new_pk)) =
            (release_key(1), release_key(2), release_key(9));
        assert_eq!(before[1], next_pk, "the next key of the old pair");
        let one = ApproverSet::parse(&g.doc).unwrap();
        let on =
            |prev: &ApproverSet, name: &str, key: &p256::ecdsa::SigningKey, by: &ReleaseKey| {
                let doc = list(prev.seq + 1, Some(prev), &[("phone-1", &p1), (name, key)]);
                ListRow {
                    seq: prev.seq + 1,
                    sigs: format!(
                        "{}{}",
                        sign_approvers_release(by, &doc),
                        sign_approvers_device(&p1, "phone-1", &doc)
                    ),
                    doc,
                }
            };
        let two_row = on(&one, "phone-2", &p2, &old);
        let two = ApproverSet::parse(&two_row.doc).unwrap();
        let three_row = on(&two, "phone-3", &phone(3), &next);
        let rows = [g, two_row, three_row];
        let after = [next_pk, new_pk];
        let at = |s: &ApproverSet| Anchor::parse(&Anchor::of(&rows, s).unwrap().text()).unwrap();
        // the old image reads to list 3, whose release signature is the next key's
        assert_eq!(walk_chain(None, &[], &rows, &before, 1).unwrap().seq, 3);
        // the new image without its list has no start at all: what the build must not let happen
        assert!(walk_chain(None, &[], &rows, &after, 1).is_err());
        let anchor = at(&two);
        assert_eq!(
            walk_chain(None, std::slice::from_ref(&anchor), &rows, &after, 3)
                .unwrap()
                .seq,
            3
        );
        // a node that holds an older list takes the image's, one that holds a newer keeps its own
        assert_eq!(
            walk_chain(Some(&one), std::slice::from_ref(&anchor), &rows, &after, 3)
                .unwrap()
                .seq,
            3
        );
        let three = ApproverSet::parse(&rows[2].doc).unwrap();
        assert_eq!(
            walk_chain(
                Some(&three),
                std::slice::from_ref(&anchor),
                &rows[..2],
                &after,
                1
            )
            .unwrap()
            .seq,
            3
        );
        // another document under the list's number is not that list
        let mut forged = rows.clone();
        forged[1].doc = list(2, Some(&one), &[("thief", &phone(4))]);
        assert!(walk_chain(None, std::slice::from_ref(&anchor), &forged, &after, 1).is_err());
        assert_eq!(
            walk_chain(
                Some(&one),
                std::slice::from_ref(&anchor),
                &forged,
                &after,
                1
            )
            .unwrap()
            .seq,
            1
        );
        assert!(walk_chain(None, std::slice::from_ref(&anchor), &[], &after, 1).is_err());
        // the same question asked about an image, before it goes live: with the newest list it
        // follows, with an old one or none the list of the lost phone would be its last
        let trust = |lists: &[&ApproverSet]| Trust {
            release_keys: after.to_vec(),
            approver_lists: lists.iter().map(|s| at(s).text()).collect(),
        };
        assert!(trust(&[&two]).follows(&rows).is_ok());
        assert!(trust(&[&three]).follows(&rows).is_ok());
        assert!(
            trust(&[&one, &two]).follows(&rows).is_ok(),
            "one for each database"
        );
        assert!(trust(&[]).follows(&rows).is_err());
        assert!(
            trust(&[&one]).follows(&rows).is_err(),
            "a value nobody renewed"
        );
        assert!(trust(&[]).follows(&[]).is_err(), "no list at all");
    }

    /// Somebody who writes the control database takes the newest list out, or puts the lists of
    /// another database in: a phone that was taken off the list never approves again by that.
    #[test]
    fn a_database_without_the_list_a_program_was_built_with_is_not_read_from_its_start() {
        let (lost, new) = (phone(1), phone(2));
        let (g, keys) = genesis(&[("lost", &lost)]);
        let ((cur, _), (next, _)) = (release_key(1), release_key(2));
        let one = ApproverSet::parse(&g.doc).unwrap();
        let by_keys = |doc: &str| {
            format!(
                "{}{}",
                sign_approvers_release(&cur, doc),
                sign_approvers_release(&next, doc)
            )
        };
        let doc = list(2, Some(&one), &[("new", &new)]);
        let two = ApproverSet::parse(&doc).unwrap();
        let rows = [
            g.clone(),
            ListRow {
                seq: 2,
                sigs: by_keys(&doc),
                doc,
            },
        ];
        let anchors = [Anchor::of(&rows, &two).unwrap()];
        assert_eq!(walk_chain(None, &anchors, &rows, &keys, 1).unwrap().seq, 2);
        // the row taken out: before, list 1 and the lost phone counted again
        let why = walk_chain(None, &anchors, &rows[..1], &keys, 1).unwrap_err();
        assert!(why.contains("list 2") && why.contains("not there"), "{why}");
        // another database's chain, longer and compiled in as well: a server that holds this one's
        // list 1 or 2 does not move over to it
        let doc = list(1, None, &[("other", &phone(5))]);
        let b1 = ListRow {
            seq: 1,
            sigs: by_keys(&doc),
            doc,
        };
        let b1_set = ApproverSet::parse(&b1.doc).unwrap();
        let doc = list(
            2,
            Some(&b1_set),
            &[("other", &phone(5)), ("more", &phone(6))],
        );
        let b2 = ListRow {
            seq: 2,
            sigs: by_keys(&doc),
            doc,
        };
        let b2_set = ApproverSet::parse(&b2.doc).unwrap();
        let other = [b1, b2];
        let both = [anchors[0].clone(), Anchor::of(&other, &b2_set).unwrap()];
        assert_eq!(
            walk_chain(Some(&one), &both, &other, &keys, 1).unwrap(),
            one
        );
        assert_eq!(
            walk_chain(Some(&two), &both, &other, &keys, 1).unwrap(),
            two
        );
    }

    #[test]
    fn an_anchor_that_does_not_read_is_left_out_and_another_database_starts_at_its_first_list() {
        let (h, k) = ("ab".repeat(32), "cd".repeat(32));
        let bads = [
            format!("1:{h}"),
            format!("1:{h}:{k}"),
            format!("0:{h}:{h}"),
            format!("2:{h}:{h}:{h}"),
            format!("2:{h}:{}", "g".repeat(64)),
        ];
        for bad in ["", "1", "0:aa", "1:zz", "x:y"]
            .into_iter()
            .chain(bads.iter().map(String::as_str))
        {
            assert!(Anchor::parse(bad).is_err(), "{bad:?}");
            assert!(Anchor::compiled(Some(bad)).is_empty(), "{bad:?}");
        }
        assert!(Anchor::compiled(None).is_empty());
        let good = format!("1:{h}:{h}, 7:{h}:{k}");
        assert_eq!(Anchor::compiled(Some(&good)).len(), 2);
        // a database whose lists the program was not built with starts from its own first list
        let (g, keys) = genesis(&[("phone-1", &phone(1))]);
        let other = Anchor::compiled(Some(&good));
        assert_eq!(
            walk_chain(None, &other, &[g.clone()], &keys, 1)
                .unwrap()
                .seq,
            1
        );
        assert!(
            walk_chain(None, &other, &[g], &keys[..1], 1).is_err(),
            "signed by both keys"
        );
    }
}
