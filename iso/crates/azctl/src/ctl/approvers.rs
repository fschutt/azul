//! The phones that approve release images, and pairing them with this computer.
//!
//! A phone pairs in person (`azlin_pair`): this computer shows a QR code, both screens show six
//! digits, the owner compares them. The pairing lives in this computer's keychain: the phone's
//! record and the key the two share (`pair/phones`), and this computer's iroh key
//! (`pair/endpoint-key`), whose public half the phone dials. Pairing alone gives no rights.
//!
//! Who may approve is the approver list in the control database (`approver_sets`): a chain each
//! node walks from the genesis. List `n + 1` counts only with signatures of two different
//! groups: this computer's release key, the offline next key, an approver of list `n` (on its
//! phone). Adding or removing a phone builds the next list, collects the signatures, stores it
//! and reads the chain back. With one group only, the list is kept in a file for the offline
//! machine, and the change finishes when its signature comes back.
//!
//! A request (an image to put live, a list change) waits on this computer while the phone
//! fetches it when its app opens. The GUI's calls each run on a runtime that ends with the call,
//! so a pairing or a request that outlives one call lives in a session with a runtime of its own
//! ([`PairSession`], [`ApprovalSession`]).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use azlin_pair::approve::{Ask, Desk, DeskStatus, PendingView, Verdict};
use azlin_pair::iroh_transport::{IrohEndpoint, Relays, Setup};
use azlin_pair::pair::{ComputerCheck, ComputerPairing, PairedPhone};
use azlin_pair::{DeviceInfo, DeviceRecord, PairError, Platform, Secret32};
use azlin_proto::approval::{self, Approver, ApproverSet, ListRow};
use azlin_proto::args;
use azlin_proto::image::ImageManifest;
use serde::{Deserialize, Serialize};

use super::control::Ctl;
use super::keychain::Read;
use super::out;
use super::relkey::Passphrase;

/// This computer's iroh key in the keychain: the phones know its public half.
const ENDPOINT_KEY: &str = "pair/endpoint-key";
/// The paired phones with the keys they share with this computer (JSON).
const PHONES: &str = "pair/phones";
/// The name the phones show for this computer.
const NAME: &str = "pair/name";
/// The name until the owner gives one.
pub const DEFAULT_NAME: &str = "AzCtl";
/// How long a fresh pairing endpoint may take to learn its addresses.
const ADDRS_WAIT: Duration = Duration::from_secs(3);
/// How long an activation stays installable after the phone approved it.
pub const NOT_AFTER_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(30 * 86_400);

// ---- what the GUI and the CLI show -------------------------------------------------------------

/// One approver of a list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApproverEntry {
    pub device_id: String,
    pub name: String,
    /// Its approval key (SEC1 P-256, base64).
    pub public_key: String,
    /// When it was added (unix seconds).
    pub added: i64,
    /// Whether it is paired with this computer (so this computer can ask it).
    pub paired: bool,
}

/// An approver list as the chain reaches it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListView {
    pub seq: u64,
    /// The SHA-256 of its document (what the next list names).
    pub sha256: String,
    pub approvers: Vec<ApproverEntry>,
}

/// A phone paired with this computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairedView {
    pub device_id: String,
    pub name: String,
    pub platform: String,
    /// How its approval key checks the owner, and at which tier.
    pub method: String,
    pub tier: String,
    pub paired_at: azlin_proto::units::UnixSecs<azlin_proto::units::OperatorClock>,
    /// Whether it is in the current approver list (only then can it approve).
    pub in_list: bool,
}

/// `approvers`: the current list, the paired phones, this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApproversDoc {
    /// The current list as a release build names it (`AZLIN_APPROVERS_ANCHOR`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
    /// The newest list the chain reaches from the genesis under this azctl's release keys; none
    /// before the genesis.
    pub current: Option<ListView>,
    /// Why stored lists do not count (a list not on top of the one before, signed by one group
    /// only, a genesis without both release keys), if any.
    pub problem: Option<String>,
    pub paired: Vec<PairedView>,
    /// This computer's device id (requests name it as the requester) and name.
    pub this_computer: String,
    pub this_name: String,
}

/// A change of the approver list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApproverEdit {
    /// A paired phone becomes an approver (the doc's "adding a new phone").
    Add(DeviceRecord),
    /// An approver leaves (a phone given away); the list keeps at least one.
    Remove(String),
    /// A lost phone leaves and its replacement comes, in one list.
    Replace { remove: String, add: DeviceRecord },
}

/// The next list, as it will be signed and stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApproverPlan {
    pub seq: u64,
    /// Its document, byte for byte what is signed and stored.
    pub doc: String,
    /// The current list's document (empty before the genesis).
    pub previous: String,
    pub before: Vec<ApproverEntry>,
    pub after: Vec<ApproverEntry>,
}

/// Which signatures a change gathers. The dev key's passphrase is a [`Secret`]: the derived
/// `Debug` never shows it (ARCH27 RF10).
///
/// [`Secret`]: azlin_proto::Secret
#[derive(Debug, Clone)]
pub struct Cosign {
    /// Sign with this computer's release key (Touch ID; with `dev`, the dev key's passphrase).
    pub release: bool,
    pub dev: bool,
    pub pass: Passphrase,
    /// The dev key's passphrase as a window handed it over; none: read from `pass`.
    pub passphrase: Option<azlin_proto::Secret<String>>,
    /// Signature lines made elsewhere: the offline next key's (`approvers sign-next`), or the
    /// ones an earlier run kept.
    pub lines: Vec<String>,
    /// Ask a phone of the current list to sign (it shows the change; its owner confirms).
    pub ask_phone: bool,
    /// The document an earlier run kept: a change that waited for the offline machine signs
    /// this exact list again, so the signature made there still fits.
    pub doc: Option<String>,
}

impl Default for Cosign {
    fn default() -> Cosign {
        Cosign {
            release: true,
            dev: false,
            pass: Passphrase::Terminal,
            passphrase: None,
            lines: Vec::new(),
            ask_phone: false,
            doc: None,
        }
    }
}

/// A stored change, read back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApproverChange {
    pub seq: u64,
    pub doc: String,
    /// The signature lines stored with it.
    pub sigs: String,
    /// The groups that signed, for people ("release key 5c1e0000", "approver Anna's iPhone").
    pub groups: Vec<String>,
    pub before: Vec<ApproverEntry>,
    pub after: Vec<ApproverEntry>,
}

/// What a change came to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ApproverOutcome {
    /// Stored, and the chain reads back with it on top.
    Done(ApproverChange),
    /// Signed by one group only: the list and its signature are kept in these files. The
    /// offline machine signs the list (`azctl approvers sign-next <doc_file>`), and the change
    /// runs again with `--doc <doc_file> --sig <sigs_file> --sig <its line>`.
    NeedsSecondGroup {
        plan: ApproverPlan,
        groups: Vec<String>,
        doc_file: PathBuf,
        sigs_file: PathBuf,
    },
}

