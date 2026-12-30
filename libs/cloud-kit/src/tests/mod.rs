//! Unit tests of the kit: the token server and the bucket are a fake [`Transport`] that answers
//! as the real ones do (the token server's JSON, S3's XML) and records every call.

mod account;
/// The token server is reached through the Azlin transport, at an Azlin host (RF39 2c).
mod azlin_class;
/// Every answer of the token server read once by what it means, and asked again by one policy.
mod answers;
/// A locked drive's way back: its status, the proof, a device's key.
mod archive;
mod ban;
/// Objects whose size is known are asked for within it (the sync's blobs, records and index, the vault).
mod bounded_reads;
mod bucket;
/// Many files at once: folders deleted and moved, batch deletes and moves.
mod bulk;
mod cash;
mod claim;
mod claim_ticket;
mod cloud_drive;
mod devices;
mod drive;
/// An Azlin drive under answers that say too little (a HEAD's refusal has no body).
mod drive_chaos;
#[cfg(feature = "encryption")]
mod encryption;
mod endpoints;
mod failover;
pub(crate) mod fake_s3;
/// The entry points of the fuzz targets (`fuzz/`), run on inputs that need no fuzzer.
mod fuzz_entry;
/// Grants whose answer was lost: the lockdown and a pick-up's claim asked again.
mod grants;
mod hello;
mod lane;
mod leave;
mod lock;
mod lockdown;
/// A new order is on the keyring's list before it is sent: a lost answer leaves a record, no
/// second order of one intent is open at once.
mod orders;
mod outbox;
/// Small files packed by an encrypted drive, through the sync (feature `encryption`).
#[cfg(feature = "encryption")]
mod packing;
/// What this computer paid for: the booked sale kept before the checkout leaves the list.
mod paid;
mod pending;
mod plan_action;
pub(crate) mod period;
mod prices;
/// The orders this client sends and the answers it reads, as the contract's fixture has them: the token
/// server is tested against the same one.
mod purchase;
/// The receipt of a paid checkout: awaited on the list past its grant, until an answer names it.
mod receipt_wait;
/// A payment taken back is not the end of an unclaimed checkout: its claim secret stays until the
/// token server's hand-over is over, so a restore's drive can be opened (X-DELTA-MONEY5-1).
mod taken_back;
mod recovery;
mod recovery_keys;
/// A refusal of the token server read once, as the contract's typed value (RF51).
mod refusal;
mod renewal;
mod restore;
mod secrets;
mod session;
mod settings;
mod share;
mod state;
mod sync;
/// The note and the journal a cut pass leaves, where they are not true any more.
mod sync_after_cuts;
/// The sync under hostile conditions: failed passes, files it cannot take, twin names, clocks.
mod sync_chaos;
/// A pass crashed at a named point (the fault seam), and the pass after it.
mod sync_faults;
mod sync_format;
mod sync_guard;
/// The shipped sync made safe: links, a missing folder, the trash, the breaker, whole downloads,
/// permissions, the disk's reserve, saves, settling files, the drive's bad entries.
mod sync_harden;
/// What a session does to the synced folder itself: the user's deletes and renames, a pass
/// whose folder is gone, a pairing from before folder markers.
mod sync_root_and_links;
/// The sync's writes into the folder outside a pass: untrash, recovery, moves in.
#[cfg(unix)]
mod sync_folder_writes;
/// Folders as entries of their own: empty ones made, deleted and renamed on every device.
mod sync_folders;
/// Two folders of the drive that the disk of this computer takes for one.
mod sync_one_folder;
/// Links as entries of their own: relative ones inside the folder sync, no other is ever made.
#[cfg(unix)]
mod sync_links;
/// The name policy: names no folder can hold, names other systems cannot hold, look-alikes.
mod sync_names;
mod sync_local;
mod sync_left_out;
mod sync_merge;
mod sync_named;
/// The look a pass takes at its planned deletes right before the commit, and the saves that hold one.
mod sync_relook;
/// The verbs of the cloud client: a pass, an estimate that changes nothing, the status, the errors.
mod ops;
/// Storage operators beside Azlin: whose a drive token is, the cards, the signed prices.
mod operators;
mod sync_ondemand;
/// The per-file problem list: codes, what stays listed, escaped names.
mod sync_problems;
/// A pass or a read-back whose files all fail tells a thousand of each kind and counts the rest.
mod sync_bounded_reports;
/// A hostile server, network or disk as the engine names it: moved, read-only, too large,
/// immutable files, unlistable folders, a crash mid-download, attributes not synced.
mod sync_hostile;
/// The base as a SQLite state database.
#[cfg(feature = "state-db")]
mod sync_base;
/// Conflicts between devices that were offline, run until every device is quiet.
mod sync_cascade;
/// The engine around real passes: loops, the operations log, problems, recovery, marks.
mod sync_engine;
/// The sync test harness's drive folder as a drive side.
mod sync_folder_remote;
/// The journal: steps a crash cut off are finished or rolled back.
mod sync_journal;
/// The loop detector.
mod sync_loops;
/// The operations log.
mod sync_oplog;
/// What spares a file the mark "from the internet".
mod sync_made_here;
/// The system's mark "from the internet".
mod sync_quarantine;
/// "Up to date" only when every file is on the drive ([`crate::sync::standing`]).
mod sync_standing;
/// Bounded retries and Retry-After.
mod sync_retry;
/// The watcher and the full passes' clock.
mod sync_watcher;
mod sync_remote;
mod sync_rules;
mod sync_session;
mod spend;
mod sync_stream;
/// Who may say "the user confirmed this delete": the trust judge's truth table.
mod sync_trust;
mod token;
mod usage;
mod transport;
mod user_errors;
/// A drive's period tokens kept with the drive itself (feature `encryption`).
#[cfg(feature = "encryption")]
mod vault;
/// The period vault on this computer is ciphertext under a key of the keyring (AZ-K13).
#[cfg(feature = "encryption")]
mod vault_seal;
mod voucher;

