//! Encrypted drives in AzDrive (feature `encryption`, off by default).
//!
//! An Azlin drive opens through azlin-storage's `AutoEncrypted`: its first call, on a worker
//! thread, finds whether the drive is encrypted (this computer keeps its key, or the bucket
//! holds key files) and then goes through the encryption, the index from
//! [`restoring_provider`] - the bucket's encrypted metadata repository, browsed without listing
//! the bucket; a plain drive is used as it is.
//!
//! The flows, from a cloud drive's menu in the source list:
//! - "Encrypt this drive...": a question, then the drive's keys (its key and this computer's
//!   member key in the keyring, the recovery wrap and this computer's wrap in the bucket), then
//!   the RECOVERY SHEET: the recovery code in groups, to write down and confirm by typing one
//!   group back (it is stored nowhere: this is the one time it shows). Then the drive's
//!   plaintext files move into the encryption on a worker thread, resumably: the migration's
//!   state file sits beside the drives file and the next "Encrypt" continues from it.
//! - "Unlock with the recovery code...": a computer without the drive's key types the code;
//!   the key is kept in its keyring and the computer gets a wrap of its own.
//! - "I was hacked: new keys...": a question, then the drive's lockdown (every other computer,
//!   key and link loses access at once) and a new drive key (azlin-storage's `rotation`), then
//!   the recovery sheet of the NEW code, then "Re-encrypt every file?" - recommended after a
//!   compromise: every file into a new object with a new key, in the background, resumably.
//!
//! In the background: the RECOMPRESSION PASS (azlin-storage's `recompress`). A timer looks once
//! a minute; when the computer has been idle for five minutes on mains power and on a network
//! that costs nothing (azul's `PowerState` and `NetworkState`: not metered, not Low Data
//! Mode), and it is healthy (its client health 85 or more: not in Low Power Mode, not hot -
//! `crate::health`), the first open encrypted drive's files are written again, smaller, on a
//! worker thread, and the pass stops at the first input, when the power cord goes, when the
//! network starts to cost or when the computer weakens. Its state sits beside the migration's,
//! so the next idle minute continues where it stopped.
//!
//! The same timer keeps the drive index small. In such a minute (idle, on mains, on a free
//! network), before the pass, an encrypted drive whose index was not maintained from this
//! computer in the last six hours gets one maintenance round (azlin-storage's
//! `MetaIndexProvider::maintain_drive`). The round runs under the bucket's lease, so only one
//! computer runs it at a time. It folds the index's packs (into packs of at most 48 MiB, which a
//! drive the owner has not paid still takes), writes a checkpoint and deletes what was retired a
//! day ago; once a day per drive - from whichever computer is first - the log then says what the
//! reclaimer would delete of the drive's data objects (`AZDRIVE_RECLAIM`: the digest of the set, the
//! commits that released it, whether the head listed again agrees, the clean rounds so far and what
//! holds the switch to deleting back; a drive too big to judge says so). One thing runs at a time:
//! the round or the pass.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
};

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, TextInputOnTextInputCallbackType, TimerCallbackInfo,
        TimerCallbackReturn,
    },
    prelude::*,
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    sensor::{BatteryState, NetworkState, PowerState},
    widgets::{ButtonType, OnTextInputReturn, TextInputState, TextInputValid},
};
use azcloud_kit::{
    account::Leaving,
    azlin_contract::IdempotentScope,
    token::{Presigned, RecoveryRefusal},
    TokenServer,
};
use azul_appkit::{
    client_health::{client_health, Device},
    l10n::{t, t_args, t_label, t_text, Arg, Phrase, Text},
};
use azul_storage::config::SlotId;
#[cfg(test)]
use azul_storage::config::{DriveId, EncryptionRecord};
use azul_storage::{durable, keyring::Asking, crypto::{
        device, hybrid_drop,
        keys::{load_recovery_wrap, RecoveryCode, RecoveryKdf, RecoveryWrap},
        keystate::{self, Evidence, Op, PaidMonths, Read, TokenFacts, VaultFacts, Verdict},
        random_bytes, CryptoError, KeyId, Zeroizing,
    }, encrypted::{open_encrypted, AutoEncrypted, IndexProvider, Recorded, TellKeyId}, packing::{pack_reads, PackUpkeep}, keyring::KeyringStore, scratch::Scratch, meta::{
        merge::keep_both, DriveBucket, IndexProfile, Maintained, Maintenance, MetaIndexProvider,
        MetaRepo, ReclaimOptions, RestoreSource,
    }, migrate::{migrate, MigrationState}, recompress::{run_pass, RecompressPolicy, RecompressState}, rotation::{self, reencrypt_pass, ReencryptState}, time::now_unix, trust::{EncState, RestoreKind, Via}, Drive, LocalDrive};
use azul_storage_azul::azul_transport::AzulTransport;

use crate::{
    browse,
    jobs::Job,
    recovery_health::{
        registrations_to_retry, state_mut, state_of, FindableSigned, PendingRegistration,
        Registration, RegistrationAnswer, Signed,
    },
    spawn,
    ui_dialogs::{button, buttons, label, line, on_cancel_popup, typed_button},
    with_state, DriveState, Popup,
};

/// AzDrive's profile of the provider of encrypted drives' indexes: the drive's encrypted metadata
/// repository (azlin-storage's `meta` module), this computer's copy of it kept in the user's cache
/// folder between runs (`<cache>/AzDrive/drive-index`), so a drive opens with one conditional read
/// and browses without listing the bucket. The copies are lazy (C6): opening reads the pack
/// indexes only, and a folder's objects arrive in ranged chunk reads when it is browsed, so a
/// computer new to a drive browses it before every pack has downloaded. Small files are packed
/// together (one ranged read each, one index commit per pack), their journal beside the drive's
/// index copy. `restore` is where the drive's restore announcement comes from.
pub(crate) fn index_profile(cache_root: Option<PathBuf>, restore: RestoreSource) -> IndexProfile {
    IndexProfile {
        device_name: String::from("AzDrive"),
        cache_root,
        lazy: true,
        packing: true,
        restore,
        // The rounds count the days and keep the list of what leaves (`azul_storage::meta::leaving`); nothing is
        // deleted before this says `ReclaimOptions::delete()`.
        reclaim: ReclaimOptions::mark(),
    }
}

/// The drive index's provider with this computer's copies under `cache_root` for a bucket that belongs to no
/// account: the test commands and the tests. The app itself takes [`restoring_provider`] or the slot's
/// provider (`AutoEncrypted::provider`), which knows when the drive was restored.
pub(crate) fn meta_provider(cache_root: Option<PathBuf>) -> MetaIndexProvider {
    MetaIndexProvider::new(index_profile(
        cache_root,
        // gate:restore-none allow: a bucket of the test commands has no token server to ask [X-DELTA-AZDRIVE-SYNC-3]
        RestoreSource::none("a bucket of no account has no token server to ask"),
    ))
}

/// The provider of one drive's slot: its indexes ask `restore` (the drive's restore announcement
/// as the token server gave it) at every poll and every commit. The jobs that open the same
/// drive's index on their own (migrate, rotate, re-encrypt, totals) take this provider from the
/// slot ([`AutoEncrypted::provider`]) and not one of their own.
pub(crate) fn restoring_provider(
    cache_root: Option<PathBuf>,
    restore: RestoreSource,
) -> Arc<dyn IndexProvider> {
    Arc::new(MetaIndexProvider::new(index_profile(cache_root, restore)))
}

/// The run's cache folder (`--cache-dir`, else `<cache>/AzDrive`; `None` in a `--shot` run
/// without the switch), set once at the start.
static CACHE_DIR: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Sets the run's cache folder (the start, once): the drives' index copies live in it.
pub(crate) fn set_cache_dir(dir: Option<PathBuf>) {
    // The poison pill of the analysis of a file's deflate streams and JPEG images, and of the
    // decode of a stored transform: the counted marker of one under way is kept here, so a file
    // that ended the program three times is not analysed (nor a stream decoded) again.
    azul_storage::crypto::codec::set_analysis_marker_dir(dir.as_ref().map(|d| d.join("analysis")));
    let _ = CACHE_DIR.set(dir);
    // Print's copies of an emergency kit a run before left behind.
    crate::recovery::forget_print_copies();
}

/// The run's cache folder: `--cache-dir`, else `<cache>/AzDrive` (before the start set it too);
/// `None` in a `--shot` run without the switch.
pub(crate) fn run_cache_dir() -> Option<PathBuf> {
    match CACHE_DIR.get() {
        Some(dir) => dir.clone(),
        None => crate::path_of(azul::file::FilePath::get_cache_dir().into_option())
            .map(|dir| dir.join("AzDrive")),
    }
}

/// The folder of this computer's copies of the encrypted drives' indexes: `drive-index/` in the
/// run's cache folder (before the start set it: in `<cache>/AzDrive`).
pub(crate) fn drive_index_root() -> Option<PathBuf> {
    drive_index_root_in(run_cache_dir().as_deref())
}

/// `drive-index/` in the cache folder `cache_dir`; `None` without one (the copies in memory).
pub(crate) fn drive_index_root_in(cache_dir: Option<&Path>) -> Option<PathBuf> {
    cache_dir.map(|dir| dir.join("drive-index"))
}

/// Where the encrypted drive `drive`'s search index (the plain text of its files) is kept: in
/// the drive's own cache folder under `root`, beside its drive index (`<root>/<hash of the
/// drive>/search`, gone with it when the drive's key is rotated) - never in the cache the other
/// drives share; `None` without a cache folder.
pub(crate) fn search_index_dir(root: Option<PathBuf>, drive: &str) -> Option<PathBuf> {
    crate::footprint::drive_cache_dir(root, drive).map(|dir| dir.join("search"))
}

/// What the layers over an Azlin drive's bytes are made of on this computer: the keyring its keys are kept
/// in and the folder of its index copies and encrypted local copies ([`drive_index_root`]; none: kept in
/// memory, no copy). A test gives it its own.
pub(crate) struct Layers {
    pub keyring: Arc<dyn KeyringStore>,
    pub index_root: Option<PathBuf>,
}

impl Layers {
    /// This computer's: the keys of the Azlin apps' shared keyring (`keyring`: the app's, behind its gate;
    /// it may ask the user), the run's cache folder.
    pub(crate) fn here(keyring: Arc<dyn KeyringStore>) -> Layers {
        Layers {
            keyring,
            index_root: drive_index_root(),
        }
    }
}

/// What `azcloud_kit::open_azlin` makes the encryption's gate over an Azlin drive from, on this computer: the keyring the
/// drive's key is kept in, how this app keeps the drives' indexes (the provider, made with the restore announcement of
/// the drive's own account), the folder of the copies it keeps, and where the key ids the drive opens with are told to
/// (`slot`: the slot's own name, the drives file's `id`, which the UI thread writes the key id under,
/// [`crate::take_key_records`]). THE one composition of what is AzDrive's of the layers; the rest - the retries, the
/// encrypted copies below the gate, and the gate itself, over THIS account's bytes under THIS account's drive id with
/// THIS entry's record - is made by the opener, which no caller of it can talk into another drive's id, another drive's
/// bytes or a record of its own (X-DELTA-STRUCT4-1: the composition was a closure this app wrote, `azlin_stack`, and
/// the type of its result said "an `AutoEncrypted`", not "this account's bytes under this account's id").
pub(crate) fn gate_parts(
    layers: Layers,
    slot: SlotId<'_>,
    records: &crate::KeyRecords,
) -> azcloud_kit::GateParts {
    let index_root = layers.index_root.clone();
    azcloud_kit::GateParts {
        keyring: layers.keyring,
        provider: Box::new(move |restore| restoring_provider(index_root, restore)),
        on_encrypted: key_recorder(slot, records),
        copies: layers.index_root,
    }
}

/// What a drive does when it opens encrypted: tells the UI thread the id of the key it opened with, to write into the
/// drives file under the slot's name (`slot`), so the drive opens as an encrypted one for good.
fn key_recorder(slot: SlotId<'_>, records: &crate::KeyRecords) -> TellKeyId {
    let queue = records.clone();
    let slot = slot.as_str().to_string();
    Arc::new(move |key: &KeyId| {
        if let Ok(mut queue) = queue.lock() {
            queue.push(crate::KeyRecord {
                drive_id: slot.clone(),
                key_id: key.to_hex(),
            });
        }
    })
}

/// An Azlin drive's bucket as the gate the tests use over a bucket they hold - a `MemoryBucket`, no account - under
/// `drive`, over `keyring` and `provider` (production's is made by `azcloud_kit::open_azlin` from [`gate_parts`]):
/// what the glue of the encryption flows is tested with. The drive's id and the slot's name are two types, so the
/// swap that looked the key up under the slot's name (`AutoEncrypted::new(bucket, slot, ..)`) does not compile
/// (X-DELTA-STRUCT4-3: both were `&str`, side by side).
#[cfg(test)]
pub(crate) fn wrap_with(
    keyring: Arc<dyn KeyringStore>,
    provider: Option<Arc<dyn IndexProvider>>,
    drive: DriveId<'_>,
    bucket: Arc<dyn Drive>,
    record: EncryptionRecord,
    slot: SlotId<'_>,
    records: &crate::KeyRecords,
) -> Arc<AutoEncrypted> {
    Arc::new(
        AutoEncrypted::new(bucket, drive.as_str(), keyring, provider)
            .with_record(recorded(&record))
            .on_encrypted(key_recorder(slot, records)),
    )
}

/// What the drives file says of a drive's encryption, as azlin-storage's `AutoEncrypted` takes it.
#[cfg(test)]
fn recorded(record: &EncryptionRecord) -> Recorded {
    // A key id that cannot be read is a damaged record, not "no id" (X-DELTA-AZDRIVE-KEYS-21).
    Recorded::from_entry(record.encrypted, record.key_id.as_deref())
}

/// "Remove drive" confirmed: the drive leaves this computer. A worker thread takes it off - its
/// session and keys, the copies and indexes (with the plain text of its files), the vault of the
/// paid months, the open calls, the states of its jobs, its sync pairing's state - and the
/// drives-file entry goes LAST, only when the rest is clean (`footprint::forget`), so a delete the
/// keyring refused leaves the drive on the list for another try. The keys, the paid months and the
/// calls that guard them go only once the drive's recovery code was typed back right (once): the
/// keys here may be the only way into the drive, and a removal must not make one nobody can open.
/// Without a checked code they stay, and that is said. The window keeps the drive until the
/// answer ([`EncryptionOutcome::Forgotten`]).
///
/// The bridge is asked first, in a job of its own: it serves the drive with a session and a device of
/// its own, and when mail waits in it the drive stays with everything it has ([`ForgetHeld`]). The rest
/// starts with its answer ([`forget_without_bridge`]).
pub(crate) fn start_forget(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
) {
    let Some(index) = s.slot_index(drive_id) else {
        return;
    };
    // One that is being set up may become a device of this very drive.
    if s.bridge.is_busy() {
        s.info(Text::key("azdrive-forget-bridge-busy"));
        return;
    }
    let name = s.slots[index].entry.name.clone();
    s.popup.open(Popup::Encryption(Dialog::Busy {
        title: t("azdrive-forget-busy-title"),
        text: t_args("azdrive-forget-busy", &[("name", Arg::from(name.clone()))]),
    }));
    let drive_id = drive_id.to_string();
    spawn(info, app, s, Job::Encryption(EncryptionJob::BridgeOff { drive_id, name }));
}

/// The removal of [`start_forget`] once the bridge is off the drive.
fn forget_without_bridge(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
    bridge: BridgeAccess,
) {
    let Some(index) = s.slot_index(drive_id) else {
        // Taken off in another way meanwhile. What the bridge still has is on its page.
        if matches!(s.popup.as_ref(), Some(Popup::Encryption(Dialog::Busy { .. }))) {
            s.popup.close();
        }
        s.bridge.reload();
        return;
    };
    let name = s.slots[index].entry.name.clone();
    // The keys of a space belong to the account, and the account stays on this computer: other spaces are in it, and the drive can come back
    // (Add drive > Other storage > Show my drives).
    let entry = &s.slots[index].entry;
    let uses_keyring = entry.space().is_none() && (entry.needs_keyring() || entry.azlin().is_some());
    let grant = crate::sign_in::grant_of(
        &s.slots[index].entry,
        s.slots.iter().map(|slot| &slot.entry),
    );
    // What the recovery record says of the drive's code NOW, as the key permit's witness; the keyring
    // and the vault are asked when the job runs.
    let token = crate::recovery_health::token_facts(&s.settings.recovery.drives, drive_id);
    // An Azlin drive's period vault on this computer is compared with the drive's own when the
    // job runs: months that are only here are not thrown away with the drive.
    let vault = s.slots[index].entry.azlin().map(|_| VaultCheck {
        store: crate::periods::store_through(&s.period_tokens, s.keyrings.user()),
        azlin: s.slots[index].azlin.clone(),
        keyring: s.keyrings.user().clone(),
    });
    // A synced drive's pairing goes with it: its passes stop now; its state folder (the base, the
    // states and the logs, which name its files) is taken off with the rest; the files stay where
    // they are.
    let pairings: Vec<azcloud_kit::sync::session::SyncSetup> = s
        .settings
        .synced
        .iter()
        .filter(|pairing| pairing.drive_id == drive_id)
        .cloned()
        .collect();
    if !pairings.is_empty() {
        crate::sync_jobs::stop(info, app, s, drive_id);
    }
    // What else runs for the drive holds its credentials and writes what the removal takes away:
    // told to stop before the removal starts (X-DELTA-AZDRIVE-KEYS-32). A paused transfer ends here: one that
    // went on meanwhile would have a new flag, which nobody raises.
    crate::suspend::drive_gone(info, app, s, drive_id);
    crate::stop_jobs_of(s, drive_id);
    let computer = crate::footprint::Computer {
        drives_file: s.drives_file.clone(),
        cache_dir: s.cache_dir.clone(),
        drive_index_root: drive_index_root(),
        state_dir: state_dir_path(s),
        sync_root: crate::sync_jobs::state_root(s),
        nodes_root: crate::nodes_root(),
        period_tokens: s.period_tokens.clone(),
        outbox: s.keyrings.user().outbox(),
        picked_scratch: crate::picker::picked_scratch(),
        scratch_root: None,
    };
    let places = crate::footprint::Places::of(&computer, drive_id, &pairings);
    spawn(
        info,
        app,
        s,
        Job::Encryption(EncryptionJob::Forget {
            drive_id: drive_id.to_string(),
            name,
            places,
            uses_keyring,
            token,
            grant,
            vault,
            bridge,
        }),
    );
}

/// An Azlin drive's period vault on this computer, to be compared with the drive's own before it
/// is taken off with the drive.
#[derive(Clone)]
pub(crate) struct VaultCheck {
    store: azcloud_kit::PeriodTokenStore,
    azlin: Option<Arc<azcloud_kit::AzlinAccount>>,
    /// The keyring the drive's vault key is read from: the app's, behind its gate.
    keyring: azcloud_kit::SharedKeyring,
}

impl VaultCheck {
    /// Whether the drive's own vault holds everything this computer's holds (what it lacks is
    /// written into it once more). `Err`: it could not be told - the drive is not open, its key is
    /// not here, a vault could not be read - and not telling is not "yes".
    fn redundant(&self, drive_id: &str) -> Result<bool, String> {
        // A drive with no vault of its own (its key is not here) is held by this computer's alone:
        // not redundant unless it holds nothing.
        let tokens =
            crate::jobs::drive_tokens(&self.store, drive_id, self.azlin.as_ref(), &self.keyring)?;
        tokens.local_is_redundant().map_err(|e| e.to_string())
    }
}

impl PaidMonths for VaultCheck {
    fn held_elsewhere(&self, drive: &str) -> Read<bool> {
        match self.redundant(drive) {
            Ok(elsewhere) => Read::Found(elsewhere),
            Err(why) => Read::Failed(why),
        }
    }
}

/// The removal as the worker thread runs it: the key permit is asked NOW for the removal of the drive -
/// what the recovery record said when the button was pressed (`token`), what the keyring holds this
/// moment (a key change that is unfinished: the new key is in one keyring entry only, the index may be
/// sealed under it; a setup that is unfinished; a keyring that cannot be read), and what the drive's own
/// vault holds of the months paid (`vault`) - and every store of the drive is taken off
/// ([`crate::footprint::forget`]). A Permit is the proof the keys go with; a refusal is the sentence the
/// window can show, and means "the keys STAY": the credentials, the copies, the states and the listing go
/// all the same, so a drive whose keys are not on this computer, or cannot be judged, still leaves the
/// list.
pub(crate) fn forget_job(
    keyring: &dyn KeyringStore,
    drive_id: &str,
    places: &crate::footprint::Places,
    uses_keyring: bool,
    token: TokenFacts,
    vault: Option<&dyn PaidMonths>,
) -> azul_storage::footprint::ForgetReport {
    // A drive that keeps no key in the keyring has nothing the keyring could prove.
    let proof = if uses_keyring {
        removal_proof(keyring, drive_id, token, vault)
    } else {
        None
    };
    crate::footprint::forget(
        drive_id,
        places,
        uses_keyring.then_some(keyring),
        proof.as_ref(),
    )
}

/// The proof of a removal: the key permit's Permit, asked on the keyring's four entries read now, the
/// recovery record's witness and - only when nothing else refuses, for it writes into the drive's vault
/// what the drive lacks and reads it back - the vault's. `None` where the permit is refused: the keys stay.
pub(crate) fn removal_proof(
    keyring: &dyn KeyringStore,
    drive_id: &str,
    token: TokenFacts,
    vault: Option<&dyn PaidMonths>,
) -> Option<azul_storage::footprint::RemovalProof> {
    let mut evidence = Evidence::new(drive_id, now_unix());
    evidence.keyring = device::key_facts(keyring, drive_id);
    evidence.token = token;
    let mut verdict = keystate::ask(Op::Remove, &evidence);
    if keystate::waits_for_the_vault(&verdict) {
        evidence.vault = match vault {
            Some(vault) => VaultFacts::of(vault, drive_id),
            None => VaultFacts::no_vault(),
        };
        verdict = keystate::ask(Op::Remove, &evidence);
    }
    match verdict {
        Verdict::Permit(permit) => azul_storage::footprint::RemovalProof::from_permit(permit).ok(),
        Verdict::Refuse(reason) => {
            // A drive whose code was never checked is the common case and says nothing; the rest are
            // proofs the settings would have made and the keyring or the vault took back.
            if !matches!(
                reason.kind,
                keystate::Refusal::CodeNotChecked | keystate::Refusal::CodeNotRegistered
            ) {
                println!("AZDRIVE_FORGET_PROOF_TAKEN {drive_id}: {:?}", reason.kind);
            }
            None
        }
    }
}

/// What the user must know of the sign-in of a removed drive: it stays valid at its provider
/// (another drive may share it, the provider cannot end it from here, or it could not be ended),
/// and where it is ended by hand. Nothing is said of a sign-in that was ended or never was.
fn tell_grant(s: &mut DriveState, end: &crate::sign_in::GrantEnd) {
    use crate::sign_in::GrantEnd;
    match end {
        GrantEnd::Ended | GrantEnd::NothingToEnd => {}
        GrantEnd::Kept { provider } => {
            s.warn(Phrase::new("azdrive-forget-grant-kept").arg("provider", *provider));
        }
        GrantEnd::InAccount { provider, page } => {
            s.warn(
                Phrase::new("azdrive-forget-grant-in-account")
                    .arg("provider", *provider)
                    .arg("page", *page),
            );
        }
        GrantEnd::NotEnded { provider, why } => {
            s.warn(
                Phrase::new("azdrive-forget-grant-not-ended")
                    .arg("provider", *provider)
                    .arg("why", why.as_str()),
            );
        }
    }
}

/// Whether the encryption flows are offered: always - the drive index is in every build.
pub(crate) fn offered() -> bool {
    true
}

/// Where a drive's migration keeps its state: beside the drives file.
fn state_file(s: &DriveState, drive_id: &str) -> Result<PathBuf, String> {
    Ok(crate::footprint::migration_state(&state_dir(s)?, drive_id))
}

/// The folder of the encryption's local state files: beside the drives file, or - when the
/// system names no configuration folder, so there is no drives file - in scratch, the private
/// folder of this user's (never the system's shared temporary folder). Made by [`state_dir`].
fn state_dir_path(s: &DriveState) -> PathBuf {
    match s.drives_file.as_ref().and_then(|file| file.parent()) {
        Some(parent) => parent.join("encryption"),
        None => Scratch::new("encryption").dir().to_path_buf(),
    }
}

/// [`state_dir_path`], with a scratch folder made and checked (a folder beside the drives file is
/// made by the first state saved in it).
fn state_dir(s: &DriveState) -> Result<PathBuf, String> {
    if s.drives_file
        .as_ref()
        .and_then(|file| file.parent())
        .is_none()
    {
        let scratch = Scratch::new("encryption");
        scratch.ensure().map_err(|e| {
            format!(
                "the folder for the encryption's state ({}): {e}",
                scratch.dir().display()
            )
        })?;
    }
    Ok(state_dir_path(s))
}

/// The state of a "re-encrypt everything" pass as the NEXT pass takes it up: the one a pass of the
/// current keys left, not one of the keys before. A pass that began before the keys were made
/// (`rotated_at`) has a cut-off and a cursor of other files: loaded after a second rotation it
/// skipped the files at or before its cursor and the ones newer than its cut-off, which are in
/// objects of the keys before, and ended - and the reminder to re-encrypt stopped
/// (X-DELTA-AZDRIVE-KEYS-29). A state of unknown age (`rotated_at` 0) is taken as it is.
fn current_pass(state: Option<ReencryptState>, rotated_at: u64) -> Option<ReencryptState> {
    state.filter(|state| state.before >= rotated_at)
}

/// The state a pass saved and did not finish, if any. A state that is there and cannot be read
/// or does not parse is an error and not "no state": a pass that started over would redo - and
/// send again - what it had done, and nobody would know. A damaged file is set aside whole
/// (`<name>.damaged`) so the next run starts anew, and the error says where it went.
fn load_state<T>(file: &Path, parse: impl FnOnce(&str) -> Option<T>) -> Result<Option<T>, String> {
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(format!(
                "the saved state of this pass ({}) cannot be read: {e}",
                file.display()
            ))
        }
    };
    if let Some(state) = std::str::from_utf8(&bytes).ok().and_then(parse) {
        return Ok(Some(state));
    }
    let aside = crate::footprint::damaged_aside(file);
    let set_aside = durable::replace(&aside, &bytes, durable::Mode::Private)
        .and_then(|()| std::fs::remove_file(file));
    Err(match set_aside {
        Ok(()) => format!(
            "the saved state of this pass ({}) is damaged, so the pass was not started over it; \
             it was set aside as {}, and the next run starts anew",
            file.display(),
            aside.display()
        ),
        Err(e) => format!(
            "the saved state of this pass ({}) is damaged, so the pass was not started over it, \
             and it could not be set aside ({e}): delete it to start anew",
            file.display()
        ),
    })
}

/// Saves a pass's state where it can be found again after a cut: written whole beside the file,
/// synced, renamed over it (`durable::replace`), readable by this user only. Never half a file.
fn save_state(file: &Path, json: &str) -> Result<(), azul_storage::DriveError> {
    durable::replace(file, json.as_bytes(), durable::Mode::Private)
        .map_err(|e| azul_storage::DriveError::Io(format!("{}: {e}", file.display())))
}

// ==== The recompression pass ====

/// Seconds without input before the pass starts (it stops at the first input).
const RECOMPRESS_IDLE_SECS: u64 = 300;
/// How often the timer looks.
const RECOMPRESS_CHECK_MS: u64 = 60_000;
/// One pass at a time.
static RECOMPRESSING: AtomicBool = AtomicBool::new(false);

/// Whether the pass (and the drive index's upkeep) may run now: [`recompress_allowed`] of the
/// power, the network and the computer's client health now.
fn recompress_may_run() -> bool {
    let (power, battery, network) = (
        PowerState::query(),
        BatteryState::query(),
        NetworkState::query(),
    );
    let health = client_health(&Device::of_azul(&power, &battery, &network));
    recompress_allowed(power, network, health)
}

/// Whether the pass may run on `power` and `network` at the computer's client `health`: idle
/// long enough, on mains power, on a network that costs the user nothing - the pass rewrites
/// every file of the drive - and healthy ([`crate::health::recompress_allowed`]: not in Low
/// Power Mode, not hot). A platform azul cannot read answers "on battery, just used"
/// ([`PowerState::query`]), so the pass waits there; a network it cannot read counts as free
/// ([`NetworkState::query`]).
fn recompress_allowed(power: PowerState, network: NetworkState, health: u8) -> bool {
    power.is_idle_on_mains(RECOMPRESS_IDLE_SECS)
        && network.allows_background_transfer()
        && crate::health::recompress_allowed(health)
}

/// Starts the one timer that starts the pass and the drive index's maintenance rounds (from
/// the window's start).
pub(crate) fn start_recompression(info: &mut CallbackInfo, app: &RefAny) {
    if !offered() {
        return;
    }
    let get_time = info.get_system_time_fn();
    info.add_timer(
        TimerId::unique(),
        Timer::create(app.clone(), on_recompress_timer, get_time).with_interval(
            Duration::System(SystemTimeDiff::from_millis(RECOMPRESS_CHECK_MS)),
        ),
    );
}

extern "C" fn on_recompress_timer(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    if !offered() {
        return TimerCallbackReturn::terminate_unchanged();
    }
    let mut callback_info = info.callback_info;
    let app = data.clone();
    // A recovery drill that is due opens (once a minute, when no dialog shows), and so does the
    // question of re-encrypting the files a rotation left under their old file keys.
    if let Some(mut s) = data.downcast_mut::<DriveState>() {
        let now = now_unix();
        if crate::recovery::drill_if_due(&mut s, now) {
            return TimerCallbackReturn::continue_and_refresh_dom();
        }
        if reencrypt_if_due(&mut s, now) {
            crate::save_settings(&mut callback_info, &app, &mut s);
            return TimerCallbackReturn::continue_and_refresh_dom();
        }
        if resume_migration(&mut callback_info, &app, &mut s) {
            return TimerCallbackReturn::continue_and_refresh_dom();
        }
    }
    if RECOMPRESSING.load(Ordering::SeqCst) || !recompress_may_run() {
        return TimerCallbackReturn::continue_unchanged();
    }
    let Some(mut s) = data.downcast_mut::<DriveState>() else {
        return TimerCallbackReturn::continue_unchanged();
    };
    let encrypted: Vec<(String, Arc<AutoEncrypted>)> = s
        .slots
        .iter()
        .filter_map(|slot| {
            let auto = slot.auto.clone()?;
            auto.state().has_drive_index().then(|| (slot.entry.id.clone(), auto))
        })
        .collect();
    // The drive index's upkeep first: a short round, once every six hours per drive.
    let now = now_unix();
    let running = MAINTAINING.load(Ordering::SeqCst);
    let due = encrypted
        .iter()
        .find(|(drive_id, _)| maintenance_due(now, maintained_at(drive_id), running));
    if let Some((drive_id, auto)) = due.cloned() {
        MAINTAINING.store(true, Ordering::SeqCst);
        MAINTAINED_AT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(drive_id.clone(), now);
        spawn(
            &mut callback_info,
            &app,
            &mut s,
            Job::Encryption(EncryptionJob::Maintain { drive_id, auto }),
        );
        return TimerCallbackReturn::continue_unchanged();
    }
    if running {
        return TimerCallbackReturn::continue_unchanged();
    }
    let Some((drive_id, auto)) = encrypted.into_iter().next() else {
        return TimerCallbackReturn::continue_unchanged();
    };
    let state_file = match state_dir(&s) {
        Ok(dir) => crate::footprint::recompress_state(&dir, &drive_id),
        Err(why) => {
            eprintln!("AZDRIVE_RECOMPRESS_SKIPPED {drive_id}: {why}");
            return TimerCallbackReturn::continue_unchanged();
        }
    };
    RECOMPRESSING.store(true, Ordering::SeqCst);
    spawn(
        &mut callback_info,
        &app,
        &mut s,
        Job::Encryption(EncryptionJob::Recompress {
            drive_id,
            auto,
            state_file,
        }),
    );
    TimerCallbackReturn::continue_unchanged()
}

// ==== The drive index's upkeep ====

/// How long after a drive's index was maintained from this computer the next round is due.
const MAINTAIN_EVERY_SECS: u64 = 6 * 3_600;

/// One round at a time (beside the recompression pass, never during it).
static MAINTAINING: AtomicBool = AtomicBool::new(false);
/// When a round of each drive's index last started from this computer (seconds since 1970),
/// by drive id. Kept in memory only, so the first idle minute after a start runs one round.
static MAINTAINED_AT: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());

/// Whether a drive's index is due for a maintenance round at `now`: none running, and none
/// started from this computer in the last [`MAINTAIN_EVERY_SECS`] (`last`).
fn maintenance_due(now: u64, last: Option<u64>, running: bool) -> bool {
    !running && last.is_none_or(|last| now.saturating_sub(last) >= MAINTAIN_EVERY_SECS)
}

/// When the round of the drive `drive_id`'s index last started from this computer.
fn maintained_at(drive_id: &str) -> Option<u64> {
    MAINTAINED_AT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(drive_id)
        .copied()
}

/// The line that says a maintenance round of the drive `drive_id` ended, with what its repack
/// did to the packs (the E2E proof waits for it and reads the counts).
fn maintained_marker(drive_id: &str, packs: &PackUpkeep) -> String {
    let repack = &packs.repack;
    format!(
        "AZDRIVE_MAINTAINED {drive_id} packs_read={} packs_written={} packs_emptied={} \
         files_moved={}",
        repack.packs_read, repack.packs_written, repack.packs_emptied, repack.files_moved
    )
}

/// The `AZDRIVE_PACK_READS` lines of a transfer's drives (`source_id`, `target_id`) that
/// opened encrypted in this process: what their reads of packs cost so far, ranged GETs, packs
/// fetched whole and bytes (the E2E proof counts what reading one small file cost).
pub(crate) fn pack_reads_lines(source_id: &str, target_id: &str) -> Vec<String> {
    let mut drives = vec![source_id];
    if target_id != source_id {
        drives.push(target_id);
    }
    drives
        .into_iter()
        .filter_map(|drive| {
            pack_reads(drive).map(|reads| {
                format!(
                    "AZDRIVE_PACK_READS {drive} ranged={} whole={} bytes={}",
                    reads.ranged, reads.whole, reads.bytes
                )
            })
        })
        .collect()
}

/// The log line of the round that deletes what is past its ninety days
/// ([`azul_storage::encrypted::Upkept::reclaim`]): what it deleted, what is on the list, what holds it back - or
/// why the round could not read the drive. `None`: no round was due.
fn reclaim_marker(
    drive: &str,
    outcome: Option<Result<azul_storage::meta::ReclaimReport, String>>,
) -> Option<String> {
    Some(match outcome? {
        Ok(report) => format!("AZDRIVE_RECLAIM {drive} {}", report.line()),
        Err(why) => format!("AZDRIVE_RECLAIM_STOPPED {drive}: {why}"),
    })
}

/// One maintenance round of the drive `drive`'s index in `bucket`
/// ([`IndexProvider::upkeep`]), with this computer's key from `keyring`: what it did to the
/// index, and to the packs of the drive's small files. `None`: there is no index yet, or
/// another computer's round holds the lease. `provider` is the drive's own: it knows whether the
/// drive was restored, and without that nothing is deleted.
fn run_maintenance(
    provider: &dyn IndexProvider,
    bucket: &Arc<dyn Drive>,
    keyring: &dyn KeyringStore,
    drive: &str,
    rules: &Maintenance,
) -> Result<Option<(Maintained, PackUpkeep)>, String> {
    let drive_key = device::unlock(bucket.as_ref(), keyring, drive)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| String::from("azdrive-enc-err-no-key"))?;
    // The round knows the drive: it refuses a manifest older than this computer's copy has seen.
    let Some(upkept) = provider
        .upkeep(drive, Arc::clone(bucket), &drive_key, rules)
        .map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    let index = upkept.index;
    if let Some(line) = reclaim_marker(drive, upkept.reclaim) {
        println!("{line}");
    }
    // The packs of small files: uploads a crash left half done cleared up, sparse packs repacked.
    let packs = open_encrypted(Arc::clone(bucket), keyring, drive, provider)
        .and_then(|encrypted| encrypted.maintain_packs(now_unix()))
        .map_err(|e| e.to_string())?;
    Ok(Some((index, packs)))
}

// ==== The dialog ====

/// How many groups of the code the sheet asks for (the plan's four, of five).
pub(crate) const SETUP_CHECKS: usize = 4;

/// The recovery sheet: the code, then four of its groups typed back.
pub(crate) struct Sheet {
    pub drive_id: String,
    /// The code as shown: 13 groups of four (`XXXX-XXXX-...`), or five groups of a code from before
    /// 2026-12. A secret: never printed.
    pub code: Zeroizing<String>,
    /// Which groups (0-based, in order) the user types back: [`SETUP_CHECKS`] of them, chosen
    /// at random.
    pub checks: Vec<usize>,
    /// What the user typed for each of them.
    pub typed: Vec<Zeroizing<String>>,
    pub error: String,
    /// The sheet of a key rotation's new code: re-encryption is offered next (else the
    /// migration of a newly encrypted drive starts).
    pub after_rotation: bool,
    /// What the emergency kit's last button did (printed, saved, why not).
    pub kit_note: String,
    /// The sheet of a NEW drive's code (encrypted as it was made): nothing to move into the
    /// encryption afterwards.
    pub new_drive: bool,
    /// "Copy" put the code on the clipboard (cleared again after
    /// [`azul_appkit::secret_clipboard::CLEAR_SECRET_MS`]). The sheet takes the code off the
    /// clipboard when it leaves a step whether or not this is set: the text on the page is
    /// selectable, and a Cmd-C of it is a copy this flag never heard of.
    pub copied: bool,
    /// The code this one replaces, as typed under "I was hacked: new keys": it signs the new
    /// code's registration at the token server (F12 C). A secret: never printed.
    pub previous_code: Option<Zeroizing<String>>,
    /// The sheet of a further recovery code (a second kit): it only closes when its groups are
    /// typed back - the drive was set up long ago.
    pub extra: bool,
    /// The second step: the code is hidden and its groups are asked for. The groups are typed
    /// from the user's own copy - a code that stays on the screen while it is checked is checked
    /// by copying it (AZ-K12).
    pub checking: bool,
}

/// A group of a recovery code as people type it: no spaces or dashes, upper case, `O` for 0,
/// `I` and `L` for 1.
fn normalized(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            other => other,
        })
        .collect()
}

impl Sheet {
    /// The sheet of `code`, asking for [`SETUP_CHECKS`] of its groups chosen at random (a
    /// shuffle by the OS random source; the first groups when it fails).
    pub(crate) fn new(drive_id: &str, code: Zeroizing<String>) -> Sheet {
        let groups = code.split('-').count().max(1);
        let mut order: Vec<usize> = (0..groups).collect();
        let mut random = [0u8; 16];
        if random_bytes(&mut random).is_ok() {
            for i in (1..groups).rev() {
                order.swap(i, usize::from(random[i % random.len()]) % (i + 1));
            }
        }
        let mut checks: Vec<usize> = order.into_iter().take(SETUP_CHECKS.min(groups)).collect();
        checks.sort_unstable();
        let typed = checks.iter().map(|_| Zeroizing::new(String::new())).collect();
        Sheet {
            drive_id: drive_id.to_string(),
            code,
            checks,
            typed,
            error: String::new(),
            after_rotation: false,
            kit_note: String::new(),
            new_drive: false,
            copied: false,
            previous_code: None,
            extra: false,
            checking: false,
        }
    }

    /// The code is hidden and its groups are asked for ([`Sheet::checking`]); what was typed
    /// before is gone.
    pub(crate) fn hide_code(&mut self) {
        self.checking = true;
        self.clear_typed();
    }

    /// The code shows again; what was typed is gone.
    pub(crate) fn show_code(&mut self) {
        self.checking = false;
        self.clear_typed();
    }

    fn clear_typed(&mut self) {
        self.error.clear();
        for typed in &mut self.typed {
            *typed = Zeroizing::new(String::new());
        }
    }

    /// The sheet of a further recovery code (a second kit).
    #[must_use]
    pub(crate) fn extra(mut self) -> Sheet {
        self.extra = true;
        self
    }

    /// The sheet's title: a new drive's (its purchase), else the code's.
    pub(crate) fn title(&self) -> String {
        t(if self.new_drive {
            "azdrive-enc-sheet-title-new"
        } else {
            "azdrive-enc-sheet-title"
        })
    }

    /// What the sheet says after "Copy".
    pub(crate) fn copied_note(&self) -> String {
        if self.copied {
            t("azdrive-enc-code-copied")
        } else {
            String::new()
        }
    }

    /// The sheet of a new drive's code.
    #[must_use]
    pub(crate) fn for_new_drive(mut self) -> Sheet {
        self.new_drive = true;
        self
    }

    /// The sheet of a key rotation's new code.
    #[must_use]
    pub(crate) fn after_rotation(mut self) -> Sheet {
        self.after_rotation = true;
        self
    }

    /// The new code's registration is signed with `previous` (the code it replaces).
    #[must_use]
    pub(crate) fn replacing(mut self, previous: Option<Zeroizing<String>>) -> Sheet {
        self.previous_code = previous;
        self
    }

    /// The groups (0-based) the user types back, in order.
    #[cfg(test)]
    pub(crate) fn asked(&self) -> Vec<usize> {
        self.checks.clone()
    }

    /// What the user typed into the box of the `slot`-th group asked for.
    pub(crate) fn set_typed(&mut self, slot: usize, text: Zeroizing<String>) {
        if let Some(typed) = self.typed.get_mut(slot) {
            *typed = text;
        }
    }

    /// The groups asked for as people count them: `1, 3, 4 and 5` (in the window's language).
    pub(crate) fn asked_words(&self) -> String {
        let numbers: Vec<String> = self.checks.iter().map(|g| (g + 1).to_string()).collect();
        match numbers.split_last() {
            Some((last, rest)) if !rest.is_empty() => t_args(
                "azdrive-enc-groups-and",
                &[
                    ("rest", Arg::from(rest.join(", "))),
                    ("last", Arg::from(last.as_str())),
                ],
            ),
            Some((last, _)) => last.clone(),
            None => String::new(),
        }
    }

    /// Whether every group typed is the one asked for.
    pub(crate) fn confirmed(&self) -> bool {
        let groups: Vec<&str> = self.code.split('-').collect();
        !self.checks.is_empty()
            && self.checks.iter().zip(&self.typed).all(|(&group, typed)| {
                groups
                    .get(group)
                    .is_some_and(|code| normalized(code) == normalized(typed))
            })
    }
}

/// The encryption dialog's pages.
pub(crate) enum Dialog {
    /// "Encrypt this drive?"
    Confirm { drive_id: String },
    /// A job runs: what it does.
    Busy { title: String, text: String },
    /// The recovery code, shown once.
    Sheet(Sheet),
    /// The recovery code typed in to unlock the drive on this computer.
    Unlock {
        drive_id: String,
        typed: Zeroizing<String>,
        error: String,
    },
    /// The end: a title and a sentence.
    Message { title: String, text: String },
    /// "I was hacked: new keys for this drive?", with the current recovery code if the user
    /// has it (it signs the new code's registration).
    ConfirmRotate {
        drive_id: String,
        typed: Zeroizing<String>,
        error: String,
    },
    /// After a rotation: "Re-encrypt every file?"
    OfferReencrypt { drive_id: String },
    /// A device was removed from the drive: it cannot sign in again but keeps the drive's key and
    /// what it copied; "I was hacked: new keys" is offered (AZ-K4).
    DeviceRemoved { drive_id: String, device: String },
    /// "Lock down with the recovery code...": the code typed, signing a lockdown without a
    /// drive token.
    RecoveryLockdown {
        drive_id: String,
        typed: Zeroizing<String>,
        error: String,
    },
    /// "Cancel lockdown": the recovery code typed, signing the cancel (F12, "the recovery code
    /// always wins" - a device alone cancels nothing).
    CancelLockdown {
        drive_id: String,
        typed: Zeroizing<String>,
        error: String,
    },
    /// "Get drive back" on a computer without the drive's device key: the recovery code
    /// typed, signing the token server's challenge for the locked drive.
    GetDriveBack {
        drive_id: String,
        /// The paid checkout the proof unlocks, when the payment came first.
        checkout: Option<String>,
        typed: Zeroizing<String>,
        error: String,
    },
    /// "Do you still have your emergency kit?": the code typed for a drill.
    Drill {
        drive_id: String,
        typed: Zeroizing<String>,
        error: String,
    },
    /// Trusted contacts: the owner's shares, a contact's side, the recovery with two shares.
    Contacts(crate::recovery_contacts::Page),
    /// The drive's recovery keys: the kit's lookup, a second kit, a key removed.
    Keys(crate::recovery_keys::Page),
    /// "Add device": the join code made for it (a secret: never printed), as text, as a QR
    /// code and as a file.
    Invite {
        drive_id: String,
        code: Zeroizing<String>,
        note: String,
    },
}

impl Dialog {
    /// Whether its close box and Escape take it away: not the recovery sheet, whose code shows
    /// only this once - the setup finishes when its groups are typed back.
    pub(crate) fn may_close(&self) -> bool {
        !matches!(self, Dialog::Sheet(_))
    }

    /// Whether it shows something only this once: a recovery code (its sheet), the join code
    /// made for another computer, the shares made for trusted contacts or the code two shares
    /// gave back. Only its user closes it.
    pub(crate) const fn must_be_seen(&self) -> bool {
        match self {
            Dialog::Sheet(_) | Dialog::Invite { .. } => true,
            Dialog::Contacts(page) => page.shows_a_secret_once(),
            _ => false,
        }
    }

    /// Whether it only reports work under way: the work's answer takes its place.
    pub(crate) const fn reports_progress(&self) -> bool {
        matches!(self, Dialog::Busy { .. })
    }
}

fn drive_name(s: &DriveState, drive_id: &str) -> String {
    s.drive_name(&browse::Place::folder(drive_id, ""))
}

/// The line that says where the signature of the recovery code of the drive `drive_id` goes. Every dialog that ends in
/// [`recovery_lockdown`] or [`cancel_lockdown`] shows it: a computer that lost the drive's keys has nothing but the list of
/// drives to say whose the drive is, and the person sees it here. A drive that is not in the list is looked up at Azlin.
pub(crate) fn goes_to(s: &DriveState, drive_id: &str) -> Dom {
    let operator = s.slot_index(drive_id).and_then(|index| s.slots[index].entry.operator());
    line(&t_text(&crate::way::goes_to(operator, s.keyrings.operators())))
}

/// A dialog's column of `children`.
fn dialog_column(children: Vec<Dom>) -> Dom {
    Dom::create_div()
        .with_css(crate::look::dialog_column())
        .with_children(DomVec::from(children))
}

/// The field of a recovery code typed to unlock, to lock down or to prove a drive; Enter in it
/// presses the dialog's button `press`.
fn code_field(app: &RefAny, press: ButtonOnClickCallbackType) -> Dom {
    crate::ui_dialogs::enter_presses(
        TextInput::create()
            .with_placeholder(AzString::from(crate::recovery::CODE_PLACEHOLDER))
            .with_on_text_input(app.clone(), on_typed as TextInputOnTextInputCallbackType),
        app.clone(),
        press,
    )
    .dom()
}

/// The second step of the recovery sheet: the code is NOT on this page. The groups asked for are
/// typed from the user's own copy; a sheet that keeps the code on the screen while it is checked
/// is checked by copying it (AZ-K12).
fn check_page(sheet: &Sheet, app: &RefAny) -> Dom {
    let mut body = dialog_column(Vec::new());
    body.add_child(label(&t_args(
        "azdrive-enc-sheet-check",
        &[("groups", Arg::from(sheet.asked_words()))],
    )));
    let mut boxes = Dom::create_div().with_css("display: flex; flex-direction: row;");
    for (slot, (&group, typed)) in sheet.checks.iter().zip(&sheet.typed).enumerate() {
        boxes.add_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: column; margin-right: 8px;")
                .with_child(label(&t_args(
                    "azdrive-enc-group",
                    &[("n", Arg::from(group + 1))],
                )))
                .with_child(
                    crate::ui_dialogs::enter_presses(
                        TextInput::create()
                            .with_text(AzString::from(typed.as_str()))
                            .with_placeholder(AzString::from(group_hint(sheet, group)))
                            .with_on_text_input(
                                RefAny::new(GroupRef {
                                    app: app.clone(),
                                    slot,
                                }),
                                on_group_typed as TextInputOnTextInputCallbackType,
                            ),
                        app.clone(),
                        on_sheet_done,
                    )
                        .dom()
                        .with_id(crate::ids::sheet_group(slot)),
                ),
        );
    }
    body.add_child(boxes);
    if !sheet.error.is_empty() {
        body.add_child(line(&sheet.error).with_css("color: system:danger;"));
    }
    body.add_child(buttons(vec![
        button("azdrive-enc-sheet-show", app, on_sheet_show).with_id(crate::ids::SHEET_BACK),
        typed_button(
            "azdrive-enc-written-down",
            ButtonType::Primary,
            app,
            on_sheet_done,
        )
        .with_id(crate::ids::SHEET_DONE),
    ]));
    body
}

/// The lines of the "Encrypt this drive" confirm, as resource keys: what encrypting does, and -
/// first - for a drive that holds files and shows no key file, that this computer cannot tell it
/// from an encrypted drive whose storage hides its key files (X-DELTA-AZDRIVE-KEYS-19: encrypting
/// moves what the storage shows into a new key).
fn confirm_lines(state: Option<EncState>) -> Vec<&'static str> {
    let mut lines = Vec::with_capacity(5);
    if state.is_some_and(EncState::encrypt_needs_warning) {
        lines.push("azdrive-enc-confirm-cannot-tell");
    }
    lines.extend([
        "azdrive-enc-confirm-1",
        "azdrive-enc-confirm-2",
        "azdrive-enc-confirm-3",
        "azdrive-enc-confirm-4",
    ]);
    lines
}

/// The dialog's title and content.
pub(crate) fn dialog_parts(dialog: &Dialog, s: &DriveState, app: &RefAny) -> (String, Dom) {
    let column = dialog_column;
    match dialog {
        Dialog::Confirm { drive_id } => {
            let state = s
                .slot_index(drive_id)
                .and_then(|index| s.slots[index].auto.as_ref())
                .map(|auto| auto.state());
            let mut children: Vec<Dom> = confirm_lines(state).into_iter().map(line).collect();
            children.push(buttons(vec![
                button("kit-button-cancel", app, on_cancel_popup),
                typed_button("azdrive-enc-encrypt", ButtonType::Primary, app, on_encrypt),
            ]));
            (
                t_args(
                    "azdrive-enc-confirm-title",
                    &[("name", Arg::from(drive_name(s, drive_id)))],
                ),
                column(children),
            )
        }
        Dialog::Busy { title, text } => (
            title.clone(),
            column(vec![
                line(text),
                buttons(vec![button("azdrive-enc-hide", app, on_cancel_popup)]),
            ]),
        ),
        Dialog::Sheet(sheet) if sheet.checking => (sheet.title(), check_page(sheet, app)),
        Dialog::Sheet(sheet) => {
            let mut body = column(Vec::new());
            if sheet.new_drive {
                body.add_child(line(
                    "azdrive-enc-your-new-drive-encrypted",
                ));
            }
            body.add_child(line(
                "azdrive-enc-write-down-print-save",
            ));
            // The code as text, in rows when it is long: selectable, and a "Copy" whose copy leaves
            // the clipboard again.
            let mut code_rows = Dom::create_div()
                .with_css(
                    "display: flex; flex-direction: column; font-family: monospace; font-size: 20px; \
                     letter-spacing: 1px; user-select: text; cursor: text; margin-right: 12px;",
                )
                .with_id(crate::ids::SHEET_CODE);
            for row in crate::paper::rows_of(sheet.code.as_str()) {
                code_rows.add_child(Dom::create_span_with_text(AzString::from(row)));
            }
            body.add_child(
                Dom::create_div()
                    .with_css(
                        "display: flex; flex-direction: row; align-items: center; \
                         margin-top: 14px; margin-bottom: 6px;",
                    )
                    .with_child(code_rows)
                    .with_child(
                        button("azdrive-bridge-copy", app, on_copy_code)
                            .with_id(crate::ids::SHEET_COPY),
                    ),
            );
            if sheet.copied {
                body.add_child(line(&sheet.copied_note()).with_css("font-size: 12px;"));
            }
            // The emergency kit: Print, Save as PDF, Save to a USB stick, and its QR code - once
            // the token server has the code (until then it locks nothing down).
            let state = crate::recovery_health::state_of(&s.settings.recovery.drives, &sheet.drive_id);
            if crate::recovery::RegisteredCode::of(state, sheet).is_some() {
                for piece in crate::recovery::kit_pieces(app, &sheet.code, &sheet.kit_note) {
                    body.add_child(piece);
                }
            } else {
                body.add_child(
                    line(&t("azdrive-kit-not-active-yet"))
                        .with_css("font-size: 12px;")
                        .with_id(crate::ids::KIT_NOT_ACTIVE),
                );
            }
            // The check is the next step, with the code hidden.
            body.add_child(line(&t_args(
                "azdrive-enc-sheet-next",
                &[("groups", Arg::from(sheet.asked_words()))],
            )));
            body.add_child(buttons(vec![typed_button(
                "azdrive-enc-sheet-hide",
                ButtonType::Primary,
                app,
                on_sheet_hide,
            )
            .with_id(crate::ids::SHEET_NEXT)]));
            (sheet.title(), body)
        }
        Dialog::Unlock {
            drive_id, error, ..
        } => {
            let mut body = column(vec![
                line("azdrive-enc-unlock-what"),
                label("azdrive-drill-code"),
                code_field(app, on_unlock)
                    .with_id(crate::ids::UNLOCK_CODE),
            ]);
            if !error.is_empty() {
                body.add_child(line(error).with_css("color: system:danger;"));
            }
            body.add_child(buttons(vec![
                button("kit-button-cancel", app, on_cancel_popup),
                typed_button("azdrive-enc-unlock", ButtonType::Primary, app, on_unlock),
            ]));
            (
                t_args("azdrive-enc-unlock-title", &[("name", Arg::from(drive_name(s, drive_id)))]),
                body,
            )
        }
        Dialog::RecoveryLockdown {
            drive_id, error, ..
        } => {
            let mut body = column(vec![line("azdrive-enc-from-computer-lost-drive")]);
            body.add_child(goes_to(s, drive_id));
            body.add_child(label("azdrive-drill-code"));
            body.add_child(code_field(app, on_recovery_lockdown));
            if !error.is_empty() {
                body.add_child(line(error).with_css("color: system:danger;"));
            }
            body.add_child(buttons(vec![
                button("kit-button-cancel", app, on_cancel_popup),
                typed_button(
                    "azdrive-enc-lock-down",
                    ButtonType::Primary,
                    app,
                    on_recovery_lockdown,
                ),
            ]));
            (
                t_args(
                    "azdrive-enc-lockdown-title",
                    &[("name", Arg::from(drive_name(s, drive_id)))],
                ),
                body,
            )
        }
        Dialog::Invite { drive_id, code, note } => {
            let mut body = column(vec![
                line(&t_args(
                    "azdrive-invite-what",
                    &[("name", Arg::from(drive_name(s, drive_id)))],
                )),
                Dom::create_span_with_text(AzString::from(code.as_str()))
                    .with_css(
                        "font-family: monospace; font-size: 11px; user-select: text; \
                         cursor: text; margin-top: 8px; word-break: break-all;",
                    )
                    .with_id(crate::ids::INVITE_CODE),
            ]);
            if let Ok(symbol) = azul_appkit::qr::QrCode::encode(code.as_bytes()) {
                body.add_child(
                    azul_appkit::ui::qr_dom(&symbol, INVITE_MODULE_PX)
                        .with_css("margin-top: 8px;"),
                );
            }
            if !note.is_empty() {
                body.add_child(line(note).with_css("font-size: 12px;"));
            }
            body.add_child(buttons(vec![
                button("azdrive-invite-save", app, on_invite_save)
                    .with_id(crate::ids::INVITE_SAVE),
                typed_button(
                    "azdrive-button-close",
                    ButtonType::Primary,
                    app,
                    on_cancel_popup,
                ),
            ]));
            (t("azdrive-invite-title"), body)
        }
        Dialog::Message { title, text } => (
            title.clone(),
            column(vec![
                line(text),
                buttons(vec![typed_button(
                    "azdrive-button-close",
                    ButtonType::Primary,
                    app,
                    on_cancel_popup,
                )]),
            ]),
        ),
        Dialog::CancelLockdown {
            drive_id, error, ..
        } => {
            let mut body = column(vec![line("azdrive-enc-lockdown-started-recovery-code")]);
            body.add_child(goes_to(s, drive_id));
            body.add_child(label("azdrive-drill-code"));
            body.add_child(code_field(app, on_cancel_lockdown_signed).with_id(crate::ids::LOCKDOWN_CANCEL_CODE));
            if !error.is_empty() {
                body.add_child(line(error).with_css("color: system:danger;"));
            }
            body.add_child(buttons(vec![
                button("azdrive-button-close", app, on_cancel_popup),
                typed_button(
                    "azdrive-enc-cancel-lockdown",
                    ButtonType::Primary,
                    app,
                    on_cancel_lockdown_signed,
                )
                .with_id(crate::ids::LOCKDOWN_CANCEL_CONFIRM),
            ]));
            (
                t_args("azdrive-enc-cancel-title", &[("name", Arg::from(drive_name(s, drive_id)))]),
                body,
            )
        }
        Dialog::GetDriveBack {
            drive_id, error, ..
        } => {
            let mut body = column(vec![
                line("azdrive-archive-code-why"),
                label("azdrive-drill-code"),
                code_field(app, on_get_back_signed)
                    .with_id(crate::ids::ARCHIVE_CODE),
            ]);
            if !error.is_empty() {
                body.add_child(line(error).with_css("color: system:danger;"));
            }
            body.add_child(buttons(vec![
                button("azdrive-button-close", app, on_cancel_popup),
                typed_button(
                    "azdrive-archive-get-back",
                    ButtonType::Primary,
                    app,
                    on_get_back_signed,
                )
                .with_id(crate::ids::ARCHIVE_CODE_CONFIRM),
            ]));
            (
                t_args("azdrive-archive-code-title", &[("name", Arg::from(drive_name(s, drive_id)))]),
                body,
            )
        }
        Dialog::ConfirmRotate {
            drive_id, error, ..
        } => (
            t_args("azdrive-enc-rotate-title", &[("name", Arg::from(drive_name(s, drive_id)))]),
            column(vec![
                line("azdrive-enc-rotate-when"),
                line("azdrive-enc-rotate-1"),
                line("azdrive-enc-rotate-2"),
                line("azdrive-enc-rotate-3"),
                line("azdrive-enc-rotate-then"),
                line("azdrive-enc-rotate-history"),
                label("azdrive-enc-your-current-recovery-code"),
                line("azdrive-enc-token-server-takes-new").with_css("font-size: 12px;"),
                code_field(app, on_rotate)
                    .with_id(crate::ids::ROTATE_CODE),
                line(error).with_css("color: system:danger;"),
                buttons(vec![
                    button("kit-button-cancel", app, on_cancel_popup),
                    typed_button(
                        "azdrive-enc-rotate-button",
                        ButtonType::Primary,
                        app,
                        on_rotate,
                    ),
                ]),
            ]),
        ),
        Dialog::Drill { .. } => crate::recovery::drill_parts(dialog, s, app),
        Dialog::Contacts(page) => crate::recovery_contacts::dialog_parts(page, s, app),
        Dialog::Keys(page) => crate::recovery_keys::dialog_parts(page, s, app),
        Dialog::DeviceRemoved { drive_id, device } => (
            t("azdrive-device-removed-title"),
            column(vec![
                line(&t_text(&Text::from(crate::devices::removed_text(
                    &drive_name(s, drive_id),
                    device,
                )))),
                buttons(vec![
                    button("azdrive-drill-later", app, on_cancel_popup),
                    typed_button(
                        "azdrive-side-rotate",
                        ButtonType::Primary,
                        app,
                        on_new_keys_after_removal,
                    ),
                ]),
            ]),
        ),
        Dialog::OfferReencrypt { drive_id } => (
            t("azdrive-enc-reencrypt-title"),
            column(vec![
                line(&t_args(
                    "azdrive-enc-reencrypt-why",
                    &[("name", Arg::from(drive_name(s, drive_id)))],
                )),
                line("azdrive-enc-reencrypt-how"),
                buttons(vec![
                    button("azdrive-drill-later", app, on_cancel_popup),
                    typed_button(
                        "azdrive-enc-reencrypt-button",
                        ButtonType::Primary,
                        app,
                        on_reencrypt,
                    ),
                ]),
            ]),
        ),
    }
}

// ==== Opening it ====

/// Whether a drive's encryption was set up and its recovery code never typed back (AzDrive
/// closed on the sheet): the drive is not used until a new code's sheet passed.
pub(crate) fn setup_unfinished(state: Option<&crate::recovery_health::RecoveryState>) -> bool {
    state.is_some_and(|state| state.code_made.is_some() && state.code_checked.is_none())
}

/// The drives a new code is being made for (one job each).
static NEW_CODE_ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn new_code_asked() -> std::sync::MutexGuard<'static, Vec<String>> {
    NEW_CODE_ASKED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What opening a drive whose setup never passed its sheet does ([`guard_unfinished_setup`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnfinishedSetup {
    /// Nothing: the setup is finished, or this computer is known to hold no key of the drive to seal
    /// a new code to (the drive is not encrypted here: its setup resumes by itself).
    Nothing,
    /// A NEW recovery code is made (its wrap in the old one's place) and its sheet shows. Only for
    /// a code the token server holds no key of: its registration is unsigned, which the server takes
    /// for a drive's first key only.
    NewCode,
    /// The drill: the drive's code is registered at the token server, so a new code's unsigned
    /// registration would be refused (403 `recovery_key_required`: a drive that has a key takes a
    /// replacement only signed by it) and the wrap would hold a code the server cannot name - no
    /// kit, red health, a blank computer that cannot find the drive. The typed code is compared with
    /// the wrap in the bucket ([`rotation_stopped`] forgets the stored key a replaced wrap made
    /// stale), and it is the code that signs a replacement (X-DELTA-KEYS2-1).
    Drill,
}

/// Whether the drive is KNOWN to hold no key on this computer (a setup waiting to be finished, a drive
/// that is not encrypted, an encrypted one this computer found by its record or its key files only -
/// `Via::KeyInKeyring` is what a key in the keyring is decided as): there is no key to seal a new code
/// to. A drive no call decided yet ([`EncState::Undecided`]: the first folder of a run) is not known,
/// and is treated as it was.
fn known_without_key(state: EncState) -> bool {
    match state {
        EncState::SetupPending
        | EncState::Unencrypted(_)
        | EncState::Encrypted {
            via: Via::Record | Via::KeyFilesListed,
            ..
        } => true,
        EncState::Undecided
        | EncState::Encrypted {
            via: Via::KeyInKeyring,
            ..
        } => false,
    }
}

/// Whether the drive is KNOWN to hold its key on this computer (the keyring has it).
fn known_with_key(state: EncState) -> bool {
    match state {
        EncState::Encrypted {
            via: Via::KeyInKeyring,
            ..
        } => true,
        EncState::Encrypted {
            via: Via::Record | Via::KeyFilesListed,
            ..
        }
        | EncState::Undecided
        | EncState::SetupPending
        | EncState::Unencrypted(_) => false,
    }
}

/// What opening a folder of a drive whose recovery record is `state` does; `without_key`: the drive
/// is known to hold no key on this computer ([`known_without_key`]). A pure decision, so that the
/// tests ask what `guard_unfinished_setup` asks.
pub(crate) fn unfinished_setup(
    state: Option<&crate::recovery_health::RecoveryState>,
    without_key: bool,
) -> UnfinishedSetup {
    if !setup_unfinished(state) || without_key {
        return UnfinishedSetup::Nothing;
    }
    match state.map(|state| &state.registration) {
        Some(Registration::Registered) => UnfinishedSetup::Drill,
        _ => UnfinishedSetup::NewCode,
    }
}

/// Opening a drive whose setup never passed its sheet ([`setup_unfinished`]: AzDrive closed on
/// it; the code was stored nowhere and nobody confirmed it): the drive is not used yet - a NEW
/// recovery code is made (its wrap in the old one's place) and its sheet shows, as at the
/// drive's making; or, for a code the token server holds, the drill ([`UnfinishedSetup`]).
pub(crate) fn guard_unfinished_setup(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    place: &browse::Place,
) {
    let browse::Place::Folder { drive, .. } = place else {
        return;
    };
    let drive = drive.clone();
    let state = s.settings.recovery.drives.iter().find(|r| r.drive_id == drive);
    if !offered() || !setup_unfinished(state) {
        return;
    }
    let showing = match s.popup.as_ref() {
        Some(Popup::Encryption(Dialog::Sheet(sheet))) => sheet.drive_id == drive,
        Some(Popup::Encryption(Dialog::Busy { .. })) => true,
        _ => false,
    };
    let waiting = s.popup.waiting().any(|popup| {
        matches!(popup, Popup::Encryption(Dialog::Sheet(sheet)) if sheet.drive_id == drive)
    });
    if showing || waiting || new_code_asked().contains(&drive) {
        return;
    }
    let Some(auto) = auto_of(s, &drive) else {
        return;
    };
    match unfinished_setup(
        state_of(&s.settings.recovery.drives, &drive),
        known_without_key(auto.state()),
    ) {
        UnfinishedSetup::Nothing => return,
        UnfinishedSetup::Drill => {
            // Not while another dialog shows: asked again at the next folder.
            if s.popup.is_none() {
                println!("AZDRIVE_RECOVERY_SETUP_UNFINISHED_DRILL {drive}");
                new_code_asked().push(drive.clone());
                crate::recovery::open_drill(s, &drive);
            }
            return;
        }
        UnfinishedSetup::NewCode => {}
    }
    println!("AZDRIVE_RECOVERY_SETUP_UNFINISHED {drive}");
    new_code_asked().push(drive.clone());
    if s.popup.is_none() {
        s.popups_opened += 1;
        s.popup.open(Popup::Encryption(Dialog::Busy {
            title: t("azdrive-enc-finishing-title"),
            text: t("azdrive-enc-finishing"),
        }));
    }
    // The new code's wrap replaces the old one's before its sheet is shown: what the record holds of the old
    // code - its public key, its registration - is no witness from then on, whatever becomes of the job (a
    // kill after the wrap leaves a drive whose wrap holds a code nobody saw, and a record that still
    // answers for the one before: a drill passed its paper offline, X-DELTA-KEYS3-1). The marker is the
    // setup's: a code is owed, made now, nothing of it checked, registered or known.
    let before = setup_marked_first(s, &drive, false);
    spawn(
        info,
        app,
        s,
        Job::Encryption(EncryptionJob::NewCode {
            drive_id: drive,
            auto,
            before,
        }),
    );
}

extern "C" fn on_copy_code(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| {
        let Some(Popup::Encryption(Dialog::Sheet(sheet))) = s.popup.as_mut() else {
            return;
        };
        // A recovery code is a secret: clipboard managers and history leave it alone, and it
        // leaves the clipboard again unless something else was copied meanwhile.
        crate::ui_bridge::clipboard_secret(
            info,
            sheet.code.as_str(),
            "AZDRIVE_CODE_CLIPBOARD_CLEARED",
        );
        sheet.copied = true;
        println!("AZDRIVE_CODE_COPIED {}", sheet.drive_id);
        let _ = app;
    })
}

/// Whether a drive that was just made is encrypted as part of its making: every new Azlin
/// drive (bought, a test drive, a voucher's, a claimed checkout's) - "we always encrypt".
pub(crate) fn sets_up_encryption_at_creation(entry: &azul_storage::config::DriveEntry) -> bool {
    entry.azlin().is_some()
}

/// A drive that was just made ([`sets_up_encryption_at_creation`]) gets its keys now: the
/// drive key and this computer's member key in the keyring, the recovery wrap and this
/// computer's wrap in the bucket - then the recovery sheet (four groups typed back, the
/// emergency kit), which finishes the drive's making. Nothing is moved afterwards: the drive is
/// empty. A build without a drive index cannot open encrypted drives, so it leaves the drive
/// plain. Called by the flows that MAKE a drive (bought, claimed): the drive is remembered as
/// made in this run, the only new drive a scan's end sets up by itself ([`resume_wanted`]).
pub(crate) fn encrypt_new_drive(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
) {
    {
        let mut made = made_this_run();
        if !made.iter().any(|d| d == drive_id) {
            made.push(drive_id.to_string());
        }
    }
    begin_new_drive_setup(info, app, s, drive_id);
}

/// The setup of a new drive, once per drive and run: the job and its busy dialog.
fn begin_new_drive_setup(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
) {
    let Some(index) = s.slot_index(drive_id) else {
        return;
    };
    if !offered() || !sets_up_encryption_at_creation(&s.slots[index].entry) {
        return;
    }
    let Some(auto) = auto_of(s, drive_id) else {
        return;
    };
    {
        let mut started = new_drive_set_up();
        if started.iter().any(|d| d == drive_id) {
            return;
        }
        started.push(drive_id.to_string());
    }
    println!("AZDRIVE_ENCRYPTING_NEW_DRIVE {drive_id}");
    // Another dialog stays (a paid drive that arrived while the Add drive dialog is open): the
    // sheet waits for it to close.
    if s.popup.is_none() {
        s.popups_opened += 1;
        s.popup.open(Popup::Encryption(Dialog::Busy {
            title: t("azdrive-enc-setting-up-title"),
            text: t("azdrive-enc-setting-up"),
        }));
    }
    // The marker is saved by the job before it makes the key: a setup that stops after its recovery
    // wrap comes back to the sheet (X-DELTA-KEYS2-3).
    let before = setup_marked_first(s, drive_id, false);
    spawn(
        info,
        app,
        s,
        Job::Encryption(EncryptionJob::SetUp {
            drive_id: drive_id.to_string(),
            auto,
            new_drive: true,
            before,
        }),
    );
}

/// The new drives whose setup started in this run (at their making, or when a scan ended on
/// them, [`resume_wanted`]): each is set up once per run.
static NEW_DRIVE_SET_UP: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn new_drive_set_up() -> std::sync::MutexGuard<'static, Vec<String>> {
    NEW_DRIVE_SET_UP
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The drives this run made (bought or claimed, [`encrypt_new_drive`]).
static MADE_THIS_RUN: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn made_this_run() -> std::sync::MutexGuard<'static, Vec<String>> {
    MADE_THIS_RUN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Whether the end of a scan sets the drive up by itself, from the drive's state (`None`: the
/// drive is not open), whether this run made the drive and whether its setup started in this run.
/// Only a drive this run made, whose first try could not start (it was not open yet), and a setup
/// of THIS computer that stopped halfway in an earlier run (its key is in the keyring): a new
/// drive that comes up from the storage with no key, no note and an empty listing is a server's
/// word, and a key made on it would be a second key family beside the drive's real one - it waits
/// for "Encrypt this drive" (X-DELTA-AZDRIVE-KEYS-19).
fn resume_wanted(state: Option<EncState>, made_this_run: bool, started: bool) -> bool {
    !started
        && state.is_some_and(|state| {
            state.resumes_setup() || (made_this_run && state.needs_encryption())
        })
}

/// A new Azlin drive takes no file until it is encrypted (azlin-storage refuses the writes): when
/// a scan ends on one that THIS run made and could not set up at once, or on a setup of this
/// computer that stopped halfway ([`resume_wanted`]), its setup runs now. Not while this run's
/// setup of it is under way or done; a failure leaves "Encrypt this drive" in its menu.
pub(crate) fn resume_new_drive_setup(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(drive_id) = s.current_drive_id() else {
        return;
    };
    let state = s
        .slot_index(&drive_id)
        .and_then(|index| s.slots[index].auto.as_ref())
        .map(|auto| auto.state());
    let made_here = made_this_run().contains(&drive_id);
    let started = new_drive_set_up().contains(&drive_id);
    if !resume_wanted(state, made_here, started) {
        return;
    }
    println!("AZDRIVE_NEW_DRIVE_NOT_ENCRYPTED {drive_id}");
    begin_new_drive_setup(info, app, s, &drive_id);
}

/// The drive's `AutoEncrypted`, opening the drive first; `None` (with a message) when it cannot
/// be opened yet.
/// [`auto_of`] for the recovery modules: the drive's `AutoEncrypted`, opened first; `None`
/// (with a message) when it cannot be opened yet.
pub(crate) fn auto_for(s: &mut DriveState, drive_id: &str) -> Option<Arc<AutoEncrypted>> {
    auto_of(s, drive_id)
}

pub(crate) fn auto_of(s: &mut DriveState, drive_id: &str) -> Option<Arc<AutoEncrypted>> {
    let index = s.slot_index(drive_id)?;
    if s.slots[index].locked() {
        s.error(Text::key("azdrive-restore-open-first"));
        return None;
    }
    crate::open_slot(s, index)?;
    let auto = s.slots[index].auto.clone();
    if auto.is_none() {
        s.error(Text::key("azdrive-enc-only-azlin"));
    }
    auto
}

// ==== "Restore as of..." ====

/// "Restore as of...": the drive's own restore, to run on the job's thread (the drive opened
/// first); `None` (with a message) when it cannot be opened.
pub(crate) fn restore_of(
    s: &mut DriveState,
    drive_id: &str,
) -> Option<crate::restore::EncryptedRestore> {
    let auto = auto_of(s, drive_id)?;
    Some(restore_with(auto))
}

/// The closure the restore job is given for the open drive `auto`: the one place it is made, so
/// that a test of the job ([`crate::restore::run`]) enters with the very closure production
/// does and not one made by hand (X-DELTA-AZDRIVE-KEYS-40).
pub(crate) fn restore_with(auto: Arc<AutoEncrypted>) -> crate::restore::EncryptedRestore {
    Box::new(move |as_of| restore_encrypted(&auto, as_of))
}

/// An encrypted drive back as its metadata repository had it at `as_of` (seconds since 1970),
/// as one new commit ([`azcloud_kit::restore_drive_as_of`]) through a copy of the repository of
/// its own (in memory; the open drive's index sees the commit at its next poll): the files put
/// back or taken away.
///
/// The drive is decided first, on the job's thread, and what "could not tell" (a keyring that
/// would not open, no answer, a locked drive) and "not encrypted" do is the state's policy
/// ([`EncState::restore_kind`]): an error for the user. NEVER the bucket's restore at the token
/// server, which rolls every object of the bucket back, an encrypted drive's included
/// (X-AR5b-2).
fn restore_encrypted(auto: &AutoEncrypted, as_of: i64) -> Result<usize, String> {
    let state = auto.decide().map_err(|e| e.to_string())?;
    match state.restore_kind() {
        RestoreKind::Files => {}
        RestoreKind::OpenFirst => return Err(String::from("azdrive-restore-open-first")),
        RestoreKind::EncryptFirst => return Err(String::from("azdrive-restore-encrypt-first")),
    }
    // Only where the restore goes on: the keyring is read here and nowhere before (a refusal of the
    // state's policy touches none). The key permit's RestoreAsOf cell: a key change that is not over
    // refuses it (the repository would be opened with the key the change replaces).
    let permit = device::restore_permit(
        auto.keyring().as_ref(),
        auto.drive(),
        state.has_drive_index(),
    )
    .map_err(|e| e.to_string())?;
    let bucket = Arc::clone(auto.bucket());
    let restored = (|| -> Result<usize, String> {
        let key = device::unlock_for_restore(
            &permit,
            bucket.as_ref(),
            auto.keyring().as_ref(),
            auto.drive(),
        )
        .map_err(|e| e.to_string())?
        .ok_or_else(|| String::from("azdrive-enc-err-device-no-key"))?;
        let device_id = azul_storage::ids::new_uuid();
        let mut repo = MetaRepo::open(DriveBucket::new(bucket), key, &device_id, "AzDrive")
            .map_err(|e| e.to_string())?;
        let restore = azcloud_kit::restore_drive_as_of(&mut repo, as_of, &mut keep_both)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| String::from("azdrive-enc-err-made-later"))?;
        Ok(restore.restored + restore.removed)
    })();
    // The files changed and no key did: the key id this computer recorded stays
    // (X-DELTA-AZDRIVE-KEYS-18; `reopen` is for an act that brings a key).
    auto.reload();
    restored
}

/// The bucket below an encrypted drive (decided first: why it could not be is the error); an
/// error for one that is not, whose index names only each file's current version.
fn versioned_bucket(auto: &AutoEncrypted) -> Result<Arc<dyn Drive>, String> {
    if !auto.decide().map_err(|e| e.to_string())?.has_drive_index() {
        return Err(String::from(
            "a plain drive keeps no versions of its files: its index names each file's current \
             version only",
        ));
    }
    Ok(Arc::clone(auto.bucket()))
}

/// Every stored version of the file `key` of an encrypted drive, oldest first, from its
/// metadata repository (a copy of its own, in memory), the drive key from `keyring`.
pub(crate) fn file_versions(
    auto: &AutoEncrypted,
    keyring: &dyn KeyringStore,
    key: &str,
) -> Result<Vec<azcloud_kit::restore::FileVersion>, String> {
    let bucket = versioned_bucket(auto)?;
    let drive_key = device::unlock(bucket.as_ref(), keyring, auto.drive())
        .map_err(|e| e.to_string())?
        .ok_or_else(|| String::from("azdrive-enc-err-device-no-key"))?;
    let device_id = azul_storage::ids::new_uuid();
    let mut repo = MetaRepo::open(DriveBucket::new(bucket), drive_key, &device_id, "AzDrive")
        .map_err(|e| e.to_string())?;
    azcloud_kit::restore::file_versions(&mut repo, key).map_err(|e| e.to_string())
}

/// The version `id` of the file `key` of an encrypted drive put back as the drive's (an older
/// version, or a file deleted since), as one commit; the open drive reads its index again.
pub(crate) fn restore_file_version(
    auto: &AutoEncrypted,
    keyring: &dyn KeyringStore,
    key: &str,
    id: azul_storage::meta::ObjectId,
) -> Result<(), String> {
    let bucket = versioned_bucket(auto)?;
    // The drive has an index of its own, so it is decided encrypted (`versioned_bucket`); the key
    // permit's RestoreAsOf cell refuses while a key change is not over.
    let permit = device::restore_permit(keyring, auto.drive(), auto.state().has_drive_index())
        .map_err(|e| e.to_string())?;
    let drive_key = device::unlock_for_restore(&permit, bucket.as_ref(), keyring, auto.drive())
        .map_err(|e| e.to_string())?
        .ok_or_else(|| String::from("azdrive-enc-err-device-no-key"))?;
    let device_id = azul_storage::ids::new_uuid();
    let mut repo = MetaRepo::open(DriveBucket::new(bucket), drive_key, &device_id, "AzDrive")
        .map_err(|e| e.to_string())?;
    let restored = azcloud_kit::restore::restore_file_version(&mut repo, key, id, &mut keep_both)
        .map(drop)
        .map_err(|e| e.to_string());
    auto.reload();
    restored
}

/// "Encrypt this drive...": the question.
pub(crate) fn ask_encrypt(s: &mut DriveState, drive_id: &str) {
    if s.popup.is_none() {
        s.popups_opened += 1;
        s.popup.open(Popup::Encryption(Dialog::Confirm {
            drive_id: drive_id.to_string(),
        }));
    }
}

/// Asks the drive index of every open encrypted Azlin drive whose totals are due for them (the
/// files' size before compression, their stored bytes): the usage line's extra information.
pub(crate) fn request_totals(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let now = azul_storage::time::now_unix();
    let due: Vec<(String, Arc<AutoEncrypted>)> = s
        .slots
        .iter()
        .filter_map(|slot| {
            let azlin_id = slot.entry.azlin()?;
            let auto = slot.auto.clone()?;
            (auto.state().has_drive_index()
                && crate::usage_view::totals_due(s.usage.get(azlin_id), now))
            .then(|| (azlin_id.to_string(), auto))
        })
        .collect();
    for (azlin_id, auto) in due {
        // Asked once: a second look before the answer does not ask again.
        let previous = s.usage.get(&azlin_id).copied().unwrap_or_default();
        s.usage.insert(
            azlin_id.clone(),
            crate::usage_view::DriveUsage {
                totals_at: Some(now),
                ..previous
            },
        );
        spawn(
            info,
            app,
            s,
            Job::Encryption(EncryptionJob::Totals { azlin_id, auto }),
        );
    }
}

/// Whether a recovery sheet may take the window's dialog now: no dialog is open, or one that
/// only reports progress is (the encryption's own "working" page: the sheet is what it waits
/// for). The popup slot's [`open_when_free`](crate::popup_slot::PopupSlot::open_when_free) goes
/// by the same rule.
pub(crate) fn sheet_shows_now(popup: Option<&Popup>) -> bool {
    popup.is_none_or(Popup::reports_progress)
}

/// The set-up's answer for a new drive that holds key files already: another computer made its
/// keys first (a paid drive picked up with its claim code after the computer it was bought on
/// set it up). It is not set up again; it opens here with an invite from that computer or with
/// its recovery code. Also the l10n key of what the status line says then.
pub(crate) const ENCRYPTED_ELSEWHERE: &str = "azdrive-enc-new-drive-encrypted-elsewhere";

/// Whether a failed set-up is told in a dialog of its own: not for a drive another computer
/// encrypted first (the status line says it), and never in place of another open dialog (the
/// Add drive dialog the drive was picked up in stays; the status line says why).
pub(crate) fn set_up_failure_shows_as_dialog(why: &str, popup: Option<&Popup>) -> bool {
    why != ENCRYPTED_ELSEWHERE && sheet_shows_now(popup)
}

/// The drives whose move of plaintext files into the encryption was looked at in this run.
static MIGRATION_LOOKED_AT: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The drives whose move runs now: one at a time per drive, however it was started (the sheet's
/// end, the resume).
static MIGRATING: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn migrating() -> std::sync::MutexGuard<'static, Vec<String>> {
    MIGRATING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Whether the encryption of the drive `drive_id` has plaintext files left to move: its mark in
/// the settings says so, or the move's journal does (`done` false). A journal that cannot be read
/// is an error, said by `Err`.
fn files_left_to_move(s: &DriveState, drive_id: &str) -> Result<bool, String> {
    let marked =
        state_of(&s.settings.recovery.drives, drive_id).is_some_and(|state| state.moves_files);
    let file = state_file(s, drive_id)?;
    let journal = load_state(&file, |text| MigrationState::from_json(text).ok())?;
    Ok(move_is_due(marked, journal.as_ref()))
}

/// Whether a drive's encryption has plaintext files left to move: the settings' mark says so
/// (until the move's end clears it), or the move's journal was left unfinished.
fn move_is_due(marked: bool, journal: Option<&MigrationState>) -> bool {
    marked || journal.is_some_and(|state| !state.done)
}

/// Whether the plaintext files of a drive may move into its encryption: its recovery code was made
/// on this computer and typed back right ([`setup_unfinished`] says no code was shown yet). The move
/// deletes every original once its copy is verified: a drive whose sheet was never passed - or never
/// made, a setup that stopped after its recovery wrap - would hold its files only under a code
/// nobody saw. No record of a code made here says no too (X-DELTA-KEYS2-3). The drive's sheet comes
/// first ([`guard_unfinished_setup`]); the move goes on after it, from the sheet's end.
fn may_move_files(state: Option<&crate::recovery_health::RecoveryState>) -> bool {
    state.is_some_and(|state| state.code_made.is_some()) && !setup_unfinished(state)
}

/// An encryption that was stopped goes on (AZ-K9): a drive open encrypted on this computer whose
/// plaintext files were not all moved in - a kill during the move - starts its move again, once per
/// run and drive, when no dialog shows; not while its recovery sheet was not passed
/// ([`may_move_files`]). The move continues from its journal; it deletes an original only after the
/// encrypted copy is verified. Whether a move started.
fn resume_migration(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) -> bool {
    if s.popup.is_some() {
        return false;
    }
    let candidates: Vec<String> = s
        .slots
        .iter()
        .filter(|slot| {
            slot.auto
                .as_ref()
                .is_some_and(|auto| auto.state().has_drive_index())
        })
        .map(|slot| slot.entry.id.clone())
        .collect();
    for drive_id in candidates {
        if migrating().contains(&drive_id) {
            continue;
        }
        // Looked at again at every minute until the sheet was passed.
        if !may_move_files(state_of(&s.settings.recovery.drives, &drive_id)) {
            continue;
        }
        {
            let mut looked = MIGRATION_LOOKED_AT
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if looked.contains(&drive_id) {
                continue;
            }
            looked.push(drive_id.clone());
        }
        match files_left_to_move(s, &drive_id) {
            Ok(true) => {
                println!("AZDRIVE_MIGRATION_RESUMED {drive_id}");
                start_migration(info, app, s, &drive_id);
                return true;
            }
            Ok(false) => {}
            Err(why) => {
                let name = drive_name(s, &drive_id);
                s.warn(
                    Phrase::new("azdrive-enc-migrate-stopped")
                        .arg("name", name.as_str())
                        .arg("why", t_label(&why)),
                );
            }
        }
    }
    false
}

/// The question of re-encrypting the files a rotation left under their old file keys, asked
/// again (AZ-K18): a drive whose files wait ([`RecoveryState::reencrypt_due`]) that is open
/// encrypted on this computer and was not asked about in the last week, when no dialog shows.
/// What was asked is stamped (the caller saves the settings). Whether a dialog opened.
fn reencrypt_if_due(s: &mut DriveState, now: u64) -> bool {
    if s.popup.is_some() {
        return false;
    }
    let due = s
        .settings
        .recovery
        .drives
        .iter()
        .find(|state| {
            state.reencrypt_ask_due(now)
                && s.slot_index(&state.drive_id)
                    .and_then(|index| s.slots[index].auto.as_ref())
                    .is_some_and(|auto| auto.state().has_drive_index())
        })
        .map(|state| state.drive_id.clone());
    let Some(drive_id) = due else {
        return false;
    };
    state_mut(&mut s.settings.recovery.drives, &drive_id).reencrypt_questioned(now);
    println!("AZDRIVE_REENCRYPT_DUE {drive_id}");
    s.popups_opened += 1;
    s.popup
        .open(Popup::Encryption(Dialog::OfferReencrypt { drive_id }));
    true
}

/// "I was hacked: new keys...": the question.
pub(crate) fn ask_rotate(s: &mut DriveState, drive_id: &str) {
    if s.popup.is_none() {
        s.popups_opened += 1;
        s.popup.open(Popup::Encryption(Dialog::ConfirmRotate {
            drive_id: drive_id.to_string(),
            typed: Zeroizing::new(String::new()),
            error: String::new(),
        }));
    }
}

/// "I was hacked: new keys…" from the answer to a device's removal: the question of the new keys
/// for the drive the device was removed from.
extern "C" fn on_new_keys_after_removal(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |_info, _app, s| {
        let Some(Popup::Encryption(Dialog::DeviceRemoved { drive_id, .. })) = s.popup.take() else {
            return;
        };
        ask_rotate(s, &drive_id);
    })
}

extern "C" fn on_rotate(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, _app, s| {
        if matches!(s.popup.as_ref(), Some(Popup::Encryption(Dialog::ConfirmRotate { .. }))) {
            // New keys are made only after Touch ID or the password (the gated tier).
            crate::presence::ask(info, s, crate::presence::Gated::Rotate);
        }
    })
}

/// "I was hacked: new keys..." confirmed and the user's presence checked: the typed code is
/// checked, the dialog says it works, the rotation runs on a worker thread.
pub(crate) fn rotate_confirmed(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    let Some(Popup::Encryption(Dialog::ConfirmRotate {
        drive_id, typed, ..
    })) = s.popup.as_ref()
    else {
        return;
    };
    let drive_id = drive_id.clone();
    // The current code, when typed, signs the new one's registration (F12 C).
    let current = if typed.trim().is_empty() {
        None
    } else {
        let known = crate::recovery_health::state_of(&s.settings.recovery.drives, &drive_id)
            .and_then(|state| state.recovery_key.clone());
        match current_code(known.as_deref(), &drive_id, typed) {
            Ok(code) => Some(code.to_text()),
            Err(why) => {
                if let Some(Popup::Encryption(Dialog::ConfirmRotate { error, .. })) =
                    s.popup.as_mut()
                {
                    *error = why;
                }
                return;
            }
        }
    };
    s.popup.close();
    let Some(auto) = auto_of(s, &drive_id) else {
        return;
    };
    let Some(azlin) = s
        .slot_index(&drive_id)
        .and_then(|index| s.slots[index].azlin.clone())
    else {
        s.error(Text::key("azdrive-enc-only-azlin-lockdown"));
        return;
    };
    s.popup.open(Popup::Encryption(Dialog::Busy {
        title: t("azdrive-enc-rotating-title"),
        text: t("azdrive-enc-rotating"),
    }));
    // The rotation replaces the recovery wrap before the new code is shown: the code typed back
    // right until now - and the key a drill compares a typed code with - is no witness from here
    // on, whatever becomes of the job (it may stop with the wrap replaced and the new code never
    // seen, or be killed in the middle of it). The forgetting is written by the JOB, on its own
    // thread, before its first irreversible step ([`Before`], X-DELTA-KEYS3-1): a save the window
    // spawns runs on another thread and nothing orders it before the job's wrap. What was taken
    // out is handed to the job, which gives it back to the outcome when it stopped before it
    // changed anything ([`rotation_stopped`]).
    let (taken, before) = rotation_marked(
        s.settings_drive.clone(),
        &s.settings_base,
        &mut s.settings,
        &drive_id,
    );
    spawn(
        info,
        app,
        s,
        Job::Encryption(EncryptionJob::Rotate {
            reencrypt_state: state_dir(s)
                .ok()
                .map(|dir| crate::footprint::reencrypt_state(&dir, &drive_id)),
            drive_id,
            auto,
            azlin,
            current,
            taken,
            before,
        }),
    );
}

/// What a drive's recovery record forgot when a rotation began ([`rotation_begins`]), handed to the job
/// and back by an outcome that says the job stopped before it changed anything ([`rotation_stopped`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RecordTaken {
    /// The settings' `code_checked`: when the code was last typed back right.
    pub code_checked: Option<u64>,
    /// The settings' `recovery_key`: the public key a drill compares a typed code with.
    pub recovery_key: Option<String>,
}

/// A rotation is about to start: the code typed back right until now, and the key a drill compares a
/// typed code with, are no witness from here on ([`RecoveryState::wrap_may_change`]); what was taken
/// out is handed back for [`rotation_stopped`].
fn rotation_begins(state: &mut crate::recovery_health::RecoveryState) -> RecordTaken {
    let taken = RecordTaken {
        code_checked: state.code_checked,
        recovery_key: state.recovery_key.clone(),
    };
    state.wrap_may_change();
    taken
}

/// The window's side of the first step of a rotation: `mine` (the window's settings) forgets what a
/// rotation may make stale ([`rotation_begins`]), and the job's [`Before`] writes exactly that to the
/// settings file - merged, as every save of the settings is - on the job's thread, before the job's
/// account lockdown and before its first key (X-DELTA-KEYS3-1: the forgetting used to be a save the
/// window spawned, which nothing ordered before the wrap, and a rotation killed after its wrap left
/// the old paper's key in the file). `None` without a settings drive: nothing is saved anywhere.
fn rotation_marked(
    settings_drive: Option<LocalDrive>,
    start: &crate::model::Settings,
    mine: &mut crate::model::Settings,
    drive_id: &str,
) -> (RecordTaken, Option<Before>) {
    let taken = rotation_begins(state_mut(&mut mine.recovery.drives, drive_id));
    let before =
        settings_drive.map(|drive| settings_written_first(drive, start.clone(), mine.clone()));
    (taken, before)
}

/// A rotation ended in an error. Before it changed anything ([`RotationStopped::begun`] false: the
/// account's lockdown went wrong, the key permit refused, the settings could not be written) the wrap
/// is the one that was checked and what was forgotten is put back - the check and the key: left
/// forgotten, the drive read as a setup whose sheet was never passed and the next folder made a NEW
/// code, which the token server - holding the old one's key - refused to register unsigned
/// (X-DELTA-KEYS2-1). After it the wrap may be another's: the check stays forgotten and so does the
/// key, so that a drill asks the bucket's wrap what it holds (X-DELTA-KEYS3-1: both were forgotten
/// when the rotation began, and a rotation that never returned is the same record).
fn rotation_stopped(state: &mut crate::recovery_health::RecoveryState, stopped: &RotationStopped) {
    if stopped.begun {
        state.recovery_key = None;
        return;
    }
    if state.code_checked.is_none() {
        state.code_checked = stopped.taken.code_checked;
    }
    if state.recovery_key.is_none() {
        state.recovery_key = stopped.taken.recovery_key.clone();
    }
}

extern "C" fn on_reencrypt(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| {
        let Some(Popup::Encryption(Dialog::OfferReencrypt { drive_id })) = s.popup.take() else {
            return;
        };
        let Some(auto) = auto_of(s, &drive_id) else {
            return;
        };
        let name = drive_name(s, &drive_id);
        let state_file = match state_dir(s) {
            Ok(dir) => crate::footprint::reencrypt_state(&dir, &drive_id),
            Err(why) => {
                s.error(
                    Phrase::new("azdrive-enc-reencrypt-stopped")
                        .arg("name", name.as_str())
                        .arg("why", t_label(&why)),
                );
                return;
            }
        };
        s.info(Phrase::new("azdrive-enc-reencrypting").arg("name", name));
        spawn(
            info,
            app,
            s,
            Job::Encryption(EncryptionJob::Reencrypt {
                rotated_at: state_of(&s.settings.recovery.drives, &drive_id)
                    .and_then(|state| state.reencrypt_due)
                    .unwrap_or(0),
                drive_id,
                auto,
                state_file,
            }),
        );
    })
}

/// "Unlock with the recovery code...".
pub(crate) fn ask_unlock(s: &mut DriveState, drive_id: &str) {
    if s.popup.is_none() {
        s.popups_opened += 1;
        s.popup.open(Popup::Encryption(Dialog::Unlock {
            drive_id: drive_id.to_string(),
            typed: Zeroizing::new(String::new()),
            error: String::new(),
        }));
    }
}

pub(crate) extern "C" fn on_typed(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    let keep = OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    };
    let Some(mut s) = data.downcast_mut::<DriveState>() else {
        return keep;
    };
    let text = Zeroizing::new(state.get_text().as_str().to_string());
    if let Some(Popup::Encryption(
        Dialog::Unlock { typed, error, .. }
        | Dialog::RecoveryLockdown { typed, error, .. }
        | Dialog::CancelLockdown { typed, error, .. }
        | Dialog::GetDriveBack { typed, error, .. }
        | Dialog::ConfirmRotate { typed, error, .. }
        | Dialog::Drill { typed, error, .. },
    )) = s.popup.as_mut()
    {
        *typed = text;
        error.clear();
    }
    keep
}

/// What a group's box on the recovery sheet carries: which of the groups asked for it is.
struct GroupRef {
    app: RefAny,
    slot: usize,
}

/// A group typed on the recovery sheet.
/// What the empty box of group `group` shows: one `X` for every character of the group (four
/// for a code of 256 bits, five for a code from before 2026-12).
fn group_hint(sheet: &Sheet, group: usize) -> String {
    match sheet.code.split('-').nth(group) {
        Some(symbols) => "X".repeat(symbols.chars().count()),
        None => String::from("XXXX"),
    }
}

extern "C" fn on_group_typed(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    let keep = OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    };
    let Some((mut app, slot)) = data
        .downcast_ref::<GroupRef>()
        .map(|group| (group.app.clone(), group.slot))
    else {
        return keep;
    };
    let Some(mut s) = app.downcast_mut::<DriveState>() else {
        return keep;
    };
    if let Some(Popup::Encryption(Dialog::Sheet(sheet))) = s.popup.as_mut() {
        sheet.set_typed(slot, Zeroizing::new(state.get_text().as_str().to_string()));
        sheet.error.clear();
    }
    keep
}

extern "C" fn on_encrypt(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| {
        let Some(Popup::Encryption(Dialog::Confirm { drive_id })) = s.popup.take() else {
            return;
        };
        let Some(auto) = auto_of(s, &drive_id) else {
            return;
        };
        s.popup.open(Popup::Encryption(Dialog::Busy {
            title: t("azdrive-enc-encrypting-title"),
            text: t("azdrive-enc-encrypting"),
        }));
        // The marker ([`setup_marker`]: a code is owed, the files still have to move) is saved by
        // the job itself before it makes the key.
        let before = setup_marked_first(s, &drive_id, true);
        spawn(
            info,
            app,
            s,
            Job::Encryption(EncryptionJob::SetUp {
                drive_id,
                auto,
                new_drive: false,
                before,
            }),
        );
    })
}

/// "Hide code and check": the second step of the sheet. The code leaves the clipboard now
/// (when it is still the code), so that the check cannot be pasted - also when it got there by
/// a Cmd-C of the selectable text and not by the Copy button, which is the only thing that sets
/// `copied` (X-DELTA-AZDRIVE-KEYS-24).
extern "C" fn on_sheet_hide(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, _app, s| {
        let Some(Popup::Encryption(Dialog::Sheet(sheet))) = s.popup.as_mut() else {
            return;
        };
        crate::ui_bridge::clipboard_forget(info, sheet.code.as_str());
        sheet.copied = false;
        sheet.hide_code();
    })
}

/// "Show code again": back to the first step.
extern "C" fn on_sheet_show(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |_info, _app, s| {
        if let Some(Popup::Encryption(Dialog::Sheet(sheet))) = s.popup.as_mut() {
            sheet.show_code();
        }
    })
}

extern "C" fn on_sheet_done(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| {
        let Some(Popup::Encryption(Dialog::Sheet(sheet))) = s.popup.as_mut() else {
            return;
        };
        if !sheet.confirmed() {
            sheet.error = t_args(
                "azdrive-enc-groups-wrong",
                &[("groups", Arg::from(sheet.asked_words()))],
            );
            return;
        }
        let drive_id = sheet.drive_id.clone();
        let (extra, after_rotation, new_drive) =
            (sheet.extra, sheet.after_rotation, sheet.new_drive);
        // The sheet closes: the code leaves the clipboard if it is still there, however it got
        // there (X-DELTA-AZDRIVE-KEYS-24).
        crate::ui_bridge::clipboard_forget(info, sheet.code.as_str());
        // The groups typed back are the user's own close of the sheet: it goes now, and what
        // follows shows after it.
        s.popup.user_closed();
        if extra {
            // A second kit: its key is at the token server already; nothing else to set up.
            crate::recovery::forget_print_copies();
            println!("AZDRIVE_RECOVERY_CODE_VERIFIED {drive_id}");
            s.success(Phrase::new("azdrive-keys-second-works"));
            return;
        }
        // The sheet closes: Print's copies of the kit go; the setup's check is kept.
        crate::recovery::forget_print_copies();
        crate::recovery::setup_verified(s, &drive_id);
        crate::save_settings(info, app, s);
        if after_rotation {
            s.popup.open(Popup::Encryption(Dialog::OfferReencrypt { drive_id }));
            return;
        }
        if new_drive {
            // A new drive is empty: nothing to move into the encryption.
            let name = drive_name(s, &drive_id);
            println!("AZDRIVE_ENCRYPTED_NEW_DRIVE {drive_id}");
            s.success(Phrase::new("azdrive-enc-new-drive-ready").arg("name", name));
            crate::refresh(info, app, s);
            return;
        }
        start_migration(info, app, s, &drive_id);
    })
}

/// The drive's plaintext files into the encryption, on a worker thread.
pub(crate) fn start_migration(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
) {
    let Some(auto) = auto_of(s, drive_id) else {
        return;
    };
    let state_file = match state_file(s, drive_id) {
        Ok(file) => file,
        Err(why) => {
            let name = drive_name(s, drive_id);
            s.error(
                Phrase::new("azdrive-enc-migrate-stopped")
                    .arg("name", name.as_str())
                    .arg("why", t_label(&why)),
            );
            return;
        }
    };
    {
        // One move at a time per drive: a second start while it runs would move the same files.
        let mut running = migrating();
        if running.iter().any(|other| other == drive_id) {
            return;
        }
        running.push(drive_id.to_string());
    }
    s.popup.open(Popup::Encryption(Dialog::Busy {
        title: t("azdrive-enc-migrating-title"),
        text: t_args(
            "azdrive-enc-migrating",
            &[("name", Arg::from(drive_name(s, drive_id)))],
        ),
    }));
    spawn(
        info,
        app,
        s,
        Job::Encryption(EncryptionJob::Migrate {
            drive_id: drive_id.to_string(),
            auto,
            state_file,
        }),
    );
}

extern "C" fn on_unlock(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| {
        let Some(Popup::Encryption(Dialog::Unlock {
            drive_id,
            typed,
            error,
        })) = s.popup.as_mut()
        else {
            return;
        };
        let Some(code) = RecoveryCode::parse(typed) else {
            *error = t("azdrive-drill-not-a-code");
            return;
        };
        let drive_id = drive_id.clone();
        let Some(auto) = auto_of(s, &drive_id) else {
            return;
        };
        s.popup.open(Popup::Encryption(Dialog::Busy {
            title: t("azdrive-enc-unlocking-title"),
            text: t("azdrive-enc-unlocking"),
        }));
        spawn(
            info,
            app,
            s,
            Job::Encryption(EncryptionJob::Recover {
                drive_id,
                auto,
                code,
            }),
        );
    })
}

// ==== The jobs ====

/// Work a job does on its own thread BEFORE its first irreversible step: a write of the
/// settings that the step's effect depends on, so that it is on disk before the effect exists
/// (X-DELTA-AZDRIVE-KEYS-20). An error stops the job with nothing done.
pub(crate) type Before = Box<dyn FnOnce() -> Result<(), String> + Send>;

/// What a setup writes into the drive's recovery record before it makes the key: a code is owed
/// (made `now`, no check yet - [`setup_unfinished`] reads that as a setup whose sheet was not
/// passed), and, for a drive that held files, the mark that they still have to move. A setup that
/// stops after its recovery wrap - a keyring that refuses a step, a kill before the outcome reached
/// the window - leaves exactly this behind, so the next start makes a code and shows its sheet and
/// the move waits for it ([`may_move_files`]): the mark alone used to say "a setup may run", which
/// the resume read as "a code was made", and moved every file under a code nobody saw
/// (X-DELTA-KEYS2-3). A failed setup takes it back ([`setup_marker_undone`]).
fn setup_marker(state: &mut crate::recovery_health::RecoveryState, moves_files: bool, now: u64) {
    state.code_made(now, None);
    if moves_files {
        state.files_will_move();
    }
}

/// The write that puts that marker ([`setup_marker`]) on disk: `mine` (the window's settings)
/// with the marker set, saved by a merge against `start` as every save of the settings is. The
/// mark used to be set by the outcome handler of the setup, after the key was made: a kill in
/// between left an encrypted drive with no mark, no journal and its plaintext files in the
/// bucket, invisible in the encrypted view (X-DELTA-AZDRIVE-KEYS-20).
fn mark_setup_first(
    drive: LocalDrive,
    start: crate::model::Settings,
    mut mine: crate::model::Settings,
    drive_id: &str,
    moves_files: bool,
    now: u64,
) -> Before {
    setup_marker(
        state_mut(&mut mine.recovery.drives, drive_id),
        moves_files,
        now,
    );
    settings_written_first(drive, start, mine)
}

/// The job's [`Before`] that writes `mine` (the window's settings, with what the job's effect depends on
/// already set) to the settings file by a merge against `start`, as every save of the settings is: on
/// the job's own thread, so that it is on disk before the effect exists. The one writer of such a
/// step - the setup's marker and a rotation's forgetting of the recovery record.
fn settings_written_first(
    drive: LocalDrive,
    start: crate::model::Settings,
    mine: crate::model::Settings,
) -> Before {
    Box::new(move || crate::save_settings_merged(&drive, &start, &mine).map_err(|e| e.to_string()))
}

/// The first step of a setup on the window's side: the job's [`Before`] (the marker on disk before
/// the key exists) and the same marker in the window's settings, so that the outcome handler can
/// take it back ([`setup_marker_undone`]). `None` without a settings drive: nothing is marked.
fn setup_marked_first(s: &mut DriveState, drive_id: &str, moves_files: bool) -> Option<Before> {
    let now = now_unix();
    let drive = s.settings_drive.clone()?;
    let before = mark_setup_first(
        drive,
        s.settings_base.clone(),
        s.settings.clone(),
        drive_id,
        moves_files,
        now,
    );
    setup_marker(
        state_mut(&mut s.settings.recovery.drives, drive_id),
        moves_files,
        now,
    );
    Some(before)
}

/// A setup that ended in an error: the marker its first step left is taken back for a drive that
/// holds no key on this computer - nothing was made, and a record of a drive with no code is a
/// "Recovery: red, never checked" line for a drive that is not encrypted. The next try marks it
/// again. A drive that holds the key keeps it: its sheet is owed.
fn setup_marker_undone(
    states: &mut Vec<crate::recovery_health::RecoveryState>,
    drive_id: &str,
    encrypted_here: bool,
) -> bool {
    if encrypted_here {
        return false;
    }
    let Some(index) = states.iter().position(|state| state.drive_id == drive_id) else {
        return false;
    };
    let state = &mut states[index];
    if state.code_checked.is_some() {
        return false;
    }
    state.code_made = None;
    state.files_moved();
    if *state == crate::recovery_health::RecoveryState::new(drive_id) {
        states.remove(index);
    }
    true
}

/// A job that began with the setup's marker ([`setup_marked_first`]) and ended in an error: what the window does
/// to the marker (X-DELTA-KEYS5-6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MarkedJob {
    /// The drive's setup: nothing was made unless the key is in the keyring - what the drive's cached state
    /// says, which is `Undecided` until a call decided it ([`setup_marker_undone`]).
    SetUp { state: EncState },
    /// A new code for a drive that IS encrypted ([`EncryptionJob::NewCode`]): the sheet is owed whatever came of
    /// the job, and the next folder that opens makes the code again. The marker stays - whether a listing had
    /// decided the state when the refusal came back used to decide whether the drive would ever ask for a new
    /// code again.
    NewCode,
}

/// Whether the marker was taken back for the failed `job` of `drive_id` (the caller saves the settings then).
fn marker_after_failure(
    job: MarkedJob,
    states: &mut Vec<crate::recovery_health::RecoveryState>,
    drive_id: &str,
) -> bool {
    match job {
        MarkedJob::SetUp { state } => setup_marker_undone(states, drive_id, known_with_key(state)),
        MarkedJob::NewCode => false,
    }
}

/// A recovery or a join took the drive's key on this computer. When it is another key than the one
/// this computer held (`key_changed`: the drive's keys were changed on another computer) the recovery
/// record of the old key is stale and says so no more ([`RecoveryState::drive_key_changed`]): it
/// would pass the old paper in the drill and refuse the new code. A computer with no record has
/// nothing to clear. Whether the record changed (the caller saves the settings).
fn recovered_with(
    states: &mut [crate::recovery_health::RecoveryState],
    drive_id: &str,
    key_changed: bool,
) -> bool {
    if !key_changed {
        return false;
    }
    match states.iter_mut().find(|state| state.drive_id == drive_id) {
        Some(state) => {
            state.drive_key_changed();
            true
        }
        None => false,
    }
}

/// One blocking encryption task.
pub(crate) enum EncryptionJob {
    /// The drive's keys and the recovery code (`new_drive`: as part of the drive's making).
    SetUp {
        drive_id: String,
        auto: Arc<AutoEncrypted>,
        new_drive: bool,
        /// Done after the checks and before the key is made (see [`Before`]).
        before: Option<Before>,
    },
    /// The recovery code opens the drive's key on this computer.
    Recover {
        drive_id: String,
        auto: Arc<AutoEncrypted>,
        code: RecoveryCode,
    },
    /// The plaintext files moved into the encryption, the state in `state_file`.
    Migrate {
        drive_id: String,
        auto: Arc<AutoEncrypted>,
        state_file: PathBuf,
    },
    /// The recompression pass, while the computer stays idle on mains; the state in
    /// `state_file`.
    Recompress {
        drive_id: String,
        auto: Arc<AutoEncrypted>,
        state_file: PathBuf,
    },
    /// "I was hacked": the lockdown (through the Azlin drive, which keeps its new grant), then
    /// the key rotation (or the rest of one that stopped).
    Rotate {
        drive_id: String,
        auto: Arc<AutoEncrypted>,
        azlin: Arc<azcloud_kit::AzlinAccount>,
        /// The current recovery code as typed (it signs the new code's registration).
        current: Option<Zeroizing<String>>,
        /// The state of the "re-encrypt everything" pass of the keys before: a pass that stopped
        /// has its cursor and its cut-off time there, and a new rotation makes both wrong
        /// (X-DELTA-AZDRIVE-KEYS-29). `None`: no state folder.
        reencrypt_state: Option<PathBuf>,
        /// What the drive's recovery record forgot when the rotation began ([`rotation_begins`]):
        /// put back when the job stops before it changed anything ([`rotation_stopped`]).
        taken: RecordTaken,
        /// Done after the key permit and before the account's lockdown (see [`Before`]): the record's
        /// forgetting on disk, ahead of the first thing that replaces the recovery wrap
        /// (X-DELTA-KEYS3-1).
        before: Option<Before>,
    },
    /// A new recovery code for a drive whose setup never passed its sheet.
    NewCode {
        drive_id: String,
        auto: Arc<AutoEncrypted>,
        /// Done after the key permit and before the wrap is replaced (see [`Before`]): the record's
        /// forgetting of the old code on disk, ahead of the new code's wrap (X-DELTA-KEYS3-1).
        before: Option<Before>,
    },
    /// The drive index's totals (the usage line's original size).
    Totals {
        azlin_id: String,
        auto: Arc<AutoEncrypted>,
    },
    /// Every file into a new object, the state in `state_file`.
    Reencrypt {
        drive_id: String,
        auto: Arc<AutoEncrypted>,
        state_file: PathBuf,
        /// When the keys the pass is for were made (the last rotation's end; 0: not known): a
        /// state of a pass that began before is of the keys before.
        rotated_at: u64,
    },
    /// The drive's recovery key (from its recovery code) registered at its token server, as
    /// signed while the code was shown ([`PendingRegistration`]) - a grant: under the drive's
    /// keyring lock with its newest drive token. Sent again at every start and daily look
    /// until the token server has it.
    RegisterRecoveryKey {
        drive_id: String,
        token_url: String,
        keyring: azcloud_kit::SharedKeyring,
        pending: PendingRegistration,
    },
    /// "Cancel lockdown": the cancel signed with the recovery code (F12; no drive token).
    CancelLockdown {
        drive_id: String,
        code: RecoveryCode,
        token_url: String,
    },
    /// "Lock down with the recovery code": the lockdown signed with the drive's recovery key,
    /// no drive token sent; the pending family's token kept as this computer's session.
    RecoveryLockdown {
        drive_id: String,
        code: RecoveryCode,
        token_url: String,
        keyring: azcloud_kit::SharedKeyring,
    },
    /// A maintenance round of the drive's index, in idle time on mains power.
    Maintain {
        drive_id: String,
        auto: Arc<AutoEncrypted>,
    },
    /// The emergency kit written into the folder picked (a USB stick).
    SaveKit {
        path: PathBuf,
        bytes: Zeroizing<Vec<u8>>,
    },
    /// A drill's look at the bucket's recovery wrap: which drive key it seals, and - for a record that keeps no
    /// key of the code (a drive set up before the drills) - whether the code opens it ([`WrapLook`]).
    CheckCode {
        drive_id: String,
        auto: Arc<AutoEncrypted>,
        code: RecoveryCode,
        look: WrapLook,
    },
    /// A task of the trusted contacts (keys in the keyring, a recovery's lockdown).
    Contacts(crate::recovery_contacts::ContactsJob),
    /// The drive's other devices counted (member wraps beside this computer's).
    CountDevices {
        drive_id: String,
        auto: Arc<AutoEncrypted>,
    },
    /// A task of the recovery keys (the lookup, a second kit, a removal).
    Keys(crate::recovery_keys::KeysJob),
    /// "Add device": a join code of a new member family, the drive key sealed into it.
    Invite {
        drive_id: String,
        auto: Arc<AutoEncrypted>,
        token_url: String,
        shared: azcloud_kit::SharedKeyring,
        name: String,
    },
    /// "Remove drive", first step: the bridge of this computer off the drive ([`start_forget`]).
    BridgeOff { drive_id: String, name: String },
    /// "Remove drive": everything of the drive taken off this computer, the drives-file entry last
    /// ([`start_forget`]).
    Forget {
        drive_id: String,
        name: String,
        places: crate::footprint::Places,
        /// The drive keeps a session or keys in the keyring.
        uses_keyring: bool,
        /// What the recovery record said of the drive's code when the button was pressed: the key
        /// permit is asked with it when the job runs ([`forget_job`]).
        token: TokenFacts,
        /// The sign-in at a provider (a Google Drive, a Dropbox) to end before its refresh token
        /// goes with the keyring entry (AZ-CN12).
        grant: Option<crate::sign_in::Grant>,
        /// An Azlin drive's period vault on this computer, to be compared with the drive's own
        /// before it goes (`None`: the drive has none).
        vault: Option<VaultCheck>,
        /// What the first step came to: said with the rest.
        bridge: BridgeAccess,
    },
    /// A joined drive's key from its join code's seal: this device enrolled with it.
    AdoptJoinKey {
        drive_id: String,
        auto: Arc<AutoEncrypted>,
        seal: Zeroizing<String>,
        /// The id of the drive key the join code names (codes from before name none).
        key_id: Option<String>,
    },
}

/// What a rotation brings back to the UI thread.
pub(crate) struct RotationDone {
    /// The new recovery code, for the sheet. A secret: never printed.
    pub code: Zeroizing<String>,
    /// The code it replaces, as typed (it signs the new one's registration). A secret.
    pub previous_code: Option<Zeroizing<String>>,
    pub mail_key: MailKey,
    pub members_removed: usize,
    /// The further recovery codes (kits) whose wraps went: their paper opens nothing now.
    pub codes_removed: usize,
    pub shares_revoked: usize,
    /// What the rotation's last step could not clear away (the keys ARE changed).
    pub left_over: Vec<String>,
}

/// What a key change means for the mail server that stores copies in the drive.
pub(crate) enum MailKey {
    /// No mail server has a key of this drive.
    NotOn,
    /// The server goes on sealing to the key from before, until somebody gives it the new one.
    New,
    /// The new key could not be read just now. The keys did change, so the person hears the same as for [`MailKey::New`].
    NotRead,
}

/// What a rotation that ended in an error says of how far it got.
pub(crate) struct RotationStopped {
    /// What the dialog says.
    pub why: String,
    /// Whether the drive's keys, its index or its recovery wrap may have changed
    /// ([`rotation::begun`]; a keyring that cannot be read says yes): from then on the code typed
    /// back right before the job is no witness. Before it - the key permit, the account's
    /// lockdown, the first keyring write - nothing of the drive changed.
    pub begun: bool,
    /// What the drive's recovery record forgot as the job started ([`rotation_begins`]), put back by
    /// [`rotation_stopped`] when the job stopped before it changed anything.
    pub taken: RecordTaken,
}

impl EncryptionJob {
    /// What the job does with the keyring, for `spawn` ([`crate::jobs::KeyringUse`]). Every job is
    /// the person's action, but the work that runs by itself in the background: the look at a
    /// drive's keys and the registration of a recovery key sent again hold the app's quiet
    /// keyring, and the idle passes (maintenance, recompression, the totals) work on a drive
    /// that is open already.
    pub(crate) fn keyring_use(&self, keyrings: &crate::keyrings::Keyrings) -> crate::jobs::KeyringUse {
        use crate::jobs::KeyringUse;
        let quiet = |keyring: &azcloud_kit::SharedKeyring, why: &'static str| {
            if keyrings.is_background(keyring) {
                KeyringUse::Background
            } else {
                KeyringUse::Person(why)
            }
        };
        match self {
            EncryptionJob::Maintain { .. }
            | EncryptionJob::Recompress { .. }
            | EncryptionJob::Totals { .. } => KeyringUse::Background,
            EncryptionJob::RegisterRecoveryKey { keyring, .. } => {
                quiet(keyring, "register a recovery key")
            }
            EncryptionJob::Keys(crate::recovery_keys::KeysJob::List { keyring, .. }) => {
                quiet(keyring, "list the recovery keys")
            }
            _ => KeyringUse::Person("encrypt a drive"),
        }
    }
}

/// What an encryption task found.
pub(crate) enum EncryptionOutcome {
    /// The recovery code to show (`Err`: why there is none).
    SetUp {
        drive_id: String,
        new_drive: bool,
        result: Result<Zeroizing<String>, String>,
    },
    /// A NEW recovery code for a drive whose setup never passed its sheet ([`EncryptionJob::NewCode`]): `Ok`
    /// its sheet, shown as a new drive's; `Err` the words of what stopped it. Its own outcome and not the
    /// setup's: a failed NewCode is no failed setup. The drive IS encrypted and its sheet is still owed, so the
    /// window says the bucket's words as a warning and takes NO marker back - the setup's failure arm said "the
    /// drive was made, but it is not encrypted yet" and undid the owed-sheet marker unless the cached state said
    /// the key was in the keyring, which depends on whether a listing finished first (X-DELTA-KEYS5-6).
    NewCode {
        drive_id: String,
        result: Result<Zeroizing<String>, String>,
    },
    /// The code opened the drive's key on this computer (`Ok(true)`: it is not the key this
    /// computer held before - the drive's keys were changed on another computer).
    Recovered {
        drive_id: String,
        result: Result<bool, String>,
    },
    /// A joined drive's key from its join code's seal ([`EncryptionJob::AdoptJoinKey`]): the
    /// answer of an unlock (`Ok(true)` as for [`EncryptionOutcome::Recovered`]), and - when this
    /// device has the key - whether the code's one-time key file is still in the drive
    /// (`invite_left`: why it could not be deleted).
    JoinKeyAdopted {
        drive_id: String,
        result: Result<bool, String>,
        invite_left: Option<String>,
    },
    Migrated {
        drive_id: String,
        result: Result<MigrationState, String>,
    },
    /// The pass stopped (`Ok(true)`: it finished).
    Recompressed {
        drive_id: String,
        result: Result<bool, String>,
    },
    Rotated {
        drive_id: String,
        result: Result<RotationDone, RotationStopped>,
    },
    Reencrypted {
        drive_id: String,
        result: Result<ReencryptState, String>,
    },
    /// (the files' size before compression, their stored bytes)
    Totals {
        azlin_id: String,
        result: Result<(u64, u64), String>,
    },
    RecoveryKeyRegistered {
        drive_id: String,
        /// The code's public recovery key the request registers.
        public_key: String,
        answer: RegistrationAnswer,
        /// Why not all of it, when not.
        why: Option<String>,
    },
    /// The pending recovery-key lockdown called off (or why not).
    LockdownCancelled {
        drive_id: String,
        result: Result<(), String>,
    },
    /// The recovery-key lockdown pending until then (seconds since 1970), or why not.
    LockedDown {
        drive_id: String,
        result: Result<Option<u64>, String>,
    },
    /// What the round did (`None`: no index yet, or another computer's round was running).
    Maintained {
        drive_id: String,
        result: Result<Option<(Maintained, PackUpkeep)>, String>,
    },
    /// The emergency kit is in the folder picked (its bytes), or why not.
    KitSaved {
        path: PathBuf,
        len: usize,
        result: Result<(), String>,
    },
    /// What a drill's look at the bucket's recovery wrap found ([`WrapAnswer`]); the code's public recovery key.
    CodeChecked {
        drive_id: String,
        recovery_key: String,
        result: Result<WrapAnswer, String>,
    },
    /// What a task of the trusted contacts found.
    Contacts(crate::recovery_contacts::ContactsDone),
    /// How many other devices have the drive's key.
    DevicesCounted {
        drive_id: String,
        result: Result<u32, String>,
    },
    /// What a task of the recovery keys found.
    Keys(crate::recovery_keys::KeysDone),
    /// The join code for another device (a secret), or why there is none.
    Invited {
        drive_id: String,
        result: Result<Zeroizing<String>, String>,
    },
    /// The bridge serves the drive no more: now the drive goes.
    BridgeOff { drive_id: String, bridge: BridgeAccess },
    /// What taking the drive off this computer did, store by store.
    Forgotten {
        drive_id: String,
        name: String,
        report: azul_storage::footprint::ForgetReport,
        /// What ending the drive's sign-in at its provider came to (`None`: it has none).
        grant: Option<crate::sign_in::GrantEnd>,
        /// The bridge has left the drive; why its access has not ended yet, if it has not.
        bridge: BridgeAccess,
    },
    /// Nothing was taken off: the bridge of this computer goes on with the drive.
    ForgetHeld { name: String, held: ForgetHeld },
}

/// The access of this computer's bridge to a drive that was taken off the computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BridgeAccess {
    None,
    /// The token server has not ended it yet: why. It is asked again when AzDrive starts.
    NotEnded(String),
}

/// Why a drive stays on this computer although it was to leave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ForgetHeld {
    /// The bridge has so many mails to send.
    MailWaits(usize),
    /// The bridge could not be stopped: why.
    NotStopped(String),
}

/// Runs on a worker thread. `keyrings`: the app's, behind their gate; the job's own keyring is the one
/// the person's actions use.
pub(crate) fn run(job: EncryptionJob, keyrings: &crate::keyrings::Keyrings) -> EncryptionOutcome {
    let keyring = keyrings.store(Asking::User);
    match job {
        EncryptionJob::SetUp {
            drive_id,
            auto,
            new_drive,
            before,
        } => {
            let result = set_up_job(&auto, &keyring, new_drive, before);
            EncryptionOutcome::SetUp {
                drive_id,
                new_drive,
                result,
            }
        }
        EncryptionJob::Recover {
            drive_id,
            auto,
            code,
        } => {
            let result = recover_job(&keyring, &auto, &code);
            EncryptionOutcome::Recovered { drive_id, result }
        }
        EncryptionJob::Migrate {
            drive_id,
            auto,
            state_file,
        } => {
            let result = (|| -> Result<MigrationState, String> {
                // The saved state first: one that cannot be read stops the pass before it touches
                // the drive, and is not read as "nothing saved" (X-AR5b-12).
                let mut state =
                    load_state(&state_file, |text| MigrationState::from_json(text).ok())?
                        .unwrap_or_default();
                let provider =
                    auto.provider().ok_or_else(|| String::from("azdrive-enc-err-no-index"))?;
                let drive = open_encrypted(
                    Arc::clone(auto.bucket()),
                    &keyring,
                    auto.drive(),
                    provider.as_ref(),
                )
                .map_err(|e| e.to_string())?;
                let mut save =
                    |state: &MigrationState| save_state(&state_file, &state.to_json());
                migrate(&drive, &mut state, &mut save, &|| false).map_err(|e| e.to_string())?;
                Ok(state)
            })();
            EncryptionOutcome::Migrated { drive_id, result }
        }
        EncryptionJob::Recompress {
            drive_id,
            auto,
            state_file,
        } => {
            let result = (|| -> Result<bool, String> {
                let mut state =
                    load_state(&state_file, |text| RecompressState::from_json(text).ok())?
                        .unwrap_or_default();
                let provider = auto
                    .provider()
                    .ok_or_else(|| String::from("azdrive-enc-err-no-index"))?;
                let drive = open_encrypted(
                    Arc::clone(auto.bucket()),
                    &keyring,
                    auto.drive(),
                    provider.as_ref(),
                )
                .map_err(|e| e.to_string())?;
                let mut save =
                    |state: &RecompressState| save_state(&state_file, &state.to_json());
                // The pass stops at the first input, when the power cord goes, when the network
                // starts to cost, and when the computer weakens (Low Power Mode, heat).
                let stop = || !recompress_may_run();
                run_pass(
                    &drive,
                    &mut state,
                    &RecompressPolicy::default(),
                    now_unix(),
                    &mut save,
                    &stop,
                )
                .map_err(|e| e.to_string())
            })();
            EncryptionOutcome::Recompressed { drive_id, result }
        }
        EncryptionJob::Rotate {
            drive_id,
            auto,
            azlin,
            current,
            reencrypt_state,
            taken,
            before,
        } => {
            let result = rotate_job(
                &auto,
                &keyring,
                &RotateCalls {
                    lockdown: &|| azlin.lockdown().map_err(|e| e.to_string()),
                    kdf: &RecoveryKdf::fresh,
                },
                current,
                reencrypt_state.as_deref(),
                taken,
                before,
            );
            EncryptionOutcome::Rotated { drive_id, result }
        }
        EncryptionJob::NewCode {
            drive_id,
            auto,
            before,
        } => {
            let result = new_code_job(&auto, &keyring, &RecoveryKdf::fresh, before);
            EncryptionOutcome::NewCode { drive_id, result }
        }
        EncryptionJob::Totals { azlin_id, auto } => {
            let result = (|| -> Result<(u64, u64), String> {
                let provider = auto
                    .provider()
                    .ok_or_else(|| String::from("azdrive-enc-err-no-index"))?;
                let drive = open_encrypted(
                    Arc::clone(auto.bucket()),
                    &keyring,
                    auto.drive(),
                    provider.as_ref(),
                )
                .map_err(|e| e.to_string())?;
                let totals = drive.totals().map_err(|e| e.to_string())?;
                Ok((totals.original_bytes, totals.stored_bytes))
            })();
            EncryptionOutcome::Totals { azlin_id, result }
        }
        EncryptionJob::Reencrypt {
            drive_id,
            auto,
            state_file,
            rotated_at,
        } => {
            let result = (|| -> Result<ReencryptState, String> {
                let mut state = current_pass(
                    load_state(&state_file, |text| ReencryptState::from_json(text).ok())?,
                    rotated_at,
                )
                .unwrap_or_else(|| ReencryptState::new(now_unix()));
                let provider = auto
                    .provider()
                    .ok_or_else(|| String::from("azdrive-enc-err-no-index"))?;
                let drive = open_encrypted(
                    Arc::clone(auto.bucket()),
                    &keyring,
                    auto.drive(),
                    provider.as_ref(),
                )
                .map_err(|e| e.to_string())?;
                // The key permit asks: a key change that is not over refuses it.
                let permit = rotation::ask_reencrypt(&keyring, auto.drive(), &drive)
                    .map_err(|e| e.to_string())?;
                let mut save =
                    |state: &ReencryptState| save_state(&state_file, &state.to_json());
                reencrypt_pass(&permit, &drive, &mut state, &mut save, &|| false)
                    .map_err(|e| e.to_string())?;
                // Done: the next "Re-encrypt" starts a new pass. A state that cannot be removed
                // is said (the next pass would find a finished one).
                if let Err(e) = std::fs::remove_file(&state_file) {
                    if e.kind() != std::io::ErrorKind::NotFound {
                        eprintln!(
                            "AZDRIVE_REENCRYPT_STATE_KEPT {}: {e}",
                            state_file.display()
                        );
                    }
                }
                Ok(state)
            })();
            EncryptionOutcome::Reencrypted { drive_id, result }
        }
        EncryptionJob::RegisterRecoveryKey {
            drive_id,
            token_url,
            keyring,
            pending,
        } => {
            let (answer, why) = register(&drive_id, &token_url, &keyring, &pending);
            EncryptionOutcome::RecoveryKeyRegistered {
                drive_id,
                public_key: pending.public_key,
                answer,
                why,
            }
        }
        EncryptionJob::CancelLockdown {
            drive_id,
            code,
            token_url,
        } => {
            let result = cancel_lockdown(&drive_id, &code, &token_url, keyrings.user());
            EncryptionOutcome::LockdownCancelled { drive_id, result }
        }
        EncryptionJob::RecoveryLockdown {
            drive_id,
            code,
            token_url,
            keyring,
        } => {
            let result = recovery_lockdown(&drive_id, &code, &token_url, &keyring);
            EncryptionOutcome::LockedDown { drive_id, result }
        }
        EncryptionJob::Maintain { drive_id, auto } => {
            let result = auto
                .provider()
                .ok_or_else(|| String::from("azdrive-enc-err-no-index"))
                .and_then(|provider| {
                    run_maintenance(
                        provider.as_ref(),
                        auto.bucket(),
                        &keyring,
                        auto.drive(),
                        &Maintenance::default(),
                    )
                });
            EncryptionOutcome::Maintained { drive_id, result }
        }
        EncryptionJob::SaveKit { path, bytes } => EncryptionOutcome::KitSaved {
            result: crate::recovery::save_kit(&path, &bytes),
            len: bytes.len(),
            path,
        },
        EncryptionJob::CheckCode {
            drive_id,
            auto,
            code,
            look,
        } => {
            let recovery_key = recovery_key_of(&code, &drive_id).public_base64();
            let result = check_wrap(auto.bucket().as_ref(), &keyring, auto.drive(), &code, look);
            EncryptionOutcome::CodeChecked {
                drive_id,
                recovery_key,
                result,
            }
        }
        EncryptionJob::Contacts(job) => {
            EncryptionOutcome::Contacts(crate::recovery_contacts::run(job, keyrings))
        }
        EncryptionJob::CountDevices { drive_id, auto } => {
            let result = device::other_devices(auto.bucket().as_ref(), &keyring, auto.drive())
                .map_err(|e| e.to_string());
            EncryptionOutcome::DevicesCounted { drive_id, result }
        }
        EncryptionJob::Keys(job) => EncryptionOutcome::Keys(crate::recovery_keys::run(job, keyrings)),
        EncryptionJob::Invite {
            drive_id,
            auto,
            token_url,
            shared,
            name,
        } => {
            let result = invite_job(&auto, &keyring, &|| {
                let way = crate::way::Way::to(&token_url, &shared).map_err(|e| e.to_string())?;
                let server = way.server().map_err(|e| e.to_string())?;
                shared
                    .invite(&server, &drive_id, &name, None)
                    .map_err(|e| e.to_string())
            });
            EncryptionOutcome::Invited { drive_id, result }
        }
        EncryptionJob::BridgeOff { drive_id, name } => {
            use crate::ui_bridge::Bridge;
            let off = |bridge| EncryptionOutcome::BridgeOff { drive_id: drive_id.clone(), bridge };
            match crate::ui_bridge::before_removal(&drive_id, keyrings.user()) {
                Bridge::NotThere | Bridge::Ended => off(BridgeAccess::None),
                Bridge::StillIn(why) => off(BridgeAccess::NotEnded(why)),
                Bridge::MailWaits(count) => EncryptionOutcome::ForgetHeld { name, held: ForgetHeld::MailWaits(count) },
                Bridge::NotStopped(why) => EncryptionOutcome::ForgetHeld { name, held: ForgetHeld::NotStopped(why) },
            }
        }
        EncryptionJob::Forget {
            drive_id,
            name,
            places,
            uses_keyring,
            token,
            grant,
            vault,
            bridge,
        } => {
            // The sign-in at a provider is ended first: it needs the refresh token the keyring is
            // about to lose, and a copy of that token must open nothing afterwards (AZ-CN12).
            let grant = grant.map(|grant| {
                crate::sign_in::end_grant(
                    &grant,
                    &keyring,
                    &AzulTransport::foreign(crate::USER_AGENT),
                )
            });
            // The user asked for this: the keyring may ask (the unlock prompt, Touch ID). The vault is
            // compared with the drive's only when nothing else would keep the keys: without a proof it
            // stays, and nothing is asked of the drive for it.
            let report = forget_job(
                &keyring,
                &drive_id,
                &places,
                uses_keyring,
                token,
                vault.as_ref().map(|vault| vault as &dyn PaidMonths),
            );
            EncryptionOutcome::Forgotten {
                drive_id,
                name,
                report,
                grant,
                bridge,
            }
        }
        EncryptionJob::AdoptJoinKey {
            drive_id,
            auto,
            seal,
            key_id,
        } => {
            let (result, invite_left) =
                adopt_join_key_noting(&keyring, &auto, &seal, key_id.as_deref());
            EncryptionOutcome::JoinKeyAdopted {
                drive_id,
                result,
                invite_left,
            }
        }
    }
}

/// How far a drill's look at the bucket's recovery wrap goes ([`check_wrap`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WrapLook {
    /// The record vouches for the code (it keeps the code's public key: [`crate::recovery::DrillAnswer::Matches`]):
    /// only WHICH drive key the wrap seals is asked, from the file's header - about 400 bytes and no key
    /// derivation.
    Key,
    /// The record keeps no key of the code (a setup from before the drills,
    /// [`crate::recovery::DrillAnswer::AskTheBucket`]): the code must open the wrap too - one Argon2id
    /// derivation - and the key it opens must be the one this computer holds.
    KeyAndCode,
}

/// What a drill's look at the bucket's recovery wrap found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WrapAnswer {
    /// The wrap seals the drive key this computer holds (and, when asked, the code opens it): the drill passes.
    Holds,
    /// The wrap seals the key this computer holds, and the code does not open it: the paper of a code a
    /// rotation replaced.
    WrongCode,
    /// The wrap seals ANOTHER drive key than this computer holds - a stale computer, a wrap another writer put
    /// over the drive's: whatever opens it opens nothing of this drive's index. The drill does not pass,
    /// whatever paper was typed (X-DELTA-KEYS5-1).
    OtherKey,
}

/// A drill's look at the recovery wrap in `bucket`, as the worker thread makes it: does the wrap seal the drive
/// key `keyring` holds - and, for [`WrapLook::KeyAndCode`], does `code` open it. The record of the settings
/// says what the wrap held when this computer last wrote it down, never what it holds NOW: a wrap put over the
/// drive's (the NewCode of a stale computer before 3e9c143af, or any writer of the bucket) agreed with the
/// record, and the paper typed matched it, offline (X-DELTA-KEYS5-1).
///
/// The key this computer holds is read first, the wrap ONCE: the key id compared is the id of the very bytes
/// that are opened, so a wrap another computer replaces between the look and the check cannot split the two.
/// A keyring that holds no key or cannot be read, a wrap that cannot be read or parsed: an error, nothing
/// passes - there is nothing to compare, and "unknown" is never "the same".
fn check_wrap(
    bucket: &dyn Drive,
    keyring: &dyn KeyringStore,
    drive: &str,
    code: &RecoveryCode,
    look: WrapLook,
) -> Result<WrapAnswer, String> {
    let held = device::load_drive_key(keyring, drive)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| String::from("azdrive-enc-err-no-key"))?;
    let wrap = load_recovery_wrap(bucket).map_err(|e| e.to_string())?;
    // The file's header names the key it seals: the cheap refusal, before any key is derived.
    if wrap.drive_key_id != held.id() {
        return Ok(WrapAnswer::OtherKey);
    }
    match look {
        WrapLook::Key => Ok(WrapAnswer::Holds),
        WrapLook::KeyAndCode => match wrap.open(drive, code) {
            // The key the code opened - not the header's word for it - is the key this computer holds.
            Ok(opened) if opened.id() == held.id() => Ok(WrapAnswer::Holds),
            Ok(_) => Ok(WrapAnswer::OtherKey),
            Err(CryptoError::WrongKey) => Ok(WrapAnswer::WrongCode),
            Err(e) => Err(e.to_string()),
        },
    }
}

/// "Add device" as the job runs it: a join code for another device whose drive key rides along, sealed to
/// a one-time key whose secret is in the code. The key permit's `Invite` cell is asked FIRST, before the
/// token server makes the member family of the code (`make_code`): a key change that is not over would hand
/// out the key it replaces, and a refusal after the family was made left it at the server, unseen, until a
/// lockdown (X-DELTA-KEYS3-6). The permit goes into `seal_invite`: a refactor that drops the ask changes a type.
///
/// The invite's wrap goes into the bucket BEFORE the member family is made (X-KEYS4-2): the family is the
/// step that cannot be taken back, so it comes last, and nothing that can fail comes after it. The crash table
/// (each row is a stop after the step; the next "Add device" finds):
///
/// | after | the bucket | the token server | what is left |
/// |---|---|---|---|
/// | the ask | nothing | nothing | nothing |
/// | the wrap | an invite wrap whose one-time secret was in memory only | no family | a wrap nobody can open (a key change takes it out) |
/// | a family that was not made | the wrap is taken back ([`device::take_back_invite`]) | no family | nothing |
/// | the family | the wrap | a family, the code in memory only | the one window left: a family nobody holds the code of, until a lockdown or the device's removal; the idle expiry (90 days) is for a drive that is not paid, so a PAID drive's family stays while the drive is paid and in its grace (X-DELTA-KEYS5-5) |
pub(crate) fn invite_job(
    auto: &AutoEncrypted,
    keyring: &dyn KeyringStore,
    make_code: &dyn Fn() -> Result<azcloud_kit::JoinCode, String>,
) -> Result<Zeroizing<String>, String> {
    let key = match device::load_drive_key(keyring, auto.drive()).map_err(|e| e.to_string())? {
        Some(drive_key) => {
            let permit = device::wraps_permit(Op::Invite, keyring, auto.drive())
                .map_err(|e| e.to_string())?;
            Some((drive_key, permit))
        }
        None => None,
    };
    let sealed = match &key {
        Some((drive_key, permit)) => Some(
            device::seal_invite(permit, auto.bucket().as_ref(), auto.drive(), drive_key)
                .map_err(|e| e.to_string())?,
        ),
        None => None,
    };
    let mut code = match make_code() {
        Ok(code) => code,
        Err(why) => {
            if let Some(invite) = &sealed {
                if let Err(left) =
                    device::take_back_invite(keyring, auto.bucket().as_ref(), auto.drive(), invite)
                {
                    eprintln!("AZDRIVE_INVITE_NOT_TAKEN_BACK {}: {left}", auto.drive());
                }
            }
            return Err(why);
        }
    };
    if let (Some((drive_key, _)), Some(invite)) = (&key, &sealed) {
        code.key_seal = Some(device::invite_text(invite).to_string());
        // the joining device takes no other key than this one
        code.key_id = Some(drive_key.id().to_hex());
    }
    Ok(Zeroizing::new(code.encode()))
}

/// What the window says of a new code that was not made because the drive's recovery wrap seals another
/// key than the one this computer holds: its keys were changed on another computer, and the wrap was left
/// as it is (X-DELTA-KEYS4-2).
pub(crate) const NEW_CODE_OLD_KEY: &str = "azdrive-enc-new-code-old-key";

/// What the window says of a new code that was not made because the drive's recovery wrap changed while
/// the code was being made: nothing was replaced, and the next open of the drive makes the code again.
pub(crate) const NEW_CODE_WRAP_MOVED: &str = "azdrive-enc-new-code-wrap-moved";

/// What the window says of a new code that was not made for any other reason - the wrap's head, its read, its
/// parse or the put failed, or the record could not be written: the bucket's words, and that the drive is
/// encrypted and the code is made again when the drive is opened next (X-DELTA-KEYS5-6).
pub(crate) const NEW_CODE_FAILED: &str = "azdrive-enc-new-code-failed";

/// The words of a refusal of the new code's job: a label of the window for the two refusals of the wrap's
/// own look and put (a wrap of another key, a wrap that moved), the error's text for the rest.
fn new_code_refused(error: azul_storage::DriveError) -> String {
    match error {
        azul_storage::DriveError::KeyRefused { .. } => String::from(NEW_CODE_OLD_KEY),
        azul_storage::DriveError::Conflict { .. } => String::from(NEW_CODE_WRAP_MOVED),
        other => other.to_string(),
    }
}

/// Whether the failure of a setup job (`why`) is one of the two refusals of [`new_code_refused`]: the
/// window says them in a sentence of their own (the drive is not "not encrypted yet": its wrap is as it was).
pub(crate) fn new_code_was_left_unmade(why: &str) -> bool {
    why == NEW_CODE_OLD_KEY || why == NEW_CODE_WRAP_MOVED
}

/// A new recovery code for a drive whose setup never passed its sheet, as the job runs it: the key from
/// the keyring (or this device's wrap), the key permit's NewCode cell, a look at the wrap that is to be
/// replaced, the record's forgetting on disk ([`Before`]), then the new code's wrap in the old one's place.
/// `kdf` is the cost of the code's key derivation, a parameter so that a test pays a small one.
///
/// The wrap in the bucket is looked at BEFORE the record forgets anything: a computer whose key another
/// computer's key change replaced (its key is the old one, the wrap seals the new one) would put a wrap of
/// its old key over the drive's, and the paper of the new key's code would open nothing (X-DELTA-KEYS4-2).
/// What is written is conditional on the version looked at. The crash table (each row is a stop after the
/// step, the next start finds):
///
/// | after | the bucket | the record | the next open |
/// |---|---|---|---|
/// | the look | unchanged | unchanged | NewCode again |
/// | the record's forgetting | unchanged | forgot the old code's key and registration | NewCode again (the drill asks the bucket) |
/// | the put | the new code's wrap, its code in no one's hands | forgot | NewCode again: the sheet was never passed |
/// | a put that lost its race | the other computer's wrap, byte for byte | forgot | NewCode again, the look refuses a wrap of another key |
fn new_code_job(
    auto: &AutoEncrypted,
    keyring: &dyn KeyringStore,
    kdf: &dyn Fn() -> Result<RecoveryKdf, CryptoError>,
    before: Option<Before>,
) -> Result<Zeroizing<String>, String> {
    let bucket = Arc::clone(auto.bucket());
    // The key is in the keyring after `unlock` (it was, or the device's wrap opened it
    // and it was kept): read from there, it is the evidence the wrap may be published.
    device::unlock(bucket.as_ref(), keyring, auto.drive())
        .map_err(|e| e.to_string())?
        .ok_or_else(|| String::from("azdrive-enc-err-no-key"))?;
    let (key, stashed) = device::held(keyring, &device::drive_key_entry(auto.drive()))
        .map_err(|e| e.to_string())?
        .ok_or_else(|| String::from("azdrive-enc-err-no-key"))?;
    // The key permit's NewCode cell: a key change that is not over replaces the wrap again,
    // and this code would open nothing once it is done (KEYS-7).
    let permit =
        device::wraps_permit(Op::NewCode, keyring, auto.drive()).map_err(|e| e.to_string())?;
    // The wrap that is to go: it must seal this computer's key (else it is not ours to replace), and
    // the put is made only while it is still this version.
    let seen = device::look_at_first_wrap(bucket.as_ref(), &stashed, auto.drive())
        .map_err(new_code_refused)?;
    // The record forgets the old code's witness before its wrap goes (X-DELTA-KEYS3-1).
    if let Some(before) = before {
        before()?;
    }
    let code = RecoveryCode::generate().map_err(|e| e.to_string())?;
    let kdf = kdf().map_err(|e| e.to_string())?;
    let wrap = RecoveryWrap::seal(&key, auto.drive(), &code, kdf).map_err(|e| e.to_string())?;
    device::publish_recovery_wrap(
        &permit,
        bucket.as_ref(),
        &stashed,
        &wrap,
        device::Publish::Replacing(&seen),
    )
    .map_err(new_code_refused)?;
    Ok(code.to_text())
}

/// The setup of a drive's encryption as the job runs it: the checks, the marker ([`Before`]), the
/// drive's keys, the recovery code for the sheet. The keyring is a parameter so that the tests ask it
/// of a keyring that refuses a step. What the setup's last step could not take away is said in the
/// log, not raised: from the drive key in the keyring on, the recovery wrap is sealed to it and the
/// code is the drive's recovery code, so the job succeeds and the sheet shows (X-DELTA-KEYS2-3: the
/// job used to fail after the wrap and the key existed, dropping the code of a drive that was
/// encrypted).
fn set_up_job(
    auto: &AutoEncrypted,
    keyring: &dyn KeyringStore,
    new_drive: bool,
    before: Option<Before>,
) -> Result<Zeroizing<String>, String> {
    if auto.provider().is_none() {
        return Err(String::from("azdrive-enc-err-no-index"));
    }
    // A drive that arrived with key files was set up by the computer it was bought on: this one
    // joins it (an invite, the recovery code), it does not make new keys.
    // (A setup of this computer that stopped halfway has the key files of its try in the bucket and
    // its key in the keyring: it is finished, not refused.)
    if new_drive
        && device::is_encrypted(auto.bucket().as_ref()).map_err(|e| e.to_string())?
        && !device::setup_pending(keyring, auto.drive()).map_err(|e| e.to_string())?
    {
        return Err(String::from(ENCRYPTED_ELSEWHERE));
    }
    // Recorded before it is done: the marker that a code is owed and that the files still have to
    // move is on disk before the key exists (X-DELTA-AZDRIVE-KEYS-20, X-DELTA-KEYS2-3).
    if let Some(before) = before {
        before()?;
    }
    let kdf = RecoveryKdf::fresh().map_err(|e| e.to_string())?;
    let made =
        device::setup_new_drive_reporting(auto.bucket().as_ref(), keyring, auto.drive(), kdf)
            .map_err(|e| e.to_string())?;
    if !made.left_over.is_empty() {
        eprintln!(
            "AZDRIVE_SETUP_LEFT_OVER {}: {}",
            auto.drive(),
            made.left_over.join("; ")
        );
    }
    auto.reopen();
    Ok(made.code.to_text())
}

/// What a drive key this computer held before a recovery or a join was.
enum HeldKey {
    /// None: this computer had no key of the drive.
    Nothing,
    Key(KeyId),
    /// The keyring could not be read.
    Unreadable,
}

fn held_key(keyring: &dyn KeyringStore, drive: &str) -> HeldKey {
    match device::load_drive_key(keyring, drive) {
        Ok(Some(key)) => HeldKey::Key(key.id()),
        Ok(None) => HeldKey::Nothing,
        Err(_) => HeldKey::Unreadable,
    }
}

/// Whether the key this computer holds now is another than the one it held before
/// ([`held_key`]): the drive's keys were changed on another computer. A keyring that could not be
/// read before, or cannot be read now, says yes - the record is asked again, which only costs a
/// drill; no is said only for a key that was read.
///
/// A computer that held NO key (a lost keychain, a reinstall with the settings restored) has nothing to
/// compare the key it takes with, and the recovery record in its settings is of the key it HAD: the id the
/// drives file recorded for the drive (`recorded`, the one place a computer writes down which key it opened
/// the drive with) stands in for it - a key that is not the recorded one is another line of the drive's keys
/// and the record of its code is the dead code's; a record with no id, or one that cannot be read, says
/// yes (X-DELTA-KEYS3-5: this said no for every computer without a key, and a recovery after a lost keychain
/// kept the record of the dead code - its drill passed the old paper and refused the live one).
fn key_changed_since(
    before: HeldKey,
    recorded: Recorded,
    keyring: &dyn KeyringStore,
    drive: &str,
) -> bool {
    match (before, held_key(keyring, drive)) {
        (HeldKey::Key(was), HeldKey::Key(is)) => was != is,
        (HeldKey::Nothing, HeldKey::Key(is)) => {
            recorded.damaged || recorded.key_id.is_none_or(|was| was != is)
        }
        (HeldKey::Nothing, HeldKey::Nothing) => false,
        (HeldKey::Key(_) | HeldKey::Nothing, HeldKey::Unreadable)
        | (HeldKey::Key(_), HeldKey::Nothing)
        | (HeldKey::Unreadable, _) => true,
    }
}

/// The recovery job: the code opens the drive's key on this computer. `Ok(true)`: it is not the key
/// this computer held - the drive's keys were changed on another computer - and the recovery record
/// of the old key is stale ([`RecoveryState::drive_key_changed`]).
fn recover_job(
    keyring: &dyn KeyringStore,
    auto: &AutoEncrypted,
    code: &RecoveryCode,
) -> Result<bool, String> {
    let before = held_key(keyring, auto.drive());
    // What the drives file recorded, as of now: `reopen` forgets the decision, not the record.
    let recorded = auto.recorded();
    device::recover(auto.bucket().as_ref(), keyring, auto.drive(), code)
        .map_err(|e| e.to_string())?;
    auto.reopen();
    Ok(key_changed_since(before, recorded, keyring, auto.drive()))
}

/// [`adopt_join_key_with`] that also says whether the key taken is another than the one this
/// computer held (`Ok(true)`, see [`recover_job`]).
fn adopt_join_key_noting(
    keyring: &dyn KeyringStore,
    auto: &AutoEncrypted,
    seal: &str,
    key_id: Option<&str>,
) -> (Result<bool, String>, Option<String>) {
    let before = held_key(keyring, auto.drive());
    let recorded = auto.recorded();
    let (result, invite_left) = adopt_join_key_with(keyring, auto, seal, key_id);
    (
        result.map(|()| key_changed_since(before, recorded, keyring, auto.drive())),
        invite_left,
    )
}

/// What the rotation's job calls out to, as parameters so that a test lets the first fail and gives the
/// second a cost a test can pay: the account's lockdown, and the key derivation of the new recovery code.
pub(crate) struct RotateCalls<'a> {
    pub lockdown: &'a dyn Fn() -> Result<(), String>,
    pub kdf: &'a dyn Fn() -> Result<RecoveryKdf, CryptoError>,
}

/// "I was hacked" as the job runs it: the lockdown when it is needed (`calls.lockdown`: the account's
/// call), then the key rotation or the rest of one that stopped. An error says how far the rotation got
/// ([`RotationStopped::begun`]).
///
/// The order is the record's: the key permit asks (reads only), then `before` writes what the
/// rotation makes stale in the drive's recovery record - the check of the code and the key a drill
/// compares it with - to the settings file, and only then does the lockdown run and the first key
/// move (X-DELTA-KEYS3-1). A `before` that fails stops the job with nothing done.
fn rotate_job(
    auto: &AutoEncrypted,
    keyring: &dyn KeyringStore,
    calls: &RotateCalls<'_>,
    current: Option<Zeroizing<String>>,
    reencrypt_state: Option<&Path>,
    taken: RecordTaken,
    before: Option<Before>,
) -> Result<RotationDone, RotationStopped> {
    let rotated = (|| -> Result<RotationDone, String> {
        let provider = auto
            .provider()
            .ok_or_else(|| String::from("azdrive-enc-err-no-index"))?;
        // The key permit asks BEFORE the lockdown: the rotation of THIS device that stopped has had
        // its lockdown, a journal anyone planted in the bucket is none and must not skip it, and a
        // rotation that cannot be finished is refused here, while the other computers keep their
        // access.
        let rotation = rotation::ask(auto.bucket().as_ref(), keyring, auto.drive())
            .map_err(|e| e.to_string())?;
        // The record's forgetting is on disk before the first step that can change the wrap.
        if let Some(before) = before {
            before()?;
        }
        if rotation.lockdown().is_some() {
            (calls.lockdown)()?;
        }
        let kdf = (calls.kdf)().map_err(|e| e.to_string())?;
        let rotated = rotation::rotate(
            rotation.permit(),
            Arc::clone(auto.bucket()),
            keyring,
            auto.drive(),
            provider.as_ref(),
            kdf,
        )
        .map_err(|e| e.to_string())?;
        auto.reopen();
        // The keys changed: a "re-encrypt everything" pass that stopped under the keys before has
        // its cursor and its cut-off in a file that is wrong now, and a new pass loaded it, skipped
        // the files at or before the cursor and ended at once (X-DELTA-AZDRIVE-KEYS-29). The pass
        // asks for its own age as well ([`current_pass`]), for a file that could not be removed
        // here.
        if let Some(file) = reencrypt_state {
            if let Err(e) = std::fs::remove_file(file) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    eprintln!("AZDRIVE_REENCRYPT_STATE_KEPT {}: {e}", file.display());
                }
            }
        }
        Ok(RotationDone {
            code: rotated.recovery_code.to_text(),
            previous_code: current,
            mail_key: mail_key_of(auto, keyring),
            members_removed: rotated.members_removed,
            codes_removed: rotated.codes_removed,
            shares_revoked: rotated.shares_revoked,
            left_over: rotated.left_over,
        })
    })();
    rotated.map_err(|why| RotationStopped {
        why,
        // collapse-ok: a keyring that cannot be read says "begun" - the conservative answer, the
        // check stays forgotten.
        begun: rotation::begun(keyring, auto.drive()).unwrap_or(true),
        taken,
    })
}

/// Whether the drive's mail server has to be given a new key, right after the keys of the drive changed.
fn mail_key_of(auto: &AutoEncrypted, keyring: &dyn KeyringStore) -> MailKey {
    let key = match device::load_drive_key(keyring, auto.drive()) {
        Ok(Some(key)) => key,
        Ok(None) => return MailKey::NotOn,
        Err(e) => {
            eprintln!("AZDRIVE_MAIL_KEY_NOT_READ {}: {e}", auto.drive());
            return MailKey::NotRead;
        }
    };
    match hybrid_drop::public_record(auto.bucket().as_ref(), &key, auto.drive()) {
        Ok(Some(_)) => MailKey::New,
        Ok(None) => MailKey::NotOn,
        Err(e) => {
            eprintln!("AZDRIVE_MAIL_KEY_NOT_READ {}: {e}", auto.drive());
            MailKey::NotRead
        }
    }
}

/// How big a join code's QR code draws its modules (it holds more than a recovery code).
const INVITE_MODULE_PX: usize = 2;

/// "Add device" (the other devices' row of the recovery methods): a join code for it, made in
/// the background.
pub(crate) fn invite_device(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
) {
    if s.popup.is_some() {
        return;
    }
    let Some(token_url) = token_url_of(s, drive_id) else {
        s.error(Phrase::new("azdrive-no-token-server"));
        return;
    };
    let Some(auto) = auto_of(s, drive_id) else {
        return;
    };
    s.popups_opened += 1;
    s.popup.open(Popup::Encryption(Dialog::Busy {
        title: t("azdrive-invite-title"),
        text: t("azdrive-invite-making"),
    }));
    let job = EncryptionJob::Invite {
        drive_id: drive_id.to_string(),
        auto,
        token_url,
        shared: s.keyrings.user().clone(),
        name: drive_name(s, drive_id),
    };
    spawn(info, app, s, Job::Encryption(job));
}

/// A joined drive's join code carried its key (`seal`): this device takes it in the
/// background.
pub(crate) fn adopt_join_key(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
    seal: String,
    key_id: Option<String>,
) {
    let seal = Zeroizing::new(seal);
    let Some(auto) = auto_of(s, drive_id) else {
        return;
    };
    let job = EncryptionJob::AdoptJoinKey {
        drive_id: drive_id.to_string(),
        auto,
        seal,
        key_id,
    };
    spawn(info, app, s, Job::Encryption(job));
}

/// "Save to file…" of the join code: the system's save dialog asks for the place, and the file is
/// written HERE, readable by this user only (`paper::save_private`) - `FileDialog::save_bytes`
/// writes it with the default mode (0644 on Unix), and a join code is the drive token and the key
/// seal of a computer that joins: whoever reads the file joins (X-DELTA-AZDRIVE-KEYS-24).
extern "C" fn on_invite_save(mut data: RefAny, _info: CallbackInfo) -> Update {
    let code = {
        let Some(s) = data.downcast_ref::<DriveState>() else {
            return Update::DoNothing;
        };
        match s.popup.as_ref() {
            Some(Popup::Encryption(Dialog::Invite { code, .. })) => code.clone(),
            _ => return Update::DoNothing,
        }
    };
    crate::paper::save_private(
        "azdrive-invite-save",
        &t("azdrive-invite-file-name"),
        Zeroizing::new(code.as_bytes().to_vec()),
        RefAny::new(InviteSave { app: data.clone() }),
        on_invite_saved,
    );
    Update::DoNothing
}

/// The join code's save dialog: the app.
struct InviteSave {
    app: RefAny,
}

/// The save dialog of the join code answered: what became of it is said in the dialog.
fn on_invite_saved(
    info: &mut CallbackInfo,
    mut then: RefAny,
    saved: crate::paper::Saved,
) -> Update {
    let Some(mut app) = then.downcast_ref::<InviteSave>().map(|d| d.app.clone()) else {
        return Update::DoNothing;
    };
    with_state(&mut app, info, |_info, _app, s| {
        if let Some(Popup::Encryption(Dialog::Invite { note, .. })) = s.popup.as_mut() {
            *note = if saved.ok {
                println!("AZDRIVE_INVITE_SAVED");
                t_args(
                    "azdrive-kit-saved",
                    &[("name", Arg::from(saved.name.as_str()))],
                )
            } else {
                t("azdrive-kit-not-saved")
            };
        }
    })
}

/// The token server's recovery key of `drive_id` from its recovery `code`
/// ([`azcloud_kit::RecoveryKey`]).
pub(crate) fn recovery_key_of(code: &RecoveryCode, drive_id: &str) -> azcloud_kit::RecoveryKey {
    azcloud_kit::RecoveryKey::derive(code.as_bytes(), drive_id)
}

/// The recovery code typed where the token server takes only the drive's CURRENT code's
/// signature (F12, "the recovery code always wins": cancelling a lockdown, a new code's
/// registration after "I was hacked"): parsed, and checked offline against the code's public
/// key when this computer knows it ([`crate::recovery::drill_answer`]).
pub(crate) fn current_code(
    known_key: Option<&str>,
    drive_id: &str,
    typed: &str,
) -> Result<RecoveryCode, String> {
    let Some(code) = RecoveryCode::parse(typed) else {
        return Err(t("azdrive-drill-not-a-code"));
    };
    match crate::recovery::drill_answer(known_key, drive_id, typed) {
        crate::recovery::DrillAnswer::NotTheCode => Err(t("azdrive-enc-not-current-code")),
        _ => Ok(code),
    }
}

/// The drive's token server, from its entry (else this run's).
pub(crate) fn token_url_of(s: &DriveState, drive_id: &str) -> Option<String> {
    let fallback = s.token.url.clone();
    s.slot_index(drive_id)
        .and_then(|index| crate::periods::azlin_drive(&s.slots[index].entry, fallback.as_deref()))
        .map(|(_, url)| url)
}

/// The registration of the new recovery `code` of `drive_id` at its token server: signed now,
/// while the code is at hand (the replacement by `previous`, the code it replaces, F12 C; the
/// findable key by the code's drive key), kept in the drive's recovery state and sent in the
/// background - and again at every start and daily look until the token server has it. The
/// emergency kit is offered only then. A drive without a token server has nothing to register.
pub(crate) fn begin_registration(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
    code: &str,
    previous: Option<&str>,
) {
    let Some(code) = RecoveryCode::parse(code) else {
        return;
    };
    let Some(token_url) = token_url_of(s, drive_id) else {
        state_mut(&mut s.settings.recovery.drives, drive_id).nothing_to_register();
        crate::save_settings(info, app, s);
        return;
    };
    let pending = match sign_registration(drive_id, &code, previous.and_then(RecoveryCode::parse)) {
        Ok(pending) => pending,
        Err(why) => {
            // nothing to send: the state says the code is missing at the token server
            let state = state_mut(&mut s.settings.recovery.drives, drive_id);
            state.registration = Registration::Missing;
            crate::save_settings(info, app, s);
            let name = drive_name(s, drive_id);
            s.warn(
                Phrase::new("azdrive-enc-key-refused")
                    .arg("name", name.as_str())
                    .arg("why", t_label(&why)),
            );
            return;
        }
    };
    state_mut(&mut s.settings.recovery.drives, drive_id).registration_started(pending.clone());
    crate::save_settings(info, app, s);
    if !registering(drive_id, &pending.public_key) {
        return;
    }
    let job = EncryptionJob::RegisterRecoveryKey {
        drive_id: drive_id.to_string(),
        token_url,
        keyring: s.keyrings.user().clone(),
        pending,
    };
    spawn(info, app, s, Job::Encryption(job));
}

/// The signed registration of `code` for `drive_id` (`previous`: the code it replaces).
fn sign_registration(
    drive_id: &str,
    code: &RecoveryCode,
    previous: Option<RecoveryCode>,
) -> Result<PendingRegistration, String> {
    let public_key = recovery_key_of(code, drive_id).public_base64();
    let signed = |p: Presigned| Signed {
        nonce: p.nonce,
        signature: p.signature,
    };
    let replace = match previous {
        Some(previous) => {
            let key = recovery_key_of(&previous, drive_id);
            let p = Presigned::replace(drive_id, &public_key, |m| Ok(key.sign_base64(m)))
                .map_err(|e| e.to_string())?;
            Some(signed(p))
        }
        None => None,
    };
    let findable = crate::recovery_keys::findable_key_of(code).public_base64();
    let signer = recovery_key_of(code, drive_id);
    let p = Presigned::add(drive_id, &findable, |m| Ok(signer.sign_base64(m)))
        .map_err(|e| e.to_string())?;
    Ok(PendingRegistration {
        public_key,
        replace,
        findable: Some(FindableSigned {
            public: findable,
            signed: signed(p),
        }),
        key_set: false,
    })
}

/// Sends a kept registration (on a worker thread): the key (unless set already), then the
/// findable key; what the token server answered, and why not all of it.
fn register(
    drive_id: &str,
    token_url: &str,
    keyring: &azcloud_kit::SharedKeyring,
    pending: &PendingRegistration,
) -> (RegistrationAnswer, Option<String>) {
    let not_asked = |e: azcloud_kit::TokenError| (RegistrationAnswer::NotSet { last: true }, Some(e.to_string()));
    let way = match crate::way::Way::to(token_url, keyring) {
        Ok(way) => way,
        Err(e) => return not_asked(e),
    };
    let server = match way.server() {
        Ok(server) => server,
        Err(e) => return not_asked(e),
    };
    // one key across the retries of each change (azcloud_kit::outbox): one whose answer was
    // lost is answered like the first when asked again
    let outbox = keyring.outbox();
    let public = pending.public_key.as_str();
    let presigned = |signed: &Signed| Presigned {
        nonce: signed.nonce.clone(),
        signature: signed.signature.clone(),
    };
    if !pending.key_set {
        let set = format!("set:{public}");
        let sent = keyring.with_drive_token(drive_id, |token| {
            outbox.send(IdempotentScope::RecoveryKey, drive_id, &set, |call| {
                match &pending.replace {
                    // F12 C: the code it replaces signed the change
                    Some(signed) => server.replace_recovery_key_presigned(
                        drive_id,
                        token,
                        public,
                        call,
                        &presigned(signed),
                    ),
                    None => server.set_recovery_key(drive_id, token, public, call),
                }
            })
        });
        match sent {
            Ok(Ok(_)) => {}
            // a refusal of a request whose first answer was lost (its nonce counted once): the
            // server's list says whether the key is there
            Ok(Err(e))
                if azcloud_kit::outbox::is_final_error(&e)
                    && listed(&server, keyring, drive_id, public) => {}
            Ok(Err(e)) => {
                let last = azcloud_kit::outbox::is_final_error(&e);
                // The code that replaces another is signed by the one it replaces: a signature no
                // key of the drive made is a mistyped or an older code, and the drive token is
                // good (the server answers it as its own refusal, not as a 401).
                let why = if e.recovery_refusal() == Some(RecoveryRefusal::BadSignature) {
                    String::from("azdrive-enc-err-keeps-previous-code")
                } else {
                    e.to_string()
                };
                return (RegistrationAnswer::NotSet { last }, Some(why));
            }
            // the lock or the drive's session: asked again later
            Err(e) => return (RegistrationAnswer::NotSet { last: false }, Some(e.to_string())),
        }
    }
    let Some(findable) = &pending.findable else {
        return (RegistrationAnswer::Done { findable: None }, None);
    };
    let add = format!("add:{}", findable.public);
    let sent = keyring.with_drive_token(drive_id, |token| {
        outbox.send(IdempotentScope::RecoveryKey, drive_id, &add, |call| {
            server.add_recovery_key_presigned(
                drive_id,
                token,
                &findable.public,
                crate::recovery_health::FINDABLE_LABEL,
                call,
                &presigned(&findable.signed),
            )
        })
    });
    let done = RegistrationAnswer::Done {
        findable: Some(findable.public.clone()),
    };
    match sent {
        Ok(Ok(_)) => (done, None),
        // there from an earlier try whose answer was lost
        Ok(Err(e)) if e.recovery_refusal() == Some(RecoveryRefusal::KeyExists) => (done, None),
        Ok(Err(e)) => (
            RegistrationAnswer::KeySetOnly {
                last: azcloud_kit::outbox::is_final_error(&e),
            },
            Some(crate::recovery_keys::token_text(&e)),
        ),
        Err(e) => (RegistrationAnswer::KeySetOnly { last: false }, Some(e.to_string())),
    }
}

/// Whether the drive's recovery keys at the token server include `public`.
fn listed(
    server: &TokenServer<'_>,
    keyring: &azcloud_kit::SharedKeyring,
    drive_id: &str,
    public: &str,
) -> bool {
    keyring
        .with_drive_token(drive_id, |token| server.recovery_keys(drive_id, token))
        .ok()
        .and_then(Result::ok)
        .is_some_and(|keys| keys.iter().any(|key| key.recovery_pubkey == public))
}

/// The registrations being sent in this process (drive, public key): one request per code at
/// a time (a second with the same signed nonce would be refused).
static REGISTERING: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// Takes the registration of `public_key` for `drive_id` (false: it is out already).
fn registering(drive_id: &str, public_key: &str) -> bool {
    let mut out = REGISTERING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if out.iter().any(|(d, k)| d == drive_id && k == public_key) {
        return false;
    }
    out.push((drive_id.to_string(), public_key.to_string()));
    true
}

/// The registration of `public_key` for `drive_id` answered.
fn registered(drive_id: &str, public_key: &str) {
    REGISTERING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .retain(|(d, k)| !(d == drive_id && k == public_key));
}

/// Sends the kept registrations again (`only`: of these drives): at the start, with the daily
/// look. A code from before AzDrive kept its registration is looked up in the token server's
/// list of the drive's keys instead.
pub(crate) fn retry_registrations(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    only: Option<&[String]>,
) {
    let wanted = |drive_id: &str| only.is_none_or(|only| only.iter().any(|d| d == drive_id));
    for (drive_id, pending) in registrations_to_retry(&s.settings.recovery.drives) {
        if !wanted(&drive_id) {
            continue;
        }
        let Some(token_url) = token_url_of(s, &drive_id) else {
            continue;
        };
        if !registering(&drive_id, &pending.public_key) {
            continue;
        }
        println!("AZDRIVE_RECOVERY_KEY_RETRY {drive_id}");
        // At the start and with the daily look: quietly (a refused read is sent next time).
        let job = EncryptionJob::RegisterRecoveryKey {
            drive_id,
            token_url,
            keyring: s.keyrings.background().clone(),
            pending,
        };
        spawn(info, app, s, Job::Encryption(job));
    }
    let unknown: Vec<String> = s
        .settings
        .recovery
        .drives
        .iter()
        .filter(|state| {
            state.registration == Registration::Unknown
                && state.code_made.is_some()
                && state.recovery_key.is_some()
                && wanted(&state.drive_id)
        })
        .map(|state| state.drive_id.clone())
        .collect();
    for drive_id in unknown {
        if token_url_of(s, &drive_id).is_some() {
            crate::recovery_keys::check_keys_quietly(info, app, s, &drive_id);
        }
    }
}

/// A pending recovery-key lockdown called off with the recovery code (F12: its key signs a
/// fresh nonce; no drive token). "None is pending" (409) is NOT "called off": the token server
/// answers it both when the lockdown was called off and when its notice ended and the drive was
/// handed over, so a cancel that lost that race must not be shown as done (T1-N2) - it says what
/// is known and sends the user to the drive's devices.
fn cancel_lockdown(
    drive_id: &str,
    code: &RecoveryCode,
    token_url: &str,
    keyring: &azcloud_kit::SharedKeyring,
) -> Result<(), String> {
    // The dialog named the operator the signature goes to.
    let way = crate::way::Way::of_drive(drive_id, token_url, keyring, crate::way::WithoutToken::Told)
        .map_err(|e| e.to_string())?;
    let server = way.server().map_err(|e| e.to_string())?;
    let key = recovery_key_of(code, drive_id);
    let findable = crate::recovery_keys::findable_key_of(code);
    let cancelled = server
        .lockdown_cancel_signed(drive_id, |message| Ok(key.sign_base64(message)))
        .or_else(|e| {
            // Not the drive key: the code's findable key (a second kit registers only that).
            if e.is_unauthorized() {
                server.lockdown_cancel_signed(drive_id, |message| {
                    Ok(findable.sign_base64(message))
                })
            } else {
                Err(e)
            }
        });
    match cancelled {
        Ok(_) => Ok(()),
        Err(e) if e.recovery_refusal() == Some(RecoveryRefusal::NoPendingLockdown) => {
            Err(String::from("azdrive-enc-err-no-lockdown-pending"))
        }
        Err(e) if e.is_unauthorized() => Err(String::from("azdrive-enc-err-code-mismatch")),
        Err(e) => Err(e.to_string()),
    }
}

/// A lockdown signed with the drive's recovery key (a fresh nonce, no drive token); the
/// pending family's token kept as this computer's session (its credentials come with the
/// first refresh, once the lockdown takes effect).
pub(crate) fn recovery_lockdown(
    drive_id: &str,
    code: &RecoveryCode,
    token_url: &str,
    keyring: &azcloud_kit::SharedKeyring,
) -> Result<Option<u64>, String> {
    // The dialog named the operator the signature goes to.
    let way = crate::way::Way::of_drive(drive_id, token_url, keyring, crate::way::WithoutToken::Told)
        .map_err(|e| e.to_string())?;
    let server = way.server().map_err(|e| e.to_string())?;
    let key = recovery_key_of(code, drive_id);
    let findable = crate::recovery_keys::findable_key_of(code);
    // one key across the retries of this lockdown (azcloud_kit::outbox): one whose answer was
    // lost, signed anew, gets the same pending family
    let pending = keyring
        .outbox()
        .send(IdempotentScope::Lockdown, drive_id, "recovery", |call| {
            server
                .recovery_lockdown(drive_id, call, |message| Ok(key.sign_base64(message)))
                .or_else(|e| {
                    // Not the drive key: the code's findable key (a second kit registers only
                    // that).
                    if e.is_unauthorized() {
                        server.recovery_lockdown(drive_id, call, |message| {
                            Ok(findable.sign_base64(message))
                        })
                    } else {
                        Err(e)
                    }
                })
        })
        .map_err(|e| {
            if e.is_unauthorized() {
                String::from("azdrive-enc-err-code-mismatch")
            } else if e.recovery_refusal() == Some(RecoveryRefusal::NoRecoveryKey) {
                String::from("azdrive-enc-err-no-recovery-key")
            } else {
                e.to_string()
            }
        })?;
    let entry = azul_storage::config::keyring_key(drive_id);
    let _lock = keyring.lock(&entry).map_err(|e| e.to_string())?;
    let session = azcloud_kit::AzlinSession {
        drive_id: drive_id.to_string(),
        drive_token: azcloud_kit::DriveToken::new(&pending.drive_token),
        access_key_id: String::new(),
        secret_access_key: String::new(),
        session_token: None,
        expires_at: Some(0),
        grant: azcloud_kit::Grant::ReadWrite,
    };
    keyring
        .set(&entry, &session.to_keyring_secret())
        .map_err(|e| e.to_string())?;
    Ok(pending.pending_until)
}

/// A joined drive's key from its join code's `seal` (`key_id`: the id of the key the code names),
/// taken on `keyring`: this device is enrolled with it and the drive opens again. This device has
/// the key once that works. An invite that could not be deleted from the drive is not the join's
/// failure, and not the user's to miss: its reason comes back beside the answer (`invite_left`)
/// and is said in a dialog.
fn adopt_join_key_with(
    keyring: &dyn KeyringStore,
    auto: &AutoEncrypted,
    seal: &str,
    key_id: Option<&str>,
) -> (Result<(), String>, Option<String>) {
    let named = match key_id {
        Some(text) => KeyId::from_hex(text.trim())
            .map(Some)
            .ok_or_else(|| String::from("azdrive-invite-seal-damaged")),
        None => Ok(None),
    };
    let mut invite_left = None;
    let result = named.and_then(|named| {
        let invite = device::invite_from_text(seal)
            .ok_or_else(|| String::from("azdrive-invite-seal-damaged"))?;
        device::adopt_invite_reporting(
            auto.bucket().as_ref(),
            keyring,
            auto.drive(),
            &invite,
            named.as_ref(),
        )
        .map(|adopted| {
            invite_left = adopted.invite_left.as_ref().map(ToString::to_string);
            auto.reopen();
        })
        .map_err(|e| e.to_string())
    });
    (result, invite_left)
}

/// A setup's or a new code's recovery code is made: the record takes it, the drive's key is registered for a
/// restore, the code's registration begins and its sheet shows - in place of the busy setup (its window), else
/// once the dialog showing closed (a paid drive that arrived while the Add drive dialog was open).
fn code_made_sheet(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
    new_drive: bool,
    code: Zeroizing<String>,
) {
    // A drive that held files before its encryption: they move in once the sheet is done - also when a
    // restart makes a new code for the sheet, which is built as a new drive's otherwise (AZ-K9).
    let moves = !new_drive
        || state_of(&s.settings.recovery.drives, drive_id).is_some_and(|state| state.moves_files);
    crate::recovery::code_made(s, drive_id, &code);
    if moves {
        state_mut(&mut s.settings.recovery.drives, drive_id).files_will_move();
    }
    crate::save_settings(info, app, s);
    // this computer made the drive key: its own key is registered for a restore
    crate::archive::register_device_key(info, app, s, drive_id);
    // registered while the sheet shows: its kit is offered once the server has it
    begin_registration(info, app, s, drive_id, &code, None);
    let sheet = Sheet::new(drive_id, code);
    let sheet = if moves { sheet } else { sheet.for_new_drive() };
    s.popup
        .open_when_free(Popup::Encryption(Dialog::Sheet(sheet)));
}

/// What the status line says of a NEW code that was not made (`why`, the failure of [`new_code_job`]): the two
/// refusals of the wrap's own look and put ([`new_code_was_left_unmade`]) in the sentence of their own, every
/// other failure - the wrap's head, its read, its parse, the put - in the bucket's own words and what happens
/// next. The drive IS encrypted, so never "the drive was made, but it is not encrypted yet"; the sheet is
/// still owed, and the next folder that opens makes the code again (X-DELTA-KEYS5-6).
pub(crate) fn new_code_not_made(why: &str, name: &str) -> Text {
    if new_code_was_left_unmade(why) {
        return Text::from(Phrase::new(why).arg("name", name));
    }
    Text::from(
        Phrase::new(NEW_CODE_FAILED)
            .arg("name", name)
            .arg("why", t_label(why)),
    )
}

/// The UI thread takes a task's answer.
pub(crate) fn on_outcome(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    outcome: EncryptionOutcome,
) {
    // A task that wrote the drive's bucket (its keys, its objects, its index): the space used
    // as its node counts it now.
    if let EncryptionOutcome::SetUp { drive_id, .. }
    | EncryptionOutcome::NewCode { drive_id, .. }
    | EncryptionOutcome::Recovered { drive_id, .. }
    | EncryptionOutcome::Migrated { drive_id, .. }
    | EncryptionOutcome::Recompressed { drive_id, .. }
    | EncryptionOutcome::Rotated { drive_id, .. }
    | EncryptionOutcome::Reencrypted { drive_id, .. }
    | EncryptionOutcome::Maintained { drive_id, .. } = &outcome
    {
        let drive_id = drive_id.clone();
        crate::usage_view::drive_written(info, app, s, &drive_id);
    }
    match outcome {
        EncryptionOutcome::SetUp {
            drive_id,
            new_drive,
            result,
        } => {
            new_code_asked().retain(|d| *d != drive_id);
            match result {
                Ok(code) => code_made_sheet(info, app, s, &drive_id, new_drive, code),
                Err(why) => {
                    // The marker the job's first step left ([`setup_marker`]) goes again for a drive
                    // that holds no key here: nothing was made.
                    let state = s
                        .slot_index(&drive_id)
                        .and_then(|index| s.slots[index].auto.as_ref())
                        .map_or(EncState::Undecided, |auto| auto.state());
                    if marker_after_failure(
                        MarkedJob::SetUp { state },
                        &mut s.settings.recovery.drives,
                        &drive_id,
                    ) {
                        crate::save_settings(info, app, s);
                    }
                    if matches!(
                        s.popup.as_ref(),
                        Some(Popup::Encryption(Dialog::Busy { .. }))
                    ) {
                        s.popup.close();
                    }
                    if why == ENCRYPTED_ELSEWHERE {
                        println!("AZDRIVE_ENCRYPTED_ELSEWHERE {drive_id}");
                        let name = drive_name(s, &drive_id);
                        s.info(Phrase::new(ENCRYPTED_ELSEWHERE).arg("name", name));
                    } else {
                        let shows_as_dialog = set_up_failure_shows_as_dialog(&why, s.popup.as_ref());
                        let why = t_label(&why);
                        let text = if new_drive {
                            t_args("azdrive-enc-new-drive-not-encrypted", &[("why", Arg::from(why))])
                        } else {
                            why
                        };
                        if shows_as_dialog {
                            s.popup.open(Popup::Encryption(Dialog::Message {
                                title: t("azdrive-enc-not-encrypted"),
                                text,
                            }));
                        } else {
                            s.warn(text);
                        }
                    }
                }
            }
        }
        EncryptionOutcome::NewCode { drive_id, result } => {
            new_code_asked().retain(|d| *d != drive_id);
            match result {
                // The sheet a new drive's making shows (the four groups, the kit, no migration).
                Ok(code) => code_made_sheet(info, app, s, &drive_id, true, code),
                Err(why) => {
                    if matches!(
                        s.popup.as_ref(),
                        Some(Popup::Encryption(Dialog::Busy { .. }))
                    ) {
                        s.popup.close();
                    }
                    // No marker is taken back and no cached state is read: the drive is encrypted, the sheet
                    // is owed, and the next folder that opens makes the code again (X-DELTA-KEYS5-6).
                    if marker_after_failure(
                        MarkedJob::NewCode,
                        &mut s.settings.recovery.drives,
                        &drive_id,
                    ) {
                        crate::save_settings(info, app, s);
                    }
                    println!("AZDRIVE_NEW_CODE_NOT_MADE {drive_id}: {why}");
                    let name = drive_name(s, &drive_id);
                    s.warn(new_code_not_made(&why, &name));
                }
            }
        }
        EncryptionOutcome::Recovered { drive_id, result } => match result {
            Ok(key_changed) => {
                if recovered_with(&mut s.settings.recovery.drives, &drive_id, key_changed) {
                    crate::save_settings(info, app, s);
                }
                if matches!(
                    s.popup.as_ref(),
                    Some(Popup::Encryption(Dialog::Busy { .. }))
                ) {
                    s.popup.close();
                }
                // The drive was unlocked to be opened (its menu offers it wherever the window is):
                // it shows now, read again when it showed already.
                if s.current_drive_id().as_deref() == Some(drive_id.as_str()) {
                    crate::refresh(info, app, s);
                } else {
                    crate::go(info, app, s, browse::Place::folder(&drive_id, ""), true);
                }
                let name = drive_name(s, &drive_id);
                s.info(Phrase::new("azdrive-enc-unlocked").arg("name", name));
                // this computer holds the drive key again: its own key is registered for a
                // restore (once)
                crate::archive::register_device_key(info, app, s, &drive_id);
            }
            Err(why) => {
                s.popup.open(Popup::Encryption(Dialog::Message {
                    title: t("azdrive-enc-not-unlocked"),
                    text: t_label(&why),
                }));
            }
        },
        EncryptionOutcome::JoinKeyAdopted {
            drive_id,
            result,
            invite_left,
        } => {
            let joined = result.is_ok();
            // The unlock's own ending: the drive shows, its key is registered for a restore.
            on_outcome(
                info,
                app,
                s,
                EncryptionOutcome::Recovered {
                    drive_id: drive_id.clone(),
                    result,
                },
            );
            if let (true, Some(why)) = (joined, invite_left) {
                eprintln!("AZDRIVE_INVITE_LEFT {drive_id}: {why}");
                let name = drive_name(s, &drive_id);
                s.popup.open_when_free(Popup::Encryption(Dialog::Message {
                    title: t("azdrive-join-invite-left-title"),
                    text: t_args(
                        "azdrive-join-invite-left",
                        &[("name", Arg::from(name)), ("why", Arg::from(why))],
                    ),
                }));
            }
        }
        EncryptionOutcome::Migrated { drive_id, result } => {
            migrating().retain(|other| *other != drive_id);
            if matches!(s.popup.as_ref(), Some(Popup::Encryption(Dialog::Busy { .. }))) {
                s.popup.close();
            }
            let name = drive_name(s, &drive_id);
            match result {
                Ok(state) => {
                    if state.done {
                        // Nothing is left to move: the mark that resumes the move goes.
                        state_mut(&mut s.settings.recovery.drives, &drive_id).files_moved();
                        crate::save_settings(info, app, s);
                    }
                    let mut said = Text::from(
                        Phrase::new("azdrive-enc-migrated")
                            .arg("count", state.moved)
                            .arg("name", name.as_str())
                            .arg("skipped", state.skipped.len()),
                    );
                    if !state.done {
                        said = said.then(" ").then(Text::key("azdrive-enc-migrated-changed"));
                    }
                    s.info(said);
                    crate::refresh(info, app, s);
                }
                Err(why) => s.error(
                    Phrase::new("azdrive-enc-migrate-stopped")
                        .arg("name", name.as_str())
                        .arg("why", t_label(&why)),
                ),
            }
        }
        // Quiet either way: the pass runs while nobody looks, and an error (no answer from the
        // bucket) is tried again at the next idle minute, from where it stopped.
        EncryptionOutcome::Recompressed { drive_id, result } => {
            RECOMPRESSING.store(false, Ordering::SeqCst);
            if let Err(why) = result {
                eprintln!("AZDRIVE_RECOMPRESS_STOPPED {drive_id}: {why}");
            }
        }
        EncryptionOutcome::Rotated { drive_id, result } => match result {
            Ok(done) => {
                crate::recovery::code_made(s, &drive_id, &done.code);
                // The rotation removed every other computer and invite: what the recovery health
                // counted of them is gone (X-DELTA-AZDRIVE-KEYS-27).
                state_mut(&mut s.settings.recovery.drives, &drive_id).keys_changed();
                // The files keep their old file keys until the pass has been over all of them:
                // the question comes back until it is done (AZ-K18).
                state_mut(&mut s.settings.recovery.drives, &drive_id).reencrypt_wanted(now_unix());
                crate::save_settings(info, app, s);
                begin_registration(
                    info,
                    app,
                    s,
                    &drive_id,
                    &done.code,
                    done.previous_code.as_deref().map(|c| c.as_str()),
                );
                let name = drive_name(s, &drive_id);
                let mut said = Text::from(
                    Phrase::new("azdrive-enc-rotated")
                        .arg("name", name.as_str())
                        .arg("members", done.members_removed)
                        .arg("codes", done.codes_removed)
                        .arg("links", done.shares_revoked),
                );
                match done.mail_key {
                    MailKey::NotOn => {}
                    MailKey::New | MailKey::NotRead => {
                        said = said.then(" ").then(Text::key("azdrive-enc-rotated-mail"));
                    }
                }
                s.info(said);
                if !done.left_over.is_empty() {
                    s.warn(
                        Phrase::new("azdrive-enc-rotated-left-over")
                            .arg("what", done.left_over.join("; ")),
                    );
                }
                s.popup.open(Popup::Encryption(Dialog::Sheet(
                    Sheet::new(&drive_id, done.code)
                        .after_rotation()
                        .replacing(done.previous_code),
                )));
                crate::refresh(info, app, s);
            }
            Err(stopped) => {
                rotation_stopped(
                    state_mut(&mut s.settings.recovery.drives, &drive_id),
                    &stopped,
                );
                crate::save_settings(info, app, s);
                s.popup.open(Popup::Encryption(Dialog::Message {
                    title: t("azdrive-enc-not-rotated"),
                    text: t_args(
                        "azdrive-enc-not-rotated-why",
                        &[("why", Arg::from(t_label(&stopped.why)))],
                    ),
                }));
            }
        },
        // Quiet: the usage line goes without its extra information until the next look.
        EncryptionOutcome::Totals { azlin_id, result } => match result {
            Ok((original, stored)) => crate::usage_view::totals_seen(
                s,
                &azlin_id,
                original,
                stored,
                azul_storage::time::now_unix(),
            ),
            Err(why) => eprintln!("AZDRIVE_TOTALS_FAILED {azlin_id}: {why}"),
        },
        EncryptionOutcome::Reencrypted { drive_id, result } => {
            let name = drive_name(s, &drive_id);
            match result {
                Ok(state) => {
                    // Every file was written anew: nothing waits, nothing is asked again.
                    state_mut(&mut s.settings.recovery.drives, &drive_id).reencrypted();
                    crate::save_settings(info, app, s);
                    let mut said = Text::from(
                        Phrase::new("azdrive-enc-reencrypted")
                            .arg("count", state.done)
                            .arg("name", name.as_str()),
                    );
                    if state.failed > 0 {
                        said = said.then(" ").then(
                            Phrase::new("azdrive-enc-reencrypt-damaged").arg("count", state.failed),
                        );
                    }
                    s.info(said);
                }
                Err(why) => s.error(
                    Phrase::new("azdrive-enc-reencrypt-stopped")
                        .arg("name", name.as_str())
                        .arg("why", t_label(&why)),
                ),
            }
        }
        EncryptionOutcome::BridgeOff { drive_id, bridge } => forget_without_bridge(info, app, s, &drive_id, bridge),
        EncryptionOutcome::Forgotten {
            drive_id,
            name,
            report,
            grant,
            bridge,
        } => {
            if matches!(
                s.popup.as_ref(),
                Some(Popup::Encryption(Dialog::Busy { .. }))
            ) {
                s.popup.close();
            }
            s.bridge.reload();
            match bridge {
                BridgeAccess::None => {}
                BridgeAccess::NotEnded(why) => {
                    println!("AZDRIVE_BRIDGE_STILL_IN {drive_id}");
                    s.warn(crate::ui_bridge::still_in_text(&name, &Leaving::NotEnded(why)));
                }
            }
            // The keyring entry with the refresh token is gone whatever else failed: a sign-in
            // that stays valid is said now, not at a retry that no longer holds the token.
            if let Some(grant) = &grant {
                tell_grant(s, grant);
            }
            if report.complete() {
                println!("AZDRIVE_FORGOTTEN {drive_id}");
                crate::actions::drive_forgotten(
                    info,
                    app,
                    s,
                    &drive_id,
                    &name,
                    report.keys_kept(),
                );
            } else {
                // The drive stays on the list, its entries findable by its id: removing it again
                // does the rest (what is gone is gone; every store is tried again).
                let why = report
                    .failures()
                    .iter()
                    .map(|(store, e)| format!("{store}: {e}"))
                    .collect::<Vec<_>>()
                    .join("; ");
                eprintln!("AZDRIVE_FORGET_FAILED {drive_id}: {why}");
                s.error(
                    Phrase::new("azdrive-forget-failed")
                        .arg("name", name.as_str())
                        .arg("why", why),
                );
            }
        }
        EncryptionOutcome::ForgetHeld { name, held } => {
            if matches!(s.popup.as_ref(), Some(Popup::Encryption(Dialog::Busy { .. }))) {
                s.popup.close();
            }
            s.bridge.reload();
            s.error(match held {
                ForgetHeld::MailWaits(count) => {
                    Phrase::new("azdrive-forget-bridge-mail").arg("name", name.as_str()).arg("n", count)
                }
                ForgetHeld::NotStopped(why) => {
                    Phrase::new("azdrive-forget-bridge-on").arg("name", name.as_str()).arg("why", why)
                }
            });
        }
        EncryptionOutcome::Invited { drive_id, result } => match result {
            Ok(code) => {
                println!("AZDRIVE_INVITED {drive_id}");
                s.popup.open(Popup::Encryption(Dialog::Invite {
                    drive_id,
                    code,
                    note: String::new(),
                }));
            }
            Err(why) => {
                s.popup.open(Popup::Encryption(Dialog::Message {
                    title: t("azdrive-invite-title"),
                    text: t_args("azdrive-invite-not-made", &[("why", Arg::from(t_label(&why)))]),
                }));
            }
        },
        EncryptionOutcome::RecoveryKeyRegistered {
            drive_id,
            public_key,
            answer,
            why,
        } => {
            registered(&drive_id, &public_key);
            state_mut(&mut s.settings.recovery.drives, &drive_id)
                .registration_answered(&public_key, answer.clone());
            crate::save_settings(info, app, s);
            let name = drive_name(s, &drive_id);
            let why = t_label(why.as_deref().unwrap_or_default());
            match answer {
                RegistrationAnswer::Done { findable } => {
                    println!("AZDRIVE_RECOVERY_KEY {drive_id}");
                    if findable.is_some() {
                        println!("AZDRIVE_RECOVERY_FINDABLE {drive_id}");
                    }
                }
                RegistrationAnswer::KeySetOnly { .. } => {
                    println!("AZDRIVE_RECOVERY_KEY {drive_id}");
                    s.warn(
                        Phrase::new("azdrive-keys-not-findable-yet")
                            .arg("name", name.as_str())
                            .arg("why", why),
                    );
                }
                RegistrationAnswer::NotSet { last } => {
                    println!("AZDRIVE_RECOVERY_KEY_NOT_REGISTERED {drive_id}");
                    let key = if last {
                        "azdrive-enc-key-refused"
                    } else {
                        "azdrive-enc-key-not-registered"
                    };
                    s.warn(Phrase::new(key).arg("name", name.as_str()).arg("why", why));
                }
            }
        }
        EncryptionOutcome::LockdownCancelled { drive_id, result } => match result {
            Ok(()) => {
                s.popup.close();
                crate::periods::lockdown_cancelled(s, &drive_id);
            }
            Err(why) => {
                s.popup.open(Popup::Encryption(Dialog::CancelLockdown {
                    drive_id,
                    typed: Zeroizing::new(String::new()),
                    error: t_label(&why),
                }));
            }
        },
        EncryptionOutcome::LockedDown { drive_id, result } => {
            let name = drive_name(s, &drive_id);
            s.popup.open(Popup::Encryption(match result {
                Ok(until) => {
                    let until =
                        until.map_or_else(|| String::from("none"), azul_storage::time::iso8601);
                    println!("AZDRIVE_RECOVERY_LOCKDOWN {drive_id}");
                    Dialog::Message {
                        title: t_args("azdrive-enc-locked-title", &[("name", Arg::from(name))]),
                        text: t_args("azdrive-enc-locked", &[("until", Arg::from(until))]),
                    }
                }
                Err(why) => Dialog::Message {
                    title: t("azdrive-enc-not-locked"),
                    text: t_label(&why),
                },
            }));
        }
        // Quiet, like the recompression pass: a round that stopped runs again six hours on.
        EncryptionOutcome::Maintained { drive_id, result } => {
            MAINTAINING.store(false, Ordering::SeqCst);
            match result {
                Ok(Some((_, packs))) => println!("{}", maintained_marker(&drive_id, &packs)),
                Ok(None) => {}
                Err(why) => eprintln!("AZDRIVE_MAINTAIN_STOPPED {drive_id}: {why}"),
            }
        }
        EncryptionOutcome::KitSaved { path, len, result } => {
            crate::recovery::kit_saved(s, &path, len, result);
        }
        EncryptionOutcome::CodeChecked {
            drive_id,
            recovery_key,
            result,
        } => crate::recovery::bucket_answered(info, app, s, &drive_id, recovery_key, result),
        EncryptionOutcome::Contacts(done) => crate::recovery_contacts::on_done(info, app, s, done),
        EncryptionOutcome::DevicesCounted { drive_id, result } => {
            crate::recovery::devices_counted(info, app, s, &drive_id, result);
        }
        EncryptionOutcome::Keys(done) => crate::recovery_keys::on_done(info, app, s, done),
    }
}

/// A drill's look at the bucket's recovery wrap, on a worker thread: every drill passes through it
/// (X-DELTA-KEYS5-1), the record's own word for the code or not ([`WrapLook`]).
pub(crate) fn check_code_in_bucket(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
    code: RecoveryCode,
    look: WrapLook,
) {
    let Some(auto) = auto_of(s, drive_id) else {
        return;
    };
    s.popup.open(Popup::Encryption(Dialog::Busy {
        title: t("azdrive-enc-checking-title"),
        text: t("azdrive-enc-checking"),
    }));
    let job = EncryptionJob::CheckCode {
        drive_id: drive_id.to_string(),
        auto,
        code,
        look,
    };
    spawn(info, app, s, Job::Encryption(job));
}

/// Counts the drive's other devices on a worker thread (Options > Drives' Count again).
pub(crate) fn count_devices(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    drive_id: &str,
) {
    let Some(auto) = auto_of(s, drive_id) else {
        return;
    };
    let job = EncryptionJob::CountDevices {
        drive_id: drive_id.to_string(),
        auto,
    };
    spawn(info, app, s, Job::Encryption(job));
}

/// "Cancel lockdown" (the bar over a drive with a pending recovery-key lockdown): the dialog
/// that asks for the recovery code.
pub(crate) fn ask_cancel_lockdown(s: &mut DriveState, drive_id: &str) {
    if s.popup.is_none() {
        s.popups_opened += 1;
        s.popup.open(Popup::Encryption(Dialog::CancelLockdown {
            drive_id: drive_id.to_string(),
            typed: Zeroizing::new(String::new()),
            error: String::new(),
        }));
    }
}

extern "C" fn on_cancel_lockdown_signed(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| {
        let Some(Popup::Encryption(Dialog::CancelLockdown {
            drive_id, typed, ..
        })) = s.popup.as_ref()
        else {
            return;
        };
        let drive_id = drive_id.clone();
        let known = crate::recovery_health::state_of(&s.settings.recovery.drives, &drive_id)
            .and_then(|state| state.recovery_key.clone());
        let checked = current_code(known.as_deref(), &drive_id, typed).and_then(|code| {
            token_url_of(s, &drive_id)
                .map(|url| (code, url))
                .ok_or_else(|| t("azdrive-enc-no-token-server-here"))
        });
        let (code, token_url) = match checked {
            Ok(found) => found,
            Err(why) => {
                if let Some(Popup::Encryption(Dialog::CancelLockdown { error, .. })) =
                    s.popup.as_mut()
                {
                    *error = why;
                }
                return;
            }
        };
        s.popup.open(Popup::Encryption(Dialog::Busy {
            title: t("azdrive-enc-cancelling-title"),
            text: t("azdrive-enc-cancelling"),
        }));
        let job = EncryptionJob::CancelLockdown {
            drive_id,
            code,
            token_url,
        };
        spawn(info, app, s, Job::Encryption(job));
    })
}

/// "Get drive back" on a computer without the locked drive's device key: the recovery code
/// is asked for.
pub(crate) fn ask_get_back(s: &mut DriveState, drive_id: &str, checkout: Option<String>) {
    if s.popup.is_none() {
        s.popups_opened += 1;
        s.popup.open(Popup::Encryption(Dialog::GetDriveBack {
            drive_id: drive_id.to_string(),
            checkout,
            typed: Zeroizing::new(String::new()),
            error: String::new(),
        }));
    }
}

/// The recovery code typed for a locked drive: checked as the drive's current code where this
/// computer knows it, then its key signs the token server's challenge ([`crate::archive`]).
extern "C" fn on_get_back_signed(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| {
        let Some(Popup::Encryption(Dialog::GetDriveBack {
            drive_id,
            checkout,
            typed,
            ..
        })) = s.popup.as_ref()
        else {
            return;
        };
        let drive_id = drive_id.clone();
        let checkout = checkout.clone();
        let known = crate::recovery_health::state_of(&s.settings.recovery.drives, &drive_id)
            .and_then(|state| state.recovery_key.clone());
        match current_code(known.as_deref(), &drive_id, typed) {
            Ok(code) => {
                s.popup.close();
                crate::archive::prove_start(
                    info,
                    app,
                    s,
                    &drive_id,
                    crate::archive::ProveWith::RecoveryCode(code),
                    checkout,
                );
            }
            Err(why) => {
                if let Some(Popup::Encryption(Dialog::GetDriveBack { error, .. })) =
                    s.popup.as_mut()
                {
                    *error = why;
                }
            }
        }
    })
}

/// "Lock down with the recovery code...": the dialog.
pub(crate) fn ask_recovery_lockdown(s: &mut DriveState, drive_id: &str) {
    if s.popup.is_none() {
        s.popups_opened += 1;
        s.popup.open(Popup::Encryption(Dialog::RecoveryLockdown {
            drive_id: drive_id.to_string(),
            typed: Zeroizing::new(String::new()),
            error: String::new(),
        }));
    }
}

extern "C" fn on_recovery_lockdown(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, app, s| {
        let Some(Popup::Encryption(Dialog::RecoveryLockdown {
            drive_id, typed, ..
        })) = s.popup.as_ref()
        else {
            return;
        };
        let drive_id = drive_id.clone();
        let code = RecoveryCode::parse(typed);
        let token_url = token_url_of(s, &drive_id);
        let (Some(code), Some(token_url)) = (code, token_url) else {
            if let Some(Popup::Encryption(Dialog::RecoveryLockdown { error, .. })) =
                s.popup.as_mut()
            {
                *error = t("azdrive-enc-lockdown-bad-code");
            }
            return;
        };
        s.popup.open(Popup::Encryption(Dialog::Busy {
            title: t("azdrive-enc-locking-title"),
            text: t("azdrive-enc-locking"),
        }));
        let job = EncryptionJob::RecoveryLockdown {
            drive_id,
            code,
            token_url,
            keyring: s.keyrings.user().clone(),
        };
        spawn(info, app, s, Job::Encryption(job));
    })
}

#[cfg(test)]
pub(crate) mod tests {
    /// The job run on the keyrings of a test (the process's map, an open gate).
    fn run_test(job: EncryptionJob) -> EncryptionOutcome {
        super::run(job, &crate::keyrings::test_keyrings())
    }

    use azul::sensor::NetworkKind;
    use azul_storage::{crypto::DriveKey, footprint::KeyEntry, trust::EncState};

    use super::*;

    /// An encrypted drive's search index (the plain text of its files) lives in the drive's own
    /// cache folder, beside its drive index - one folder per drive, gone with it - never in the
    /// cache the other drives share.
    #[test]
    fn an_encrypted_drives_search_index_lives_in_the_drives_own_cache_folder() {
        let cache = PathBuf::from("/cache/AzDrive/drive-index");
        let a = search_index_dir(Some(cache.clone()), "drive-a").expect("a folder");
        let b = search_index_dir(Some(cache.clone()), "drive-b").expect("a folder");
        assert!(a.starts_with(&cache) && a.ends_with("search"), "{}", a.display());
        assert_ne!(a, b);
        assert_eq!(a.parent().and_then(std::path::Path::parent), Some(cache.as_path()));
        assert_eq!(search_index_dir(None, "drive-a"), None, "no cache folder, no index");
    }

    /// This computer's copies of the drives' indexes (and the search indexes beside them) live
    /// in the run's cache folder - `--cache-dir`, else `<cache>/AzDrive` - so a test run keeps
    /// them in its own folder; a run without one (`--shot`) keeps them in memory.
    #[test]
    fn the_drive_index_copies_live_in_the_runs_cache_folder() {
        let cache = PathBuf::from("/run/cache");
        assert_eq!(drive_index_root_in(Some(&cache)), Some(cache.join("drive-index")));
        assert_eq!(drive_index_root_in(None), None);
    }

    #[test]
    fn a_drives_recovery_key_at_the_token_server_comes_from_its_recovery_code() {
        // The key a lockdown without a drive token is signed with: derived from the code on
        // the sheet (azlin-cloud-kit's RecoveryKey), the same wherever the code is typed.
        let code = RecoveryCode::from_bytes([0x5A; 16]);
        assert_eq!(
            recovery_key_of(&code, "d_1").public_base64(),
            "TZrvbj1nF30/6IIsz2wc36FCNEID9Pu4HUE9+wjQ7Wo="
        );
        let typed = RecoveryCode::parse(&code.to_text()).unwrap();
        assert_eq!(
            recovery_key_of(&typed, "d_1").public_base64(),
            recovery_key_of(&code, "d_1").public_base64(),
            "the code as typed back"
        );
        assert_ne!(
            recovery_key_of(&code, "d_2").public_base64(),
            recovery_key_of(&code, "d_1").public_base64()
        );
    }

    /// F12: a lockdown is cancelled, and a new code registered, only with the drive's CURRENT
    /// code - one that is no code, or another drive's or an old one, is refused here before
    /// anything is signed; a code this computer has no public key of goes to the server.
    #[test]
    fn only_the_drives_current_recovery_code_cancels_a_lockdown_or_signs_a_new_one() {
        let _words = crate::l10n::in_english();
        let code = RecoveryCode::from_bytes([0x5A; 16]);
        let old = RecoveryCode::from_bytes([0x11; 16]);
        let known = recovery_key_of(&code, "d_1").public_base64();
        let typed = code.to_text();
        let ok = current_code(Some(&known), "d_1", &typed).expect("the drive's code");
        assert_eq!(ok.as_bytes(), code.as_bytes());
        let lower = typed.to_lowercase();
        assert!(current_code(Some(&known), "d_1", &lower).is_ok(), "as people type it");
        let refused = current_code(Some(&known), "d_1", &old.to_text()).unwrap_err();
        assert!(refused.contains("not the current recovery code"), "{refused}");
        assert!(
            current_code(Some(&known), "d_2", &typed).is_err(),
            "the same code is another drive's key"
        );
        let refused = current_code(Some(&known), "d_1", "hello").unwrap_err();
        assert!(refused.contains("52 letters and digits"), "{refused}");
        assert!(
            current_code(None, "d_1", &old.to_text()).is_ok(),
            "no public key here: the token server checks the signature"
        );
    }

    /// "We always encrypt": a new Azlin drive gets its keys and its recovery sheet as it is
    /// made; a folder of this computer or another bucket does not.
    #[test]
    fn a_new_azlin_drive_is_encrypted_as_it_is_made() {
        use azul_storage::config::{DriveAuth, DriveEntry, DriveLocation};
        let azlin = DriveEntry {
            id: String::from("d_new"),
            name: String::from("Photos"),
            location: DriveLocation::S3 {
                endpoint: String::from("https://s3.example.test"),
                region: String::from("us-east-1"),
                bucket: String::from("d-new"),
                path_style: true,
                auth: DriveAuth::Azlin {
                    drive_id: String::from("d_new"),
                    account_url: String::new(),
                    encrypted: false,
                    key_id: None,
                },
            },
        };
        assert!(sets_up_encryption_at_creation(&azlin));
        let own_bucket = DriveEntry {
            location: DriveLocation::S3 {
                endpoint: String::from("https://s3.example.test"),
                region: String::from("us-east-1"),
                bucket: String::from("mine"),
                path_style: true,
                auth: DriveAuth::Keyring,
            },
            ..azlin.clone()
        };
        assert!(!sets_up_encryption_at_creation(&own_bucket));
        let code = RecoveryCode::from_bytes([0x5A; 16]);
        assert!(Sheet::new("d_new", code.to_text()).for_new_drive().new_drive);
        assert!(!Sheet::new("d_new", code.to_text()).new_drive);
    }

    /// Item 7: the recovery code is part of the purchase - shown as text to copy, the emergency
    /// kit, the four groups; a copy leaves the clipboard again; a drive whose sheet never passed
    /// is not used until a new code's sheet does.
    #[test]
    fn a_new_drives_sheet_is_the_purchases_and_the_drive_waits_for_it() {
        let _words = crate::l10n::in_english();
        let code = RecoveryCode::from_bytes([0x5A; 16]);
        let sheet = Sheet::new("d_new", code.to_text()).for_new_drive();
        assert_eq!(sheet.title(), "Recovery code of your new drive");
        assert_eq!(Sheet::new("d_new", code.to_text()).title(), "Recovery code");
        assert_eq!(sheet.copied_note(), "");
        let copied = Sheet {
            copied: true,
            ..Sheet::new("d_new", code.to_text())
        };
        assert!(copied.copied_note().contains("cleared in a minute"), "{}", copied.copied_note());
        let mut state = crate::recovery_health::RecoveryState::new("d_new");
        assert!(!setup_unfinished(None), "a drive without encryption");
        assert!(!setup_unfinished(Some(&state)), "no code made yet");
        state.code_made(100, None);
        assert!(setup_unfinished(Some(&state)), "a code made, never typed back");
        state.setup_verified(200);
        assert!(!setup_unfinished(Some(&state)));
    }

    #[test]
    fn a_new_drives_sheet_waits_for_another_open_dialog() {
        assert!(sheet_shows_now(None));
        assert!(sheet_shows_now(Some(&Popup::Encryption(Dialog::Busy {
            title: String::new(),
            text: String::new(),
        }))));
        assert!(!sheet_shows_now(Some(&Popup::Encryption(Dialog::Message {
            title: String::new(),
            text: String::new(),
        }))));
    }

    /// A drive picked up on a second computer was encrypted by the computer it was bought on:
    /// it is not set up again, that is said on the status line, and no failed set-up takes the
    /// place of an open dialog (the Add drive dialog the claim code was typed into).
    #[test]
    fn a_set_up_that_cannot_happen_never_replaces_an_open_dialog() {
        let add = Popup::AddDrive(crate::add_drive::AddDialog::new(1));
        let busy = Popup::Encryption(Dialog::Busy {
            title: String::new(),
            text: String::new(),
        });
        let failed = "azdrive-enc-err-no-index";
        assert!(!set_up_failure_shows_as_dialog(failed, Some(&add)), "the dialog stays");
        assert!(set_up_failure_shows_as_dialog(failed, None));
        assert!(set_up_failure_shows_as_dialog(failed, Some(&busy)), "the busy note gives way");
        assert!(!set_up_failure_shows_as_dialog(ENCRYPTED_ELSEWHERE, None));
        assert!(!set_up_failure_shows_as_dialog(ENCRYPTED_ELSEWHERE, Some(&busy)));
        let _words = crate::l10n::in_english();
        let said = t_args(ENCRYPTED_ELSEWHERE, &[("name", Arg::from("Photos"))]);
        assert!(said.starts_with("Photos was encrypted on"), "{said}");
        assert!(said.contains("recovery code"), "{said}");
    }

    #[test]
    fn a_rotations_sheet_offers_re_encryption_next() {
        let code = RecoveryCode::from_bytes([0x5A; 16]);
        assert!(!Sheet::new("d_1", code.to_text()).after_rotation);
        assert!(Sheet::new("d_1", code.to_text()).after_rotation().after_rotation);
    }

    #[test]
    fn the_recompression_pass_waits_for_a_network_that_costs_nothing() {
        let idle = PowerState {
            on_mains: true,
            idle_secs: RECOMPRESS_IDLE_SECS,
        };
        let on = |kind, metered, constrained| {
            recompress_allowed(
                idle,
                NetworkState {
                    kind,
                    connected: true,
                    metered,
                    constrained,
                    hotspot: false,
                },
                100,
            )
        };
        assert!(on(NetworkKind::Wired, false, false));
        assert!(!on(NetworkKind::Cellular, true, false), "a phone's hotspot");
        assert!(!on(NetworkKind::WiFi, false, true), "Low Data Mode");
        let busy = PowerState {
            on_mains: true,
            idle_secs: 0,
        };
        assert!(!recompress_allowed(busy, NetworkState::headless(), 100), "used a moment ago");
    }

    #[test]
    fn the_recompression_pass_waits_for_a_healthy_computer() {
        let idle = PowerState {
            on_mains: true,
            idle_secs: RECOMPRESS_IDLE_SECS,
        };
        assert!(recompress_allowed(idle, NetworkState::headless(), 100));
        assert!(recompress_allowed(idle, NetworkState::headless(), 85));
        assert!(
            !recompress_allowed(idle, NetworkState::headless(), 80),
            "on mains in Low Power Mode"
        );
        assert!(
            !recompress_allowed(idle, NetworkState::headless(), 70),
            "a hot computer"
        );
    }

    #[test]
    fn the_recompression_pass_waits_for_mains_power_and_five_idle_minutes() {
        let at = |on_mains, idle_secs| PowerState { on_mains, idle_secs }.is_idle_on_mains(RECOMPRESS_IDLE_SECS);
        assert!(at(true, 300));
        assert!(!at(true, 299), "used a moment ago");
        assert!(!at(false, 3_600), "on battery");
    }

    /// The groups of the code a sheet asks for, as the user types them in.
    fn type_groups(sheet: &mut Sheet, change: impl Fn(&str) -> String) {
        let groups: Vec<String> = sheet.code.split('-').map(str::to_string).collect();
        for (slot, group) in sheet.asked().into_iter().enumerate() {
            sheet.set_typed(slot, Zeroizing::new(change(&groups[group])));
        }
    }

    #[test]
    fn the_recovery_sheet_asks_for_four_different_groups_of_the_code() {
        let code = RecoveryCode::from_bytes([0x5A; 16]);
        for _ in 0..20 {
            let sheet = Sheet::new("d_1", code.to_text());
            let asked = sheet.asked();
            assert_eq!(asked.len(), SETUP_CHECKS, "four groups: {asked:?}");
            assert_eq!(SETUP_CHECKS, 4);
            assert!(asked.windows(2).all(|w| w[0] < w[1]), "different, in order: {asked:?}");
            assert!(asked.iter().all(|&group| group < 5), "groups of the code: {asked:?}");
        }
        let left_out: std::collections::HashSet<Vec<usize>> = (0..60)
            .map(|_| Sheet::new("d_1", code.to_text()).asked())
            .collect();
        assert!(left_out.len() > 1, "chosen at random: {left_out:?}");
    }

    /// Every text `dom` shows, in document order.
    fn texts_of(dom: &Dom) -> Vec<String> {
        let mut out: Vec<String> = dom
            .root
            .node_type
            .get_text()
            .into_option()
            .map(|t| t.as_str().to_string())
            .filter(|t| !t.is_empty())
            .into_iter()
            .collect();
        for child in dom.children.as_slice() {
            out.extend(texts_of(child));
        }
        out
    }

    /// AZ-K12: the sheet showed the code and asked for four of its groups on the same page, so the
    /// check was satisfied by copying and pasting from the screen - it proved that the boxes work,
    /// not that a copy of the code exists somewhere else. Now the check is a step of its own: the
    /// page that asks for the groups does not show the code, going back shows it again and wipes
    /// what was typed, and only the groups asked for, typed on that page, confirm.
    #[test]
    fn az_k12_the_page_that_asks_for_the_groups_does_not_show_the_code() {
        let _words = crate::l10n::in_english();
        let code = RecoveryCode::from_bytes([0x5A; 16]);
        let mut sheet = Sheet::new("d_1", code.to_text());
        assert!(!sheet.checking, "the first step shows the code");

        sheet.hide_code();
        assert!(sheet.checking);
        let texts = texts_of(&check_page(&sheet, &RefAny::new(0_u32)));
        assert!(!texts.is_empty(), "the page asks something");
        for group in sheet.code.split('-') {
            assert!(
                texts.iter().all(|text| !text.contains(group)),
                "group {group} of the code is on the page that checks it: {texts:?}"
            );
        }
        assert!(
            texts
                .iter()
                .any(|text| text.contains("check your copy") && text.contains("type groups")),
            "it asks for the groups from the user's copy: {texts:?}"
        );

        // What is typed there confirms; going back wipes it and shows the code again.
        type_groups(&mut sheet, str::to_lowercase);
        assert!(sheet.confirmed());
        sheet.show_code();
        assert!(!sheet.checking);
        assert!(
            !sheet.confirmed(),
            "back at the code, nothing is typed any more"
        );
        sheet.hide_code();
        assert!(!sheet.confirmed(), "and again hidden, the boxes are empty");
        sheet.error = String::from("not all");
        sheet.hide_code();
        assert!(sheet.error.is_empty(), "a step clears the last complaint");
    }

    #[test]
    fn the_recovery_sheet_takes_the_four_groups_as_people_type_them() {
        let code = RecoveryCode::from_bytes([0x5A; 16]);
        let mut sheet = Sheet::new("d_1", code.to_text());
        assert!(!sheet.confirmed(), "nothing typed");
        type_groups(&mut sheet, str::to_lowercase);
        assert!(sheet.confirmed());
        type_groups(&mut sheet, |g| format!(" {} ", g.replace('0', "O").replace('1', "l")));
        assert!(sheet.confirmed(), "O for 0, l for 1, spaces around");
    }

    #[test]
    fn the_signup_does_not_finish_until_all_four_groups_are_right() {
        let code = RecoveryCode::from_bytes([0x5A; 16]);
        let mut sheet = Sheet::new("d_1", code.to_text());
        type_groups(&mut sheet, str::to_string);
        assert!(sheet.confirmed());
        for slot in 0..SETUP_CHECKS {
            let mut wrong = Sheet::new("d_1", code.to_text());
            type_groups(&mut wrong, str::to_string);
            wrong.set_typed(slot, Zeroizing::new(String::from("WRONG")));
            assert!(!wrong.confirmed(), "group {slot} wrong");
            wrong.set_typed(slot, Zeroizing::new(String::new()));
            assert!(!wrong.confirmed(), "group {slot} empty");
        }
        // Neither its close box nor Escape takes the sheet away: the code shows only now.
        assert!(!Dialog::Sheet(Sheet::new("d_1", code.to_text())).may_close());
        assert!(Dialog::Message {
            title: String::new(),
            text: String::new()
        }
        .may_close());
    }

    #[test]
    fn the_recovery_sheets_window_has_no_close_box_and_escape_leaves_it_open() {
        // Escape is the dialog window's own (azul's Dialog closes its window before the app
        // hears of it): keeping the popup in close_popup is too late, only closedby="none"
        // keeps the window up.
        use azul::widgets::DialogClosedBy;
        let code = RecoveryCode::from_bytes([0x5A; 16]);
        let sheet = crate::Popup::Encryption(Dialog::Sheet(Sheet::new("d_1", code.to_text())));
        assert_eq!(crate::ui_dialogs::window_close(&sheet), (DialogClosedBy::None, false));
        let message = crate::Popup::Encryption(Dialog::Message {
            title: String::new(),
            text: String::new(),
        });
        assert_eq!(crate::ui_dialogs::window_close(&message), (DialogClosedBy::Auto, true));
    }

    #[test]
    fn with_the_drive_index_the_flows_are_offered() {
        assert!(offered());
    }

    /// C6 in AzDrive: a computer new to an encrypted drive lists a folder from the index's
    /// pack indexes and the chunks it needs (ranged reads), before any pack is read whole.
    #[test]
    fn a_new_computer_lists_an_encrypted_drive_before_reading_a_whole_pack() {
        use azul_storage::{
            crypto::DriveKey, encrypted::EncryptedDrive, meta::MemoryBucket, ListRequest,
        };
        let bucket = Arc::new(MemoryBucket::new());
        let key = DriveKey::generate().unwrap();
        // Another computer wrote the drive: five files, five packs of the index.
        let index = meta_provider(None)
            .open_index("d_lazy", bucket.clone(), &key)
            .unwrap();
        let writer = EncryptedDrive::new(bucket.clone() as Arc<dyn Drive>, key.clone(), index);
        for i in 0..5 {
            writer.put(&format!("docs/{i}.txt"), b"x").unwrap();
        }

        let before = bucket.whole_reads().len();
        let index = meta_provider(None)
            .open_index("d_lazy", bucket.clone(), &key)
            .unwrap();
        let drive = EncryptedDrive::new(bucket.clone() as Arc<dyn Drive>, key, index);
        let page = drive.list(&ListRequest::folder("docs/")).unwrap();
        assert_eq!(page.objects.len(), 6, "the folder's marker and five files");
        let packs_read = bucket.whole_reads()[before..]
            .iter()
            .filter(|key| key.ends_with(".pack"))
            .count();
        assert_eq!(packs_read, 0, "no pack read whole before the first listing");
        assert!(bucket.counts().range_reads > 0);
    }

    /// AZ-M4. The provider an Azlin drive's slot gets asks the drive's restore announcement (the
    /// token server's word, as the drive's last refresh answered it) when its index opens: the
    /// wiring that lets the index copy take an operator's restore once instead of refusing the
    /// restored drive as a rollback for good.
    #[test]
    fn az_m4_the_provider_of_a_slot_asks_the_restore_announcement_of_its_drive() {
        use azul_storage::{crypto::DriveKey, meta::MemoryBucket};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let asked = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&asked);
        let provider = restoring_provider(
            None,
            RestoreSource::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
                None
            }),
        );
        let bucket: Arc<dyn Drive> = Arc::new(MemoryBucket::new());
        let key = DriveKey::generate().unwrap();
        provider.open_index("d_restore", bucket, &key).unwrap();
        assert!(
            asked.load(Ordering::SeqCst) > 0,
            "the index asked where the drive's restore stands"
        );
    }

    /// X-DELTA-AZDRIVE-SYNC-3. A job that opens the index of the slot's drive on its own
    /// (migrate, recompress, rotate, re-encrypt, totals) took `index_provider()` - a provider made
    /// without the drive's restore source, so a drive the operator restored was refused to the job
    /// as a rollback for good while the slot took the announcement. It takes the slot's provider
    /// (`AutoEncrypted::provider`) and so asks the same source. RED not run: the old job built its
    /// provider with no source and asked nothing.
    #[test]
    fn x_delta_azdrive_sync_3_a_job_opens_the_drives_index_with_the_provider_of_its_slot() {
        use azul_storage::{crypto::DriveKey, keyring::MemoryKeyring, meta::MemoryBucket};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let asked = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&asked);
        let provider = restoring_provider(
            None,
            RestoreSource::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
                None
            }),
        );
        let bucket = Arc::new(MemoryBucket::new());
        let auto = wrap_with(
            Arc::new(MemoryKeyring::new()),
            Some(provider),
            DriveId::named("d_job"),
            bucket.clone(),
            EncryptionRecord::default(),
            SlotId::named("slot-1"),
            &crate::KeyRecords::default(),
        );
        let job = auto
            .provider()
            .expect("the provider the slot was made with");
        let key = DriveKey::generate().unwrap();
        job.open_index("d_job", bucket as Arc<dyn Drive>, &key)
            .unwrap();
        assert!(
            asked.load(Ordering::SeqCst) > 0,
            "the job's index asked where the drive's restore stands"
        );
        let none = wrap_with(
            Arc::new(MemoryKeyring::new()),
            None,
            DriveId::named("d_none"),
            Arc::new(MemoryBucket::new()),
            EncryptionRecord::default(),
            SlotId::named("slot-2"),
            &crate::KeyRecords::default(),
        );
        assert!(
            none.provider().is_none(),
            "a drive made without an index has none"
        );
    }

    /// AZ-M2. The reclaimer's round after a maintenance round is told in the log - in shadow mode
    /// what it would delete - or why it could not read the drive; no round, no line.
    #[test]
    fn az_m2_the_reclaimers_round_is_told_in_the_log_as_what_it_would_delete() {
        use azul_storage::meta::{ReclaimMode, ReclaimReport};

        assert_eq!(reclaim_marker("d1", None), None);
        let line =
            reclaim_marker("d1", Some(Ok(ReclaimReport::none(ReclaimMode::Shadow)))).unwrap();
        assert!(
            line.starts_with("AZDRIVE_RECLAIM d1 reclaim (shadow): would delete 0 objects"),
            "{line}"
        );
        let stopped = reclaim_marker("d1", Some(Err(String::from("no answer")))).unwrap();
        assert_eq!(stopped, "AZDRIVE_RECLAIM_STOPPED d1: no answer");
    }

    /// X-DELTA-AZDRIVE-SYNC-5 / -6. The owner reads the log to decide whether the reclaimer may be
    /// switched on: a drive over the budget says "too big to judge" and how big it is; a run that
    /// was configured to delete says what held it back; a round carries the digest of its
    /// candidates, whether the head listed again agrees, and the clean rounds so far.
    #[test]
    fn x_delta_azdrive_sync_5_the_log_line_says_too_big_to_judge_and_what_holds_the_switch_back() {
        use azul_storage::meta::{GoEvidence, Hold, NotYet, ReclaimMode, ReclaimReport};

        let mut big = ReclaimReport::too_big(ReclaimMode::Shadow, 700 << 20, 256 << 20);
        let line = reclaim_marker("d1", Some(Ok(big.clone()))).unwrap();
        assert!(
            line.starts_with("AZDRIVE_RECLAIM d1 reclaim (shadow)"),
            "{line}"
        );
        assert!(
            line.contains("700 MiB")
                && line.contains("256 MiB")
                && line.contains("too big to judge"),
            "{line}"
        );
        assert_eq!(
            big.stopped,
            Some(NotYet::TooBig {
                bytes: 700 << 20,
                budget: 256 << 20
            })
        );

        big.digest = String::from("0123456789abcdef0123456789abcdef");
        big.rederived = Some(true);
        big.evidence = Some(GoEvidence {
            clean_rounds: 3,
            days: 2,
            devices: 1,
            drive_devices: 2,
            ..GoEvidence::default()
        });
        big.held = Some(Hold::Rounds { have: 3, need: 7 });
        let line = reclaim_marker("d1", Some(Ok(big))).unwrap();
        for part in [
            "digest 0123456789abcdef",
            "agrees",
            "clean rounds 3 over 2 days by 1 of 2 devices",
            "held back: 3 clean rounds in a row, 7 wanted",
        ] {
            assert!(line.contains(part), "{part}: {line}");
        }
    }

    #[test]
    fn a_drive_index_is_maintained_once_every_six_hours_and_one_round_at_a_time() {
        let now = 1_760_000_000;
        assert!(maintenance_due(now, None, false), "never maintained from here");
        assert!(!maintenance_due(now, Some(now - 60), false), "a minute ago");
        assert!(!maintenance_due(now, Some(now - 6 * 3_600 + 1), false));
        assert!(maintenance_due(now, Some(now - 6 * 3_600), false), "six hours ago");
        assert!(!maintenance_due(now, None, true), "a round is running");
    }

    #[test]
    fn an_idle_rounds_maintenance_folds_the_drive_indexs_packs_into_one() {
        use azul_storage::{
            crypto::DriveKey, encrypted::EncryptedDrive, keyring::MemoryKeyring,
            meta::MemoryBucket, ListRequest,
        };
        let bucket: Arc<dyn Drive> = Arc::new(MemoryBucket::new());
        let keyring = MemoryKeyring::new();
        let key = DriveKey::generate().unwrap();
        device::store_drive_key(&keyring, "d_upkeep", &key).unwrap();
        let index = meta_provider(None)
            .open_index("d_upkeep", Arc::clone(&bucket), &key)
            .unwrap();
        let drive = EncryptedDrive::new(Arc::clone(&bucket), key, index);
        for i in 0..3 {
            drive.put(&format!("docs/{i}.txt"), b"x").unwrap();
        }
        let rules = Maintenance {
            compact_at_packs: 2,
            ..Maintenance::default()
        };
        let (done, _) =
            run_maintenance(&meta_provider(None), &bucket, &keyring, "d_upkeep", &rules)
                .unwrap()
                .expect("no other computer holds the lease");
        assert!(done.compacted);
        let page = drive.list(&ListRequest::folder("docs/")).unwrap();
        assert_eq!(page.objects.len(), 4, "the folder's marker and three files");

        // A computer without the drive's key maintains nothing.
        let stranger = MemoryKeyring::new();
        assert!(run_maintenance(&meta_provider(None), &bucket, &stranger, "d_upkeep", &rules).is_err());
    }

    /// The end of a maintenance round says what its repack did, in the fields the E2E pack
    /// proof reads.
    #[test]
    fn a_maintenance_rounds_end_says_what_its_repack_did() {
        let packs = PackUpkeep {
            recovered: 9,
            repack: azul_storage::packing::RepackReport {
                packs_read: 3,
                packs_written: 1,
                files_moved: 40,
                packs_emptied: 2,
                ..Default::default()
            },
            collected: 7,
        };
        assert_eq!(
            maintained_marker("d_upkeep", &packs),
            "AZDRIVE_MAINTAINED d_upkeep packs_read=3 packs_written=1 packs_emptied=2 \
             files_moved=40"
        );
    }

    /// After a transfer, each of its drives opened encrypted says what its reads of packs cost
    /// so far: a small file read back is one ranged GET of about its size, its pack not
    /// fetched whole. A drive that never opened encrypted (a folder here) says nothing.
    #[test]
    fn a_transfer_says_what_its_drives_reads_of_packs_cost() {
        use azul_storage::{crypto::DriveKey, keyring::MemoryKeyring, meta::MemoryBucket};
        let drive = "d_pack_reads";
        let bucket: Arc<dyn Drive> = Arc::new(MemoryBucket::new());
        let keyring = MemoryKeyring::new();
        device::store_drive_key(&keyring, drive, &DriveKey::generate().unwrap()).unwrap();
        let encrypted =
            open_encrypted(Arc::clone(&bucket), &keyring, drive, &meta_provider(None)).unwrap();
        let note = b"a small note, packed with the others. ".repeat(10);
        for i in 0..3 {
            encrypted.put(&format!("notes/{i}.txt"), &note).unwrap();
        }
        assert_eq!(
            pack_reads_lines(drive, "home"),
            vec![format!("AZDRIVE_PACK_READS {drive} ranged=0 whole=0 bytes=0")],
            "opened, nothing read yet"
        );

        assert_eq!(encrypted.get("notes/1.txt").unwrap(), note);
        let reads = pack_reads(drive).unwrap();
        assert_eq!((reads.ranged, reads.whole), (1, 0), "one ranged GET, no whole pack");
        assert!(reads.bytes > 0 && reads.bytes <= note.len() as u64 + 4096, "{reads:?}");
        assert_eq!(
            pack_reads_lines("home", drive),
            vec![format!(
                "AZDRIVE_PACK_READS {drive} ranged=1 whole=0 bytes={}",
                reads.bytes
            )]
        );
        assert!(pack_reads_lines("home", "home").is_empty());
    }

    /// AzDrive's encrypted drives pack their small files: a sync of a folder of notes sends a
    /// few packs, not one object (and one index commit) per note.
    #[test]
    fn azdrives_encrypted_drives_pack_small_files() {
        let packing = meta_provider(None).packing("d_any").expect("small files are packed");
        assert_eq!(packing.threshold, azul_storage::SMALL_FILE_BYTES);
        assert_eq!(packing.journal, None, "no cache folder: the journal in memory");
        let dir = std::env::temp_dir().join("azdrive-pack-provider");
        let with_cache = meta_provider(Some(dir.clone())).packing("d_any").unwrap();
        let journal = with_cache.journal.expect("beside the drive's index copy");
        assert!(journal.starts_with(&dir) && journal.ends_with("packs"), "{journal:?}");
    }

    /// A keyring whose prompt the user declined.
    struct Declined;

    impl KeyringStore for Declined {
        fn get(&self, _key: &str) -> Result<Option<String>, azul_storage::keyring::KeyringError> {
            Err(azul_storage::keyring::KeyringError::Denied)
        }
        fn set(&self, _key: &str, _secret: &str) -> Result<(), azul_storage::keyring::KeyringError> {
            Err(azul_storage::keyring::KeyringError::Denied)
        }
        fn delete(&self, _key: &str) -> Result<(), azul_storage::keyring::KeyringError> {
            Err(azul_storage::keyring::KeyringError::Denied)
        }
    }

    /// X-AR5b-2: "Restore as of" of a drive the keyring would not open used to read "could not
    /// tell" as "plain" and ask the token server to roll EVERY object of the bucket back. The
    /// drive is decided first and its state names what happens: open it first (the keyring
    /// refused, the bucket is reachable), or encrypt it first - an error either way, never the
    /// bucket's restore.
    #[test]
    fn x_ar5b_2_a_drive_the_keyring_will_not_open_is_not_restored_by_its_bucket() {
        use azul_storage::{local::LocalDrive, testing::TempDir};
        let dir = TempDir::new("restore-declined");
        std::fs::write(dir.path().join("a.txt"), b"plain").unwrap();
        let bucket: Arc<dyn Drive> = Arc::new(LocalDrive::new(dir.path().to_path_buf()));

        let declined = AutoEncrypted::new(Arc::clone(&bucket), "d_1", Arc::new(Declined), None);
        let said = restore_encrypted(&declined, 0).unwrap_err();
        assert!(said.contains("keyring"), "the keyring's refusal is said: {said}");
        assert_eq!(declined.state(), EncState::Undecided);
        let versions = versioned_bucket(&declined).err().expect("refused");
        assert!(versions.contains("keyring"), "{versions}");

        // A bucket with a file and no key anywhere: not encrypted, so nothing to restore from.
        let plain = AutoEncrypted::new(
            Arc::clone(&bucket),
            "d_2",
            Arc::new(azul_storage::keyring::MemoryKeyring::new()),
            None,
        );
        assert_eq!(
            restore_encrypted(&plain, 0),
            Err(String::from("azdrive-restore-encrypt-first"))
        );
        assert!(versioned_bucket(&plain).is_err(), "a plain drive keeps no versions");
        assert!(dir.path().join("a.txt").exists(), "and nothing was touched");
    }

    /// X-AR5b-12: the saved state of a pass. None saved is a new pass; one saved comes back whole
    /// (written through `durable::replace`, this user's only); one that cannot be parsed is an
    /// error and not "nothing saved" - the pass would redo, and send again, what it had done -
    /// and it is set aside whole so the next run starts anew.
    #[test]
    fn x_ar5b_12_a_damaged_state_file_is_an_error_and_is_set_aside_never_a_silent_restart() {
        use azul_storage::testing::TempDir;
        let dir = TempDir::new("job-state");
        let folder = dir.path().join("encryption");
        let file = folder.join("d_1.migration.json");
        let parse = |text: &str| MigrationState::from_json(text).ok();

        assert!(load_state(&file, parse).unwrap().is_none(), "no file: a new pass");

        let saved = MigrationState {
            moved: 3,
            ..MigrationState::default()
        };
        save_state(&file, &saved.to_json()).unwrap();
        assert_eq!(load_state(&file, parse).unwrap(), Some(saved));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "this user's only: {mode:o}");
        }
        let names: Vec<String> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["d_1.migration.json"], "no temporary file is left");

        std::fs::write(&file, "{ \"moved\": ").unwrap();
        let why = load_state(&file, parse).unwrap_err();
        assert!(why.contains("damaged") && why.contains("not started over it"), "{why}");
        assert!(!file.exists(), "set aside");
        let aside = folder.join("d_1.migration.json.damaged");
        assert_eq!(std::fs::read_to_string(&aside).unwrap(), "{ \"moved\": ");
        assert!(load_state(&file, parse).unwrap().is_none(), "the next run starts anew");

        // Not text at all is damaged too.
        std::fs::write(&file, [0xff, 0xfe, 0x00]).unwrap();
        assert!(load_state(&file, parse).unwrap_err().contains("damaged"));
    }

    /// X-AR5b-12, through the job: a migration whose saved state is damaged stops with the error
    /// before it opens the drive - it does not move the files all over again.
    #[test]
    fn x_ar5b_12_a_migration_with_a_damaged_state_stops_before_it_touches_the_drive() {
        use azul_storage::{keyring::MemoryKeyring, meta::MemoryBucket, testing::TempDir};
        let dir = TempDir::new("job-state-run");
        let file = dir.path().join("encryption").join("d_1.migration.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "not json at all").unwrap();
        let auto = Arc::new(AutoEncrypted::new(
            Arc::new(MemoryBucket::new()),
            "d_1",
            Arc::new(MemoryKeyring::new()),
            None,
        ));
        let outcome = run_test(EncryptionJob::Migrate {
            drive_id: String::from("d_1"),
            auto,
            state_file: file.clone(),
        });
        match outcome {
            EncryptionOutcome::Migrated { result: Err(why), .. } => {
                assert!(why.contains("damaged"), "{why}")
            }
            _ => panic!("a damaged state is an error"),
        }
        assert!(!file.exists(), "set aside");
    }

    /// AZ-K9: a drive whose encryption was stopped - a kill during the sheet, or during the move -
    /// left plaintext files in the bucket and nothing started the move again. It is due when the
    /// settings' mark says the files still have to move, or the journal of the move is unfinished;
    /// a drive that was made encrypted (no mark, no journal) and one whose move ended (no mark, a
    /// finished journal) have nothing to move.
    #[test]
    fn az_k9_a_stopped_move_is_due_by_its_mark_or_its_unfinished_journal() {
        let unfinished = MigrationState::default();
        let finished = MigrationState {
            done: true,
            ..MigrationState::default()
        };
        assert!(!move_is_due(false, None), "a drive made encrypted");
        assert!(
            move_is_due(true, None),
            "stopped before the journal had a line"
        );
        assert!(
            move_is_due(false, Some(&unfinished)),
            "stopped during the move"
        );
        assert!(!move_is_due(false, Some(&finished)), "the move ended");
        assert!(
            move_is_due(true, Some(&finished)),
            "ended, but the mark is not cleared yet: the move runs once more and clears it"
        );
    }

    /// An index provider with an index in memory, the stand-in for the drive's repository.
    struct MemoryProvider;

    impl IndexProvider for MemoryProvider {
        fn open_index(
            &self,
            _drive: &str,
            _bucket: Arc<dyn Drive>,
            _drive_key: &azul_storage::crypto::DriveKey,
        ) -> Result<Arc<dyn azul_storage::encrypted::NameIndex>, azul_storage::DriveError> {
            Ok(Arc::new(azul_storage::encrypted::MemoryIndex::new()))
        }
    }

    /// A bucket that takes everything but the delete of a key file: it answers an error.
    struct KeepsKeyFiles(Arc<azul_storage::meta::MemoryBucket>);

    impl Drive for KeepsKeyFiles {
        fn list(
            &self,
            request: &azul_storage::ListRequest,
        ) -> Result<azul_storage::ListPage, azul_storage::DriveError> {
            self.0.list(request)
        }
        fn get(&self, key: &str) -> Result<Vec<u8>, azul_storage::DriveError> {
            self.0.get(key)
        }
        fn get_range(
            &self,
            key: &str,
            range: azul_storage::ByteRange,
        ) -> Result<Vec<u8>, azul_storage::DriveError> {
            self.0.get_range(key, range)
        }
        fn put(&self, key: &str, bytes: &[u8]) -> Result<(), azul_storage::DriveError> {
            self.0.put(key, bytes)
        }
        fn delete(&self, _key: &str) -> Result<(), azul_storage::DriveError> {
            Err(azul_storage::DriveError::Transport(String::from(
                "the connection was cut",
            )))
        }
        fn head(&self, key: &str) -> Result<azul_storage::ObjectInfo, azul_storage::DriveError> {
            self.0.head(key)
        }
        fn put_if(
            &self,
            key: &str,
            bytes: &[u8],
            condition: &azul_storage::Precondition,
        ) -> Result<Option<String>, azul_storage::DriveError> {
            self.0.put_if(key, bytes, condition)
        }
    }

    /// X-AR5b-9: AzDrive's join takes the drive key from the join code and keeps it, whether or
    /// not the code's one-time key file can be deleted; when it cannot, the answer is still a
    /// join, and the reason comes back beside it for the dialog that says the code is live. A
    /// damaged key id or seal is a refusal and nothing is kept.
    #[test]
    fn x_ar5b_9_a_join_whose_invite_cannot_be_deleted_is_a_join_with_the_word_beside_it() {
        use azul_storage::{
            crypto::device,
            keyring::{KeyringStore, MemoryKeyring},
            meta::MemoryBucket,
        };
        let kdf = RecoveryKdf::with_cost(64, 1, 1).unwrap();
        let bucket = Arc::new(MemoryBucket::new());
        let (key, _code) =
            device::setup_new_drive(bucket.as_ref(), &MemoryKeyring::new(), "d_az", kdf).unwrap();
        let invite = invited(bucket.as_ref(), "d_az", &key);
        let seal = device::invite_text(&invite).to_string();
        let key_id = key.id().to_hex();
        let provider: Option<Arc<dyn IndexProvider>> = Some(Arc::new(MemoryProvider));
        let drive_over = |bucket: Arc<dyn Drive>, keyring: &Arc<dyn KeyringStore>| {
            wrap_with(
                Arc::clone(keyring),
                provider.clone(),
                DriveId::named("d_az"),
                bucket,
                EncryptionRecord::default(),
                SlotId::named("slot-1"),
                &crate::KeyRecords::default(),
            )
        };

        // A damaged seal, or a key id that is no id: refused, nothing kept, no word.
        let keyring: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
        let auto = drive_over(bucket.clone(), &keyring);
        assert_eq!(
            adopt_join_key_with(keyring.as_ref(), &auto, "not hex", Some(&key_id)),
            (Err(String::from("azdrive-invite-seal-damaged")), None)
        );
        assert_eq!(
            adopt_join_key_with(keyring.as_ref(), &auto, &seal, Some("not a key id")),
            (Err(String::from("azdrive-invite-seal-damaged")), None)
        );
        assert_eq!(
            device::load_drive_key(keyring.as_ref(), "d_az").unwrap(),
            None
        );

        // A bucket that cannot delete the key file: joined, the key kept, the reason beside it.
        let auto = drive_over(Arc::new(KeepsKeyFiles(bucket.clone())), &keyring);
        let (result, left) = adopt_join_key_with(keyring.as_ref(), &auto, &seal, Some(&key_id));
        assert_eq!(result, Ok(()));
        assert!(left.is_some_and(|why| why.contains("connection was cut")));
        assert_eq!(
            device::load_drive_key(keyring.as_ref(), "d_az").unwrap(),
            Some(key.clone())
        );

        // A bucket that deletes: joined, no word. (A second device; the first one's file stays.)
        let second: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
        let auto = drive_over(bucket.clone(), &second);
        assert_eq!(
            adopt_join_key_with(second.as_ref(), &auto, &seal, Some(&key_id)),
            (Ok(()), None)
        );
        assert_eq!(
            device::load_drive_key(second.as_ref(), "d_az").unwrap(),
            Some(key)
        );
    }

    /// X-AR6-26802cb54-1: the glue around AutoEncrypted. A drive that opens encrypted puts its slot's
    /// id and its key's id in the queue the UI thread writes into the drives file (once per
    /// opening), a drive that does not queues nothing, and the drives file's record is what the
    /// drive is told - recorded as encrypted, it is locked without its key, never plain.
    #[test]
    fn x_ar6_26802cb54_1_the_key_id_of_an_encrypted_drive_is_queued_for_the_drives_file() {
        use azul_storage::{
            crypto::device,
            keyring::{KeyringStore, MemoryKeyring},
            meta::MemoryBucket,
        };
        let keyring: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
        let bucket = Arc::new(MemoryBucket::new());
        let kdf = RecoveryKdf::with_cost(64, 1, 1).unwrap();
        let (key, _code) =
            device::setup_new_drive(bucket.as_ref(), keyring.as_ref(), "d_az", kdf).unwrap();
        let provider: Option<Arc<dyn IndexProvider>> = Some(Arc::new(MemoryProvider));

        let records = crate::KeyRecords::default();
        let auto = wrap_with(
            Arc::clone(&keyring),
            provider.clone(),
            DriveId::named("d_az"),
            bucket.clone(),
            EncryptionRecord::default(),
            SlotId::named("slot-1"),
            &records,
        );
        assert!(
            records.lock().unwrap().is_empty(),
            "nothing is queued before the first call"
        );
        assert!(matches!(auto.decide(), Ok(EncState::Encrypted { .. })));
        {
            let queued = records.lock().unwrap();
            assert_eq!(queued.len(), 1, "once per opening");
            assert_eq!(
                queued[0].drive_id, "slot-1",
                "the slot's id, not the Azlin drive's"
            );
            assert_eq!(queued[0].key_id, key.id().to_hex());
        }
        auto.reopen();
        auto.decide().unwrap();
        assert_eq!(
            records.lock().unwrap().len(),
            2,
            "told again when it opens again"
        );

        // A drive recorded as encrypted, on a device with no key: locked, nothing queued.
        let locked_records = crate::KeyRecords::default();
        let locked = wrap_with(
            Arc::new(MemoryKeyring::new()),
            provider.clone(),
            DriveId::named("d_az"),
            bucket.clone(),
            EncryptionRecord {
                encrypted: true,
                key_id: Some(key.id().to_hex()),
            },
            SlotId::named("slot-1"),
            &locked_records,
        );
        assert!(matches!(
            locked.decide(),
            Err(azul_storage::DriveError::Locked { .. })
        ));
        assert!(locked_records.lock().unwrap().is_empty());

        // A drive that is not encrypted queues nothing either.
        let plain_records = crate::KeyRecords::default();
        let plain = wrap_with(
            Arc::new(MemoryKeyring::new()),
            provider,
            DriveId::named("d_new"),
            Arc::new(MemoryBucket::new()),
            EncryptionRecord::default(),
            SlotId::named("slot-2"),
            &plain_records,
        );
        assert!(matches!(plain.decide(), Ok(EncState::Unencrypted(_))));
        assert!(plain_records.lock().unwrap().is_empty());
    }

    /// X-AR6-26802cb54-1: the UI thread's half of the same glue. What the worker threads queued
    /// reaches the slot and the drives file - for the drive it names and no other -; a drive that
    /// is gone from the slots, or recorded with that key already, changes and writes nothing; a
    /// new key (a rotation) is written over the old; and a drives file that refuses the write is
    /// named with its drive for the window to say, the slot having the record all the same (the
    /// drive is not opened as a plain one meanwhile).
    #[test]
    fn x_ar6_26802cb54_1_a_queued_key_id_reaches_the_slot_and_the_drives_file() {
        use azul_storage::{
            config::{DriveAuth, DriveEntry, DriveLocation, DrivesFile},
            testing::TempDir,
        };
        let azlin = |slot: &str| DriveEntry {
            id: slot.to_string(),
            name: format!("Drive {slot}"),
            location: DriveLocation::S3 {
                endpoint: String::from("https://s3.example.test"),
                region: String::from("us-east-1"),
                bucket: slot.to_string(),
                path_style: true,
                auth: DriveAuth::Azlin {
                    drive_id: format!("d_{slot}"),
                    account_url: String::new(),
                    encrypted: false,
                    key_id: None,
                },
            },
        };
        let recorded = |entry: &DriveEntry| entry.encryption_record().unwrap();
        let encrypted_with = |key: &str| EncryptionRecord {
            encrypted: true,
            key_id: Some(key.to_string()),
        };
        let dir = TempDir::new("key-records");
        let file = dir.path().join("drives.json");
        DrivesFile::update(&file, |drives| {
            drives.add(azlin("slot-1"));
            drives.add(azlin("slot-2"));
        })
        .unwrap();
        let mut slots = vec![
            crate::Slot::new(azlin("slot-1")),
            crate::Slot::new(azlin("slot-2")),
        ];
        let queue = crate::KeyRecords::default();
        let queued = |slot: &str, key: &str| {
            queue.lock().unwrap().push(crate::KeyRecord {
                drive_id: slot.to_string(),
                key_id: key.to_string(),
            });
        };
        let first = "11".repeat(16);
        let second = "22".repeat(16);

        // The drive it names gets it, in its slot and in the file; the other one does not; a
        // record for a drive that is not there (removed meanwhile) is dropped.
        queued("slot-1", &first);
        queued("slot-gone", &first);
        assert!(crate::write_key_records(&mut slots, &queue, Some(&file)).is_empty());
        assert!(queue.lock().unwrap().is_empty(), "the queue is emptied");
        let written = DrivesFile::load(&file).unwrap();
        assert_eq!(recorded(&slots[0].entry), encrypted_with(&first));
        assert_eq!(
            recorded(written.get("slot-1").unwrap()),
            encrypted_with(&first)
        );
        assert_eq!(recorded(&slots[1].entry), EncryptionRecord::default());
        assert_eq!(
            recorded(written.get("slot-2").unwrap()),
            EncryptionRecord::default()
        );
        assert!(written.get("slot-gone").is_none());

        // Told again with the same key (the drive opened again): nothing to write, so a file that
        // would refuse the write is not even asked.
        let refusing = file.join("not-a-folder").join("drives.json");
        queued("slot-1", &first);
        assert!(crate::write_key_records(&mut slots, &queue, Some(&refusing)).is_empty());

        // A new key (a rotation) is written over the old one.
        queued("slot-1", &second);
        assert!(crate::write_key_records(&mut slots, &queue, Some(&file)).is_empty());
        let written = DrivesFile::load(&file).unwrap();
        assert_eq!(recorded(&slots[0].entry), encrypted_with(&second));
        assert_eq!(
            recorded(written.get("slot-1").unwrap()),
            encrypted_with(&second)
        );

        // A file that refuses the write: named with the drive, the slot has the key all the same,
        // the real file was not touched.
        queued("slot-2", &first);
        let refused = crate::write_key_records(&mut slots, &queue, Some(&refusing));
        assert_eq!(refused.len(), 1, "{refused:?}");
        assert_eq!(refused[0].0, "Drive slot-2");
        assert!(!refused[0].1.is_empty());
        assert_eq!(recorded(&slots[1].entry), encrypted_with(&first));
        assert_eq!(
            recorded(DrivesFile::load(&file).unwrap().get("slot-2").unwrap()),
            EncryptionRecord::default()
        );

        // No drives file (a run without a configuration folder): the slots only.
        queued("slot-1", &first);
        assert!(crate::write_key_records(&mut slots, &queue, None).is_empty());
        assert_eq!(recorded(&slots[0].entry), encrypted_with(&first));
    }

    // ==== X-DELTA-AZDRIVE-KEYS-29: a pass of the keys before is not the next pass ====

    /// A pass that stopped under the keys before has a cut-off and a cursor of other files. After a
    /// second rotation the next pass took it up, skipped the files at or before the cursor, and
    /// ended; the weekly reminder to re-encrypt stopped with it.
    #[test]
    fn x_delta_azdrive_keys_29_a_pass_of_the_keys_before_is_not_taken_up_by_the_next_one() {
        let mut stopped = ReencryptState::new(1_000);
        stopped.cursor = Some(String::from("photos/m.jpg"));
        stopped.done = 40;
        // a second rotation ended at 2_000: the state is of the keys before
        assert!(current_pass(Some(stopped.clone()), 2_000).is_none());
        // the same state under the keys it was made for: taken up where it stopped
        assert_eq!(
            current_pass(Some(stopped.clone()), 1_000),
            Some(stopped.clone())
        );
        assert_eq!(
            current_pass(Some(stopped.clone()), 900),
            Some(stopped.clone())
        );
        // a pass of unknown age is taken as it is; no state is no state
        assert_eq!(current_pass(Some(stopped.clone()), 0), Some(stopped));
        assert!(current_pass(None, 5).is_none());
    }

    // ==== X-DELTA-AZDRIVE-KEYS-2, -8: the proof of a removal is taken back at removal time ====

    const KEYS_DRIVE: &str = "d_k2";

    /// The recovery record of a drive whose code was typed back right and is registered.
    struct CheckedCode;

    impl azul_storage::crypto::keystate::RecoveryRecord for CheckedCode {
        fn code_checked(&self) -> Read<u64> {
            Read::Found(1_000)
        }
        fn code_registered(&self) -> Read<bool> {
            Read::Found(true)
        }
    }

    fn a_checked_code() -> TokenFacts {
        TokenFacts::of(&CheckedCode)
    }

    /// The drive's own vault in a test: what it says of the months.
    struct Months(Result<bool, String>);

    impl PaidMonths for Months {
        fn held_elsewhere(&self, _drive: &str) -> Read<bool> {
            match &self.0 {
                Ok(elsewhere) => Read::Found(*elsewhere),
                Err(why) => Read::Failed(why.clone()),
            }
        }
    }

    fn no_places() -> crate::footprint::Places {
        crate::footprint::Places {
            drives_file: None,
            spots: Vec::new(),
            open_copies: azul_storage::scratch::Scratch::tagged_under(
                std::path::Path::new("/nonexistent/azdrive-scratch"),
                "open",
                KEYS_DRIVE,
            ),
        }
    }

    /// The keyring of a device whose rotation stopped after the index was sealed under K2: the
    /// drive key is K1, `drive-key-previous` K1, `drive-key-next` K2, and a member key.
    fn keyring_of_a_stopped_rotation() -> (azul_storage::keyring::MemoryKeyring, DriveKey, DriveKey)
    {
        let keyring = azul_storage::keyring::MemoryKeyring::new();
        let (k1, k2) = (DriveKey::generate().unwrap(), DriveKey::generate().unwrap());
        device::store_drive_key(&keyring, KEYS_DRIVE, &k1).unwrap();
        let (previous, next) = device::rotation_key_entries(KEYS_DRIVE);
        drop(device::stash(&keyring, &previous, &k1).unwrap());
        drop(device::stash(&keyring, &next, &k2).unwrap());
        device::member_secret(&keyring, KEYS_DRIVE).unwrap();
        (keyring, k1, k2)
    }

    /// X-DELTA-AZDRIVE-KEYS-2: the proof was a flag in the settings; after a rotation that
    /// stopped (the index sealed under K2, the keyring's drive key K1) "Remove drive" deleted
    /// DriveKey, RotationPrevious, RotationNext and the member key of a drive that still held its
    /// data, and the code on paper opened K1, which opens no index. The removal asks the keyring
    /// when it runs, and a key change that is unfinished keeps every key.
    #[test]
    fn x_delta_azdrive_keys_2_a_removal_after_a_stopped_rotation_keeps_every_key() {
        let (keyring, k1, k2) = keyring_of_a_stopped_rotation();
        let report = forget_job(
            &keyring,
            KEYS_DRIVE,
            &no_places(),
            true,
            a_checked_code(),
            None,
        );
        assert!(report.complete());
        let kept: Vec<String> = report.kept().iter().map(|k| k.what.clone()).collect();
        for entry in [
            KeyEntry::DriveKey,
            KeyEntry::RotationPrevious,
            KeyEntry::RotationNext,
            KeyEntry::MemberKey,
        ] {
            assert!(
                kept.contains(&entry.name(KEYS_DRIVE)),
                "{entry:?} stays: {kept:?}"
            );
        }
        assert_eq!(
            device::load_drive_key(&keyring, KEYS_DRIVE).unwrap(),
            Some(k1)
        );
        let (_, next) = device::rotation_key_entries(KEYS_DRIVE);
        assert_eq!(
            device::held(&keyring, &next).unwrap().map(|(key, _)| key),
            Some(k2),
            "the one copy of K2 is still in the keyring"
        );
    }

    /// X-DELTA-AZDRIVE-KEYS-2: the same removal after a rotation that FINISHED (the keyring's new
    /// key is the drive key; the leftovers of its cleanup are no key change under way) takes
    /// everything off, as before.
    #[test]
    fn x_delta_azdrive_keys_2_a_finished_rotations_leftovers_do_not_stop_a_removal() {
        let keyring = azul_storage::keyring::MemoryKeyring::new();
        let k2 = DriveKey::generate().unwrap();
        device::store_drive_key(&keyring, KEYS_DRIVE, &k2).unwrap();
        drop(device::stash(&keyring, &device::rotation_key_entries(KEYS_DRIVE).1, &k2).unwrap());
        let report = forget_job(
            &keyring,
            KEYS_DRIVE,
            &no_places(),
            true,
            a_checked_code(),
            None,
        );
        assert!(report.complete());
        assert!(report.kept().is_empty(), "{:?}", report.kept());
        assert_eq!(device::load_drive_key(&keyring, KEYS_DRIVE).unwrap(), None);
        assert!(!rotation::unfinished(&keyring, KEYS_DRIVE).unwrap());
    }

    /// [`MemoryProvider`] whose rekey takes (the stand-in for a repository that can be sealed under a
    /// new drive key): what a rotation needs of its provider.
    struct RekeyingProvider;

    impl IndexProvider for RekeyingProvider {
        fn open_index(
            &self,
            drive: &str,
            bucket: Arc<dyn Drive>,
            drive_key: &azul_storage::crypto::DriveKey,
        ) -> Result<Arc<dyn azul_storage::encrypted::NameIndex>, azul_storage::DriveError> {
            MemoryProvider.open_index(drive, bucket, drive_key)
        }

        fn rekey(
            &self,
            _drive: &str,
            _bucket: Arc<dyn Drive>,
            _old: &azul_storage::crypto::DriveKey,
            _new: &azul_storage::crypto::DriveKey,
        ) -> Result<(), azul_storage::DriveError> {
            Ok(())
        }
    }

    /// A key change as the app runs it: asked (the key permit), then done.
    fn rotate_asked(
        bucket: Arc<dyn Drive>,
        keyring: &dyn KeyringStore,
        drive: &str,
        provider: &dyn IndexProvider,
        kdf: RecoveryKdf,
    ) -> Result<azul_storage::rotation::Rotated, azul_storage::DriveError> {
        let rotation = rotation::ask(bucket.as_ref(), keyring, drive)?;
        rotation::rotate(rotation.permit(), bucket, keyring, drive, provider, kdf)
    }

    /// A bucket that refuses every write of one key: the network went exactly there.
    struct RefusesWritesOf(Arc<azul_storage::meta::MemoryBucket>, &'static str);

    impl Drive for RefusesWritesOf {
        fn list(
            &self,
            request: &azul_storage::ListRequest,
        ) -> Result<azul_storage::ListPage, azul_storage::DriveError> {
            self.0.list(request)
        }
        fn get(&self, key: &str) -> Result<Vec<u8>, azul_storage::DriveError> {
            self.0.get(key)
        }
        fn get_range(
            &self,
            key: &str,
            range: azul_storage::ByteRange,
        ) -> Result<Vec<u8>, azul_storage::DriveError> {
            self.0.get_range(key, range)
        }
        fn put(&self, key: &str, bytes: &[u8]) -> Result<(), azul_storage::DriveError> {
            if key == self.1 {
                return Err(azul_storage::DriveError::Transport(String::from(
                    "the connection was cut",
                )));
            }
            self.0.put(key, bytes)
        }
        fn delete(&self, key: &str) -> Result<(), azul_storage::DriveError> {
            self.0.delete(key)
        }
        fn head(&self, key: &str) -> Result<azul_storage::ObjectInfo, azul_storage::DriveError> {
            self.0.head(key)
        }
        fn put_if(
            &self,
            key: &str,
            bytes: &[u8],
            condition: &azul_storage::Precondition,
        ) -> Result<Option<String>, azul_storage::DriveError> {
            if key == self.1 {
                return Err(azul_storage::DriveError::Transport(String::from(
                    "the connection was cut",
                )));
            }
            self.0.put_if(key, bytes, condition)
        }
    }

    /// A keyring that refuses to write one entry once armed (a prompt answered "No").
    struct RefusesOneEntry {
        inner: azul_storage::keyring::MemoryKeyring,
        entry: String,
        armed: std::sync::atomic::AtomicBool,
    }

    impl KeyringStore for RefusesOneEntry {
        fn get(&self, key: &str) -> Result<Option<String>, azul_storage::keyring::KeyringError> {
            self.inner.get(key)
        }
        fn set(&self, key: &str, secret: &str) -> Result<(), azul_storage::keyring::KeyringError> {
            if key == self.entry && self.armed.load(Ordering::SeqCst) {
                return Err(azul_storage::keyring::KeyringError::Denied);
            }
            self.inner.set(key, secret)
        }
        fn delete(&self, key: &str) -> Result<(), azul_storage::keyring::KeyringError> {
            self.inner.delete(key)
        }
    }

    /// What a removal with a perfect proof kept, by entry.
    fn kept_by_a_removal(
        keyring: &dyn KeyringStore,
        months: Option<&dyn PaidMonths>,
    ) -> Vec<String> {
        let report = forget_job(
            keyring,
            KEYS_DRIVE,
            &no_places(),
            true,
            a_checked_code(),
            months,
        );
        assert!(report.complete());
        report.kept().iter().map(|k| k.what.clone()).collect()
    }

    /// X-DELTA-STRUCT-KEYSTATE-1 (reopens X-DELTA-AZDRIVE-KEYS-2): "Remove drive" after a rotation that
    /// stopped AFTER its Members step. The keyring's drive key IS the new key (and `drive-key-next`
    /// holds it too), `drive-key-previous` is still there, the index is sealed under K2, the recovery
    /// wrap still seals K1: the guard compared the two entries, found them equal and called the rotation
    /// finished, and the removal with a code that was checked before erased the only copy of K2. The
    /// rotation here is the real `rotate`, whose recovery wrap is refused by the bucket.
    #[test]
    fn x_delta_struct_keystate_1_a_removal_after_a_rotation_past_its_members_step_keeps_every_key()
    {
        use azul_storage::{
            crypto::keys::RECOVERY_KEY_FILE, keyring::MemoryKeyring, meta::MemoryBucket,
        };
        let kdf = RecoveryKdf::with_cost(64, 1, 1).unwrap();
        let bucket = Arc::new(MemoryBucket::new());
        let keyring = MemoryKeyring::new();
        let (k1, _code) =
            device::setup_new_drive(bucket.as_ref(), &keyring, KEYS_DRIVE, kdf.clone()).unwrap();
        let refusing: Arc<dyn Drive> =
            Arc::new(RefusesWritesOf(Arc::clone(&bucket), RECOVERY_KEY_FILE));
        let stopped = rotate_asked(
            refusing,
            &keyring,
            KEYS_DRIVE,
            &RekeyingProvider,
            kdf.clone(),
        );
        assert!(
            stopped.is_err(),
            "the recovery wrap is the step that is refused"
        );

        // The keyring a stopped rotation leaves: K2 is the drive key and the next key, K1 the previous.
        let (previous_entry, next_entry) = device::rotation_key_entries(KEYS_DRIVE);
        let k2 = device::load_drive_key(&keyring, KEYS_DRIVE)
            .unwrap()
            .unwrap();
        assert_ne!(k2, k1);
        let held = |entry: &str| device::held(&keyring, entry).unwrap().map(|(key, _)| key);
        assert_eq!(held(&next_entry), Some(k2.clone()));
        assert_eq!(held(&previous_entry), Some(k1));
        assert!(rotation::unfinished(&keyring, KEYS_DRIVE).unwrap());

        let kept = kept_by_a_removal(&keyring, None);
        for entry in [
            KeyEntry::DriveKey,
            KeyEntry::RotationPrevious,
            KeyEntry::RotationNext,
            KeyEntry::MemberKey,
        ] {
            assert!(
                kept.contains(&entry.name(KEYS_DRIVE)),
                "{entry:?} stays: {kept:?}"
            );
        }
        assert_eq!(
            device::load_drive_key(&keyring, KEYS_DRIVE).unwrap(),
            Some(k2.clone()),
            "the only copy of the key the index is sealed under"
        );
    }

    /// The same keyring as an ORDINARY OPEN makes it: the rotation stopped when the keyring refused
    /// the drive key (the member wrap of the new key was in the bucket already), and the next open's
    /// `catch_up` brought the new key in as the drive key. `drive-key-previous` is there, the new key
    /// is the drive key and the next key: the removal keeps every key (second-round review, KEYS2).
    #[test]
    fn x_delta_struct_keystate_1_a_removal_after_an_ordinary_open_of_a_stopped_rotation_keeps_every_key(
    ) {
        use azul_storage::{keyring::MemoryKeyring, meta::MemoryBucket};
        let kdf = RecoveryKdf::with_cost(64, 1, 1).unwrap();
        let bucket = Arc::new(MemoryBucket::new());
        let keyring = RefusesOneEntry {
            inner: MemoryKeyring::new(),
            entry: device::drive_key_entry(KEYS_DRIVE),
            armed: std::sync::atomic::AtomicBool::new(false),
        };
        let (k1, _code) =
            device::setup_new_drive(bucket.as_ref(), &keyring, KEYS_DRIVE, kdf.clone()).unwrap();
        // From here the keyring refuses to make the new key the drive key.
        keyring.armed.store(true, Ordering::SeqCst);
        let arc_bucket: Arc<dyn Drive> = bucket.clone();
        assert!(rotate_asked(arc_bucket, &keyring, KEYS_DRIVE, &RekeyingProvider, kdf).is_err());
        keyring.armed.store(false, Ordering::SeqCst);
        assert_eq!(
            device::load_drive_key(&keyring, KEYS_DRIVE).unwrap(),
            Some(k1.clone()),
            "stopped before the drive key changed"
        );

        // An ordinary open.
        let (k2, before) = device::catch_up(bucket.as_ref(), &keyring, KEYS_DRIVE)
            .unwrap()
            .expect("the member wrap of the new key brings it in");
        assert_eq!(before, k1);
        assert_ne!(k2, k1);
        assert!(rotation::unfinished(&keyring, KEYS_DRIVE).unwrap());

        let kept = kept_by_a_removal(&keyring, None);
        for entry in [
            KeyEntry::DriveKey,
            KeyEntry::RotationPrevious,
            KeyEntry::RotationNext,
            KeyEntry::MemberKey,
        ] {
            assert!(
                kept.contains(&entry.name(KEYS_DRIVE)),
                "{entry:?} stays: {kept:?}"
            );
        }
        assert_eq!(
            device::load_drive_key(&keyring, KEYS_DRIVE).unwrap(),
            Some(k2),
            "the only copy of the new key"
        );
    }

    /// The control: a rotation that RAN TO THE END (it deletes both of its entries itself) leaves a
    /// removal with a checked code to take every key.
    #[test]
    fn x_delta_struct_keystate_1_a_removal_after_a_finished_rotation_takes_every_key() {
        use azul_storage::{keyring::MemoryKeyring, meta::MemoryBucket};
        let kdf = RecoveryKdf::with_cost(64, 1, 1).unwrap();
        let bucket = Arc::new(MemoryBucket::new());
        let keyring = MemoryKeyring::new();
        device::setup_new_drive(bucket.as_ref(), &keyring, KEYS_DRIVE, kdf.clone()).unwrap();
        let arc_bucket: Arc<dyn Drive> = bucket.clone();
        let done = rotate_asked(arc_bucket, &keyring, KEYS_DRIVE, &RekeyingProvider, kdf).unwrap();
        assert!(done.left_over.is_empty(), "{:?}", done.left_over);
        assert!(!rotation::unfinished(&keyring, KEYS_DRIVE).unwrap());
        let kept = kept_by_a_removal(&keyring, None);
        assert!(kept.is_empty(), "{kept:?}");
        assert_eq!(device::load_drive_key(&keyring, KEYS_DRIVE).unwrap(), None);
    }

    /// X-KEYSTATE-3: a planned key may be the ONLY copy of the key a setup made (a checkout's, or a setup
    /// that stopped before its recovery code was shown), and the old guard asked whether a KEY CHANGE was
    /// unfinished and never whether a SETUP was: with a proof of a checked code (a stale one, or another
    /// window's) the removal erased it. The key permit's Planned x Remove cell refuses, and the planned
    /// key stays with the member key.
    #[test]
    fn x_keystate_3_a_removal_keeps_a_key_that_is_only_planned() {
        let keyring = azul_storage::keyring::MemoryKeyring::new();
        let planned = DriveKey::generate().unwrap();
        device::plan_drive_key(&keyring, KEYS_DRIVE, &planned).unwrap();
        device::member_secret(&keyring, KEYS_DRIVE).unwrap();

        let kept = kept_by_a_removal(&keyring, None);
        for entry in [KeyEntry::PlannedKey, KeyEntry::MemberKey] {
            assert!(
                kept.contains(&entry.name(KEYS_DRIVE)),
                "{entry:?} stays: {kept:?}"
            );
        }
        assert_eq!(
            device::held(&keyring, &device::planned_key_entry(KEYS_DRIVE))
                .unwrap()
                .map(|(key, _)| key),
            Some(planned),
            "the only copy is still in the keyring"
        );
    }

    /// X-DELTA-STRUCT-KEYSTATE-4: a refused removal means "the keys STAY", and the removal of the drive
    /// from this computer goes on: a drive this computer holds no key of (nothing but a session) leaves
    /// with or without a checked code, and a keyring that has to be refused leaves the credentials gone
    /// all the same.
    #[test]
    fn x_delta_struct_keystate_4_a_drive_whose_keys_are_not_here_is_removed_with_or_without_a_checked_code(
    ) {
        for token in [a_checked_code(), TokenFacts::no_record()] {
            let keyring = azul_storage::keyring::MemoryKeyring::new();
            keyring
                .set(&KeyEntry::Session.name(KEYS_DRIVE), "a session")
                .unwrap();
            let report = forget_job(&keyring, KEYS_DRIVE, &no_places(), true, token, None);
            assert!(report.complete(), "{report:?}");
            assert!(report.kept().is_empty(), "{:?}", report.kept());
            assert!(
                keyring
                    .get(&KeyEntry::Session.name(KEYS_DRIVE))
                    .unwrap()
                    .is_none(),
                "the session of the drive is gone"
            );
        }
        // Keys that stay (a key change that is not over) do not keep the credentials from going.
        let (keyring, _, _) = keyring_of_a_stopped_rotation();
        keyring
            .set(&KeyEntry::Session.name(KEYS_DRIVE), "a session")
            .unwrap();
        let report = forget_job(
            &keyring,
            KEYS_DRIVE,
            &no_places(),
            true,
            a_checked_code(),
            None,
        );
        assert!(report.complete() && report.keys_kept(), "{report:?}");
        assert!(keyring
            .get(&KeyEntry::Session.name(KEYS_DRIVE))
            .unwrap()
            .is_none());
        assert!(
            rotation::unfinished(&keyring, KEYS_DRIVE).unwrap(),
            "its keys are all there"
        );
    }

    /// X-DELTA-AZDRIVE-KEYS-8: months paid that only this computer's vault holds (the drive's own
    /// could not take them, or the drive has none) go with the drive's keys and the vault's key
    /// only when the drive holds them too; a question that could not be answered is no "yes".
    #[test]
    fn x_delta_azdrive_keys_8_months_only_this_computer_holds_stay_with_their_keys() {
        use azul_storage::durable::{self, Mode};
        let dir = azul_storage::testing::TempDir::new("k8-removal");
        let vault = dir.path().join("d_k2.json");
        durable::replace(&vault, b"{}", Mode::Private).unwrap();
        let places = crate::footprint::Places {
            drives_file: None,
            spots: vec![crate::footprint::Spot {
                store: "period vault",
                paths: vec![vault.clone()],
                only_with_proof: true,
            }],
            open_copies: azul_storage::scratch::Scratch::tagged_under(
                dir.path(),
                "open",
                KEYS_DRIVE,
            ),
        };
        let keyring = azul_storage::keyring::MemoryKeyring::new();
        let drive_key = DriveKey::generate().unwrap();
        device::store_drive_key(&keyring, KEYS_DRIVE, &drive_key).unwrap();
        keyring
            .set(&KeyEntry::VaultKey.name(KEYS_DRIVE), "the vault's key")
            .unwrap();

        for not_elsewhere in [
            Ok(false),
            Err(String::from("the drive's vault was not read")),
        ] {
            let report = forget_job(
                &keyring,
                KEYS_DRIVE,
                &places,
                true,
                a_checked_code(),
                Some(&Months(not_elsewhere.clone())),
            );
            assert!(report.complete());
            assert!(
                vault.exists(),
                "{not_elsewhere:?}: the only copy of the months stays"
            );
            assert_eq!(
                device::load_drive_key(&keyring, KEYS_DRIVE).unwrap(),
                Some(drive_key.clone())
            );
            assert!(
                keyring
                    .get(&KeyEntry::VaultKey.name(KEYS_DRIVE))
                    .unwrap()
                    .is_some(),
                "and so does the key that opens it"
            );
        }
        // The drive's vault holds them: everything goes.
        let report = forget_job(
            &keyring,
            KEYS_DRIVE,
            &places,
            true,
            a_checked_code(),
            Some(&Months(Ok(true))),
        );
        assert!(
            report.complete() && report.kept().is_empty(),
            "{:?}",
            report.kept()
        );
        assert!(!vault.exists());
        assert_eq!(device::load_drive_key(&keyring, KEYS_DRIVE).unwrap(), None);
        assert!(keyring
            .get(&KeyEntry::VaultKey.name(KEYS_DRIVE))
            .unwrap()
            .is_none());
    }

    /// X-DELTA-INTEGRITY3-5: a computer that holds NO key of the drive (a member key and the vault's key; the
    /// removal reads no bucket, so the drive is not Fresh or Locked here but "not asked") goes on the same
    /// conditions as one that holds it. The test above holds the drive key; the one for a keyless computer
    /// (`x_delta_struct_keystate_4_..`) kept a session, which is nothing to keep, so it could not tell a permit
    /// from a refusal: months only this computer holds keep the vault AND the key that opens it, and so does a
    /// removal with no code typed back right; the same removal with the months kept elsewhere takes everything.
    #[test]
    fn x_delta_integrity3_5_a_computer_without_the_drive_key_keeps_what_the_conditions_keep() {
        use azul_storage::durable::{self, Mode};
        let dir = azul_storage::testing::TempDir::new("i35-removal");
        let vault = dir.path().join("d_k2.json");
        durable::replace(&vault, b"{}", Mode::Private).unwrap();
        let places = crate::footprint::Places {
            drives_file: None,
            spots: vec![crate::footprint::Spot {
                store: "period vault",
                paths: vec![vault.clone()],
                only_with_proof: true,
            }],
            open_copies: azul_storage::scratch::Scratch::tagged_under(
                dir.path(),
                "open",
                KEYS_DRIVE,
            ),
        };
        let keyring = azul_storage::keyring::MemoryKeyring::new();
        device::member_secret(&keyring, KEYS_DRIVE).unwrap();
        keyring
            .set(&KeyEntry::VaultKey.name(KEYS_DRIVE), "the vault's key")
            .unwrap();
        assert_eq!(device::load_drive_key(&keyring, KEYS_DRIVE).unwrap(), None);

        for (what, token, months) in [
            ("months only here", a_checked_code(), Months(Ok(false))),
            (
                "the vault could not be told",
                a_checked_code(),
                Months(Err(String::from("the drive's vault was not read"))),
            ),
            (
                "no code typed back right",
                TokenFacts::no_record(),
                Months(Ok(true)),
            ),
        ] {
            let report = forget_job(&keyring, KEYS_DRIVE, &places, true, token, Some(&months));
            assert!(report.complete(), "{what}: {report:?}");
            assert!(vault.exists(), "{what}: the only copy of the months stays");
            assert!(
                keyring
                    .get(&KeyEntry::VaultKey.name(KEYS_DRIVE))
                    .unwrap()
                    .is_some(),
                "{what}: and so does the key that opens it"
            );
            assert!(
                device::load_member_secret(&keyring, KEYS_DRIVE)
                    .unwrap()
                    .is_some(),
                "{what}: and the member key"
            );
        }
        // The months are kept elsewhere and the code was typed back right: everything goes.
        let report = forget_job(
            &keyring,
            KEYS_DRIVE,
            &places,
            true,
            a_checked_code(),
            Some(&Months(Ok(true))),
        );
        assert!(
            report.complete() && report.kept().is_empty(),
            "{:?}",
            report.kept()
        );
        assert!(!vault.exists());
        assert!(keyring
            .get(&KeyEntry::VaultKey.name(KEYS_DRIVE))
            .unwrap()
            .is_none());
        assert!(device::load_member_secret(&keyring, KEYS_DRIVE)
            .unwrap()
            .is_none());
    }

    /// A keyring that cannot be read.
    struct UnreadableKeyring;

    impl KeyringStore for UnreadableKeyring {
        fn get(&self, _key: &str) -> Result<Option<String>, azul_storage::keyring::KeyringError> {
            Err(azul_storage::keyring::KeyringError::Failed(String::from(
                "the keyring went",
            )))
        }
        fn set(
            &self,
            _key: &str,
            _secret: &str,
        ) -> Result<(), azul_storage::keyring::KeyringError> {
            Err(azul_storage::keyring::KeyringError::Failed(String::from(
                "the keyring went",
            )))
        }
        fn delete(&self, _key: &str) -> Result<(), azul_storage::keyring::KeyringError> {
            Err(azul_storage::keyring::KeyringError::Failed(String::from(
                "the keyring went",
            )))
        }
    }

    /// A vault that is never to be asked.
    struct NeverAsked;

    impl PaidMonths for NeverAsked {
        fn held_elsewhere(&self, _drive: &str) -> Read<bool> {
            panic!("the vault was asked for a removal the keys of which stay anyway");
        }
    }

    #[test]
    fn x_delta_azdrive_keys_8_the_proof_of_a_removal_is_made_only_when_every_question_says_yes() {
        let active = || {
            let keyring = azul_storage::keyring::MemoryKeyring::new();
            device::store_drive_key(&keyring, KEYS_DRIVE, &DriveKey::generate().unwrap()).unwrap();
            keyring
        };
        let proof =
            |keyring: &dyn KeyringStore, token: TokenFacts, months: Option<&dyn PaidMonths>| {
                removal_proof(keyring, KEYS_DRIVE, token, months)
            };
        // No code typed back right: no proof, and the drive's vault is not asked for it.
        assert!(proof(&active(), TokenFacts::no_record(), Some(&NeverAsked)).is_none());
        // A drive with no vault of its own, or whose vault holds the months: the keys go.
        assert!(proof(&active(), a_checked_code(), None).is_some());
        assert!(proof(&active(), a_checked_code(), Some(&Months(Ok(true)))).is_some());
        // The months are only here, or the vault could not be told: they stay with the keys.
        assert!(proof(&active(), a_checked_code(), Some(&Months(Ok(false)))).is_none());
        assert!(proof(
            &active(),
            a_checked_code(),
            Some(&Months(Err(String::from("unread"))))
        )
        .is_none());
        // A key change that is not over, and a keyring that cannot be read: the keys stay, and the
        // vault is not asked for it either.
        let (stopped, _, _) = keyring_of_a_stopped_rotation();
        assert!(proof(&stopped, a_checked_code(), Some(&NeverAsked)).is_none());
        assert!(proof(&UnreadableKeyring, a_checked_code(), Some(&NeverAsked)).is_none());
    }

    /// X-TESTFIX-AZUL2-4: the keyring `run` and `wrap` build - `azlin_keyring`, the one place, behind the gate - is,
    /// in this crate's test build, a map in this process and NOT the system keychain. The test
    /// binary links a libazul built without its own `test-hooks`, which ignores `AZ_KEYRING=memory`:
    /// the two `x_delta_azdrive_keys_20_*` tests below left their drives' keys in the owner's real
    /// login keychain, and a rebuilt test binary then blocked on the keychain's access prompt. The
    /// assertion is on the keyring object's own word (`protection`), made BEFORE any entry is read
    /// or written, so the test on the old code fails without touching the keychain either.
    #[test]
    fn x_testfix_azul2_4_the_keyring_a_test_build_reaches_is_a_map_of_this_process_and_never_the_system_keychain(
    ) {
        for asking in [Asking::User, Asking::Never] {
            let keyring = crate::keyrings::test_keyring(asking);
            assert_eq!(
                keyring.protection(),
                azul_storage::keyring::Protection::Memory,
                "test_keyring({asking:?}) is the SYSTEM keyring in this test build: a test that \
                 reaches it writes the owner's real keychain. azul-storage's cargo feature \
                 `memory-keyring` belongs in this crate's [dev-dependencies]"
            );
        }
        // Only now, with the map known to be the one in front of it: what one asking writes the
        // other reads (one map per process), and an entry that is not there is no error.
        let entry = "x-testfix-azul2-4/seam";
        let user = crate::keyrings::test_keyring(Asking::User);
        let never = crate::keyrings::test_keyring(Asking::Never);
        assert_eq!(never.get(entry), Ok(None));
        user.set(entry, "kept in memory").unwrap();
        assert_eq!(never.get(entry).unwrap().as_deref(), Some("kept in memory"));
        user.delete(entry).unwrap();
        user.delete(entry).unwrap();
        assert_eq!(never.get(entry), Ok(None));
    }

    /// X-DELTA-AZDRIVE-KEYS-20: "Encrypt this drive" on a drive that holds files saves the mark
    /// "the files still have to move" BEFORE the key exists. The job's own first step does it
    /// (`before`), through the real `run`: here it records whether the drive had a key, or a key
    /// file in its bucket, at that moment - the old order set the mark in the outcome handler
    /// after the key was made, and a kill in between left an encrypted drive that nothing moved
    /// the files into.
    #[test]
    fn x_delta_azdrive_keys_20_the_mark_is_on_disk_before_the_setup_makes_its_key() {
        use azul_storage::meta::MemoryBucket;
        let drive = "x-delta-keys-20-order";
        let bucket = Arc::new(MemoryBucket::new());
        let auto = Arc::new(AutoEncrypted::new(
            bucket.clone(),
            drive,
            Arc::new(crate::keyrings::test_keyring(Asking::User)),
            Some(Arc::new(MemoryProvider)),
        ));
        let seen: Arc<Mutex<Option<(bool, bool)>>> = Arc::new(Mutex::new(None));
        let before: Before = {
            let (seen, bucket) = (Arc::clone(&seen), Arc::clone(&bucket));
            Box::new(move || {
                let key = device::load_drive_key(&crate::keyrings::test_keyring(Asking::User), drive)
                    .map_err(|e| e.to_string())?
                    .is_some();
                let files = device::is_encrypted(bucket.as_ref()).map_err(|e| e.to_string())?;
                *seen.lock().unwrap() = Some((key, files));
                Ok(())
            })
        };
        let outcome = run_test(EncryptionJob::SetUp {
            drive_id: drive.to_string(),
            auto,
            new_drive: false,
            before: Some(before),
        });
        assert!(
            matches!(outcome, EncryptionOutcome::SetUp { result: Ok(_), .. }),
            "the setup went through"
        );
        assert_eq!(
            *seen.lock().unwrap(),
            Some((false, false)),
            "when the mark was saved there was no key in the keyring and no key file in the bucket"
        );
        assert!(
            device::load_drive_key(&crate::keyrings::test_keyring(Asking::User), drive)
                .unwrap()
                .is_some(),
            "and then the key was made"
        );
    }

    /// X-DELTA-AZDRIVE-KEYS-20: a mark that cannot be saved stops the setup with nothing done - no
    /// key in the keyring, nothing in the bucket (the mark vouches for the effect, so the effect
    /// does not happen without it).
    #[test]
    fn x_delta_azdrive_keys_20_a_mark_that_cannot_be_saved_stops_the_setup_before_the_key() {
        use azul_storage::meta::MemoryBucket;
        let drive = "x-delta-keys-20-refused";
        let bucket = Arc::new(MemoryBucket::new());
        let auto = Arc::new(AutoEncrypted::new(
            bucket.clone(),
            drive,
            Arc::new(crate::keyrings::test_keyring(Asking::User)),
            Some(Arc::new(MemoryProvider)),
        ));
        let before: Before =
            Box::new(|| Err(String::from("the settings folder cannot be written")));
        let outcome = run_test(EncryptionJob::SetUp {
            drive_id: drive.to_string(),
            auto,
            new_drive: false,
            before: Some(before),
        });
        match outcome {
            EncryptionOutcome::SetUp {
                result: Err(why), ..
            } => assert!(why.contains("cannot be written"), "{why}"),
            _ => panic!("a mark that is not on disk is an error"),
        }
        assert!(
            device::load_drive_key(&crate::keyrings::test_keyring(Asking::User), drive)
                .unwrap()
                .is_none(),
            "no key was made"
        );
        assert!(
            !device::is_encrypted(bucket.as_ref()).unwrap(),
            "nothing reached the bucket"
        );
    }

    /// X-DELTA-AZDRIVE-KEYS-20: what the job's first step writes is the window's settings with the
    /// drive's mark, in the settings file - and the resume finds the move due from it.
    #[test]
    fn x_delta_azdrive_keys_20_the_first_step_writes_the_settings_with_the_mark() {
        use azul_storage::testing::TempDir;
        let dir = TempDir::new("mark-first");
        let drive = LocalDrive::new(dir.path().to_path_buf());
        let start = crate::model::Settings::default();
        let before = mark_setup_first(drive, start.clone(), start, "d_1", true, 1_000);
        before().unwrap();
        let text = std::fs::read_to_string(dir.path().join(crate::SETTINGS_KEY)).unwrap();
        let saved = crate::model::Settings::parse(&text).expect("a settings file");
        let marked = state_of(&saved.recovery.drives, "d_1").is_some_and(|state| state.moves_files);
        assert!(marked, "the mark is in the file");
        assert!(
            move_is_due(marked, None),
            "and the resume finds the files due to move"
        );
        // X-DELTA-KEYS2-3: with a code owed beside it - which the move waits for.
        let state = state_of(&saved.recovery.drives, "d_1");
        assert_eq!(state.and_then(|state| state.code_made), Some(1_000));
        assert!(setup_unfinished(state), "the sheet is owed");
        assert!(
            !may_move_files(state),
            "so no file moves before it was passed"
        );
    }

    /// X-DELTA-AZDRIVE-KEYS-19: a scan's end sets a drive up by itself only for a drive THIS run
    /// made whose first try could not start, and for a setup of this computer that stopped halfway
    /// (its key is in the keyring). A drive that merely lists empty (a server's word, on a computer
    /// with no key and no note) and a drive with files and no key file wait for the user's word -
    /// the old rule set up every drive that listed empty, with a new random key: the only thing
    /// between that and a second key family beside the drive's real one was the node's conditional
    /// write.
    #[test]
    fn x_delta_azdrive_keys_19_a_scan_sets_up_only_a_drive_this_run_made_or_a_setup_of_this_computer(
    ) {
        use azul_storage::trust::{Via, Why};
        let encrypted = EncState::Encrypted {
            key_id: None,
            via: Via::KeyInKeyring,
        };
        for (state, made_here, started, wanted) in [
            // A drive this run made, not open at its making, listing empty: set up now.
            (Some(EncState::Unencrypted(Why::New)), true, false, true),
            // A drive that lists empty and this run did not make: a server's word, it waits.
            (Some(EncState::Unencrypted(Why::New)), false, false, false),
            // This computer's own stopped setup: finished, whoever made the drive.
            (Some(EncState::SetupPending), false, false, true),
            (Some(EncState::SetupPending), true, false, true),
            // Files and no key file: never by itself, made here or not.
            (
                Some(EncState::Unencrypted(Why::HiddenOrAbsent)),
                true,
                false,
                false,
            ),
            (
                Some(EncState::Unencrypted(Why::HiddenOrAbsent)),
                false,
                false,
                false,
            ),
            // Encrypted, not decided, not open: nothing to set up.
            (Some(encrypted), true, false, false),
            (Some(EncState::Undecided), true, false, false),
            (None, true, false, false),
            // Once per drive and run.
            (Some(EncState::Unencrypted(Why::New)), true, true, false),
            (Some(EncState::SetupPending), false, true, false),
        ] {
            assert_eq!(
                resume_wanted(state, made_here, started),
                wanted,
                "{state:?} made_here={made_here} started={started}"
            );
        }
    }

    /// X-DELTA-AZDRIVE-KEYS-19: the "Encrypt this drive" confirm warns - first - for a drive that
    /// holds files and shows no key file (this computer cannot tell it from an encrypted drive
    /// whose storage hides its key files, and encrypting moves what the storage shows into a new
    /// key), and for no other; every drive gets the four lines that say what encrypting does.
    #[test]
    fn x_delta_azdrive_keys_19_the_confirm_warns_for_a_drive_this_computer_cannot_tell() {
        use azul_storage::trust::Why;
        let plain = [
            "azdrive-enc-confirm-1",
            "azdrive-enc-confirm-2",
            "azdrive-enc-confirm-3",
            "azdrive-enc-confirm-4",
        ];
        for state in [
            None,
            Some(EncState::Undecided),
            Some(EncState::SetupPending),
            Some(EncState::Unencrypted(Why::New)),
        ] {
            assert_eq!(confirm_lines(state), plain, "{state:?}");
        }
        let hidden = confirm_lines(Some(EncState::Unencrypted(Why::HiddenOrAbsent)));
        assert_eq!(hidden.first(), Some(&"azdrive-enc-confirm-cannot-tell"));
        assert_eq!(&hidden[1..], plain, "and then what encrypting does");
        // The words are in both languages' resources (the line is a key, not a text).
        for lang in ["en", "de"] {
            let ftl = std::fs::read_to_string(format!(
                "{}/resources/{lang}.ftl",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap();
            for key in &hidden {
                assert!(
                    ftl.lines().any(|l| l.starts_with(&format!("{key} ="))),
                    "{lang}.ftl has no {key}"
                );
            }
        }
    }

    /// X-DELTA-AZDRIVE-KEYS-24: a page or a join code that is saved goes into the file readable by
    /// this user only - the function the save dialog's answer writes with. `FileDialog::save_bytes`
    /// wrote it with the default mode (0644 on Unix): any user of the computer could read a recovery
    /// code, a share, a claim code or a join code from the file. The save replaces a file that is
    /// there (a world-readable one stays no longer so) and leaves no temporary file beside it.
    #[test]
    fn x_delta_azdrive_keys_24_a_saved_page_or_join_code_is_readable_by_this_user_only() {
        use azul_storage::testing::TempDir;
        let dir = TempDir::new("invite-save");
        let path = dir.path().join("join-code.txt");
        std::fs::write(&path, "an older file").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        crate::paper::write_private(&path, b"AZJ1-the-join-code").unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "AZJ1-the-join-code"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0, "this user's only: {mode:o}");
        }
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["join-code.txt"], "no temporary file is left");
    }

    // ==== X-DELTA-KEYS2-1: a failed rotation does not make a new code the token server refuses ====

    /// A keyring that refuses one thing: the delete of an entry, or the write of one (a prompt
    /// answered "No").
    struct Stubborn {
        inner: azul_storage::keyring::MemoryKeyring,
        no_delete: Option<String>,
        no_set: Option<String>,
    }

    impl Stubborn {
        fn new() -> Stubborn {
            Stubborn {
                inner: azul_storage::keyring::MemoryKeyring::new(),
                no_delete: None,
                no_set: None,
            }
        }
    }

    impl KeyringStore for Stubborn {
        fn get(&self, key: &str) -> Result<Option<String>, azul_storage::keyring::KeyringError> {
            self.inner.get(key)
        }
        fn set(&self, key: &str, secret: &str) -> Result<(), azul_storage::keyring::KeyringError> {
            if self.no_set.as_deref() == Some(key) {
                return Err(azul_storage::keyring::KeyringError::Denied);
            }
            self.inner.set(key, secret)
        }
        fn delete(&self, key: &str) -> Result<(), azul_storage::keyring::KeyringError> {
            if self.no_delete.as_deref() == Some(key) {
                return Err(azul_storage::keyring::KeyringError::Denied);
            }
            self.inner.delete(key)
        }
    }

    /// A drive with its keys made, over a bucket and the keyring `keyring` (the drive id `drive`):
    /// the drive as `AutoEncrypted` sees it, and the recovery code.
    fn drive_with_keys(
        drive: &str,
        keyring: Arc<dyn KeyringStore>,
    ) -> (Arc<AutoEncrypted>, RecoveryCode) {
        drive_over_index(drive, keyring, Arc::new(MemoryProvider))
    }

    /// The same with the index a drive has: its history is in the bucket.
    pub(crate) fn drive_with_history(drive: &str, keyring: Arc<dyn KeyringStore>) -> Arc<AutoEncrypted> {
        drive_over_index(drive, keyring, Arc::new(meta_provider(None))).0
    }

    fn drive_over_index(
        drive: &str,
        keyring: Arc<dyn KeyringStore>,
        index: Arc<dyn azul_storage::encrypted::IndexProvider>,
    ) -> (Arc<AutoEncrypted>, RecoveryCode) {
        use azul_storage::meta::MemoryBucket;
        let bucket = Arc::new(MemoryBucket::new());
        let kdf = RecoveryKdf::with_cost(64, 1, 1).unwrap();
        let (_, code) =
            device::setup_new_drive(bucket.as_ref(), keyring.as_ref(), drive, kdf).unwrap();
        let auto = wrap_with(
            keyring,
            Some(index),
            DriveId::named(drive),
            bucket,
            EncryptionRecord::default(),
            SlotId::named("slot-1"),
            &crate::KeyRecords::default(),
        );
        (auto, code)
    }

    /// The cost of a recovery code's key derivation a test pays (the shipped one is 512 MiB x 3, 4 lanes).
    fn cheap_kdf() -> Result<RecoveryKdf, CryptoError> {
        RecoveryKdf::with_cost(64, 1, 1)
    }

    /// The invite a device that holds `key` makes, as the apps make one: the key permit's `Invite` is asked
    /// on a keyring that holds the key, then the invite is sealed with it.
    fn invited(
        bucket: &dyn Drive,
        drive: &str,
        key: &azul_storage::crypto::DriveKey,
    ) -> azul_storage::crypto::keys::MemberSecret {
        let keyring = azul_storage::keyring::MemoryKeyring::new();
        device::store_drive_key(&keyring, drive, key).unwrap();
        let permit = device::wraps_permit(Op::Invite, &keyring, drive).unwrap();
        device::seal_invite(&permit, bucket, drive, key).unwrap()
    }

    /// A drive whose code was made, typed back right and registered at the token server.
    fn checked_and_registered(
        drive: &str,
        code: &RecoveryCode,
    ) -> crate::recovery_health::RecoveryState {
        let mut state = crate::recovery_health::RecoveryState::new(drive);
        state.code_made(100, Some(recovery_key_of(code, drive).public_base64()));
        state.setup_verified(200);
        state.registration = Registration::Registered;
        state
    }

    /// X-DELTA-KEYS2-1: "I was hacked" with no network cleared the check of the code (the wrap may
    /// change), the job failed at the lockdown, and the next folder open read the drive as a setup
    /// whose sheet was never passed: a NEW code was made - the old code no longer opened the wrap -
    /// and registered at the token server without the old code's signature, which the server (a
    /// drive that has a key takes a replacement only signed by it) refused. The same steps as the
    /// production path takes them - `rotate_confirmed`'s `rotation_begins`, the job (`rotate_job`,
    /// the lockdown failing), `on_outcome`'s `rotation_stopped`, `go()`'s `unfinished_setup` - end
    /// with the check back and no new code.
    #[test]
    fn x_delta_keys2_1_a_rotation_that_fails_at_the_lockdown_makes_no_new_code() {
        let drive = "d_k21a";
        let keyring: Arc<dyn KeyringStore> = Arc::new(azul_storage::keyring::MemoryKeyring::new());
        let (auto, code) = drive_with_keys(drive, Arc::clone(&keyring));
        let mut state = checked_and_registered(drive, &code);
        let key_before = state.recovery_key.clone();
        assert!(
            key_before.is_some(),
            "the record holds the code's public key"
        );

        let taken = rotation_begins(&mut state);
        assert_eq!(taken.code_checked, Some(200));
        assert_eq!(
            taken.recovery_key, key_before,
            "what was forgotten is kept for the way back"
        );
        assert_eq!(
            unfinished_setup(Some(&state), false),
            UnfinishedSetup::Drill,
            "forgotten and registered: what the old code did here was a NewCode; it is the drill"
        );

        let stopped = rotate_job(
            &auto,
            keyring.as_ref(),
            &RotateCalls {
                lockdown: &|| Err(String::from("the network went")),
                kdf: &cheap_kdf,
            },
            None,
            None,
            taken,
            None,
        )
        .err()
        .expect("the lockdown failed: so did the job");
        assert_eq!(stopped.why, "the network went");
        assert!(
            !stopped.begun,
            "no key of the rotation was made: nothing of the drive changed"
        );
        rotation_stopped(&mut state, &stopped);

        assert_eq!(state.code_checked, Some(200), "the check is back");
        assert_eq!(
            state.recovery_key, key_before,
            "and the key the drill compares a typed code with (X-DELTA-KEYS3-1: forgotten with the check)"
        );
        assert!(
            !setup_unfinished(Some(&state)),
            "the drive is no setup whose sheet is owed"
        );
        assert_eq!(
            unfinished_setup(Some(&state), false),
            UnfinishedSetup::Nothing,
            "opening a folder starts no new code"
        );
        assert!(
            azul_storage::crypto::keystate::TokenFacts::of(&state)
                .refusal(300)
                .is_none(),
            "and the proof of the checked code is back"
        );
    }

    /// X-DELTA-KEYS2-1: a rotation that got as far as its keys (the journal and the keys of the
    /// try are on this computer) may have replaced the wrap: the check stays forgotten, and so
    /// does the public key stored for the code, so that a drill asks the bucket's wrap and the paper
    /// of the replaced code does not pass it. A drive whose code is registered at the token server
    /// does not get a NEW code either: the drill opens, and its answer signs the replacement.
    #[test]
    fn x_delta_keys2_1_a_rotation_that_began_keeps_the_check_forgotten_and_asks_the_bucket() {
        let drive = "d_k21b";
        let next = device::rotation_key_entries(drive).1;
        let mut stubborn = Stubborn::new();
        stubborn.no_set = Some(next);
        let keyring: Arc<dyn KeyringStore> = Arc::new(stubborn);
        let (auto, code) = drive_with_keys(drive, Arc::clone(&keyring));
        let mut state = checked_and_registered(drive, &code);

        let taken = rotation_begins(&mut state);
        let stopped = rotate_job(
            &auto,
            keyring.as_ref(),
            &RotateCalls {
                lockdown: &|| Ok(()),
                kdf: &cheap_kdf,
            },
            None,
            None,
            taken,
            None,
        )
        .err()
        .expect("the keyring refused the new key");
        assert!(
            stopped.begun,
            "the old key was put away before the new one failed: it began"
        );
        rotation_stopped(&mut state, &stopped);
        assert_eq!(state.code_checked, None, "the check stays forgotten");
        assert_eq!(
            state.recovery_key, None,
            "and the key the old paper was compared with"
        );
        assert_eq!(
            unfinished_setup(Some(&state), false),
            UnfinishedSetup::Drill
        );
        assert!(
            matches!(
                crate::recovery::drill_answer(
                    state.recovery_key.as_deref(),
                    drive,
                    &code.to_text()
                ),
                crate::recovery::DrillAnswer::AskTheBucket(_)
            ),
            "the drill compares the typed code with the wrap, not with a key that may be stale"
        );
    }

    /// X-DELTA-KEYS2-1: what `guard_unfinished_setup` does for each record. A code the token server
    /// has no key of is the case the NEW code's unsigned registration is right for (the first key of
    /// a drive); a code it has is the drill; a drive this computer holds no key of has nothing to
    /// seal a new code to.
    #[test]
    fn x_delta_keys2_1_a_registered_code_is_never_replaced_by_a_new_one_the_server_cannot_name() {
        use crate::recovery_health::PendingRegistration;
        let mut owed = crate::recovery_health::RecoveryState::new("d_1");
        owed.code_made(100, Some(String::from("key")));
        assert!(setup_unfinished(Some(&owed)));
        for (registration, without_key, wanted) in [
            (Registration::Registered, false, UnfinishedSetup::Drill),
            (Registration::Unknown, false, UnfinishedSetup::NewCode),
            (Registration::Missing, false, UnfinishedSetup::NewCode),
            (
                Registration::Pending(PendingRegistration::default()),
                false,
                UnfinishedSetup::NewCode,
            ),
            (Registration::Registered, true, UnfinishedSetup::Nothing),
            (Registration::Unknown, true, UnfinishedSetup::Nothing),
        ] {
            owed.registration = registration.clone();
            assert_eq!(
                unfinished_setup(Some(&owed), without_key),
                wanted,
                "{registration:?}, without a key: {without_key}"
            );
        }
        owed.setup_verified(200);
        assert_eq!(
            unfinished_setup(Some(&owed), false),
            UnfinishedSetup::Nothing,
            "checked"
        );
        assert_eq!(
            unfinished_setup(None, false),
            UnfinishedSetup::Nothing,
            "no record"
        );
        // What the guard asks of the drive's state: only a drive known to hold no key is skipped.
        assert!(known_without_key(EncState::SetupPending));
        assert!(
            !known_without_key(EncState::Undecided),
            "the first folder of a run: not known"
        );
        // An encrypted drive this computer found by its record or its key files has no key here
        // (a paid drive picked up on a second computer): no new code for it, and a failed setup
        // of it takes its marker back.
        let elsewhere = EncState::Encrypted {
            key_id: None,
            via: Via::KeyFilesListed,
        };
        let held = EncState::Encrypted {
            key_id: None,
            via: Via::KeyInKeyring,
        };
        assert!(known_without_key(elsewhere) && !known_with_key(elsewhere));
        assert!(!known_without_key(held) && known_with_key(held));
        assert!(!known_with_key(EncState::Undecided));
    }

    // ==== X-DELTA-KEYS2-3: a setup that stops after its wrap moves no file ====

    /// X-DELTA-KEYS2-3: "Encrypt this drive" on a drive with files: the marker is on disk before the
    /// key, the setup makes its wrap and its key, and the keyring refuses to delete the planted key.
    /// The job used to END IN AN ERROR there - after the wrap and the key existed - dropping the code
    /// and leaving a drive that was encrypted and "not encrypted yet" in its dialog; the next start
    /// found the mark and moved every file into the encryption under a code nobody saw. Now the job
    /// succeeds (the sheet shows), and when the outcome never reaches the window (the kill of the
    /// same gap) the next start has a sheet owed and a move that waits for it.
    #[test]
    fn x_delta_keys2_3_a_setup_that_ends_after_its_wrap_leaves_a_sheet_owed_and_no_move() {
        use azul_storage::testing::TempDir;
        let drive = "d_k23";
        let bucket = Arc::new(azul_storage::meta::MemoryBucket::new());
        let mut stubborn = Stubborn::new();
        stubborn.no_delete = Some(device::planned_key_entry(drive));
        let keyring: Arc<dyn KeyringStore> = Arc::new(stubborn);
        let auto = wrap_with(
            Arc::clone(&keyring),
            Some(Arc::new(MemoryProvider)),
            DriveId::named(drive),
            bucket,
            EncryptionRecord::default(),
            SlotId::named("slot-1"),
            &crate::KeyRecords::default(),
        );
        let dir = TempDir::new("setup-after-the-wrap");
        let settings = crate::model::Settings::default();
        let before = mark_setup_first(
            LocalDrive::new(dir.path().to_path_buf()),
            settings.clone(),
            settings,
            drive,
            true,
            5_000,
        );

        let code = set_up_job(&auto, keyring.as_ref(), false, Some(before))
            .expect("a leftover of the last step is no failure: the code is the drive's");
        assert!(code.len() >= 26, "the code for the sheet");
        assert!(
            auto.decide().expect("decided").has_drive_index(),
            "the drive is encrypted on this computer"
        );

        // The outcome never reached the window: the next start reads what the first step wrote.
        let text = std::fs::read_to_string(dir.path().join(crate::SETTINGS_KEY)).unwrap();
        let saved = crate::model::Settings::parse(&text).expect("a settings file");
        let state = state_of(&saved.recovery.drives, drive);
        assert!(setup_unfinished(state), "a code was made and never shown");
        assert!(!may_move_files(state), "so no file moves under it");
        assert!(
            state.is_some_and(|state| state.moves_files),
            "the files still have to move: after the sheet"
        );
        assert_eq!(
        unfinished_setup(state, known_without_key(auto.state())),
        UnfinishedSetup::NewCode,
        "the next folder makes a code and shows its sheet (the server holds no key of a new drive)"
    );
    }

    /// X-DELTA-KEYS2-3: the move starts only for a code that was seen: made here and typed back.
    #[test]
    fn x_delta_keys2_3_the_files_move_only_under_a_code_that_was_seen() {
        let mut state = crate::recovery_health::RecoveryState::new("d_1");
        assert!(!may_move_files(None), "no record of a code made here");
        assert!(!may_move_files(Some(&state)), "no code made");
        state.code_made(100, None);
        assert!(
            !may_move_files(Some(&state)),
            "a code made, never typed back"
        );
        state.setup_verified(200);
        assert!(may_move_files(Some(&state)));
    }

    /// X-DELTA-KEYS2-3: a setup that failed before it made anything takes its marker back (it
    /// would show a recovery section "red, never checked" for a drive that is not encrypted); a
    /// drive that holds the key keeps it, its sheet is owed.
    #[test]
    fn x_delta_keys2_3_a_failed_setup_takes_its_marker_back_unless_the_drive_is_encrypted() {
        let mut states = Vec::new();
        setup_marker(state_mut(&mut states, "d_1"), true, 100);
        assert!(setup_unfinished(state_of(&states, "d_1")));
        assert!(
            !setup_marker_undone(&mut states, "d_1", true),
            "encrypted: kept"
        );
        assert!(setup_unfinished(state_of(&states, "d_1")));
        assert!(setup_marker_undone(&mut states, "d_1", false));
        assert!(
            states.is_empty(),
            "no record of a drive with no key: {states:?}"
        );
        assert!(
            !setup_marker_undone(&mut states, "d_1", false),
            "nothing to take back"
        );
        // A checked code is never taken back.
        let mut checked = vec![crate::recovery_health::RecoveryState::new("d_2")];
        checked[0].code_made(100, None);
        checked[0].setup_verified(200);
        assert!(!setup_marker_undone(&mut checked, "d_2", false));
        assert_eq!(checked[0].code_checked, Some(200));
    }

    // ==== X-DELTA-KEYS2-5: a key change made elsewhere ====

    /// Computer A made the drive and rotated it; computer B (the keyring `b`) holds the key from
    /// before. Returns the new code, the drive over B's keyring, and B's record as it was made for
    /// the old code.
    fn rotated_elsewhere(
        drive: &str,
        b: Arc<dyn KeyringStore>,
    ) -> (
        RecoveryCode,
        Arc<AutoEncrypted>,
        azul_storage::crypto::DriveKey,
        Arc<azul_storage::meta::MemoryBucket>,
        crate::recovery_health::RecoveryState,
    ) {
        use azul_storage::{crypto::DriveKey, meta::MemoryBucket};
        let bucket = Arc::new(MemoryBucket::new());
        let kdf = RecoveryKdf::with_cost(64, 1, 1).unwrap();
        let a = azul_storage::keyring::MemoryKeyring::new();
        let (old_key, old_code) =
            device::setup_new_drive(bucket.as_ref(), &a, drive, kdf.clone()).unwrap();
        // B joins with the old key and keeps a record that its code was checked.
        let joining = device::recover_permit(b.as_ref(), drive).unwrap();
        device::enroll(&joining, bucket.as_ref(), b.as_ref(), drive, &old_key).unwrap();
        let record = checked_and_registered(drive, &old_code);
        // A's rotation, as far as the recovery wrap goes: a new key, its wrap under a new code in the old
        // one's place (written as a rotation writes it - over whatever is there; a new code's job could not
        // put a wrap of another key over this one any more, X-DELTA-KEYS4-2).
        let new_key = DriveKey::generate().unwrap();
        let new_code = RecoveryCode::generate().unwrap();
        let wrap = RecoveryWrap::seal(&new_key, drive, &new_code, kdf).unwrap();
        bucket
            .put(
                azul_storage::crypto::keys::RECOVERY_KEY_FILE,
                &wrap.to_bytes(),
            )
            .unwrap();
        let auto = wrap_with(
            b,
            Some(Arc::new(MemoryProvider)),
            DriveId::named(drive),
            bucket.clone(),
            EncryptionRecord::default(),
            SlotId::named("slot-1"),
            &crate::KeyRecords::default(),
        );
        (new_code, auto, new_key, bucket, record)
    }

    /// X-DELTA-KEYS2-5: computer B takes the key of a rotation made on computer A with A's new code.
    /// Its record still held the OLD code's public key and the check: the drill passed the dead
    /// paper offline and rejected the live code ("not this drive's code"), and the health stayed
    /// green. Through the Recover job's own flag and the outcome handler's `recovered_with`, the record
    /// forgets what belongs to the key before, and the drill asks the bucket.
    #[test]
    fn x_delta_keys2_5_a_recovery_with_a_key_changed_elsewhere_clears_the_record_of_the_old_code() {
        let drive = "d_k25a";
        let b: Arc<dyn KeyringStore> = Arc::new(azul_storage::keyring::MemoryKeyring::new());
        let (new_code, auto, new_key, _bucket, record) = rotated_elsewhere(drive, Arc::clone(&b));
        let mut states = vec![record];
        assert!(
            matches!(
                crate::recovery::drill_answer(
                    states[0].recovery_key.as_deref(),
                    drive,
                    &new_code.to_text()
                ),
                crate::recovery::DrillAnswer::NotTheCode
            ),
            "the live code is rejected by the stale record (the old behaviour)"
        );

        let key_changed =
            recover_job(b.as_ref(), &auto, &new_code).expect("the new code opens the new key");
        assert!(key_changed, "B held the old key");
        assert_eq!(
            device::load_drive_key(b.as_ref(), drive)
                .unwrap()
                .map(|key| key.id()),
            Some(new_key.id())
        );
        assert!(recovered_with(&mut states, drive, key_changed));

        let state = &states[0];
        assert_eq!(state.recovery_key, None);
        assert_eq!(state.code_checked, None);
        assert_eq!(
            state.code_made, None,
            "no sheet is owed: this computer made no code of the new key"
        );
        assert_eq!(state.registration, Registration::Unknown);
        assert!(
            !setup_unfinished(Some(state)),
            "no NewCode for a code made elsewhere"
        );
        assert!(
            azul_storage::crypto::keystate::TokenFacts::of(state)
                .refusal(300)
                .is_some(),
            "the old check is no proof"
        );
        assert!(
            matches!(
                crate::recovery::drill_answer(
                    state.recovery_key.as_deref(),
                    drive,
                    &new_code.to_text()
                ),
                crate::recovery::DrillAnswer::AskTheBucket(_)
            ),
            "the drill asks the bucket's wrap"
        );
    }

    /// X-DELTA-KEYS2-5: a recovery with the key this computer holds already changes nothing, a
    /// computer with no record has nothing to clear, and a keyring that could not be read says
    /// "changed" (the record is asked again: it costs a drill).
    #[test]
    fn x_delta_keys2_5_the_same_key_leaves_the_record_and_an_unreadable_keyring_clears_it() {
        let drive = "d_k25b";
        let keyring: Arc<dyn KeyringStore> = Arc::new(azul_storage::keyring::MemoryKeyring::new());
        let (auto, code) = drive_with_keys(drive, Arc::clone(&keyring));
        let mut states = vec![checked_and_registered(drive, &code)];
        let before = states.clone();
        let key_changed =
            recover_job(keyring.as_ref(), &auto, &code).expect("the code opens the key");
        assert!(!key_changed, "the key this computer held");
        assert!(!recovered_with(&mut states, drive, key_changed));
        assert_eq!(states, before);
        assert!(
            !recovered_with(&mut Vec::new(), drive, true),
            "no record, nothing to clear"
        );

        let held = device::load_drive_key(keyring.as_ref(), drive)
            .unwrap()
            .expect("the key this computer holds");
        let recorded = |key: &KeyId| Recorded::from_entry(true, Some(&key.to_hex()));
        assert!(key_changed_since(
            HeldKey::Unreadable,
            recorded(&held.id()),
            keyring.as_ref(),
            drive
        ));
        // No key held before: the drives file's word stands in (X-DELTA-KEYS3-5) - the key it recorded
        // is the key that is held now: nothing changed.
        assert!(!key_changed_since(
            HeldKey::Nothing,
            recorded(&held.id()),
            keyring.as_ref(),
            drive
        ));
    }

    /// X-DELTA-KEYS3-5: every cell of the comparison. A computer that held no key and finds the key it
    /// recorded has seen no change; another recorded key, no recorded key and a recorded key that cannot be
    /// read say a change (the record is asked again, which costs a drill); a key held before decides by itself.
    #[test]
    fn x_delta_keys3_5_what_a_computer_with_no_key_compares_the_new_key_with_is_the_drives_files_record(
    ) {
        let drive = "d_k35_table";
        let keyring: Arc<dyn KeyringStore> = Arc::new(azul_storage::keyring::MemoryKeyring::new());
        let (_auto, _code) = drive_with_keys(drive, Arc::clone(&keyring));
        let now = device::load_drive_key(keyring.as_ref(), drive)
            .unwrap()
            .unwrap()
            .id();
        let other = azul_storage::crypto::DriveKey::generate().unwrap().id();
        let record =
            |key: Option<&KeyId>| Recorded::from_entry(true, key.map(|k| k.to_hex()).as_deref());
        let changed = |before: HeldKey, recorded: Recorded| {
            key_changed_since(before, recorded, keyring.as_ref(), drive)
        };
        assert!(
            !changed(HeldKey::Nothing, record(Some(&now))),
            "the recorded key is the key taken"
        );
        assert!(
            changed(HeldKey::Nothing, record(Some(&other))),
            "another key than the recorded one"
        );
        assert!(
            changed(HeldKey::Nothing, record(None)),
            "nothing recorded says nothing"
        );
        assert!(
            changed(
                HeldKey::Nothing,
                Recorded::from_entry(true, Some("not a key id"))
            ),
            "a record that cannot be read"
        );
        assert!(
            !changed(HeldKey::Key(now), record(Some(&other))),
            "a key held before decides: the same"
        );
        assert!(
            changed(HeldKey::Key(other), record(Some(&now))),
            "a key held before decides: another"
        );
        assert!(
            changed(HeldKey::Unreadable, record(Some(&now))),
            "an unreadable keyring says yes"
        );
    }

    /// X-DELTA-KEYS3-5: computer B kept a recovery record of the drive (the old code's key, checked, registered)
    /// and lost its keychain (a reinstall with the settings restored); another computer rotated meanwhile. B
    /// recovers with the NEW code: it held no key, so the comparison said "nothing to compare, no change", the
    /// record of the dead code stayed, and B's drill passed the dead paper offline and refused the live code
    /// ("not this drive's code") while the health stayed green. The drives file recorded the key B opened the
    /// drive with: it is not the key B takes now, so the record is cleared and the drill asks the bucket.
    #[test]
    fn x_delta_keys3_5_a_recovery_after_a_lost_keychain_clears_the_record_of_the_dead_code() {
        let drive = "d_k35_recover";
        let b: Arc<dyn KeyringStore> = Arc::new(azul_storage::keyring::MemoryKeyring::new());
        let (new_code, _auto, new_key, bucket, record) = rotated_elsewhere(drive, Arc::clone(&b));
        let old_key = device::load_drive_key(b.as_ref(), drive)
            .unwrap()
            .expect("B held the old key");
        // B's keychain is gone; its drives file still says which key it opened the drive with.
        b.delete(&device::drive_key_entry(drive)).unwrap();
        let auto = wrap_with(
            Arc::clone(&b),
            Some(Arc::new(MemoryProvider)),
            DriveId::named(drive),
            bucket,
            EncryptionRecord {
                encrypted: true,
                key_id: Some(old_key.id().to_hex()),
            },
            SlotId::named("slot-1"),
            &crate::KeyRecords::default(),
        );
        let mut states = vec![record];
        assert!(
            matches!(
                crate::recovery::drill_answer(
                    states[0].recovery_key.as_deref(),
                    drive,
                    &new_code.to_text()
                ),
                crate::recovery::DrillAnswer::NotTheCode
            ),
            "premise: the dead code's key refuses the live code (what the user saw)"
        );

        let key_changed =
            recover_job(b.as_ref(), &auto, &new_code).expect("the new code opens the drive");
        assert_eq!(
            device::load_drive_key(b.as_ref(), drive)
                .unwrap()
                .map(|key| key.id()),
            Some(new_key.id())
        );
        assert!(
            key_changed,
            "the key B takes is not the one its drives file recorded: the drive's keys were changed"
        );
        assert!(recovered_with(&mut states, drive, key_changed));
        let state = &states[0];
        assert_eq!(
            (
                state.recovery_key.clone(),
                state.code_checked,
                state.code_made
            ),
            (None, None, None)
        );
        assert_eq!(state.registration, Registration::Unknown);
        assert!(
            matches!(
                crate::recovery::drill_answer(
                    state.recovery_key.as_deref(),
                    drive,
                    &new_code.to_text()
                ),
                crate::recovery::DrillAnswer::AskTheBucket(_)
            ),
            "the drill asks the bucket's wrap, which the live code opens"
        );
    }

    /// X-DELTA-KEYS3-5: the same through a join code (`JoinKeyAdopted` ends as `Recovered`), and a recovery
    /// with the key the drives file recorded changes nothing.
    #[test]
    fn x_delta_keys3_5_a_join_after_a_lost_keychain_says_so_and_the_recorded_key_says_no_change() {
        let drive = "d_k35_join";
        let b: Arc<dyn KeyringStore> = Arc::new(azul_storage::keyring::MemoryKeyring::new());
        let (_code, _auto, new_key, bucket, _record) = rotated_elsewhere(drive, Arc::clone(&b));
        let old_key = device::load_drive_key(b.as_ref(), drive).unwrap().unwrap();
        b.delete(&device::drive_key_entry(drive)).unwrap();
        let wrapped = |recorded: &azul_storage::crypto::DriveKey| {
            wrap_with(
                Arc::clone(&b),
                Some(Arc::new(MemoryProvider)),
                DriveId::named(drive),
                bucket.clone(),
                EncryptionRecord {
                    encrypted: true,
                    key_id: Some(recorded.id().to_hex()),
                },
                SlotId::named("slot-1"),
                &crate::KeyRecords::default(),
            )
        };
        let invite = invited(bucket.as_ref(), drive, &new_key);
        let seal = device::invite_text(&invite).to_string();
        let (result, left) = adopt_join_key_noting(
            b.as_ref(),
            &wrapped(&old_key),
            &seal,
            Some(&new_key.id().to_hex()),
        );
        assert_eq!(left, None);
        assert_eq!(
            result,
            Ok(true),
            "B's drives file recorded the old key; the join brought the new one"
        );
        // The same join for a computer whose drives file already records the NEW key: nothing changed.
        b.delete(&device::drive_key_entry(drive)).unwrap();
        let invite = invited(bucket.as_ref(), drive, &new_key);
        let seal = device::invite_text(&invite).to_string();
        let (result, _) = adopt_join_key_noting(
            b.as_ref(),
            &wrapped(&new_key),
            &seal,
            Some(&new_key.id().to_hex()),
        );
        assert_eq!(result, Ok(false), "the recorded key is the key taken");
    }

    /// X-DELTA-KEYS2-5: the join with a code from the computer that rotated, the other way into
    /// the same outcome (`JoinKeyAdopted` becomes `Recovered`).
    #[test]
    fn x_delta_keys2_5_a_join_with_a_key_changed_elsewhere_says_so() {
        let drive = "d_k25c";
        let b: Arc<dyn KeyringStore> = Arc::new(azul_storage::keyring::MemoryKeyring::new());
        let (_code, auto, new_key, bucket, _record) = rotated_elsewhere(drive, Arc::clone(&b));
        let invite = invited(bucket.as_ref(), drive, &new_key);
        let seal = device::invite_text(&invite).to_string();
        let (result, left) =
            adopt_join_key_noting(b.as_ref(), &auto, &seal, Some(&new_key.id().to_hex()));
        assert_eq!(left, None);
        assert_eq!(result, Ok(true), "the key is another than the one B held");
    }

    // ==== X-DELTA-KEYS3-1: a rotation that never returns ====

    /// The call of a rotation's job after which a test lets the process die: everything after it - the
    /// job's later steps, its outcome, the window's save - never happens, and what the next start finds is
    /// the keyring, the bucket and the settings FILE as they were at that call. The cells of the review's
    /// crash table (rotation.rs R0, R15, R16, R17a, R17b).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Last {
        /// R0: the account's lockdown - the job's first irreversible step, after the record's forgetting.
        Lockdown,
        /// R15: the recovery wrap put - the old code's wrap is the new code's now, which nobody has seen.
        RecoveryWrap,
        /// R16: the journal deleted.
        Journal,
        /// R17a: `drive-key-previous` deleted: the keyring reads as a finished key change.
        PreviousKey,
        /// R17b: `drive-key-next` deleted - the key change is over in the keyring and the bucket.
        NextKey,
    }

    /// A bucket of a process that dies after its last call: every call after it fails.
    struct DiesBucket {
        inner: Arc<azul_storage::meta::MemoryBucket>,
        dead: Arc<AtomicBool>,
        /// The put of this key is the last call.
        last_put: Option<&'static str>,
        /// The delete of this key is the last call.
        last_delete: Option<&'static str>,
    }

    /// What every call of a dead process gets.
    fn the_process_is_gone() -> azul_storage::DriveError {
        azul_storage::DriveError::Transport(String::from("the process is gone"))
    }

    impl Drive for DiesBucket {
        fn list(
            &self,
            request: &azul_storage::ListRequest,
        ) -> Result<azul_storage::ListPage, azul_storage::DriveError> {
            if self.dead.load(Ordering::SeqCst) {
                return Err(the_process_is_gone());
            }
            self.inner.list(request)
        }
        fn get(&self, key: &str) -> Result<Vec<u8>, azul_storage::DriveError> {
            if self.dead.load(Ordering::SeqCst) {
                return Err(the_process_is_gone());
            }
            self.inner.get(key)
        }
        fn get_range(
            &self,
            key: &str,
            range: azul_storage::ByteRange,
        ) -> Result<Vec<u8>, azul_storage::DriveError> {
            if self.dead.load(Ordering::SeqCst) {
                return Err(the_process_is_gone());
            }
            self.inner.get_range(key, range)
        }
        fn put(&self, key: &str, bytes: &[u8]) -> Result<(), azul_storage::DriveError> {
            if self.dead.load(Ordering::SeqCst) {
                return Err(the_process_is_gone());
            }
            self.inner.put(key, bytes)?;
            if self.last_put == Some(key) {
                self.dead.store(true, Ordering::SeqCst);
            }
            Ok(())
        }
        fn delete(&self, key: &str) -> Result<(), azul_storage::DriveError> {
            if self.dead.load(Ordering::SeqCst) {
                return Err(the_process_is_gone());
            }
            self.inner.delete(key)?;
            if self.last_delete == Some(key) {
                self.dead.store(true, Ordering::SeqCst);
            }
            Ok(())
        }
        fn head(&self, key: &str) -> Result<azul_storage::ObjectInfo, azul_storage::DriveError> {
            if self.dead.load(Ordering::SeqCst) {
                return Err(the_process_is_gone());
            }
            self.inner.head(key)
        }
        fn put_if(
            &self,
            key: &str,
            bytes: &[u8],
            condition: &azul_storage::Precondition,
        ) -> Result<Option<String>, azul_storage::DriveError> {
            if self.dead.load(Ordering::SeqCst) {
                return Err(the_process_is_gone());
            }
            let tag = self.inner.put_if(key, bytes, condition)?;
            if self.last_put == Some(key) {
                self.dead.store(true, Ordering::SeqCst);
            }
            Ok(tag)
        }
    }

    /// A keyring of a process that dies after its last call.
    struct DiesKeyring {
        inner: azul_storage::keyring::MemoryKeyring,
        dead: Arc<AtomicBool>,
        /// The delete of this entry is the last call.
        last_delete: Option<String>,
    }

    impl DiesKeyring {
        fn alive(&self) -> Result<(), azul_storage::keyring::KeyringError> {
            if self.dead.load(Ordering::SeqCst) {
                return Err(azul_storage::keyring::KeyringError::Failed(String::from(
                    "the process is gone",
                )));
            }
            Ok(())
        }
    }

    impl KeyringStore for DiesKeyring {
        fn get(&self, key: &str) -> Result<Option<String>, azul_storage::keyring::KeyringError> {
            self.alive()?;
            self.inner.get(key)
        }
        fn set(&self, key: &str, secret: &str) -> Result<(), azul_storage::keyring::KeyringError> {
            self.alive()?;
            self.inner.set(key, secret)
        }
        fn delete(&self, key: &str) -> Result<(), azul_storage::keyring::KeyringError> {
            self.alive()?;
            self.inner.delete(key)?;
            if self.last_delete.as_deref() == Some(key) {
                self.dead.store(true, Ordering::SeqCst);
            }
            Ok(())
        }
    }

    /// A drive whose "I was hacked" job was killed after `last`: the world the next start finds.
    struct Killed {
        drive: &'static str,
        /// The settings folder: what the dead process had written to it, and nothing else.
        settings: azul_storage::testing::TempDir,
        /// The bucket, as it was at the last call.
        bucket: Arc<azul_storage::meta::MemoryBucket>,
        /// The keyring, as it was at the last call (a read of it does not die).
        keyring: Arc<DiesKeyring>,
        /// The code on the paper that was typed back right before the rotation.
        old_code: RecoveryCode,
        /// The drive key before the job.
        old_key: azul_storage::crypto::DriveKey,
    }

    /// A rotation job killed after `last`: the world the next start finds, and what the job saw.
    struct KilledRotation {
        killed: Killed,
        /// What the job returned before the process died (to nobody).
        returned: Result<RotationDone, RotationStopped>,
        /// What the settings file held when the lockdown ran - `None` when no lockdown ran.
        at_the_lockdown: Arc<Mutex<Option<AtTheLockdown>>>,
    }

    /// What the settings file held when the lockdown ran: `(code_checked, recovery_key)`, and whether the
    /// rotation had begun in the keyring.
    type AtTheLockdown = ((Option<u64>, Option<String>), bool);

    /// The settings file as a start reads it.
    fn settings_file(dir: &azul_storage::testing::TempDir) -> crate::model::Settings {
        let text = std::fs::read_to_string(dir.path().join(crate::SETTINGS_KEY)).unwrap();
        crate::model::Settings::parse(&text).expect("a settings file")
    }

    /// The job of "I was hacked" as the app runs it - `rotation_marked`, then `rotate_job` - over a drive
    /// whose code was typed back right and registered, with the process dying after `last`.
    fn rotation_killed_after(drive: &'static str, last: Last) -> KilledRotation {
        use azul_storage::{meta::MemoryBucket, testing::TempDir};
        let dead = Arc::new(AtomicBool::new(false));
        let bucket = Arc::new(MemoryBucket::new());
        let (previous_entry, next_entry) = device::rotation_key_entries(drive);
        let keyring = Arc::new(DiesKeyring {
            inner: azul_storage::keyring::MemoryKeyring::new(),
            dead: Arc::clone(&dead),
            last_delete: match last {
                Last::PreviousKey => Some(previous_entry),
                Last::NextKey => Some(next_entry),
                _ => None,
            },
        });
        let kdf = RecoveryKdf::with_cost(64, 1, 1).unwrap();
        let (old_key, old_code) =
            device::setup_new_drive(bucket.as_ref(), keyring.as_ref(), drive, kdf).unwrap();

        // The settings as the first sheet and the drill left them, on disk through the app's own writer.
        let settings = TempDir::new("killed-rotation");
        let settings_drive = LocalDrive::new(settings.path().to_path_buf());
        let mut start = crate::model::Settings::default();
        start
            .recovery
            .drives
            .push(checked_and_registered(drive, &old_code));
        crate::save_settings_merged(&settings_drive, &crate::model::Settings::default(), &start)
            .unwrap();
        assert_eq!(
            state_of(&settings_file(&settings).recovery.drives, drive)
                .and_then(|state| state.code_checked),
            Some(200),
            "premise: the code was typed back right, and it is on disk"
        );

        let dies: Arc<dyn Drive> = Arc::new(DiesBucket {
            inner: Arc::clone(&bucket),
            dead: Arc::clone(&dead),
            last_put: (last == Last::RecoveryWrap)
                .then_some(azul_storage::crypto::keys::RECOVERY_KEY_FILE),
            last_delete: (last == Last::Journal).then_some(rotation::JOURNAL_FILE),
        });
        let auto = wrap_with(
            keyring.clone(),
            Some(Arc::new(RekeyingProvider)),
            DriveId::named(drive),
            dies,
            EncryptionRecord::default(),
            SlotId::named("slot-1"),
            &crate::KeyRecords::default(),
        );

        // What `rotate_confirmed` does, then what the worker thread does.
        let mut mine = start.clone();
        let (taken, before) = rotation_marked(Some(settings_drive), &start, &mut mine, drive);
        let at_the_lockdown = Arc::new(Mutex::new(None));
        let lockdown = {
            let (at, dir, inner, dead) = (
                Arc::clone(&at_the_lockdown),
                settings.path().to_path_buf(),
                Arc::clone(&keyring),
                Arc::clone(&dead),
            );
            move || -> Result<(), String> {
                let text = std::fs::read_to_string(dir.join(crate::SETTINGS_KEY))
                    .map_err(|e| e.to_string())?;
                let saved = crate::model::Settings::parse(&text).ok_or("no settings file")?;
                let state = state_of(&saved.recovery.drives, drive).ok_or("no record")?;
                let begun = rotation::begun(&inner.inner, drive).map_err(|e| e.to_string())?;
                *at.lock().unwrap() =
                    Some(((state.code_checked, state.recovery_key.clone()), begun));
                if last == Last::Lockdown {
                    dead.store(true, Ordering::SeqCst);
                    return Err(String::from("the process is gone"));
                }
                Ok(())
            }
        };
        let returned = rotate_job(
            &auto,
            keyring.as_ref(),
            &RotateCalls {
                lockdown: &lockdown,
                kdf: &cheap_kdf,
            },
            None,
            None,
            taken,
            before,
        );
        assert!(
            dead.load(Ordering::SeqCst),
            "premise: the call the process dies after was made ({last:?})"
        );
        KilledRotation {
            killed: Killed {
                drive,
                settings,
                bucket,
                keyring,
                old_code,
                old_key,
            },
            returned,
            at_the_lockdown,
        }
    }

    /// What a drill did ([`a_drill`]).
    struct DrillRun {
        /// What was looked at in the bucket (`None`: the typed text was no code, or not the drive's: nothing).
        asked: Option<WrapLook>,
        /// What the look found (`None`: nothing was looked at).
        answer: Option<Result<WrapAnswer, String>>,
        /// Whether the drill passed: it set `code_checked` in the record.
        passed: bool,
    }

    /// A drill with the paper `typed` as the window runs it, on the production functions and nothing but them:
    /// the offline answer (`drill_answer`, what `on_drill_check` asks), the worker's look at the bucket's wrap
    /// (`check_wrap`, what the CheckCode job runs - for the record's code too, X-DELTA-KEYS5-1) and the record's
    /// part of a pass (`record_drill_passed`, what `drill_passed` writes after `bucket_answered`).
    fn a_drill(
        record: &mut crate::recovery_health::RecoveryState,
        bucket: &dyn Drive,
        keyring: &dyn KeyringStore,
        drive: &str,
        typed: &str,
    ) -> DrillRun {
        let (code, look) =
            match crate::recovery::drill_answer(record.recovery_key.as_deref(), drive, typed) {
                crate::recovery::DrillAnswer::Matches(code) => (code, WrapLook::Key),
                crate::recovery::DrillAnswer::AskTheBucket(code) => (code, WrapLook::KeyAndCode),
                crate::recovery::DrillAnswer::NotTheCode
                | crate::recovery::DrillAnswer::NotACode => {
                    return DrillRun {
                        asked: None,
                        answer: None,
                        passed: false,
                    };
                }
            };
        let answer = check_wrap(bucket, keyring, drive, &code, look);
        let passed = answer == Ok(WrapAnswer::Holds);
        if passed {
            crate::recovery::record_drill_passed(
                record,
                1_000,
                Some(recovery_key_of(&code, drive).public_base64()),
            );
        }
        DrillRun {
            asked: Some(look),
            answer: Some(answer),
            passed,
        }
    }

    /// What the next start does and finds.
    struct NextStart {
        /// The recovery record as the settings file holds it, after the drill.
        record: crate::recovery_health::RecoveryState,
        /// What opening a folder does ([`unfinished_setup`]).
        guard: UnfinishedSetup,
        /// Whether the drill of the paper `typed` passed (and so set `code_checked`).
        drill_passed: bool,
        /// Whether the record held no key of the code, so the drill had to open the bucket's wrap with it
        /// ([`WrapLook::KeyAndCode`]).
        asked_the_bucket: bool,
        /// The keyring entries a "Remove drive" right after kept.
        kept: Vec<String>,
        /// The drive key the keyring holds after the removal.
        key_after: Option<azul_storage::crypto::DriveKey>,
    }

    /// The next start: the folder's guard, the drill with the paper `typed` as the window answers it
    /// (`on_drill_check`'s `drill_answer`, the worker's check of the wrap, `drill_passed`'s record), and
    /// "Remove drive" on what the record says then.
    fn the_next_start(killed: &Killed, typed: &RecoveryCode) -> NextStart {
        let mut states = settings_file(&killed.settings).recovery.drives;
        let drive = killed.drive;
        // A registration that was pending when the process died is sent again at every start
        // (`registrations_to_retry`) and the token server has it: what it answers for is the CODE THE
        // REQUEST NAMES, whatever the wrap holds by then.
        for state in &mut states {
            if let Registration::Pending(pending) = state.registration.clone() {
                state.registration_answered(
                    &pending.public_key,
                    RegistrationAnswer::Done { findable: None },
                );
            }
        }
        let guard = unfinished_setup(state_of(&states, drive), false);
        let record = state_mut(&mut states, drive);
        let run = a_drill(
            record,
            killed.bucket.as_ref(),
            &killed.keyring.inner,
            drive,
            &typed.to_text(),
        );
        let asked_the_bucket = run.asked == Some(WrapLook::KeyAndCode);
        let passed = run.passed;
        let record = record.clone();
        let report = forget_job(
            &killed.keyring.inner,
            drive,
            &no_places(),
            true,
            crate::recovery_health::token_facts(&states, drive),
            None,
        );
        assert!(report.complete());
        NextStart {
            record,
            guard,
            drill_passed: passed,
            asked_the_bucket,
            kept: report.kept().iter().map(|k| k.what.clone()).collect(),
            key_after: device::load_drive_key(&killed.keyring.inner, drive).unwrap(),
        }
    }

    /// What every cell after the wrap has in common: the settings file holds neither the check nor the key
    /// of the old paper, the drill with the old paper asks the bucket's wrap and does not pass it, the
    /// check stays forgotten, and "Remove drive" keeps the drive key (the only copy of the new one).
    fn the_old_paper_opens_nothing(killed: &Killed, cell: &str) -> NextStart {
        the_old_paper_opens_nothing_after(killed, cell, UnfinishedSetup::Drill)
    }

    /// [`the_old_paper_opens_nothing`] for a record whose guard is `guard` at the next start.
    fn the_old_paper_opens_nothing_after(
        killed: &Killed,
        cell: &str,
        guard: UnfinishedSetup,
    ) -> NextStart {
        let next = the_next_start(killed, &killed.old_code);
        assert_eq!(
            next.guard, guard,
            "{cell}: what opening the drive's folder does at the next start"
        );
        assert!(
            next.asked_the_bucket,
            "{cell}: the drill compares the typed code with the wrap in the bucket, not with a key of the \
             settings that may belong to a wrap that is gone: {:?}",
            next.record
        );
        assert!(
            !next.drill_passed,
            "{cell}: the old paper does not open the new wrap, and the drill must not pass it"
        );
        assert_eq!(
            next.record.code_checked, None,
            "{cell}: the check stays forgotten"
        );
        assert!(
            next.kept.contains(&device::drive_key_entry(killed.drive)),
            "{cell}: Remove drive keeps the drive key: {:?}",
            next.kept
        );
        assert!(
            next.key_after.is_some(),
            "{cell}: the keyring still holds the key the drive's index is sealed under"
        );
        next
    }

    /// X-DELTA-KEYS3-1, cell R15 of the crash table (the recovery wrap put, the process dies): the
    /// settings file has no key to compare the old paper with, so the drill asks the wrap, which holds the
    /// new code now. The rotation is not over in the keyring (the journal and both keys are there): Remove
    /// drive is refused for the key change that is not over, drill or no drill.
    #[test]
    fn x_delta_keys3_1_r15_a_rotation_killed_after_its_wrap_does_not_pass_the_old_paper() {
        let KilledRotation { killed, .. } = rotation_killed_after("d_k31_r15", Last::RecoveryWrap);
        let next = the_old_paper_opens_nothing(&killed, "R15");
        assert!(
            rotation::unfinished(&killed.keyring.inner, killed.drive).unwrap(),
            "the key change is not over: the keyring holds both keys of the rotation"
        );
        assert!(next
            .kept
            .contains(&device::rotation_key_entries(killed.drive).1));
    }

    /// X-DELTA-KEYS3-1, cell R16 (the journal deleted too).
    #[test]
    fn x_delta_keys3_1_r16_a_rotation_killed_after_its_journal_does_not_pass_the_old_paper() {
        let KilledRotation { killed, .. } = rotation_killed_after("d_k31_r16", Last::Journal);
        the_old_paper_opens_nothing(&killed, "R16");
    }

    /// X-DELTA-KEYS3-1, cell R17a - the one that lost the data: `drive-key-previous` is gone and the keyring
    /// reads as a finished key change (the new key is the drive key and the next key), the settings file
    /// held the old paper's public key, the drill passed the old paper offline, `code_checked` was set and
    /// "Remove drive" erased the only copy of the new key, whose wrap opens with a code nobody saw.
    #[test]
    fn x_delta_keys3_1_r17a_a_rotation_killed_after_its_previous_key_does_not_pass_the_old_paper() {
        let KilledRotation { killed, .. } = rotation_killed_after("d_k31_r17a", Last::PreviousKey);
        assert!(
            !rotation::unfinished(&killed.keyring.inner, killed.drive).unwrap(),
            "premise: with the previous key gone the keyring reads as finished (the judge's Active)"
        );
        let next = the_old_paper_opens_nothing(&killed, "R17a");
        assert!(
            next.kept
                .contains(&device::rotation_key_entries(killed.drive).1),
            "even the next-key entry stays: {:?}",
            next.kept
        );
        let key = next.key_after.expect("the drive key");
        assert_ne!(
            key.id(),
            killed.old_key.id(),
            "the key the drive has now, not the old one"
        );
    }

    /// X-DELTA-KEYS3-1, cell R17b: both entries are gone and the key change is over in the keyring and the
    /// bucket; only the outcome - the new code, the settings' record of it - never reached the window.
    #[test]
    fn x_delta_keys3_1_r17b_a_rotation_killed_after_its_last_step_does_not_pass_the_old_paper() {
        let KilledRotation {
            killed, returned, ..
        } = rotation_killed_after("d_k31_r17b", Last::NextKey);
        let done = returned
            .as_ref()
            .ok()
            .expect("the job's last call is the process's last, so the job returned - to nobody");
        assert!(done.left_over.is_empty(), "{:?}", done.left_over);
        the_old_paper_opens_nothing(&killed, "R17b");
    }

    /// X-DELTA-KEYS3-1, the cell before the wrap: the process dies at the account's lockdown, the wrap is the
    /// old paper's still. The record was forgotten on disk BEFORE the lockdown (the job's `before`, with
    /// nothing of the rotation in the keyring yet), the drill asks the wrap, and the paper that IS the
    /// wrap's passes it - what the forgetting costs a user is one drill, never a drive nobody can open.
    #[test]
    fn x_delta_keys3_1_r0_the_forgetting_is_on_disk_before_the_lockdown_and_the_old_paper_still_passes_the_wrap(
    ) {
        let KilledRotation {
            killed,
            returned,
            at_the_lockdown,
        } = rotation_killed_after("d_k31_r0", Last::Lockdown);
        assert!(returned.is_err(), "the lockdown never answered");
        let seen = at_the_lockdown
            .lock()
            .unwrap()
            .clone()
            .expect("the lockdown ran");
        assert_eq!(
            seen,
            ((None, None), false),
            "when the lockdown ran, the file held neither the check nor the key, and no key of the \
             rotation was in the keyring yet"
        );
        let next = the_next_start(&killed, &killed.old_code);
        assert!(next.asked_the_bucket, "{:?}", next.record);
        assert!(
            next.drill_passed,
            "the wrap is the old paper's: the drill passes through the bucket"
        );
        assert!(
            next.record.code_checked.is_some() && next.record.recovery_key.is_some(),
            "and records both again: {:?}",
            next.record
        );
        assert!(
            next.kept.is_empty() && next.key_after.is_none(),
            "a removal after a drill that passed is the one the checked code allows: the drive's keys \
             were not changed, and the paper opens them ({:?})",
            next.kept
        );
    }

    /// The twin of a rotation, found by the same sweep: a drive whose setup's sheet was never passed (its code
    /// is not registered at the token server yet) gets a NEW code when its folder opens - the job replaces the
    /// recovery wrap - and the process dies right after the wrap was put. Returns the world the next start
    /// finds: the record is the settings file's, the wrap holds a code nobody saw.
    fn new_code_killed_after_its_wrap(drive: &'static str) -> Killed {
        use crate::recovery_health::PendingRegistration;
        use azul_storage::{meta::MemoryBucket, testing::TempDir};
        let dead = Arc::new(AtomicBool::new(false));
        let bucket = Arc::new(MemoryBucket::new());
        let keyring = Arc::new(DiesKeyring {
            inner: azul_storage::keyring::MemoryKeyring::new(),
            dead: Arc::clone(&dead),
            last_delete: None,
        });
        let kdf = RecoveryKdf::with_cost(64, 1, 1).unwrap();
        let (old_key, old_code) =
            device::setup_new_drive(bucket.as_ref(), keyring.as_ref(), drive, kdf).unwrap();

        // The first sheet was shown and closed unread; the registration of its code is still pending.
        let settings = TempDir::new("killed-new-code");
        let settings_drive = LocalDrive::new(settings.path().to_path_buf());
        let mut start = crate::model::Settings::default();
        let mut owed = crate::recovery_health::RecoveryState::new(drive);
        let old_public = recovery_key_of(&old_code, drive).public_base64();
        owed.code_made(100, Some(old_public.clone()));
        owed.registration_started(PendingRegistration {
            public_key: old_public,
            ..PendingRegistration::default()
        });
        assert!(setup_unfinished(Some(&owed)), "premise: the sheet is owed");
        start.recovery.drives.push(owed);
        crate::save_settings_merged(&settings_drive, &crate::model::Settings::default(), &start)
            .unwrap();

        let dies: Arc<dyn Drive> = Arc::new(DiesBucket {
            inner: Arc::clone(&bucket),
            dead: Arc::clone(&dead),
            last_put: Some(azul_storage::crypto::keys::RECOVERY_KEY_FILE),
            last_delete: None,
        });
        let auto = wrap_with(
            keyring.clone(),
            Some(Arc::new(RekeyingProvider)),
            DriveId::named(drive),
            dies,
            EncryptionRecord::default(),
            SlotId::named("slot-1"),
            &crate::KeyRecords::default(),
        );
        // What `guard_unfinished_setup` does, then what the worker thread does.
        let before = mark_setup_first(settings_drive, start.clone(), start, drive, false, 5_000);
        let made = new_code_job(&auto, keyring.as_ref(), &cheap_kdf, Some(before));
        assert!(made.is_ok(), "the job made its code - to nobody: {made:?}");
        assert!(
            dead.load(Ordering::SeqCst),
            "premise: the wrap was the last call"
        );
        Killed {
            drive,
            settings,
            bucket,
            keyring,
            old_code,
            old_key,
        }
    }

    /// X-DELTA-KEYS3-1, the NewCode twin: the process died after the new code's wrap replaced the first one's,
    /// before the sheet or the outcome's save. The registration of the OLD code was pending and the token
    /// server has it at the next start, so the record said "registered, key of the old paper" while the wrap
    /// held a code nobody saw: a drill with the old paper - which the user still has - passed offline, set
    /// `code_checked`, and "Remove drive" took the only key of a drive whose wrap opens with the unseen code.
    /// The job's `before` took the old code's key and registration out of the record before the wrap moved.
    #[test]
    fn x_delta_keys3_1_new_code_killed_after_its_wrap_does_not_pass_the_old_paper() {
        let killed = new_code_killed_after_its_wrap("d_k31_nc");
        let file = state_of(
            &settings_file(&killed.settings).recovery.drives,
            killed.drive,
        )
        .cloned()
        .expect("a record");
        assert_eq!(
            file.recovery_key, None,
            "no key of the old paper in the file"
        );
        assert_eq!(
            file.registration,
            Registration::Unknown,
            "nor a registration of it"
        );
        let next = the_old_paper_opens_nothing_after(&killed, "NewCode", UnfinishedSetup::NewCode);
        assert!(
            next.kept.contains(&device::drive_key_entry(killed.drive)),
            "{:?}",
            next.kept
        );
    }

    // ==== X-DELTA-KEYS3-6 / X-DELTA-INTEGRITY3-3: the jobs that ask the key permits are entered ====

    /// What a job returns for a refusal of the key permit: the drive error's own text
    /// (`DriveError::Denied` renders "not allowed: ..."), the table's sentence in it.
    fn not_allowed(why: keystate::Refusal, drive: &str) -> String {
        azul_storage::DriveError::Denied {
            message: why.sentence(drive),
        }
        .to_string()
    }

    /// A drive whose "I was hacked" stopped after its Members step (the recovery wrap refused): the keyring
    /// holds DK = N = K2 and P = K1, the key change is not over. What every job that writes a wrap, hands
    /// out the key or opens the repository for a restore must refuse - in the sentence of the table.
    fn a_rotation_stopped_after_its_members_step(
        drive: &str,
        keyring: Arc<dyn KeyringStore>,
    ) -> Arc<azul_storage::meta::MemoryBucket> {
        use azul_storage::{crypto::keys::RECOVERY_KEY_FILE, meta::MemoryBucket};
        let kdf = RecoveryKdf::with_cost(64, 1, 1).unwrap();
        let bucket = Arc::new(MemoryBucket::new());
        device::setup_new_drive(bucket.as_ref(), keyring.as_ref(), drive, kdf.clone()).unwrap();
        let refusing: Arc<dyn Drive> =
            Arc::new(RefusesWritesOf(Arc::clone(&bucket), RECOVERY_KEY_FILE));
        assert!(
            rotate_asked(refusing, keyring.as_ref(), drive, &RekeyingProvider, kdf).is_err(),
            "premise: the recovery wrap is the step that is refused"
        );
        assert!(rotation::unfinished(keyring.as_ref(), drive).unwrap());
        bucket
    }

    fn drive_over(
        drive: &str,
        keyring: Arc<dyn KeyringStore>,
        bucket: Arc<azul_storage::meta::MemoryBucket>,
    ) -> Arc<AutoEncrypted> {
        wrap_with(
            keyring,
            Some(Arc::new(MemoryProvider)),
            DriveId::named(drive),
            bucket,
            EncryptionRecord::default(),
            SlotId::named("slot-1"),
            &crate::KeyRecords::default(),
        )
    }

    /// The NewCode job (a folder opened on a drive whose sheet was never passed) enters the key permit: with
    /// a key change that is not over it is refused with the table's sentence and the first wrap stays as it is.
    #[test]
    fn x_delta_keys3_6_the_new_code_job_is_refused_while_a_key_change_is_not_over() {
        let drive = "d_k36_newcode";
        let keyring: Arc<dyn KeyringStore> = Arc::new(azul_storage::keyring::MemoryKeyring::new());
        let bucket = a_rotation_stopped_after_its_members_step(drive, Arc::clone(&keyring));
        let wrap = bucket
            .get(azul_storage::crypto::keys::RECOVERY_KEY_FILE)
            .unwrap();
        let auto = drive_over(drive, Arc::clone(&keyring), Arc::clone(&bucket));
        let made = new_code_job(&auto, keyring.as_ref(), &cheap_kdf, None);
        assert_eq!(
            made.as_ref().err().map(String::as_str),
            Some(not_allowed(keystate::Refusal::WrapMayChange, drive).as_str()),
            "{made:?}"
        );
        assert_eq!(
            bucket
                .get(azul_storage::crypto::keys::RECOVERY_KEY_FILE)
                .unwrap(),
            wrap,
            "the recovery wrap is as the stopped rotation left it"
        );
    }

    // ==== X-DELTA-KEYS4-2: a new code never replaces a wrap it did not look at ====

    /// A bucket over a memory bucket that meets a new code's wrap as it is not: a head or a read of the first
    /// recovery wrap that fails, or another device's wrap that lands just before the first conditional put
    /// of it (a rotation that commits between the look and the put).
    struct WrapFaults {
        inner: Arc<azul_storage::meta::MemoryBucket>,
        head_fails: bool,
        get_fails: bool,
        /// The put of the wrap (plain or conditional) fails and writes nothing.
        put_fails: bool,
        /// Written over the wrap just before the first conditional put of it goes in.
        lands_first: Mutex<Option<Vec<u8>>>,
        /// The writes of the wrap (plain or conditional) the inner bucket took.
        wrap_writes: std::sync::atomic::AtomicUsize,
    }

    impl WrapFaults {
        fn over(inner: &Arc<azul_storage::meta::MemoryBucket>) -> WrapFaults {
            WrapFaults {
                inner: Arc::clone(inner),
                head_fails: false,
                get_fails: false,
                put_fails: false,
                lands_first: Mutex::new(None),
                wrap_writes: std::sync::atomic::AtomicUsize::new(0),
            }
        }

        fn cut() -> azul_storage::DriveError {
            azul_storage::DriveError::Transport(String::from("the connection was cut"))
        }
    }

    impl Drive for WrapFaults {
        fn list(
            &self,
            request: &azul_storage::ListRequest,
        ) -> Result<azul_storage::ListPage, azul_storage::DriveError> {
            self.inner.list(request)
        }
        fn get(&self, key: &str) -> Result<Vec<u8>, azul_storage::DriveError> {
            if self.get_fails && key == azul_storage::crypto::keys::RECOVERY_KEY_FILE {
                return Err(WrapFaults::cut());
            }
            self.inner.get(key)
        }
        fn get_range(
            &self,
            key: &str,
            range: azul_storage::ByteRange,
        ) -> Result<Vec<u8>, azul_storage::DriveError> {
            self.inner.get_range(key, range)
        }
        fn put(&self, key: &str, bytes: &[u8]) -> Result<(), azul_storage::DriveError> {
            if key == azul_storage::crypto::keys::RECOVERY_KEY_FILE {
                if self.put_fails {
                    return Err(WrapFaults::cut());
                }
                self.wrap_writes.fetch_add(1, Ordering::SeqCst);
            }
            self.inner.put(key, bytes)
        }
        fn delete(&self, key: &str) -> Result<(), azul_storage::DriveError> {
            self.inner.delete(key)
        }
        fn head(&self, key: &str) -> Result<azul_storage::ObjectInfo, azul_storage::DriveError> {
            if self.head_fails && key == azul_storage::crypto::keys::RECOVERY_KEY_FILE {
                return Err(WrapFaults::cut());
            }
            self.inner.head(key)
        }
        fn put_if(
            &self,
            key: &str,
            bytes: &[u8],
            condition: &azul_storage::Precondition,
        ) -> Result<Option<String>, azul_storage::DriveError> {
            if key == azul_storage::crypto::keys::RECOVERY_KEY_FILE {
                if self.put_fails {
                    return Err(WrapFaults::cut());
                }
                if let Some(other) = self.lands_first.lock().unwrap().take() {
                    self.inner.put(key, &other)?;
                }
                self.wrap_writes.fetch_add(1, Ordering::SeqCst);
            }
            self.inner.put_if(key, bytes, condition)
        }
    }

    /// A [`Before`] that notes it ran and what the bucket's wrap was when it did.
    fn noting_before(
        bucket: &Arc<azul_storage::meta::MemoryBucket>,
    ) -> (Before, Arc<Mutex<Option<Vec<u8>>>>) {
        let seen = Arc::new(Mutex::new(None));
        let bucket = Arc::clone(bucket);
        let note = Arc::clone(&seen);
        let before: Before = Box::new(move || {
            *note.lock().unwrap() = Some(
                bucket
                    .get(azul_storage::crypto::keys::RECOVERY_KEY_FILE)
                    .map_err(|e| e.to_string())?,
            );
            Ok(())
        });
        (before, seen)
    }

    /// A drive made on this computer (its keyring holds its key; the sheet is owed), the code of its first
    /// paper and its bucket.
    fn a_drive_made_here(
        drive: &str,
    ) -> (
        Arc<dyn KeyringStore>,
        Arc<azul_storage::meta::MemoryBucket>,
        RecoveryCode,
    ) {
        let keyring: Arc<dyn KeyringStore> = Arc::new(azul_storage::keyring::MemoryKeyring::new());
        let bucket = Arc::new(azul_storage::meta::MemoryBucket::new());
        let kdf = RecoveryKdf::with_cost(64, 1, 1).unwrap();
        let (_key, code) =
            device::setup_new_drive(bucket.as_ref(), keyring.as_ref(), drive, kdf).unwrap();
        (keyring, bucket, code)
    }

    /// X-DELTA-KEYS4-2 (cell a): computer B made the drive and closed its sheet unread; computer A rotated the
    /// drive; B still holds the key from before, inside the credential window of its token, and opens the
    /// drive's folder. The NewCode job used to put a wrap of B's OLD key over `.azlin/keys/recovery.key`, which
    /// sealed the new key under A's new code: A's paper opened nothing and A's next drill was red. The wrap is
    /// looked at first now: it seals another key, the job is refused in the window's own words, the file is
    /// byte for byte what it was, the record forgot nothing, and A's code still opens it.
    #[test]
    fn x_delta_keys4_2_a_stale_device_that_makes_a_new_code_leaves_the_recovery_wrap_byte_identical(
    ) {
        let drive = "d_k42_stale";
        let b: Arc<dyn KeyringStore> = Arc::new(azul_storage::keyring::MemoryKeyring::new());
        let (new_code, auto, _new_key, bucket, _record) = rotated_elsewhere(drive, Arc::clone(&b));
        let file = azul_storage::crypto::keys::RECOVERY_KEY_FILE;
        let wrap = bucket.get(file).unwrap();
        let (before, ran) = noting_before(&bucket);
        let made = new_code_job(&auto, b.as_ref(), &cheap_kdf, Some(before));
        assert_eq!(
            made.as_ref().err().map(String::as_str),
            Some(NEW_CODE_OLD_KEY),
            "{made:?}"
        );
        assert!(new_code_was_left_unmade(NEW_CODE_OLD_KEY));
        assert_eq!(
            bucket.get(file).unwrap(),
            wrap,
            "the recovery wrap is byte for byte what A's rotation made it"
        );
        assert!(
            ran.lock().unwrap().is_none(),
            "the record forgot nothing: the job stopped before its first step"
        );
        assert!(
            load_recovery_wrap(bucket.as_ref())
                .unwrap()
                .open(drive, &new_code)
                .is_ok(),
            "A's paper still opens the drive's wrap"
        );
    }

    /// X-DELTA-KEYS4-2 (cell b, the control): the computer that holds the drive's key makes its new code as
    /// before - the record forgets while the old wrap is still in the bucket (X-DELTA-KEYS3-1's order stays),
    /// then the wrap is replaced: the old paper opens nothing, the new code opens the wrap.
    #[test]
    fn x_delta_keys4_2_a_current_device_replaces_the_wrap_after_the_record_forgot_and_only_the_new_code_opens_it(
    ) {
        let drive = "d_k42_current";
        let (keyring, bucket, old_code) = a_drive_made_here(drive);
        let file = azul_storage::crypto::keys::RECOVERY_KEY_FILE;
        let old_wrap = bucket.get(file).unwrap();
        let auto = drive_over(drive, Arc::clone(&keyring), Arc::clone(&bucket));
        let (before, ran) = noting_before(&bucket);
        let code = new_code_job(&auto, keyring.as_ref(), &cheap_kdf, Some(before)).expect("a code");
        assert_eq!(
            ran.lock().unwrap().as_ref(),
            Some(&old_wrap),
            "the record's forgetting ran while the old wrap was in the bucket"
        );
        assert_ne!(bucket.get(file).unwrap(), old_wrap, "the wrap was replaced");
        let wrap = load_recovery_wrap(bucket.as_ref()).unwrap();
        let new_code = RecoveryCode::parse(&code).expect("the code's text");
        assert!(wrap.open(drive, &new_code).is_ok(), "the new code opens it");
        assert!(
            matches!(wrap.open(drive, &old_code), Err(CryptoError::WrongKey)),
            "the old paper opens nothing any more"
        );
    }

    /// X-DELTA-KEYS4-2 (cell c): the wrap cannot be read - the head or the read fails - so what it seals is not
    /// known: the job is refused in the bucket's own words, nothing is written and the record forgot nothing
    /// (a wrap that cannot be read is Unknown and refuses).
    #[test]
    fn x_delta_keys4_2_a_wrap_that_cannot_be_read_is_not_replaced() {
        for (head_fails, get_fails, drive) in
            [(true, false, "d_k42_head"), (false, true, "d_k42_get")]
        {
            let (keyring, bucket, _old_code) = a_drive_made_here(drive);
            let file = azul_storage::crypto::keys::RECOVERY_KEY_FILE;
            let old_wrap = bucket.get(file).unwrap();
            let mut faults = WrapFaults::over(&bucket);
            faults.head_fails = head_fails;
            faults.get_fails = get_fails;
            let faults = Arc::new(faults);
            let auto = wrap_with(
                Arc::clone(&keyring),
                Some(Arc::new(MemoryProvider)),
                DriveId::named(drive),
                Arc::clone(&faults) as Arc<dyn Drive>,
                EncryptionRecord::default(),
                SlotId::named("slot-1"),
                &crate::KeyRecords::default(),
            );
            let (before, ran) = noting_before(&bucket);
            let made = new_code_job(&auto, keyring.as_ref(), &cheap_kdf, Some(before));
            let why = made.as_ref().err().cloned().expect("a refusal");
            assert!(why.contains("the connection was cut"), "{drive}: {why}");
            assert!(
                !new_code_was_left_unmade(&why),
                "{drive}: the bucket's own words"
            );
            assert_eq!(
                bucket.get(file).unwrap(),
                old_wrap,
                "{drive}: nothing was written"
            );
            assert_eq!(faults.wrap_writes.load(Ordering::SeqCst), 0, "{drive}");
            assert!(
                ran.lock().unwrap().is_none(),
                "{drive}: the record forgot nothing"
            );
        }
    }

    /// X-DELTA-KEYS4-2 (cell d): a rotation commits between the look and the put - another device's wrap lands
    /// then - so the put, which is made only while the wrap is the version looked at, is refused: the other
    /// device's wrap is byte for byte what it wrote, the user is told to open the drive again, and the next
    /// open's look finds a wrap of another key and refuses without writing.
    #[test]
    fn x_delta_keys4_2_a_wrap_that_moves_between_the_look_and_the_put_is_not_written_over() {
        use azul_storage::crypto::DriveKey;
        let drive = "d_k42_moved";
        let (keyring, bucket, _old_code) = a_drive_made_here(drive);
        let file = azul_storage::crypto::keys::RECOVERY_KEY_FILE;
        // The other device's rotation: a new key under a new code.
        let k2 = DriveKey::generate().unwrap();
        let c2 = RecoveryCode::generate().unwrap();
        let other = RecoveryWrap::seal(&k2, drive, &c2, cheap_kdf().unwrap())
            .unwrap()
            .to_bytes();
        let faults = WrapFaults::over(&bucket);
        *faults.lands_first.lock().unwrap() = Some(other.clone());
        let faults = Arc::new(faults);
        let auto = wrap_with(
            Arc::clone(&keyring),
            Some(Arc::new(MemoryProvider)),
            DriveId::named(drive),
            Arc::clone(&faults) as Arc<dyn Drive>,
            EncryptionRecord::default(),
            SlotId::named("slot-1"),
            &crate::KeyRecords::default(),
        );
        let (before, ran) = noting_before(&bucket);
        let made = new_code_job(&auto, keyring.as_ref(), &cheap_kdf, Some(before));
        assert_eq!(
            made.as_ref().err().map(String::as_str),
            Some(NEW_CODE_WRAP_MOVED),
            "{made:?}"
        );
        assert!(new_code_was_left_unmade(NEW_CODE_WRAP_MOVED));
        assert_eq!(
            bucket.get(file).unwrap(),
            other,
            "the other device's wrap is what the bucket holds, byte for byte"
        );
        assert!(
            ran.lock().unwrap().is_some(),
            "the look had passed: the record forgot (a drill asks the bucket: one drill, never a false yes)"
        );
        // The next open: the wrap seals another key now, so the look refuses and writes nothing.
        let again = new_code_job(&auto, keyring.as_ref(), &cheap_kdf, None);
        assert_eq!(
            again.as_ref().err().map(String::as_str),
            Some(NEW_CODE_OLD_KEY),
            "{again:?}"
        );
        assert_eq!(bucket.get(file).unwrap(), other);
    }

    /// X-DELTA-KEYS4-2, the row after the record's forgetting of the crash table: the process dies right after
    /// the record forgot (the settings are on disk) and before the put. The bucket's wrap is the old one's, and
    /// the next start - the same job again - makes its code.
    #[test]
    fn x_delta_keys4_2_a_kill_after_the_records_forgetting_and_before_the_put_leaves_the_old_wrap_and_the_next_start_makes_the_code(
    ) {
        let drive = "d_k42_kill";
        let (keyring, bucket, old_code) = a_drive_made_here(drive);
        let file = azul_storage::crypto::keys::RECOVERY_KEY_FILE;
        let old_wrap = bucket.get(file).unwrap();
        let dead = Arc::new(AtomicBool::new(false));
        let dies: Arc<dyn Drive> = Arc::new(DiesBucket {
            inner: Arc::clone(&bucket),
            dead: Arc::clone(&dead),
            last_put: None,
            last_delete: None,
        });
        let auto = wrap_with(
            Arc::clone(&keyring),
            Some(Arc::new(MemoryProvider)),
            DriveId::named(drive),
            dies,
            EncryptionRecord::default(),
            SlotId::named("slot-1"),
            &crate::KeyRecords::default(),
        );
        let dying = Arc::clone(&dead);
        let before: Before = Box::new(move || {
            // the settings write is done; the process dies right after it
            dying.store(true, Ordering::SeqCst);
            Ok(())
        });
        let made = new_code_job(&auto, keyring.as_ref(), &cheap_kdf, Some(before));
        assert!(made.is_err(), "the put never reached the bucket: {made:?}");
        assert_eq!(bucket.get(file).unwrap(), old_wrap, "the old wrap stays");
        let wrap = load_recovery_wrap(bucket.as_ref()).unwrap();
        assert!(
            wrap.open(drive, &old_code).is_ok(),
            "the old paper still opens it"
        );
        // The next start: a living process over the same bucket.
        let auto = drive_over(drive, Arc::clone(&keyring), Arc::clone(&bucket));
        let code: Zeroizing<String> =
            new_code_job(&auto, keyring.as_ref(), &cheap_kdf, None).expect("the next start's code");
        let wrap = load_recovery_wrap(bucket.as_ref()).unwrap();
        assert!(wrap
            .open(drive, &RecoveryCode::parse(&code).expect("a code"))
            .is_ok());
    }

    // ==== X-DELTA-KEYS5-1: a drill looks at WHICH key the recovery wrap seals ====

    /// The drive of the KEYS5-1 drill tests: made on this computer - its keyring holds the key `held`, the
    /// bucket's wrap seals it under the code `c3` - and the record as the setup left it: it keeps C3's public
    /// key, and the code was never checked.
    struct DrillWorld {
        drive: &'static str,
        keyring: Arc<azul_storage::keyring::MemoryKeyring>,
        bucket: Arc<azul_storage::meta::MemoryBucket>,
        c3: RecoveryCode,
        record: crate::recovery_health::RecoveryState,
    }

    fn drill_world(drive: &'static str) -> DrillWorld {
        let keyring = Arc::new(azul_storage::keyring::MemoryKeyring::new());
        let bucket = Arc::new(azul_storage::meta::MemoryBucket::new());
        let (held, c3) = device::setup_new_drive(
            bucket.as_ref(),
            keyring.as_ref(),
            drive,
            cheap_kdf().unwrap(),
        )
        .unwrap();
        assert_eq!(
            load_recovery_wrap(bucket.as_ref()).unwrap().drive_key_id,
            held.id(),
            "premise: the wrap seals the key the keyring holds"
        );
        let mut record = crate::recovery_health::RecoveryState::new(drive);
        record.code_made(100, Some(recovery_key_of(&c3, drive).public_base64()));
        assert_eq!(record.code_checked, None, "premise: never checked");
        DrillWorld {
            drive,
            keyring,
            bucket,
            c3,
            record,
        }
    }

    impl DrillWorld {
        /// A wrap of ANOTHER drive key under ANOTHER code lands over the drive's: what a stale computer's NewCode
        /// did before 3e9c143af, and what any writer of the bucket can do at any time. Returns the code that
        /// opens it.
        fn another_keys_wrap_lands(&self) -> RecoveryCode {
            let other_key = azul_storage::crypto::DriveKey::generate().unwrap();
            let other_code = RecoveryCode::generate().unwrap();
            let wrap =
                RecoveryWrap::seal(&other_key, self.drive, &other_code, cheap_kdf().unwrap())
                    .unwrap();
            self.bucket
                .put(
                    azul_storage::crypto::keys::RECOVERY_KEY_FILE,
                    &wrap.to_bytes(),
                )
                .unwrap();
            other_code
        }

        fn wrap_bytes(&self) -> Vec<u8> {
            self.bucket
                .get(azul_storage::crypto::keys::RECOVERY_KEY_FILE)
                .unwrap()
        }
    }

    /// X-DELTA-KEYS5-1 (the review's scenario, the offline arm): the record keeps C3's public key, the bucket's
    /// wrap seals ANOTHER drive key (K1) under ANOTHER code, the keyring holds K2. The typed C3 matched the
    /// record offline and `drill_passed` followed at once - `code_checked` set, the health green, the removal
    /// proof's "checked code" true - while the paper opens nothing of this drive. The wrap is looked at now:
    /// it seals another key, the drill is not passed, `code_checked` stays None, and nothing was written.
    #[test]
    fn x_delta_keys5_1_a_wrap_of_another_key_does_not_pass_a_drill_the_record_agrees_with() {
        let mut w = drill_world("d_k51_offline");
        let _opens_the_wrap = w.another_keys_wrap_lands();
        let wrap = w.wrap_bytes();
        let run = a_drill(
            &mut w.record,
            w.bucket.as_ref(),
            w.keyring.as_ref(),
            w.drive,
            &w.c3.to_text(),
        );
        assert_eq!(
            run.asked,
            Some(WrapLook::Key),
            "the record vouches for the code: only the wrap's key is asked"
        );
        assert_eq!(run.answer, Some(Ok(WrapAnswer::OtherKey)));
        assert!(!run.passed, "the drill does not pass");
        assert_eq!(w.record.code_checked, None, "and checks nothing");
        assert_eq!(w.wrap_bytes(), wrap, "nothing was written");
    }

    /// X-DELTA-KEYS5-1, the control at the same size: the wrap seals the key the keyring holds, so the record's
    /// word and the bucket's agree and the drill passes - with the key look only, no code opened.
    #[test]
    fn x_delta_keys5_1_a_wrap_of_the_held_key_passes_the_drill_the_record_agrees_with() {
        let mut w = drill_world("d_k51_control");
        let run = a_drill(
            &mut w.record,
            w.bucket.as_ref(),
            w.keyring.as_ref(),
            w.drive,
            &w.c3.to_text(),
        );
        assert_eq!(run.asked, Some(WrapLook::Key));
        assert_eq!(run.answer, Some(Ok(WrapAnswer::Holds)));
        assert!(run.passed);
        assert_eq!(w.record.code_checked, Some(1_000));
    }

    /// X-DELTA-KEYS5-1, the online arm (a record that keeps no key of the code): the wrap seals another key and
    /// the typed paper is the one that opens IT. `code_opens_the_wrap` answered `Ok(true)` for any wrap its code
    /// opened and dropped the key it opened, so the paper that matches a wrong wrap passed. The key the code
    /// opens is compared with the one the keyring holds now: it is not, and the drill does not pass.
    #[test]
    fn x_delta_keys5_1_the_paper_that_opens_a_wrap_of_another_key_does_not_pass_the_online_drill() {
        let mut w = drill_world("d_k51_online");
        w.record.recovery_key = None;
        let opens_the_wrap = w.another_keys_wrap_lands();
        let run = a_drill(
            &mut w.record,
            w.bucket.as_ref(),
            w.keyring.as_ref(),
            w.drive,
            &opens_the_wrap.to_text(),
        );
        assert_eq!(
            run.asked,
            Some(WrapLook::KeyAndCode),
            "the record has no key to vouch"
        );
        assert_eq!(run.answer, Some(Ok(WrapAnswer::OtherKey)));
        assert!(!run.passed);
        assert_eq!(w.record.code_checked, None);
        assert_eq!(
            w.record.recovery_key, None,
            "and the key of that paper is not taken into the record"
        );
    }

    /// X-DELTA-KEYS5-1, the online arm's controls: the wrap seals the held key - the code that opens it passes
    /// (and its key goes into the record, as before), another code is the old answer "not this drive's".
    #[test]
    fn x_delta_keys5_1_the_online_drill_passes_the_papers_of_the_held_keys_wrap_and_only_those() {
        let mut w = drill_world("d_k51_online_ctl");
        w.record.recovery_key = None;
        let other = RecoveryCode::generate().unwrap();
        let run = a_drill(
            &mut w.record,
            w.bucket.as_ref(),
            w.keyring.as_ref(),
            w.drive,
            &other.to_text(),
        );
        assert_eq!(run.answer, Some(Ok(WrapAnswer::WrongCode)));
        assert!(!run.passed);
        let run = a_drill(
            &mut w.record,
            w.bucket.as_ref(),
            w.keyring.as_ref(),
            w.drive,
            &w.c3.to_text(),
        );
        assert_eq!(run.answer, Some(Ok(WrapAnswer::Holds)));
        assert!(run.passed);
        assert_eq!(
            w.record.recovery_key.as_deref(),
            Some(recovery_key_of(&w.c3, w.drive).public_base64().as_str()),
            "the key the paper was checked against is the record's from now on"
        );
    }

    /// X-DELTA-KEYS5-1, a wrap or a keyring that cannot be read: nothing is compared, so nothing passes, and the
    /// answer is the error's words - never "the same" for "unknown".
    #[test]
    fn x_delta_keys5_1_a_wrap_or_a_keyring_that_cannot_be_read_passes_no_drill() {
        // The bucket does not answer for the wrap (both arms).
        for forget_the_key in [false, true] {
            let mut w = drill_world(if forget_the_key {
                "d_k51_cut_online"
            } else {
                "d_k51_cut_offline"
            });
            if forget_the_key {
                w.record.recovery_key = None;
            }
            let mut faults = WrapFaults::over(&w.bucket);
            faults.get_fails = true;
            let run = a_drill(
                &mut w.record,
                &faults,
                w.keyring.as_ref(),
                w.drive,
                &w.c3.to_text(),
            );
            let Some(Err(why)) = &run.answer else {
                panic!("a wrap that cannot be read is an error: {:?}", run.answer);
            };
            assert!(why.contains("the connection was cut"), "{why}");
            assert!(!run.passed);
            assert_eq!(w.record.code_checked, None);
        }
        // The keyring cannot be read.
        let mut w = drill_world("d_k51_keyring");
        let run = a_drill(
            &mut w.record,
            w.bucket.as_ref(),
            &UnreadableKeyring,
            w.drive,
            &w.c3.to_text(),
        );
        let Some(Err(why)) = &run.answer else {
            panic!(
                "a keyring that cannot be read is an error: {:?}",
                run.answer
            );
        };
        assert!(why.contains("the keyring went"), "{why}");
        assert!(!run.passed);
        // The keyring holds no key of the drive: there is nothing to compare the wrap with.
        let empty = azul_storage::keyring::MemoryKeyring::new();
        let run = a_drill(
            &mut w.record,
            w.bucket.as_ref(),
            &empty,
            w.drive,
            &w.c3.to_text(),
        );
        assert_eq!(
            run.answer,
            Some(Err(String::from("azdrive-enc-err-no-key"))),
            "a computer without the key compares nothing"
        );
        assert!(!run.passed);
        assert_eq!(w.record.code_checked, None);
    }

    /// X-DELTA-KEYS5-1, a wrap another computer replaces between two drills: each drill reads the wrap once and
    /// compares the id of the bytes it read - the drill before the replacement passes, the one after it does
    /// not, and neither reads the record's word for what the wrap holds.
    #[test]
    fn x_delta_keys5_1_a_wrap_replaced_between_two_drills_is_seen_by_the_second() {
        let mut w = drill_world("d_k51_replaced");
        let before = a_drill(
            &mut w.record,
            w.bucket.as_ref(),
            w.keyring.as_ref(),
            w.drive,
            &w.c3.to_text(),
        );
        assert!(before.passed, "the wrap is the held key's");
        let _ = w.another_keys_wrap_lands();
        let after = a_drill(
            &mut w.record,
            w.bucket.as_ref(),
            w.keyring.as_ref(),
            w.drive,
            &w.c3.to_text(),
        );
        assert_eq!(after.answer, Some(Ok(WrapAnswer::OtherKey)));
        assert!(!after.passed);
    }

    /// X-DELTA-KEYS5-1 through `run`, the function the worker thread runs: the CheckCode job reads the wrap of
    /// the job's own bucket and the keyring the run opens, for the offline arm's `Key` look as for the online
    /// arm's. A job that answered `Holds` for a wrap it did not look at would pass every drill.
    #[test]
    fn x_delta_keys5_1_the_check_code_job_looks_at_the_wrap_in_both_arms() {
        let drive = "x-delta-keys5-1-run";
        let keyring = crate::keyrings::test_keyring(Asking::User);
        let bucket = Arc::new(azul_storage::meta::MemoryBucket::new());
        let (_held, c3) =
            device::setup_new_drive(bucket.as_ref(), &keyring, drive, cheap_kdf().unwrap())
                .unwrap();
        let auto = Arc::new(AutoEncrypted::new(
            bucket.clone(),
            drive,
            Arc::new(crate::keyrings::test_keyring(Asking::User)),
            Some(Arc::new(MemoryProvider)),
        ));
        let look = |look: WrapLook, code: &RecoveryCode| match run_test(EncryptionJob::CheckCode {
            drive_id: drive.to_string(),
            auto: Arc::clone(&auto),
            code: code.clone(),
            look,
        }) {
            EncryptionOutcome::CodeChecked {
                recovery_key,
                result,
                ..
            } => (recovery_key, result),
            _ => panic!("the CheckCode job answers CodeChecked"),
        };
        let (key, result) = look(WrapLook::Key, &c3);
        assert_eq!(result, Ok(WrapAnswer::Holds), "the wrap is the held key's");
        assert_eq!(key, recovery_key_of(&c3, drive).public_base64());
        assert_eq!(look(WrapLook::KeyAndCode, &c3).1, Ok(WrapAnswer::Holds));
        // Another key's wrap lands: neither look passes, whatever code is typed.
        let other_key = azul_storage::crypto::DriveKey::generate().unwrap();
        let other_code = RecoveryCode::generate().unwrap();
        let wrap =
            RecoveryWrap::seal(&other_key, drive, &other_code, cheap_kdf().unwrap()).unwrap();
        bucket
            .put(
                azul_storage::crypto::keys::RECOVERY_KEY_FILE,
                &wrap.to_bytes(),
            )
            .unwrap();
        assert_eq!(look(WrapLook::Key, &c3).1, Ok(WrapAnswer::OtherKey));
        assert_eq!(look(WrapLook::KeyAndCode, &c3).1, Ok(WrapAnswer::OtherKey));
        assert_eq!(
            look(WrapLook::KeyAndCode, &other_code).1,
            Ok(WrapAnswer::OtherKey),
            "the paper that opens the wrong wrap is no pass either"
        );
    }

    /// X-DELTA-KEYS5-1, what the window says when the wrap seals another key: its own sentence in both
    /// languages - the advice for a computer whose key is the old one, and for the one that is not - and no
    /// "this is not this drive's recovery code", which would tell a user with the right paper that it is wrong.
    #[test]
    fn x_delta_keys5_1_the_red_sentence_is_in_both_languages_and_does_not_blame_the_paper() {
        let _words = crate::l10n::in_english();
        for (locale, key_words, advice) in [
            ("en-US", "a different drive key", "Get a join code from a computer"),
            ("de-DE", "anderen Laufwerksschlüssel", "Holen Sie einen Beitrittscode"),
        ] {
            let _language = azul_appkit::l10n::set_locale(locale);
            let said = t("azdrive-drill-wrap-of-another-key");
            assert_ne!(
                said, "azdrive-drill-wrap-of-another-key",
                "{locale}: it has words"
            );
            assert!(said.contains(key_words), "{locale}: {said}");
            assert!(said.contains(advice), "{locale}: {said}");
            assert_ne!(said, t("azdrive-drill-not-this-drives"), "{locale}");
            assert_ne!(said, t("azdrive-drill-not-the-code"), "{locale}");
        }
        let _words = crate::l10n::in_english();
    }

    // ==== X-DELTA-KEYS5-6: a new code's failures are the new code's, not the setup's ====

    /// The words of a NewCode job that failed where the wrap's look and put can: `arrange` sets the fault. The drive
    /// is made here (its key in the keyring) and its bucket is a [`WrapFaults`]; the job is the production
    /// `new_code_job`, the reason is the string the outcome carries.
    fn why_a_new_code_failed(
        drive: &'static str,
        arrange: impl FnOnce(&mut WrapFaults, &azul_storage::meta::MemoryBucket),
    ) -> String {
        let (keyring, bucket, _old_code) = a_drive_made_here(drive);
        let mut faults = WrapFaults::over(&bucket);
        arrange(&mut faults, bucket.as_ref());
        let wrap = bucket
            .get(azul_storage::crypto::keys::RECOVERY_KEY_FILE)
            .unwrap();
        let faults = Arc::new(faults);
        let auto = wrap_with(
            Arc::clone(&keyring),
            Some(Arc::new(MemoryProvider)),
            DriveId::named(drive),
            Arc::clone(&faults) as Arc<dyn Drive>,
            EncryptionRecord::default(),
            SlotId::named("slot-1"),
            &crate::KeyRecords::default(),
        );
        let why = new_code_job(&auto, keyring.as_ref(), &cheap_kdf, None)
            .err()
            .unwrap_or_else(|| panic!("{drive}: the job must be refused"));
        assert_eq!(
            bucket
                .get(azul_storage::crypto::keys::RECOVERY_KEY_FILE)
                .unwrap(),
            wrap,
            "{drive}: nothing was written over the wrap"
        );
        why
    }

    /// X-DELTA-KEYS5-6 (i): the wrap's head, its read, its parse and the put fail - the failures the look of
    /// 3e9c143af added to the ones the job always had. Their reason is the outcome's `Err`, and the window used
    /// the SETUP's arm for it: "<why>. The drive was made, but it is not encrypted yet: Encrypt this drive...",
    /// for a drive that IS encrypted. The new code's own sentence says the bucket's words, that the drive is
    /// encrypted and that the code is made again at the next open - in both languages.
    #[test]
    fn x_delta_keys5_6_a_failed_look_or_put_of_a_new_code_says_the_buckets_words_and_not_that_the_drive_is_not_encrypted(
    ) {
        let _words = crate::l10n::in_english();
        type Arrange = fn(&mut WrapFaults, &azul_storage::meta::MemoryBucket);
        let cases: [(&'static str, Arrange, &str); 4] = [
            (
                "d_k56_head",
                |f, _| f.head_fails = true,
                "the connection was cut",
            ),
            (
                "d_k56_read",
                |f, _| f.get_fails = true,
                "the connection was cut",
            ),
            (
                "d_k56_parse",
                |_, bucket| {
                    bucket
                        .put(
                            azul_storage::crypto::keys::RECOVERY_KEY_FILE,
                            b"this is no recovery key file",
                        )
                        .unwrap();
                },
                "",
            ),
            (
                "d_k56_put",
                |f, _| f.put_fails = true,
                "the connection was cut",
            ),
        ];
        for (drive, arrange, words) in cases {
            let why = why_a_new_code_failed(drive, arrange);
            assert!(
                !new_code_was_left_unmade(&why),
                "{drive}: not one of the two refusals with a sentence of their own: {why}"
            );
            assert!(why.contains(words), "{drive}: {why}");
            let said = new_code_not_made(&why, "Photos");
            assert_eq!(said.keys(), [NEW_CODE_FAILED], "{drive}");
            let phrase = said
                .phrase(NEW_CODE_FAILED)
                .expect("the new code's sentence");
            assert_eq!(phrase.get("name"), Some(&Arg::from("Photos")), "{drive}");
            assert_eq!(
                phrase.get("why"),
                Some(&Arg::from(why.as_str())),
                "{drive}: the bucket's words"
            );
            for (locale, encrypted, not_yet) in [
                ("en-US", "The drive is encrypted", "not encrypted yet"),
                (
                    "de-DE",
                    "Das Laufwerk ist verschlüsselt",
                    "noch nicht verschlüsselt",
                ),
            ] {
                let _language = azul_appkit::l10n::set_locale(locale);
                let line = t_text(&said);
                assert!(line.contains("Photos"), "{drive} {locale}: {line}");
                assert!(line.contains(&why), "{drive} {locale}: {line}");
                assert!(line.contains(encrypted), "{drive} {locale}: {line}");
                assert!(!line.contains(not_yet), "{drive} {locale}: {line}");
            }
        }
    }

    /// X-DELTA-KEYS5-6, what stays: the two refusals of the wrap's own look and put keep the sentence of their
    /// own (the drive's name in it), whatever the wording of the others.
    #[test]
    fn x_delta_keys5_6_the_two_refusals_keep_their_own_sentence() {
        for label in [NEW_CODE_OLD_KEY, NEW_CODE_WRAP_MOVED] {
            let said = new_code_not_made(label, "Photos");
            assert_eq!(said.keys(), [label]);
            assert_eq!(
                said.phrase(label).and_then(|phrase| phrase.get("name")),
                Some(&Arg::from("Photos"))
            );
        }
    }

    /// X-DELTA-KEYS5-6 through `run`, the function the worker thread runs: the NewCode job answers its OWN
    /// outcome - the setup's arm would undo the marker and say "not encrypted yet" - and the failure that
    /// stopped it before any key derivation (the wrap's head) is its `Err`.
    #[test]
    fn x_delta_keys5_6_the_new_code_job_answers_its_own_outcome() {
        let drive = "x-delta-keys5-6-run";
        let keyring = crate::keyrings::test_keyring(Asking::User);
        let bucket = Arc::new(azul_storage::meta::MemoryBucket::new());
        device::setup_new_drive(bucket.as_ref(), &keyring, drive, cheap_kdf().unwrap()).unwrap();
        let mut faults = WrapFaults::over(&bucket);
        faults.head_fails = true;
        let auto = Arc::new(AutoEncrypted::new(
            Arc::new(faults),
            drive,
            Arc::new(crate::keyrings::test_keyring(Asking::User)),
            Some(Arc::new(MemoryProvider)),
        ));
        match run_test(EncryptionJob::NewCode {
            drive_id: drive.to_string(),
            auto,
            before: None,
        }) {
            EncryptionOutcome::NewCode {
                drive_id,
                result: Err(why),
            } => {
                assert_eq!(drive_id, drive);
                assert!(why.contains("the connection was cut"), "{why}");
            }
            EncryptionOutcome::SetUp { .. } => {
                panic!("the setup's outcome: its failure arm undoes the owed-sheet marker")
            }
            _ => panic!("the NewCode job answers NewCode, and here an error"),
        }
    }

    /// X-DELTA-KEYS5-6 (ii): the owed-sheet marker. A failed NewCode leaves it, whatever the drive's cached state
    /// is when the refusal comes back - a HEAD and a GET are fast, so whether a listing finished first and decided
    /// the state used to decide whether `code_made` was cleared and saved, and the drive never asked for a new
    /// code again. The setup's failure keeps its rule (the same call on the same record, state `Undecided`, takes
    /// the marker back: nothing was made).
    #[test]
    fn x_delta_keys5_6_a_failed_new_code_leaves_the_owed_sheet_marker_whatever_the_cached_state_says(
    ) {
        use azul_storage::trust::Why;
        let drive = "d_k56_marker";
        let owed = || {
            let mut state = crate::recovery_health::RecoveryState::new(drive);
            state.code_made(100, None);
            vec![state]
        };
        assert_eq!(
            unfinished_setup(state_of(&owed(), drive), false),
            UnfinishedSetup::NewCode,
            "premise: the sheet is owed, and the next folder that opens makes a code"
        );
        let states_of_the_drive = [
            EncState::Undecided,
            EncState::Encrypted {
                key_id: None,
                via: Via::KeyInKeyring,
            },
            EncState::Encrypted {
                key_id: None,
                via: Via::Record,
            },
            EncState::SetupPending,
            EncState::Unencrypted(Why::New),
        ];
        // The setup's rule, on the state a listing had not decided yet: the marker goes.
        let mut after_a_setup = owed();
        assert!(marker_after_failure(
            MarkedJob::SetUp {
                state: EncState::Undecided
            },
            &mut after_a_setup,
            drive
        ));
        assert_eq!(
            unfinished_setup(state_of(&after_a_setup, drive), false),
            UnfinishedSetup::Nothing,
            "what the setup's arm did to a new code's marker: the drive never asked again"
        );
        // A new code's: never, in any state.
        for state in states_of_the_drive {
            let mut states = owed();
            assert!(
                !marker_after_failure(MarkedJob::NewCode, &mut states, drive),
                "{state:?}: nothing to save"
            );
            assert_eq!(states, owed(), "{state:?}: the record is as it was");
            assert_eq!(
                unfinished_setup(state_of(&states, drive), known_without_key(state)),
                if known_without_key(state) {
                    UnfinishedSetup::Nothing
                } else {
                    UnfinishedSetup::NewCode
                },
                "{state:?}: the guard decides at the next open as it did before the failure"
            );
        }
    }

    /// X-DELTA-KEYS4-2, what the window says: the two refusals are labels with a sentence of their own in
    /// both languages, naming the drive - not the "the drive was made, but it is not encrypted yet" of a
    /// failed setup.
    #[test]
    fn x_delta_keys4_2_the_two_refusals_have_a_sentence_of_their_own_in_both_languages() {
        let _words = crate::l10n::in_english();
        for label in [NEW_CODE_OLD_KEY, NEW_CODE_WRAP_MOVED] {
            assert!(new_code_was_left_unmade(label));
            for (locale, name) in [("en-US", "Photos"), ("de-DE", "Fotos")] {
                let _language = azul_appkit::l10n::set_locale(locale);
                let said = t_args(label, &[("name", Arg::from(name))]);
                assert!(said.contains(name), "{locale} {label}: {said}");
                assert_ne!(said, label, "{locale}: the label has its words");
                assert!(
                    !said.contains("not encrypted yet")
                        && !said.contains("noch nicht verschlüsselt"),
                    "{locale} {label}: the drive IS encrypted: {said}"
                );
            }
        }
        let _words = crate::l10n::in_english();
        assert!(!new_code_was_left_unmade(ENCRYPTED_ELSEWHERE));
        assert!(!new_code_was_left_unmade("azdrive-enc-err-no-key"));
    }

    /// The Invite job (Add a device): the key permit is asked BEFORE the token server makes the member family of
    /// the code - a refusal leaves no family at the server and no invite in the bucket - and a drive that holds
    /// its key gets a seal in the code.
    #[test]
    fn x_delta_keys3_6_the_invite_job_asks_before_the_server_makes_a_code_and_a_refusal_leaves_none(
    ) {
        use azul_storage::crypto::DriveKey;
        let made = std::cell::Cell::new(0usize);
        let code = || {
            made.set(made.get() + 1);
            Ok(azcloud_kit::JoinCode {
                drive_id: String::from("d_k36_invite"),
                drive_token: String::from("dt_x"),
                member: String::from("m_x"),
                name: String::from("Laptop"),
                token_url: String::from("https://token.test"),
                key_seal: None,
                key_id: None,
            })
        };
        let invites = |bucket: &azul_storage::meta::MemoryBucket| {
            bucket
                .objects()
                .into_iter()
                .filter(|(name, _)| name.starts_with(".azlin/keys/invite-"))
                .count()
        };

        // A stopped key change: refused in the table's words, and the server was never asked.
        let drive = "d_k36_invite";
        let keyring: Arc<dyn KeyringStore> = Arc::new(azul_storage::keyring::MemoryKeyring::new());
        let bucket = a_rotation_stopped_after_its_members_step(drive, Arc::clone(&keyring));
        let auto = drive_over(drive, Arc::clone(&keyring), Arc::clone(&bucket));
        let refused = invite_job(&auto, keyring.as_ref(), &code);
        assert_eq!(
            refused.as_ref().err().map(String::as_str),
            Some(not_allowed(keystate::Refusal::KeyChangeUnfinished, drive).as_str()),
            "{refused:?}"
        );
        assert_eq!(
            made.get(),
            0,
            "the token server made no member family for a refused invite"
        );
        assert_eq!(invites(&bucket), 0, "and no invite is in the bucket");

        // The same drive without a key change under way: a code that carries the key.
        let drive = "d_k36_invite_ok";
        let keyring: Arc<dyn KeyringStore> = Arc::new(azul_storage::keyring::MemoryKeyring::new());
        let bucket = Arc::new(azul_storage::meta::MemoryBucket::new());
        let kdf = RecoveryKdf::with_cost(64, 1, 1).unwrap();
        let (key, _) =
            device::setup_new_drive(bucket.as_ref(), keyring.as_ref(), drive, kdf).unwrap();
        let auto = drive_over(drive, Arc::clone(&keyring), Arc::clone(&bucket));
        let text = invite_job(&auto, keyring.as_ref(), &code).expect("an ordinary drive invites");
        let decoded = azcloud_kit::JoinCode::decode(&text).expect("a join code");
        assert_eq!(made.get(), 1);
        assert_eq!(decoded.key_id, Some(key.id().to_hex()));
        assert!(decoded.key_seal.is_some() && invites(&bucket) == 1);

        // A device that holds no key invites with a code that carries none, and asks nothing of the judge.
        let keyless: Arc<dyn KeyringStore> = Arc::new(azul_storage::keyring::MemoryKeyring::new());
        let auto = drive_over(drive, Arc::clone(&keyless), Arc::clone(&bucket));
        let plain = invite_job(&auto, keyless.as_ref(), &code).unwrap();
        assert_eq!(
            azcloud_kit::JoinCode::decode(&plain).unwrap().key_seal,
            None
        );
        let _ = DriveKey::generate();
    }

    // ==== X-KEYS4-2: the invite's wrap is in the bucket before the member family is made ====

    /// A join code as the token server makes it, with no key.
    fn a_join_code(drive: &str) -> azcloud_kit::JoinCode {
        azcloud_kit::JoinCode {
            drive_id: drive.to_string(),
            drive_token: String::from("dt_x"),
            member: String::from("m_x"),
            name: String::from("Laptop"),
            token_url: String::from("https://token.test"),
            key_seal: None,
            key_id: None,
        }
    }

    /// The invite wraps (`.azlin/keys/invite-<id>.key`) in a bucket.
    fn invite_wraps(bucket: &azul_storage::meta::MemoryBucket) -> usize {
        bucket
            .objects()
            .into_iter()
            .filter(|(name, _)| name.starts_with(".azlin/keys/invite-"))
            .count()
    }

    /// A bucket that refuses to put an invite wrap, and lets everything else through.
    struct RefusesInviteWraps(Arc<azul_storage::meta::MemoryBucket>);

    impl RefusesInviteWraps {
        fn is_invite(key: &str) -> bool {
            key.starts_with(".azlin/keys/invite-")
        }
    }

    impl Drive for RefusesInviteWraps {
        fn list(
            &self,
            request: &azul_storage::ListRequest,
        ) -> Result<azul_storage::ListPage, azul_storage::DriveError> {
            self.0.list(request)
        }
        fn get(&self, key: &str) -> Result<Vec<u8>, azul_storage::DriveError> {
            self.0.get(key)
        }
        fn get_range(
            &self,
            key: &str,
            range: azul_storage::ByteRange,
        ) -> Result<Vec<u8>, azul_storage::DriveError> {
            self.0.get_range(key, range)
        }
        fn put(&self, key: &str, bytes: &[u8]) -> Result<(), azul_storage::DriveError> {
            if RefusesInviteWraps::is_invite(key) {
                return Err(azul_storage::DriveError::Transport(String::from(
                    "the connection was cut",
                )));
            }
            self.0.put(key, bytes)
        }
        fn delete(&self, key: &str) -> Result<(), azul_storage::DriveError> {
            self.0.delete(key)
        }
        fn head(&self, key: &str) -> Result<azul_storage::ObjectInfo, azul_storage::DriveError> {
            self.0.head(key)
        }
        fn put_if(
            &self,
            key: &str,
            bytes: &[u8],
            condition: &azul_storage::Precondition,
        ) -> Result<Option<String>, azul_storage::DriveError> {
            if RefusesInviteWraps::is_invite(key) {
                return Err(azul_storage::DriveError::Transport(String::from(
                    "the connection was cut",
                )));
            }
            self.0.put_if(key, bytes, condition)
        }
    }

    /// X-KEYS4-2: the order of the invite. The token server's member family was made first and the wrap second,
    /// so a process that died between them left a family at the server that nobody held the code of, unseen,
    /// until a lockdown. The wrap is in the bucket when the family is asked for now.
    #[test]
    fn x_keys4_2_the_invite_wrap_is_in_the_bucket_before_the_token_server_makes_the_family() {
        let drive = "d_k42i_order";
        let (keyring, bucket, _old_code) = a_drive_made_here(drive);
        let auto = drive_over(drive, Arc::clone(&keyring), Arc::clone(&bucket));
        let seen = std::cell::Cell::new(None);
        let make = || {
            seen.set(Some(invite_wraps(&bucket)));
            Ok(a_join_code(drive))
        };
        let text = invite_job(&auto, keyring.as_ref(), &make).expect("an ordinary drive invites");
        assert_eq!(
            seen.get(),
            Some(1),
            "the invite's wrap was in the bucket when the family was asked for"
        );
        let decoded = azcloud_kit::JoinCode::decode(&text).expect("a join code");
        assert!(decoded.key_seal.is_some() && decoded.key_id.is_some());
        assert_eq!(
            invite_wraps(&bucket),
            1,
            "and it stays: the code opens it once"
        );
    }

    /// X-KEYS4-2: the wrap is what can fail on this side - the bucket does not answer - and then no family is
    /// made at the server (the old order made it first and left it).
    #[test]
    fn x_keys4_2_a_bucket_that_refuses_the_wrap_makes_no_member_family() {
        let drive = "d_k42i_refused";
        let (keyring, bucket, _old_code) = a_drive_made_here(drive);
        let refusing: Arc<dyn Drive> = Arc::new(RefusesInviteWraps(Arc::clone(&bucket)));
        let auto = wrap_with(
            Arc::clone(&keyring),
            Some(Arc::new(MemoryProvider)),
            DriveId::named(drive),
            refusing,
            EncryptionRecord::default(),
            SlotId::named("slot-1"),
            &crate::KeyRecords::default(),
        );
        let made = std::cell::Cell::new(0usize);
        let make = || {
            made.set(made.get() + 1);
            Ok(a_join_code(drive))
        };
        let refused = invite_job(&auto, keyring.as_ref(), &make);
        assert!(refused.is_err(), "{refused:?}");
        assert_eq!(made.get(), 0, "the token server made no member family");
        assert_eq!(invite_wraps(&bucket), 0);
    }

    /// X-KEYS4-2: the family cannot be made (the token server does not answer): the wrap that no code carries is
    /// taken back, and the error is the server's own.
    #[test]
    fn x_keys4_2_a_family_that_was_not_made_takes_the_wrap_back() {
        let drive = "d_k42i_taken_back";
        let (keyring, bucket, _old_code) = a_drive_made_here(drive);
        let auto = drive_over(drive, Arc::clone(&keyring), Arc::clone(&bucket));
        let seen = std::cell::Cell::new(None);
        let make = || {
            seen.set(Some(invite_wraps(&bucket)));
            Err(String::from("the token server did not answer"))
        };
        let refused = invite_job(&auto, keyring.as_ref(), &make);
        assert_eq!(
            refused.as_ref().err().map(String::as_str),
            Some("the token server did not answer"),
            "{refused:?}"
        );
        assert_eq!(
            seen.get(),
            Some(1),
            "the wrap was there when the server was asked"
        );
        assert_eq!(
            invite_wraps(&bucket),
            0,
            "and it is out of the bucket again"
        );
    }

    /// X-KEYS4-2, the row after the wrap of the crash table: the process dies right after the wrap and before the
    /// family (the bucket answers nothing from then on, so the wrap cannot be taken back either). A wrap nobody
    /// can open stays and no family was made; the next "Add device" works, and its code carries ITS wrap - the
    /// orphan is no one's.
    #[test]
    fn x_keys4_2_a_kill_between_the_wrap_and_the_family_leaves_a_wrap_nobody_can_open_and_no_family(
    ) {
        let drive = "d_k42i_kill";
        let (keyring, bucket, _old_code) = a_drive_made_here(drive);
        let dead = Arc::new(AtomicBool::new(false));
        let dies: Arc<dyn Drive> = Arc::new(DiesBucket {
            inner: Arc::clone(&bucket),
            dead: Arc::clone(&dead),
            last_put: None,
            last_delete: None,
        });
        let auto = wrap_with(
            Arc::clone(&keyring),
            Some(Arc::new(MemoryProvider)),
            DriveId::named(drive),
            dies,
            EncryptionRecord::default(),
            SlotId::named("slot-1"),
            &crate::KeyRecords::default(),
        );
        let families = std::cell::Cell::new(0usize);
        let dying = Arc::clone(&dead);
        let make = || {
            // the process dies as the request goes out: no family, no answer
            dying.store(true, Ordering::SeqCst);
            Err(String::from("the process is gone"))
        };
        let refused = invite_job(&auto, keyring.as_ref(), &make);
        assert!(refused.is_err());
        assert_eq!(families.get(), 0, "no family was made");
        assert_eq!(invite_wraps(&bucket), 1, "a wrap nobody can open stays");
        // The next "Add device", in a living process.
        let auto = drive_over(drive, Arc::clone(&keyring), Arc::clone(&bucket));
        let make = || {
            families.set(families.get() + 1);
            Ok(a_join_code(drive))
        };
        let text = invite_job(&auto, keyring.as_ref(), &make).expect("the next invite works");
        assert_eq!(families.get(), 1);
        assert_eq!(invite_wraps(&bucket), 2, "the orphan and the new wrap");
        let decoded = azcloud_kit::JoinCode::decode(&text).unwrap();
        let secret = device::invite_from_text(decoded.key_seal.as_deref().expect("a seal"))
            .expect("the code's secret");
        let own = format!(".azlin/keys/invite-{}.key", secret.public().id());
        assert!(
            bucket.get(&own).is_ok(),
            "the code's secret names a wrap in the bucket: {own}"
        );
    }

    /// X-KEYS4-2, the last row of the crash table - what is NOT closed (the finding stays PARTIAL): the member
    /// family is made and the process dies before the code reaches the user. Nothing that can fail comes after
    /// the family any more, so only a kill in that instant leaves it: a family nobody holds the code of and the
    /// wrap of its invite. The token server keeps it until a lockdown or a removal of the device. Its idle expiry
    /// (90 days) applies only to a drive that is neither paid nor in its read-only grace: a PAID drive's family
    /// (the product's normal state) does not expire while the drive is paid plus its grace, so an unseen one
    /// shows on the device list and counts toward the device limit until then (X-DELTA-KEYS5-5). Closing it
    /// needs the server to expire a family that was never used (a join deadline when the member is added), or
    /// to list it as invited and not joined. Pinned as it is, so that the day the server does, this test says
    /// what changed.
    #[test]
    fn x_keys4_2_a_kill_after_the_family_leaves_a_family_nobody_holds_the_code_of_the_one_window_that_is_left(
    ) {
        let drive = "d_k42i_family";
        let (keyring, bucket, _old_code) = a_drive_made_here(drive);
        let auto = drive_over(drive, Arc::clone(&keyring), Arc::clone(&bucket));
        let families = std::cell::Cell::new(0usize);
        let make = || {
            families.set(families.get() + 1);
            Ok(a_join_code(drive))
        };
        // The job made its code and the process died before the window got it.
        drop(
            invite_job(&auto, keyring.as_ref(), &make).expect("the job made its code - to nobody"),
        );
        assert_eq!(
            (families.get(), invite_wraps(&bucket)),
            (1, 1),
            "a family at the server and the wrap of its invite, and nobody holds the code"
        );
        // The next "Add device" makes a family of its own: the first one is nobody's.
        drop(invite_job(&auto, keyring.as_ref(), &make).expect("the next invite works"));
        assert_eq!((families.get(), invite_wraps(&bucket)), (2, 2));
    }

    /// The restore flows (as of a time; one file's version) enter the key permit's RestoreAsOf cell: with a key
    /// change that is not over they are refused in the table's sentence, before the keyring is opened for the
    /// repository and before anything is committed.
    #[test]
    fn x_delta_keys3_6_the_restore_of_a_version_is_refused_while_a_key_change_is_not_over() {
        let drive = "d_k36_restore";
        let keyring: Arc<dyn KeyringStore> = Arc::new(crate::keyrings::test_keyring(Asking::User));
        let bucket = a_rotation_stopped_after_its_members_step(drive, Arc::clone(&keyring));
        let auto = drive_over(drive, Arc::clone(&keyring), Arc::clone(&bucket));
        let manifest = bucket.objects();
        let refused = restore_file_version(
            &auto,
            keyring.as_ref(),
            "notes/plan.txt",
            azul_storage::meta::ObjectId([7; 32]),
        );
        assert_eq!(
            refused,
            Err(not_allowed(keystate::Refusal::KeyChangeUnfinished, drive)),
            "as of a version"
        );
        let refused = restore_encrypted(&auto, 1_000);
        assert_eq!(
            refused,
            Err(not_allowed(keystate::Refusal::KeyChangeUnfinished, drive)),
            "as of a time"
        );
        assert_eq!(bucket.objects(), manifest, "nothing was committed");
    }

    /// X-DELTA-KEYS3-1: the job's `before` is what orders the forgetting ahead of the rotation - it stops the
    /// job with nothing done when it cannot write, and the outcome puts back what the window forgot.
    #[test]
    fn x_delta_keys3_1_a_forgetting_that_cannot_be_written_stops_the_rotation_before_its_lockdown()
    {
        let drive = "d_k31_refused";
        let keyring: Arc<dyn KeyringStore> = Arc::new(azul_storage::keyring::MemoryKeyring::new());
        let (auto, code) = drive_with_keys(drive, Arc::clone(&keyring));
        let mut state = checked_and_registered(drive, &code);
        let before_forgetting = state.clone();
        let taken = rotation_begins(&mut state);
        let lockdown_ran = Arc::new(AtomicBool::new(false));
        let lockdown = {
            let ran = Arc::clone(&lockdown_ran);
            move || -> Result<(), String> {
                ran.store(true, Ordering::SeqCst);
                Ok(())
            }
        };
        let refusing: Before =
            Box::new(|| Err(String::from("the settings folder cannot be written")));
        let stopped = rotate_job(
            &auto,
            keyring.as_ref(),
            &RotateCalls {
                lockdown: &lockdown,
                kdf: &cheap_kdf,
            },
            None,
            None,
            taken,
            Some(refusing),
        )
        .err()
        .expect("a forgetting that is not on disk stops the rotation");
        assert!(stopped.why.contains("cannot be written"), "{}", stopped.why);
        assert!(!stopped.begun, "no key of the rotation was made");
        assert!(
            !lockdown_ran.load(Ordering::SeqCst),
            "and no other device was locked out"
        );
        assert!(
            !rotation::begun(keyring.as_ref(), drive).unwrap(),
            "the keyring holds nothing of a rotation"
        );
        rotation_stopped(&mut state, &stopped);
        assert_eq!(
            state, before_forgetting,
            "what the window forgot is back: the check AND the key"
        );
    }
}