// ---- this computer and its paired phones (the keychain) ----------------------------------------

/// This computer's iroh key, made on first use: when, and only when, the keychain says it holds
/// none.
///
/// # Errors
/// A keychain that could not be read: it is no keychain without a key, and a new one over the
/// stored would leave every paired phone dialling a key this computer no longer has (C1-12). A
/// stored value that does not read as a key is kept as it is.
pub fn endpoint_key() -> anyhow::Result<Secret32> {
    match super::keychain::seen(ENDPOINT_KEY, "this computer's pairing key")? {
        super::keychain::Seen::Found(v, _) => Secret32::from_b64url(v.trim()).ok_or_else(|| {
            anyhow::anyhow!(
                "this computer's pairing key in the keychain does not read as a key: it is kept as it is, nothing was changed"
            )
        }),
        super::keychain::Seen::Absent(none) => {
            let k = Secret32::random().map_err(pair_err)?;
            super::keychain::create(none, ENDPOINT_KEY, &k.to_b64url()).map_err(|e| {
                anyhow::anyhow!("the keychain did not take this computer's pairing key: {e}")
            })?;
            Ok(k)
        }
    }
}

/// The endpoint id of `key`: the Ed25519 public key iroh derives from it.
pub fn endpoint_id_of(key: &Secret32) -> azlin_pair::EndpointId {
    ed25519_dalek::SigningKey::from_bytes(key.as_bytes())
        .verifying_key()
        .to_bytes()
}

/// This computer's device id: what its requests name as the requester.
pub fn device_id_of(key: &Secret32) -> String {
    azlin_pair::device::device_id(&endpoint_id_of(key))
}

/// The name the phones show for this computer. A keychain that cannot be read (said) shows the
/// default one: a name is a label, and nothing is made or written from it.
pub fn this_name() -> String {
    // policy: a label; the default shows when the keychain says nothing
    // gate:keychain::get_lenient( allow: a label for the phones: a key store that cannot be read is said by the store and the default name shows, and nothing is made or written from it [X-DELTA-STRUCT-KIT-9]
    super::keychain::get_lenient(NAME)
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| DEFAULT_NAME.to_string())
}

fn this_platform() -> Platform {
    if cfg!(target_os = "macos") {
        Platform::Macos
    } else if cfg!(windows) {
        Platform::Windows
    } else {
        Platform::Linux
    }
}

/// The phones paired with this computer: none when the keychain holds none.
///
/// # Errors
/// A keychain that could not be read, or a stored list that does not parse. Either is no empty
/// list: a pairing added to it would be written over the phones that are stored (C1-12).
pub fn read_paired() -> anyhow::Result<Vec<PairedPhone>> {
    match super::keychain::read(PHONES) {
        Read::Found(s) => parse_paired(&s),
        Read::Absent => Ok(Vec::new()),
        Read::Failed(why) => Err(super::keychain::not_read("the paired phones", &why)),
    }
}

/// The paired phones as the keychain stores them, or why they do not read.
fn parse_paired(stored: &str) -> anyhow::Result<Vec<PairedPhone>> {
    serde_json::from_str(stored).map_err(|e| {
        anyhow::anyhow!(
            "the paired phones in the keychain do not read ({e}): they are kept as they are, nothing was changed"
        )
    })
}

/// [`read_paired`] for a change of the list: the phones, and the witness of the read that found
/// them (or found none), which [`save_paired`] writes the changed list through. A second azctl
/// that changed the list since (the window's job and a terminal) makes the write refuse, so a
/// pairing is never lost by a list written back over it (X-DELTA-STRUCT-KIT-8).
///
/// # Errors
/// As [`read_paired`].
fn read_paired_to_change() -> anyhow::Result<(Vec<PairedPhone>, super::keychain::Witness)> {
    let (stored, witness) = super::keychain::seen(PHONES, "the paired phones")?.split();
    let phones = match stored {
        Some(s) => parse_paired(&s)?,
        None => Vec::new(),
    };
    Ok((phones, witness))
}

/// [`read_paired`] for a lookup that goes no further than telling a person: none when they could
/// not be read, and said. Whatever changes the list, or asks the phones, reads it with
/// [`read_paired`].
pub fn paired() -> Vec<PairedPhone> {
    // policy: a display; keep_paired, forget and the asker read with read_paired, which refuses
    read_paired().unwrap_or_else(|e| {
        errln!("warning: {e:#}");
        Vec::new()
    })
}

/// Writes the changed list through the witness of the read it was changed from.
fn save_paired(phones: &[PairedPhone], read: super::keychain::Witness) -> anyhow::Result<()> {
    read.write(PHONES, &serde_json::to_string(phones)?)
        .map_err(|e| anyhow::anyhow!("the keychain did not take the paired phones: {e}"))
}

/// Keeps `phone`, in place of an earlier pairing of the same device.
pub fn keep_paired(phone: PairedPhone) -> anyhow::Result<()> {
    let (mut all, read) = read_paired_to_change()?;
    all.retain(|p| p.record.device_id != phone.record.device_id);
    all.push(phone);
    save_paired(&all, read)
}

/// Forgets the pairing of `device_id`: this computer no longer lets it in. Whether it approves
/// is the approver list's matter (`approvers remove`). False when it was not paired.
pub fn forget(device_id: &str) -> anyhow::Result<bool> {
    let (mut all, read) = read_paired_to_change()?;
    let n = all.len();
    all.retain(|p| p.record.device_id != device_id);
    if all.len() == n {
        return Ok(false);
    }
    save_paired(&all, read)?;
    Ok(true)
}

/// Gives this computer the name its phones show (one line of at most 64 characters).
pub fn set_name(name: &str) -> anyhow::Result<()> {
    DeviceInfo::asker(name, this_platform())
        .check(false)
        .map_err(|e| out::err(out::USAGE, e.to_string()))?;
    super::keychain::put(NAME, "this computer's name", name).map(|_| ())
}