use std::sync::{Arc, Mutex};

use azul_storage::{HttpCall, HttpReply, Transport};

/// The token server of the tests (an unencrypted one must be on this computer).
pub(crate) const TOKEN: &str = "http://127.0.0.1:18081";
/// The bucket's endpoint the bundles name.
pub(crate) const S3: &str = "http://127.0.0.1:19000";

/// What a buyer was shown for `months` months of `tier`: EUR 9.90 by price list 7.
pub(crate) fn quoted(tier: &str, months: u32) -> crate::token::Quote {
    crate::token::Quote {
        list: 7,
        price: azlin_contract::Cents {
            amount: 990,
            currency: azlin_contract::Currency::parse("EUR").expect("a currency"),
        },
        tier: tier.to_string(),
        months,
        at_most: false,
    }
}

/// A server in a closure: every call is recorded, the closure answers it.
pub(crate) struct Fake {
    pub calls: Mutex<Vec<HttpCall>>,
    answer: Box<dyn Fn(&HttpCall, usize) -> Result<HttpReply, String> + Send + Sync>,
}

impl Fake {
    /// A server answering with `answer(call, how many calls came before)`.
    pub fn new(
        answer: impl Fn(&HttpCall, usize) -> Result<HttpReply, String> + Send + Sync + 'static,
    ) -> Arc<Fake> {
        Arc::new(Fake {
            calls: Mutex::new(Vec::new()),
            answer: Box::new(answer),
        })
    }

    pub fn calls(&self) -> Vec<HttpCall> {
        self.calls.lock().unwrap().clone()
    }
}

impl Transport for Fake {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let before = {
            let mut calls = self.calls.lock().unwrap();
            calls.push(call.clone());
            calls.len() - 1
        };
        (self.answer)(call, before)
    }
}

/// The fake behind an `Arc`, as a transport of its own (one per S3 drive the kit makes).
pub(crate) struct Shared(pub Arc<Fake>);

impl Transport for Shared {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.0.send(call)
    }
}

/// A JSON answer.
pub(crate) fn json(status: u16, body: &str) -> HttpReply {
    HttpReply {
        status,
        headers: vec![("content-type".to_string(), "application/json".to_string())],
        body: body.as_bytes().to_vec(),
    }
}

/// The token server's bundle for drive `d_1` (azlin-token's `signup_response`): temporary
/// credentials `key` expiring at `expires` (RFC 3339), the drive token `token`.
pub(crate) fn bundle(key: &str, expires: &str, token: &str) -> String {
    format!(
        r#"{{"drive": {{"id": "d_1", "name": "Azlin Storage",
              "location": {{"kind": "s3", "endpoint": "{S3}", "region": "us-east-1",
                            "bucket": "d-1", "path_style": true,
                            "auth": {{"type": "azlin", "drive_id": "d_1",
                                      "account_url": "{TOKEN}"}}}}}},
            "credentials": {{"access_key_id": "{key}", "secret_access_key": "secret-of-{key}",
                             "session_token": "session-of-{key}", "expires_at": "{expires}"}},
            "failover": [], "nodes": [], "quota_bytes": 100000000000, "read_only": false,
            "period_until": "2026-11-07T09:15:00Z", "drive_token": "{token}", "tier": "100GB"}}"#
    )
}