/// `azctl pair`: the code on the terminal, the phone's six digits compared by the person at
/// it, the pairing kept. A script cannot answer the comparison (`--yes` does not), and `--json`
/// is refused: pairing needs a person at both screens.
pub async fn pair_here(name: Option<&str>) -> anyhow::Result<PairedView> {
    if out::json() {
        return Err(out::err(
            out::USAGE,
            "pairing compares six digits on two screens: run it in a terminal or in AzCtl",
        ));
    }
    if let Some(n) = name {
        set_name(n.trim())?;
    }
    let name = this_name();
    let key = endpoint_key()?;
    let ep = bind_pairing(&key).await?;
    let addrs = ep.direct_addrs(ADDRS_WAIT).await;
    if addrs.is_empty() {
        ep.close().await;
        return Err(out::err(
            out::UNREACHABLE,
            "this computer has no network address a phone in the room could reach",
        ));
    }
    let now = azinit::util::now();
    let pairing = ComputerPairing::new(
        endpoint_id_of(&key),
        DeviceInfo::asker(&name, this_platform()),
        addrs,
        None,
        now,
    )
    .map_err(pair_err)?;
    let text = pairing.qr().text();
    outln!("Scan this code with the approval app on your phone. It works for 5 minutes, in this room's network.");
    if let Some(m) = super::qr::QrModules::of(&text) {
        for line in m.half_blocks() {
            outln!("  {line}");
        }
    }
    outln!("{text}");
    let check = match pairing.wait(&ep, now).await {
        Ok(c) => c,
        Err(e) => {
            ep.close().await;
            return Err(pair_err(e));
        }
    };
    outln!(
        "\"{}\" ({}) scanned it. Check code: {} {}",
        check.phone.name,
        check.phone.platform.as_str(),
        &check.code[..3],
        &check.code[3..]
    );
    let same = super::config::confirm("Does the phone show the same 6 digits?", false)?;
    let paired = check.confirm(same, azinit::util::now()).await;
    ep.close().await;
    let paired = paired.map_err(pair_err)?;
    let view = paired_view(&paired, None);
    keep_paired(paired)?;
    Ok(view)
}

/// A paired phone as a person reads it.
pub fn paired_view(p: &PairedPhone, current: Option<&ApproverSet>) -> PairedView {
    let r = &p.record;
    PairedView {
        device_id: r.device_id.clone(),
        name: r.info.name.clone(),
        platform: r.info.platform.as_str().to_string(),
        method: r.info.method.as_str().to_string(),
        tier: r.info.tier.as_str().to_string(),
        paired_at: azlin_proto::units::UnixSecs::new(r.paired_at),
        in_list: current.is_some_and(|c| {
            c.approvers
                .iter()
                .any(|a| a.device_id == r.device_id && a.public_key == r.info.approval_public)
        }),
    }
}

// ---- the approver list -------------------------------------------------------------------------

/// The stored approver lists, by seq.
pub async fn lists(ctl: &Ctl) -> anyhow::Result<Vec<ListRow>> {
    Ok(ctl
        .rows(
            "select seq, doc, sigs from approver_sets order by seq",
            vec![],
        )
        .await?
        .iter()
        .map(|r| ListRow {
            seq: r.get("seq").and_then(|s| s.parse().ok()).unwrap_or(0),
            doc: r.get("doc").cloned().unwrap_or_default(),
            sigs: r.get("sigs").cloned().unwrap_or_default(),
        })
        .collect())
}

/// The newest list the chain reaches under `keys`; none before the genesis.
pub fn current(rows: &[ListRow], keys: &[String]) -> Result<Option<ApproverSet>, String> {
    if rows.is_empty() {
        return Ok(None);
    }
    approval::walk_chain(None, &super::release::approver_anchors(), rows, keys, 0).map(Some)
}

/// The images that count when a list changes: what servers run and are told to run, whatever became of
/// the image since, what waits to go live, and the newest live one of each line. An older live image
/// that no server runs does not.
const IMAGES_IN_USE: &str = "select manifest from images where state in ('uploaded', 'verified') \
     or version in (select s.release from node_status s join nodes n on n.id = s.node_id) \
     or version in (select desired_release from nodes) \
     or (state = 'active' and activated_at = (select max(j.activated_at) from images j \
         where j.image_slug = images.image_slug and j.state = 'active'))";

/// The manifests of the images that count ([`IMAGES_IN_USE`]).
async fn manifests_in_use(ctl: &Ctl) -> anyhow::Result<Vec<ImageManifest>> {
    let rows = ctl.rows(IMAGES_IN_USE, args![]).await?;
    rows.iter()
        .filter_map(|r| r.get("manifest"))
        .map(|m| ImageManifest::parse(m.as_bytes()).map_err(anyhow::Error::msg))
        .collect()
}

/// Whether a server on each of these images accepts the newest of `rows`: what must hold before a list
/// is stored, since a list and its signatures never change afterwards. An image without a word about
/// what it trusts (a dev image) asks for no list.
pub fn every_server_follows(images: &[ImageManifest], rows: &[ListRow]) -> Result<(), String> {
    for m in images {
        if let Some(trust) = &m.trust {
            trust.follows(rows).map_err(|e| {
                format!(
                    "servers on {} {} would not accept the list ({e})",
                    m.image_slug, m.version
                )
            })?;
        }
    }
    Ok(())
}

fn entry(a: &Approver, phones: &[PairedPhone]) -> ApproverEntry {
    ApproverEntry {
        device_id: a.device_id.clone(),
        name: a.name.clone(),
        public_key: azlin_proto::b64(&a.public_key),
        added: a.added,
        paired: phones.iter().any(|p| {
            p.record.device_id == a.device_id && p.record.info.approval_public == a.public_key
        }),
    }
}

/// The approvers document of `rows` walked under `keys`, with the paired `phones` and this
/// computer (`me`: device id and name).
pub fn view(
    rows: &[ListRow],
    keys: &[String],
    phones: &[PairedPhone],
    me: (String, String),
) -> ApproversDoc {
    let (cur, problem) = match current(rows, keys) {
        Ok(cur) => {
            let top = rows.iter().map(|r| r.seq).max().unwrap_or(0);
            let reached = cur.as_ref().map_or(0, |s| s.seq);
            let problem = (top > reached).then(|| {
                format!(
                    "list {top} is stored but the chain stops at list {reached}: a list not on top of the one before, or signed by one group only"
                )
            });
            (cur, problem)
        }
        Err(e) => (None, Some(e)),
    };
    ApproversDoc {
        anchor: cur
            .as_ref()
            .and_then(|s| approval::Anchor::of(rows, s))
            .map(|a| a.text()),
        current: cur.as_ref().map(|s| ListView {
            seq: s.seq,
            sha256: s.sha256(),
            approvers: s.approvers.iter().map(|a| entry(a, phones)).collect(),
        }),
        problem,
        paired: phones
            .iter()
            .map(|p| paired_view(p, cur.as_ref()))
            .collect(),
        this_computer: me.0,
        this_name: me.1,
    }
}

/// The next list after `current` with `edit`, the new approver added at `now`. Refused: adding
/// an approver twice, removing one that is not there, a list left without approvers, a record
/// whose id is not its key's or whose name would break its line.
pub fn plan(
    current: Option<&ApproverSet>,
    edit: &ApproverEdit,
    now: azlin_proto::units::UnixSecs<azlin_proto::units::OperatorClock>,
) -> Result<ApproverPlan, String> {
    let now = now.get();
    let before: Vec<Approver> = current.map(|c| c.approvers.clone()).unwrap_or_default();
    let mut after = before.clone();
    let (remove, add) = match edit {
        ApproverEdit::Add(r) => (None, Some(r)),
        ApproverEdit::Remove(id) => (Some(id.as_str()), None),
        ApproverEdit::Replace { remove, add } => (Some(remove.as_str()), Some(add)),
    };
    if let Some(id) = remove {
        let n = after.len();
        after.retain(|a| a.device_id != id);
        if after.len() == n {
            return Err(format!(
                "{id} is not an approver of list {}",
                current.map_or(0, |c| c.seq)
            ));
        }
    }
    if let Some(r) = add {
        r.info.check(true).map_err(|e| e.to_string())?;
        no_stand_in(r, cfg!(feature = "dev"))?;
        if r.device_id != azlin_pair::device::device_id(&r.info.approval_public) {
            return Err(format!(
                "{}: the device id is not its approval key's",
                r.info.name
            ));
        }
        if after.iter().any(|a| a.device_id == r.device_id) {
            return Err(format!("{} is an approver already", r.info.name));
        }
        after.push(r.approver(now));
    }
    if after.is_empty() {
        return Err(
            "the list would have no approver: replace the phone instead (the lost one and its replacement in one list)"
                .into(),
        );
    }
    let seq = current.map_or(1, |c| c.seq + 1);
    let prev = current.map(|c| c.sha256());
    let doc = approval::approvers_document(seq, prev.as_deref(), &after);
    // the list must read as a node reads it, before anyone signs it
    ApproverSet::parse(&doc)?;
    Ok(ApproverPlan {
        seq,
        doc,
        previous: current.map(|c| c.doc.clone()).unwrap_or_default(),
        before: before.iter().map(|a| entry(a, &[])).collect(),
        after: after.iter().map(|a| entry(a, &[])).collect(),
    })
}

/// What the list `doc` says, for the person who is asked to sign it: its number, what it follows, and
/// every approver.
///
/// # Errors
/// A document that is no approver list, or one with a name that is no plain line.
pub fn list_words(doc: &str) -> Result<Vec<String>, String> {
    let set = ApproverSet::parse(doc)?;
    let mut out = vec![
        format!("approver list {}", set.seq),
        format!(
            "follows  {}",
            set.prev_sha256.as_deref().unwrap_or("no list")
        ),
    ];
    for a in &set.approvers {
        if a.name
            .chars()
            .chain(a.device_id.chars())
            .any(azlin_pair::bytes::hides)
        {
            return Err(format!(
                "approver {:?}: a name with characters that nobody sees",
                a.device_id
            ));
        }
        // the id is what a person compares with the phone's screen, so it must be this key's
        if a.device_id != azlin_pair::device::device_id(&a.public_key) {
            return Err(format!("approver {}: the id is not its key's", a.device_id));
        }
        out.push(format!("approves {} \"{}\"", a.device_id, a.name));
    }
    out.push(format!("SHA-256  {}", set.sha256()));
    Ok(out)
}

/// Whether `r` may be listed: a stand-in for a phone is not, outside a dev build.
fn no_stand_in(r: &azlin_pair::DeviceRecord, dev_build: bool) -> Result<(), String> {
    if r.info.tier == azlin_pair::Tier::Test && !dev_build {
        return Err(format!(
            "{} is a stand-in for tests, not a phone: it approves no release",
            r.info.name
        ));
    }
    Ok(())
}