/// An empty ListObjectsV2 answer.
pub(crate) fn empty_listing() -> HttpReply {
    HttpReply {
        status: 200,
        headers: vec![("content-type".to_string(), "application/xml".to_string())],
        body: b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult \
                xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Name>d-1</Name><Prefix>\
                </Prefix><KeyCount>0</KeyCount><MaxKeys>1000</MaxKeys><IsTruncated>false\
                </IsTruncated></ListBucketResult>"
            .to_vec(),
    }
}

/// The idempotency key the tests' grant calls carry.
pub(crate) fn grant_key() -> azlin_contract::IdempotencyKey {
    azlin_contract::IdempotencyKey::fresh([7; 16])
}

/// The header `name` of `call`.
pub(crate) fn header<'a>(call: &'a HttpCall, name: &str) -> Option<&'a str> {
    call.headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// A drive's own vault in memory (the real one needs the drive key: feature `encryption`).
#[derive(Default)]
pub(crate) struct MemoryVault(Mutex<crate::vault::VaultState>);

impl crate::vault::TokenVault for MemoryVault {
    fn read(&self) -> crate::error::CloudResult<crate::vault::VaultState> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn join(
        &self,
        change: &crate::vault::VaultState,
    ) -> crate::error::CloudResult<crate::vault::VaultState> {
        let mut state = self.0.lock().unwrap();
        state.join(change);
        Ok(state.clone())
    }

    fn place(&self) -> &'static str {
        "the drive"
    }
}

/// A drive's vault that does not answer.
pub(crate) struct DownVault;

impl crate::vault::TokenVault for DownVault {
    fn read(&self) -> crate::error::CloudResult<crate::vault::VaultState> {
        Err(crate::error::CloudError::failed("no answer from the drive"))
    }

    fn join(
        &self,
        _: &crate::vault::VaultState,
    ) -> crate::error::CloudResult<crate::vault::VaultState> {
        Err(crate::error::CloudError::failed("no answer from the drive"))
    }

    fn place(&self) -> &'static str {
        "the drive"
    }
}

/// `d_1`'s tokens on this computer and in a vault of the drive.
pub(crate) fn tokens_in_drive(
    store: &crate::period::PeriodTokenStore,
) -> (crate::vault::DriveTokens, Arc<MemoryVault>) {
    let vault = Arc::new(MemoryVault::default());
    let tokens = crate::vault::DriveTokens::new(
        "d_1",
        store.local("d_1").unwrap(),
        Some(vault.clone() as Arc<dyn crate::vault::TokenVault>),
    );
    (tokens, vault)
}

/// A call of every method of `drive` (`azul_storage::testing::every_method`): the one-byte file and the two reasons it
/// needs are made HERE - a test item may name a `Chose` and write a file, the support module may do neither (the chose
/// gate and the durable gate read it).
pub(crate) fn every_method_of(
    drive: &dyn azul_storage::Drive,
    dir: &std::path::Path,
) -> Vec<azul_storage::testing::Called> {
    use azul_storage::erase::{Chose, Target, Why};
    let file = dir.join("one-byte.txt");
    std::fs::write(&file, b"x").expect("the file of the call");
    let keys = Chose::job(
        "a call of every method",
        Target::Keys(vec![String::from("k")]),
    );
    let folder = Chose::job("a call of every method", Target::Folder(String::from("f/")));
    azul_storage::testing::every_method(
        drive,
        &file,
        || Why::UserChose(&keys),
        || Why::UserChose(&folder),
    )
}

/// A keyring (a map) holding drive `d_1`'s session with the drive token `token`, its locks in
/// `dir`.
pub(crate) fn keyring_holding(dir: &azul_storage::testing::TempDir, token: &str) -> crate::SharedKeyring {
    use azul_storage::keyring::{KeyringNamespace, KeyringStore, MemoryKeyring};
    let keyring = Arc::new(MemoryKeyring::new());
    let session = crate::DriveBundle::parse(&bundle("AKID1", "2026-10-09T21:15:00Z", token))
        .unwrap()
        .session();
    keyring
        .set(&azul_storage::config::keyring_key("d_1"), &session.to_keyring_secret())
        .unwrap();
    crate::SharedKeyring::with_lock_root(keyring, KeyringNamespace::azlin_shared(), dir.path())
}