/// The plan of a document an earlier run kept: it must be the list after `current` and make
/// the change `edit` asks for, or it is refused.
pub fn plan_of_doc(
    current: Option<&ApproverSet>,
    edit: &ApproverEdit,
    doc: &str,
) -> Result<ApproverPlan, String> {
    let next = ApproverSet::parse(doc)?;
    let want_seq = current.map_or(1, |c| c.seq + 1);
    if next.seq != want_seq || next.prev_sha256 != current.map(|c| c.sha256()) {
        return Err(format!(
            "the kept list {} is not the one after list {}: the list changed meanwhile, start again",
            next.seq,
            want_seq - 1
        ));
    }
    if let ApproverEdit::Add(r) | ApproverEdit::Replace { add: r, .. } = edit {
        no_stand_in(r, cfg!(feature = "dev"))?;
    }
    // the kept list went to another machine and back: it is the list this change makes, approver by
    // approver, and only the time it was made at may differ
    let made = ApproverSet::parse(&plan(current, edit, azlin_proto::units::UnixSecs::new(0))?.doc)?;
    let who = |s: &ApproverSet| -> Vec<(String, Vec<u8>, String)> {
        s.approvers
            .iter()
            .map(|a| (a.device_id.clone(), a.public_key.clone(), a.name.clone()))
            .collect()
    };
    if who(&made) != who(&next) {
        return Err(format!(
            "the kept list is not the one this change makes: it names {}",
            next.approvers
                .iter()
                .map(|a| format!("{:?} ({})", a.name, a.device_id))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let before: Vec<Approver> = current.map(|c| c.approvers.clone()).unwrap_or_default();
    Ok(ApproverPlan {
        seq: next.seq,
        doc: doc.to_string(),
        previous: current.map(|c| c.doc.clone()).unwrap_or_default(),
        before: before.iter().map(|a| entry(a, &[])).collect(),
        after: next.approvers.iter().map(|a| entry(a, &[])).collect(),
    })
}

/// The groups that signed `doc` with `sigs`, for people: one line per release key that signed
/// ("release key <id>") and one line for all approvers that signed ("approver <name>, <name>"),
/// since two approvers are one group, as in [`approval::groups`], the count that decides.
pub fn groups_of(
    doc: &str,
    sigs: &str,
    keys: &[String],
    previous: Option<&ApproverSet>,
) -> Vec<String> {
    let mut named = Vec::new();
    let mut approvers: Vec<&str> = Vec::new();
    for line in sigs.lines() {
        if approval::groups(doc, &format!("{line}\n"), keys, previous) == 0 {
            continue;
        }
        let mut p = line.split_whitespace();
        let what = match (p.next(), p.next()) {
            (Some("release"), Some(kid)) => format!("release key {kid}"),
            (Some("approver"), Some(id)) => {
                let name = previous
                    .and_then(|s| s.approvers.iter().find(|a| a.device_id == id))
                    .map_or(id, |a| a.name.as_str());
                if !approvers.contains(&name) {
                    approvers.push(name);
                }
                continue;
            }
            _ => continue,
        };
        if !named.contains(&what) {
            named.push(what);
        }
    }
    if !approvers.is_empty() {
        named.push(format!("approver {}", approvers.join(", ")));
    }
    named
}

/// The paired phones that may approve under `set`: in it, with the same key.
pub fn eligible_in(set: &ApproverSet, phones: &[PairedPhone]) -> Vec<String> {
    phones
        .iter()
        .filter(|p| {
            set.approvers.iter().any(|a| {
                a.device_id == p.record.device_id && a.public_key == p.record.info.approval_public
            })
        })
        .map(|p| p.record.device_id.clone())
        .collect()
}

/// [`eligible_in`], refused when no paired phone may approve: the owner pairs one and adds it.
pub fn eligible_or_refuse(
    set: &ApproverSet,
    phones: &[PairedPhone],
) -> anyhow::Result<Vec<String>> {
    let eligible = eligible_in(set, phones);
    if eligible.is_empty() {
        return Err(out::err(
            out::REFUSED,
            format!(
                "no phone paired with this computer is in approver list {}: pair one (`azctl pair`) and add it (`azctl approvers add`)",
                set.seq
            ),
        ));
    }
    Ok(eligible)
}

/// Where a change that waits for the offline machine keeps its list and signatures.
fn kept_files(env: &str, seq: u64) -> (PathBuf, PathBuf) {
    let dir = super::config::config_dir().join("approvers");
    (
        dir.join(format!("{env}-{seq}.doc")),
        dir.join(format!("{env}-{seq}.sigs")),
    )
}

/// `approvers`: the list the chain reaches, the paired phones, this computer.
pub async fn approvers(ctl: &Ctl) -> anyhow::Result<ApproversDoc> {
    let rows = lists(ctl).await?;
    let key = endpoint_key()?;
    Ok(view(
        &rows,
        &super::release::trusted_pubkeys(),
        &read_paired()?,
        (device_id_of(&key), this_name()),
    ))
}

/// Changes the approver list on `env`: the next list (or the kept one), the signatures `cosign`
/// gathers, then stored and read back when two groups signed.
pub async fn change(
    ctl: &Ctl,
    env: &str,
    edit: &ApproverEdit,
    cosign: Cosign,
) -> anyhow::Result<ApproverOutcome> {
    let rows = lists(ctl).await?;
    let keys = super::release::trusted_pubkeys();
    let cur = current(&rows, &keys).map_err(|e| {
        out::err(
            out::REFUSED,
            format!("the approver chain does not hold: {e}"),
        )
    })?;
    let plan = match &cosign.doc {
        Some(doc) => plan_of_doc(cur.as_ref(), edit, doc),
        None => plan(
            cur.as_ref(),
            edit,
            azlin_proto::units::UnixSecs::new(azinit::util::now()),
        ),
    }
    .map_err(|e| out::err(out::REFUSED, e))?;
    let mut sigs = String::new();
    for l in &cosign.lines {
        for line in l.lines().filter(|l| !l.trim().is_empty()) {
            sigs.push_str(line.trim());
            sigs.push('\n');
        }
    }
    if cosign.release {
        let key = super::relkey::signer_with(
            &super::dev::state_dir(),
            cosign.dev,
            cosign.pass,
            cosign.passphrase.as_ref().map(|p| p.expose().as_str()),
        )?;
        let line = approval::sign_approvers_release(&key, &plan.doc);
        if !sigs.contains(&line) {
            sigs.push_str(&line);
        }
    }
    if cosign.ask_phone {
        let list = cur.as_ref().ok_or_else(|| {
            out::err(
                out::REFUSED,
                "before the first list there is no approver to ask: the genesis is signed by both release keys",
            )
        })?;
        sigs.push_str(&ask_approvers_change(list, &plan).await?);
    }
    let groups = groups_of(&plan.doc, &sigs, &keys, cur.as_ref());
    if approval::groups(&plan.doc, &sigs, &keys, cur.as_ref()) < 2 {
        let (doc_file, sigs_file) = kept_files(env, plan.seq);
        super::config::write_private(&doc_file, plan.doc.as_bytes())?;
        super::config::write_private(&sigs_file, sigs.as_bytes())?;
        return Ok(ApproverOutcome::NeedsSecondGroup {
            plan,
            groups,
            doc_file,
            sigs_file,
        });
    }
    let mut after = rows.clone();
    after.push(ListRow {
        seq: plan.seq,
        doc: plan.doc.clone(),
        sigs: sigs.clone(),
    });
    if let Err(why) = every_server_follows(&manifests_in_use(ctl).await?, &after) {
        let (doc_file, sigs_file) = kept_files(env, plan.seq);
        super::config::write_private(&doc_file, plan.doc.as_bytes())?;
        super::config::write_private(&sigs_file, sigs.as_bytes())?;
        return Err(out::err(
            out::REFUSED,
            format!(
                "nothing was stored: {why}. A list is never changed afterwards. Update those servers first; if none runs that image and it will not go live, `image retire` it; else the list needs the signature of a release key they know as well: sign {} with it (`approvers sign-next`) and run this again with --doc {} --sig {} --sig <that signature>",
                doc_file.display(),
                doc_file.display(),
                sigs_file.display()
            ),
        ));
    }
    ctl.client
        .execute(
            "insert into approver_sets(seq, doc, sigs) values(?, ?, ?)",
            args![plan.seq, plan.doc.clone(), sigs.clone()],
        )
        .await?;
    let back = lists(ctl).await?;
    let head = approval::walk_chain(
        None,
        &super::release::approver_anchors(),
        &back,
        &keys,
        plan.seq,
    )
    .map_err(|e| {
        out::err(
            out::FAILED,
            format!(
                "list {} was stored but the chain does not reach it: {e}",
                plan.seq
            ),
        )
    })?;
    if head.seq != plan.seq || head.doc != plan.doc {
        return Err(out::err(
            out::FAILED,
            format!("the chain reads back list {}, not the one stored", head.seq),
        ));
    }
    let (doc_file, sigs_file) = kept_files(env, plan.seq);
    let _ = std::fs::remove_file(doc_file);
    let _ = std::fs::remove_file(sigs_file);
    ctl.log_done(
        "ctl",
        "approvers-change",
        Some(&format!("list {}", plan.seq)),
    )
    .await;
    // policy: after the list is stored; the flags only decorate the answer
    let phones = paired();
    Ok(ApproverOutcome::Done(ApproverChange {
        seq: plan.seq,
        doc: plan.doc,
        sigs,
        groups,
        before: cur
            .map(|c| c.approvers.iter().map(|a| entry(a, &phones)).collect())
            .unwrap_or_default(),
        after: head.approvers.iter().map(|a| entry(a, &phones)).collect(),
    }))
}

/// A change of the approver list by device ids, as a window names it: the records come from
/// the phones paired with this computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApproverOp {
    Add { device: String },
    Remove { device: String },
    Replace { remove: String, add: String },
}

impl ApproverOp {
    /// The edit, the paired phones' records looked up.
    pub fn edit(&self) -> anyhow::Result<ApproverEdit> {
        let record = |id: &str| -> anyhow::Result<DeviceRecord> {
            read_paired()?
                .into_iter()
                .find(|p| p.record.device_id == id)
                .map(|p| p.record)
                .ok_or_else(|| {
                    out::err(
                        out::NOT_FOUND,
                        format!("{id} is not paired with this computer"),
                    )
                })
        };
        Ok(match self {
            ApproverOp::Add { device } => ApproverEdit::Add(record(device)?),
            ApproverOp::Remove { device } => ApproverEdit::Remove(device.clone()),
            ApproverOp::Replace { remove, add } => ApproverEdit::Replace {
                remove: remove.clone(),
                add: record(add)?,
            },
        })
    }
}

/// The Setup page's change of the approver list as an action document: its plan (`dry_run`:
/// the list before and after, who signs) or its run. This computer's release key signs (the
/// production key behind Touch ID; without it, in a development build, the development key,
/// its passphrase `given` by the window), and with `ask_phone` a current approver on its phone.
/// Signed by one group only, the list is kept for the offline machine's next key.
pub async fn change_action(
    ctl: &Ctl,
    env: &str,
    op: &ApproverOp,
    ask_phone: bool,
    given: Option<&str>,
    dry_run: bool,
) -> anyhow::Result<out::Action> {
    let edit = op.edit()?;
    let rows = lists(ctl).await?;
    let keys = super::release::trusted_pubkeys();
    let cur = current(&rows, &keys).map_err(|e| {
        out::err(
            out::REFUSED,
            format!("the approver chain does not hold: {e}"),
        )
    })?;
    let p = plan(
        cur.as_ref(),
        &edit,
        azlin_proto::units::UnixSecs::new(azinit::util::now()),
    )
    .map_err(|e| out::err(out::REFUSED, e))?;
    let dev = cfg!(feature = "dev");
    let mut a = out::Action::new(
        "setup approver-change",
        dry_run,
        format!("change the approver list to list {}", p.seq),
    );
    a.steps.push(if dev {
        "sign the list with the development key (its passphrase)".to_string()
    } else {
        "sign the list with the release key (Touch ID)".to_string()
    });
    if ask_phone {
        a.steps
            .push("ask a current approver to confirm on its phone (two minutes)".to_string());
    }
    a.steps
        .push(format!("store list {} and read the chain back", p.seq));
    let names = |l: &[ApproverEntry]| l.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    a.details = serde_json::json!({
        "seq": p.seq,
        "before": names(&p.before),
        "after": names(&p.after),
        "doc": p.doc,
    });
    if cur.is_none() {
        a.warnings.push(
            "the first list is signed by both release keys: the next key signs it on the offline machine before it is stored"
                .to_string(),
        );
    } else if !ask_phone {
        a.warnings.push(
            "without a phone's confirmation the list waits for the next key's signature from the offline machine"
                .to_string(),
        );
    }
    if dry_run {
        return Ok(a);
    }
    let cosign = Cosign {
        release: true,
        dev,
        pass: Passphrase::Stdin,
        passphrase: given.map(azlin_proto::Secret::from),
        ask_phone: ask_phone && cur.is_some(),
        ..Cosign::default()
    };
    let outcome = change(ctl, env, &edit, cosign).await?;
    a.finish(serde_json::to_value(&outcome)?);
    Ok(a)
}

/// The offline next key's signature line over the list in `doc` (`approvers sign-next`, on the
/// offline machine): the export sealed under its passphrase, opened for this one signature.
pub fn sign_next(doc: &str, export: &std::path::Path, pass: Passphrase) -> anyhow::Result<String> {
    ApproverSet::parse(doc).map_err(|e| out::err(out::USAGE, e))?;
    let (key, _seed) = super::relkey::open_export(export, pass)?;
    Ok(approval::sign_approvers_release(&key, doc))
}

// ---- asking a paired phone ---------------------------------------------------------------------

/// A PairError as azctl's errors: the contract's kinds.
pub fn pair_err(e: PairError) -> anyhow::Error {
    let kind = match &e {
        PairError::Unreachable(_) | PairError::Closed => out::UNREACHABLE,
        PairError::NothingPending => out::NOT_FOUND,
        PairError::Key(_) | PairError::Protocol(_) | PairError::Invalid(_) => out::FAILED,
        _ => out::REFUSED,
    };
    out::err(kind, e.to_string())
}

/// The approval endpoint: n0's relays and discovery (the phone dials this computer by id), the
/// relays' TLS checked against the pinned roots.
async fn bind_approvals(key: &Secret32) -> anyhow::Result<IrohEndpoint> {
    let roots = azinit::util::trust::TrustPolicy::relays(&[]).map_err(|e| anyhow::anyhow!(e))?;
    IrohEndpoint::bind(Setup {
        secret: key.clone(),
        alpns: vec![azlin_pair::ALPN_APPROVE.to_vec()],
        relays: Relays::N0,
        discovery: true,
        relay_roots: roots.certs().iter().map(|c| c.to_vec()).collect(),
    })
    .await
    .map_err(pair_err)
}

/// The pairing endpoint: the same identity, direct addresses only (the phone is in the room).
async fn bind_pairing(key: &Secret32) -> anyhow::Result<IrohEndpoint> {
    IrohEndpoint::bind(Setup {
        secret: key.clone(),
        alpns: vec![azlin_pair::ALPN_PAIR.to_vec()],
        relays: Relays::None,
        discovery: false,
        relay_roots: Vec::new(),
    })
    .await
    .map_err(pair_err)
}

/// A request waiting on this computer: its desk and the endpoint the phones dial.
pub struct Waiting {
    desk: Desk,
    ep: Arc<IrohEndpoint>,
    serve: tokio::task::JoinHandle<()>,
    pub pending: PendingView,
}

/// What posting a request needs from the keychain, read where the run's keychain is at hand.
#[derive(Clone)]
pub struct Asker {
    pub key: Secret32,
    pub phones: Vec<PairedPhone>,
    pub name: String,
}

impl Asker {
    /// This computer's key, phones and name, from the keychain.
    pub fn load() -> anyhow::Result<Asker> {
        Ok(Asker {
            key: endpoint_key()?,
            phones: read_paired()?,
            name: this_name(),
        })
    }

    /// Posts `ask` for the phones `eligible` and serves them until the request is answered or
    /// expires. Spawns on the runtime it is called on.
    pub async fn post(&self, ask: Ask, eligible: Vec<String>) -> anyhow::Result<Waiting> {
        let desk = Desk::new(&device_id_of(&self.key), &self.name, self.phones.clone());
        let ep = Arc::new(bind_approvals(&self.key).await?);
        ep.set_allowed(Some(desk.allowed()));
        let pending = desk
            .post(ask, eligible, azlin_pair::APPROVAL_TTL_SECS)
            .map_err(pair_err)?;
        let (d, e) = (desk.clone(), ep.clone());
        let serve = tokio::spawn(async move { d.serve(e.as_ref()).await });
        Ok(Waiting {
            desk,
            ep,
            serve,
            pending,
        })
    }
}

impl Waiting {
    pub fn status(&self) -> DeskStatus {
        self.desk.status()
    }

    pub fn cancel(&self) {
        self.desk.cancel();
    }

    fn desk(&self) -> Desk {
        self.desk.clone()
    }

    /// The answer, a timeout, or why an answer was not taken; the endpoint closes after.
    pub async fn wait(self) -> Result<Verdict, PairError> {
        let r = self.desk.wait().await;
        self.serve.abort();
        self.ep.close().await;
        r
    }

    /// [`Waiting::wait`] for a person at a terminal: what is asked, which phone, the time left,
    /// and when the phone connects.
    pub async fn wait_saying(self) -> Result<Verdict, PairError> {
        let names = self.pending.eligible.join("\", \"");
        errln!("Please confirm with your paired phone \"{names}\". Open its approval app.");
        errln!(
            "{} - {} s left",
            self.pending.summary,
            self.pending.expires - azinit::util::now()
        );
        let desk = self.desk();
        let mut said = false;
        let ticker = async {
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                if !said && !desk.status().connected.is_empty() {
                    errln!("Phone connected - waiting for your confirmation");
                    said = true;
                }
            }
        };
        tokio::select! {
            r = self.wait() => r,
            _ = ticker => Err(PairError::Closed),
        }
    }
}

/// An approver of `current` (paired with this computer) signs the next list `plan` on its
/// phone: the signature line.
async fn ask_approvers_change(
    current: &ApproverSet,
    plan: &ApproverPlan,
) -> anyhow::Result<String> {
    let asker = Asker::load()?;
    let eligible = eligible_or_refuse(current, &asker.phones)?;
    let ask = Ask::Approvers {
        doc: plan.doc.clone(),
        previous: current.doc.clone(),
    };
    match asker.post(ask, eligible).await?.wait_saying().await {
        Ok(Verdict::Approved { text, .. }) => Ok(text),
        Ok(Verdict::Refused { name, .. }) => Err(out::err(
            out::REFUSED,
            format!("refused on \"{name}\": nothing was changed"),
        )),
        Err(e) => Err(pair_err(e)),
    }
}

/// A paired phone confirms that this computer signs with the release key `key_id` from now on. The
/// phones that may: every one paired with this computer.
///
/// # Errors
/// No phone is paired, the phone refuses or does not answer: nothing was changed.
pub async fn confirm_key_change(key_id: &str) -> anyhow::Result<()> {
    let asker = Asker::load()?;
    let eligible: Vec<String> = asker
        .phones
        .iter()
        .map(|p| p.record.device_id.clone())
        .collect();
    if eligible.is_empty() {
        return Err(out::err(
            out::REFUSED,
            "a change of the release key needs a paired phone: `azctl pair` first",
        ));
    }
    let ask = Ask::Key {
        key_id: key_id.to_string(),
    };
    match asker.post(ask, eligible).await?.wait_saying().await {
        Ok(Verdict::Approved { .. }) => Ok(()),
        Ok(Verdict::Refused { name, .. }) => Err(out::err(
            out::REFUSED,
            format!("refused on \"{name}\": the release key stays"),
        )),
        Err(e) => Err(pair_err(e)),
    }
}

// ---- sessions for the GUI ----------------------------------------------------------------------

/// A runtime of a session's own: one worker, enough for one endpoint.
fn session_runtime() -> anyhow::Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// How the GUI starts a pairing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairOptions {
    /// The name the phone shows for this computer.
    pub name: String,
}

impl Default for PairOptions {
    fn default() -> PairOptions {
        PairOptions {
            name: DEFAULT_NAME.to_string(),
        }
    }
}

/// What the pairing screen shows first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairStart {
    /// The code's text, and its QR modules (`qr_width` per row, row by row, true is dark).
    pub qr_text: String,
    pub qr_width: usize,
    pub qr_dark: Vec<bool>,
    /// When the code stops working (unix seconds).
    pub expires: i64,
    /// The name the phone will show for this computer.
    pub name: String,
}

/// The digits to compare, once a phone proved it scanned the code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairCode {
    pub code: String,
    pub phone_name: String,
    pub platform: String,
    pub device_id: String,
}

/// A pairing in progress (the GUI's): the endpoint on a runtime of its own.
pub struct PairSession {
    pub start: PairStart,
    rt: Option<tokio::runtime::Runtime>,
    ep: Arc<IrohEndpoint>,
    waiting: Mutex<Option<tokio::sync::oneshot::Receiver<Result<ComputerCheck, PairError>>>>,
    check: Mutex<Option<ComputerCheck>>,
}

impl PairSession {
    /// Binds the pairing endpoint of the computer with `key`, named `name`, and waits for a phone
    /// in the background.
    pub fn start(key: &Secret32, name: &str) -> anyhow::Result<PairSession> {
        let rt = session_runtime()?;
        let now = azinit::util::now();
        let (ep, addrs) = rt.block_on(async {
            let ep = bind_pairing(key).await?;
            let addrs = ep.direct_addrs(ADDRS_WAIT).await;
            Ok::<_, anyhow::Error>((ep, addrs))
        })?;
        if addrs.is_empty() {
            rt.block_on(ep.close());
            return Err(out::err(
                out::UNREACHABLE,
                "this computer has no network address a phone in the room could reach",
            ));
        }
        let ep = Arc::new(ep);
        let info = DeviceInfo::asker(name, this_platform());
        let pairing =
            ComputerPairing::new(endpoint_id_of(key), info, addrs, None, now).map_err(pair_err)?;
        let qr = pairing.qr();
        let qr_text = qr.text();
        let modules = super::qr::QrModules::of(&qr_text)
            .ok_or_else(|| anyhow::anyhow!("the pairing code does not fit a QR code"))?;
        let start = PairStart {
            qr_width: modules.width,
            qr_dark: modules.dark,
            qr_text,
            expires: qr.expires,
            name: name.to_string(),
        };
        let (tx, rx) = tokio::sync::oneshot::channel();
        let listener = ep.clone();
        rt.spawn(async move {
            let _ = tx.send(pairing.wait(listener.as_ref(), now).await);
        });
        Ok(PairSession {
            start,
            rt: Some(rt),
            ep,
            waiting: Mutex::new(Some(rx)),
            check: Mutex::new(None),
        })
    }

    fn rt(&self) -> anyhow::Result<&tokio::runtime::Runtime> {
        self.rt
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("the pairing has ended"))
    }

    /// Blocks until a phone proved it scanned the code: the digits to compare.
    pub fn wait(&self) -> anyhow::Result<PairCode> {
        let rx = lock(&self.waiting)
            .take()
            .ok_or_else(|| out::err(out::USAGE, "the pairing already has its phone"))?;
        let check = self
            .rt()?
            .block_on(rx)
            .map_err(|_| pair_err(PairError::Closed))?
            .map_err(pair_err)?;
        let code = PairCode {
            code: check.code.clone(),
            phone_name: check.phone.name.clone(),
            platform: check.phone.platform.as_str().to_string(),
            device_id: check.device_id(),
        };
        *lock(&self.check) = Some(check);
        Ok(code)
    }

    /// The owner compared the digits (`same`): on yes the phone's record and shared key (to
    /// keep), once the phone accepted too.
    pub fn confirm(&self, same: bool) -> anyhow::Result<PairedPhone> {
        let check = lock(&self.check)
            .take()
            .ok_or_else(|| out::err(out::USAGE, "no phone to confirm: wait for one first"))?;
        let rt = self.rt()?;
        let r = rt.block_on(check.confirm(same, azinit::util::now()));
        rt.block_on(self.ep.close());
        r.map_err(pair_err)
    }

    /// Stops the pairing: a waiting [`PairSession::wait`] returns.
    pub fn cancel(&self) {
        if let Some(rt) = &self.rt {
            rt.block_on(self.ep.close());
        }
    }
}

impl Drop for PairSession {
    fn drop(&mut self) {
        if let Some(rt) = self.rt.take() {
            rt.shutdown_background();
        }
    }
}

/// What the GUI asks a phone for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskFor {
    /// Put this signed release image live.
    Activate { image_slug: String, version: String },
}

/// What a request came to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum AskOutcome {
    /// Approved on the phone: the signed answer, and for an activation the file
    /// `image activate --approval` takes.
    Approved {
        by: String,
        method: String,
        approved_at: i64,
        text: String,
        file: Option<PathBuf>,
    },
    /// Refused on the phone: nothing was changed.
    Refused { by: String },
    /// No answer before the request expired: nothing was changed; asking again makes a new
    /// request. `phone_connected` says whether the phone ever dialed in.
    TimedOut { phone_connected: bool },
    /// An answer came that did not verify: nothing was changed, the request is dropped.
    Unverified { reason: String },
    /// Cancelled on this computer.
    Cancelled,
}

impl AskOutcome {
    /// The outcome of a wait; `connected` says whether a phone dialed in meanwhile.
    pub fn of(r: Result<Verdict, PairError>, connected: bool) -> AskOutcome {
        match r {
            Ok(Verdict::Approved {
                name,
                text,
                method,
                approved_at,
                ..
            }) => AskOutcome::Approved {
                by: name,
                method: method.as_str().to_string(),
                approved_at,
                text,
                file: None,
            },
            Ok(Verdict::Refused { name, .. }) => AskOutcome::Refused { by: name },
            Err(PairError::Timeout) => AskOutcome::TimedOut {
                phone_connected: connected,
            },
            Err(PairError::RefusedHere) => AskOutcome::Cancelled,
            Err(e) => AskOutcome::Unverified {
                reason: e.to_string(),
            },
        }
    }
}

/// Where an approval of the request `id` is written beside its image: what
/// `image activate --approval` and `image push --approval` take.
pub fn approval_file(stage: &std::path::Path, id: &str) -> PathBuf {
    let short: String = id.chars().take(16).collect();
    stage.join(format!("approval-{short}.txt"))
}

/// A request prepared where the run's keychain and control database are at hand.
pub struct Prepared {
    pub asker: Asker,
    pub ask: Ask,
    pub eligible: Vec<String>,
    /// Where an activation's approval file goes.
    pub stage: Option<PathBuf>,
}

/// The request for `what`: an activation's statement from the signed manifest and the current
/// approver list, for the paired phones in that list.
pub async fn prepare(ctl: &Ctl, what: &AskFor) -> anyhow::Result<Prepared> {
    let asker = Asker::load()?;
    match what {
        AskFor::Activate {
            image_slug,
            version,
        } => {
            let rows = lists(ctl).await?;
            let (ask, set) =
                super::image::activation_ask(&rows, image_slug, version, azinit::util::now())?;
            let eligible = eligible_or_refuse(&set, &asker.phones)?;
            Ok(Prepared {
                asker,
                ask,
                eligible,
                stage: Some(super::image::staging(image_slug, version)?),
            })
        }
    }
}

/// A request waiting for its phone (the GUI's): the endpoint on a runtime of its own.
pub struct ApprovalSession {
    pub pending: PendingView,
    stage: Option<PathBuf>,
    desk: Desk,
    rt: Option<tokio::runtime::Runtime>,
    waiting: Mutex<Option<Waiting>>,
}

impl ApprovalSession {
    pub fn start(p: Prepared) -> anyhow::Result<ApprovalSession> {
        let rt = session_runtime()?;
        let w = rt.block_on(p.asker.post(p.ask, p.eligible))?;
        Ok(ApprovalSession {
            pending: w.pending.clone(),
            stage: p.stage,
            desk: w.desk(),
            rt: Some(rt),
            waiting: Mutex::new(Some(w)),
        })
    }

    /// What the waiting screen shows: the request, whether the phone connected.
    pub fn status(&self) -> DeskStatus {
        self.desk.status()
    }

    /// Drops the request; [`ApprovalSession::wait`] returns [`AskOutcome::Cancelled`].
    pub fn cancel(&self) {
        self.desk.cancel();
    }

    /// Blocks until the phone answered or the request expired. An approved activation is
    /// written beside the image (`approval-<id>.txt`), for `image activate --approval`.
    pub fn wait(&self) -> anyhow::Result<AskOutcome> {
        let w = lock(&self.waiting)
            .take()
            .ok_or_else(|| out::err(out::USAGE, "this request was waited for already"))?;
        let rt = self
            .rt
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("the request has ended"))?;
        let r = rt.block_on(w.wait());
        let connected = !self.desk.status().connected.is_empty();
        let mut outcome = AskOutcome::of(r, connected);
        if let (AskOutcome::Approved { text, file, .. }, Some(stage)) = (&mut outcome, &self.stage)
        {
            let path = approval_file(stage, &self.pending.id);
            super::config::write_private(&path, text.as_bytes())?;
            *file = Some(path);
        }
        Ok(outcome)
    }
}

impl Drop for ApprovalSession {
    fn drop(&mut self) {
        if let Some(rt) = self.rt.take() {
            rt.shutdown_background();
        }
    }
}

#[cfg(test)]
#[path = "approvers_tests.rs"]
mod tests;
