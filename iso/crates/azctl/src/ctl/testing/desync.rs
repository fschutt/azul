//! The de-sync suite, batch 1: a database that falls out of step with what reads and writes it (the
//! owner's redirect of 2026-11-14, ARCH29 9.10.10 table D1-D16; `planning/architecture.md` 4.1 databases,
//! 4.2 connections, 1.4 rule 2 faults, S31 simulation, S40 time). This batch is the scenarios that do NOT
//! need the split of the control database into eight (D2, D5, D7, D8, D9, D11, D12), written against
//! today's single one as PROPERTY tests: each doc comment names the property and the section that keeps
//! it, never an interface the target deletes, so the same test runs on `ctl`, `fleet` or `tele` when the
//! split exists.
//!
//! The base is ARCH31-B's honest stand-in for Turso (`crate::localdb::Standin`, header of that file: its
//! hook points). One [`Turso`] is one database behind the faults a real one has, each a thing a test
//! asks for by name and none a thread racing another or a sleep:
//!
//! - a request cut by number (`plan`: `Standin::handle_planned` and `CutPlan`): failed, its answer lost, or
//!   never arrives (the cut matrix of `testing/cuts.rs` runs the same cuts over every request: D9);
//! - the database unreachable (`unreachable`): every request is a connection that closes with nothing sent;
//! - all tokens rotated (`rotate`, or `rotate_at(n)`: when the n-th pipeline arrives): the key changes, every token of the old key is a 401, as when Turso
//!   invalidates a database's tokens;
//! - a snapshot rolled back (`snapshot`, `restore`): SQLite's `vacuum into` copy of the whole file, put
//!   back under the same address, so no request sees half of it.
//!
//! A seeded fault plan ([`Rng`], one number per run) places the moments; the plan is printed by every
//! assertion of a scenario that has one, so a failing seed replays exactly. Time is the caller's: a day
//! of outage is `Control::extra_age`, a stamp in the future is a number in a row, never a sleep.

mod d11;
mod d12;
mod d2;
mod d5;
mod d7;
mod d8;
mod d9;

use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use azinit::s3d::control::Control;
use azinit::util::http::ControlClient;
use azlin_proto::args;
use azlin_proto::control::Block;
use azlin_proto::creds::Perms;
use azlin_proto::keys::{BoxKey, Seed};
use azlin_proto::master::MasterKey;
use azlin_proto::node_toml::{Dev, NodeToml, Ports};
use azlin_proto::units::{ByteSize, Days, Secs};

use crate::ctl::control::{mint_jwt, mint_node_jwt, Ctl};
use crate::ctl::signed::Signed;
use crate::localdb::{serve_answers, Answer, CutPlan, Standin, DATA_FILE};

/// The seeded generator of a fault plan (splitmix64): one number per run, no state beyond it.
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number from `lo` to `hi`, both included.
    pub(crate) fn between(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo + 1)
    }
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A copy of a whole database, taken by [`Turso::snapshot`].
pub(crate) struct Snapshot(PathBuf);

/// One database as a faulty Turso serves it, on a loopback port of its own.
pub(crate) struct Turso {
    folder: tempfile::TempDir,
    /// The key the database's tokens are signed with; every older key's token is refused.
    key: Mutex<Seed>,
    /// The Turso model (a token's per-table claim is enforced): off, as sqld answers (X-DELTA-ARCH31-1).
    model: bool,
    /// The database now serving, and the folder of its file.
    db: Mutex<(Arc<Standin>, PathBuf)>,
    /// The cuts of the pipelines the database receives, numbered from its start ([`Turso::plan`]).
    plan: Arc<CutPlan>,
    /// The database is unreachable: every request is a connection that closes with nothing sent.
    gone: AtomicBool,
    /// Pipelines that reached the front: the clock of a fault plan.
    pipelines: AtomicUsize,
    rotate_at: Mutex<Option<usize>>,
    rotations: AtomicUsize,
    folders: AtomicUsize,
    addr: std::net::SocketAddr,
}

impl Turso {
    /// A new empty database whose tokens are signed by `Seed([key; 32])`, served until the runtime ends.
    /// Two of them (two keys) are two databases: a token of one is refused by the other (4.1, tokens).
    pub(crate) async fn start(key: u8, model: bool) -> Arc<Turso> {
        let folder = tempfile::tempdir().expect("a temp folder");
        let seed = Seed([key; 32]);
        let live = folder.path().join("live-0");
        let db = Standin::open(Some(live.as_path()), Some(seed.identity().verifying_key()))
            .expect("a database file")
            .turso_model(model);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a free port on localhost");
        let addr = listener.local_addr().expect("its address");
        let t = Arc::new(Turso {
            folder,
            key: Mutex::new(seed),
            model,
            db: Mutex::new((Arc::new(db), live)),
            plan: CutPlan::new(),
            gone: AtomicBool::new(false),
            pipelines: AtomicUsize::new(0),
            rotate_at: Mutex::new(None),
            rotations: AtomicUsize::new(0),
            folders: AtomicUsize::new(0),
            addr,
        });
        let served = t.clone();
        tokio::spawn(serve_answers(
            listener,
            Arc::new(
                move |method: &str, path: &str, auth: Option<&str>, body: &[u8]| {
                    served.answer(method, path, auth, body)
                },
            ),
        ));
        t
    }

    /// The one entry of a request: the database that is serving now, which a rotation or a restore
    /// swaps between two requests.
    fn answer(&self, method: &str, path: &str, auth: Option<&str>, body: &[u8]) -> Answer {
        if self.gone.load(Ordering::SeqCst) {
            return Answer::Hangup;
        }
        if method == "POST" && path.split('?').next() == Some("/v2/pipeline") {
            let n = self.pipelines.fetch_add(1, Ordering::SeqCst) + 1;
            let due = {
                let mut at = locked(&self.rotate_at);
                let due = *at == Some(n);
                if due {
                    *at = None;
                }
                due
            };
            if due {
                self.rotate();
            }
        }
        let db = locked(&self.db).0.clone();
        db.handle_planned(&self.plan, method, path, auth, body)
    }

    /// The control URL of the database, as `Ctl::with_token` and the nodes take it.
    pub(crate) fn url(&self) -> String {
        format!("libsql://{}?tls=0", self.addr)
    }

    /// The cuts of the pipelines the database receives: `cut_request(n, how)` cuts the n-th from now.
    pub(crate) fn plan(&self) -> &Arc<CutPlan> {
        &self.plan
    }

    /// Pipelines that reached the database's front since it started (a cut or refused one counts).
    pub(crate) fn pipelines(&self) -> usize {
        self.pipelines.load(Ordering::SeqCst)
    }

    /// From now on every request is a connection that closes with nothing sent (`true`), or is answered
    /// again (`false`).
    pub(crate) fn unreachable(&self, gone: bool) {
        self.gone.store(gone, Ordering::SeqCst);
    }

    /// Rotates every token when the `n`-th pipeline from the start arrives: that request and every later
    /// one with an old token is a 401.
    pub(crate) fn rotate_at(&self, n: usize) {
        *locked(&self.rotate_at) = Some(n);
    }

    /// How many times the tokens were rotated.
    pub(crate) fn rotations(&self) -> usize {
        self.rotations.load(Ordering::SeqCst)
    }

    /// All tokens of the database at once (4.1: Turso invalidates a database's tokens with one click).
    /// The data stays; the key is a new one; tokens made before this are refused.
    pub(crate) fn rotate(&self) -> Seed {
        let n = self.rotations.fetch_add(1, Ordering::SeqCst) + 1;
        let seed = Seed([u8::try_from(100 + n).expect("a few rotations"); 32]);
        let mut db = locked(&self.db);
        let again = Standin::open(Some(db.1.as_path()), Some(seed.identity().verifying_key()))
            .expect("the database file")
            .turso_model(self.model);
        db.0 = Arc::new(again);
        *locked(&self.key) = seed.clone();
        seed
    }

    fn seed(&self) -> Seed {
        locked(&self.key).clone()
    }

    /// A token as the database's key signs it now: `access` is `rw` or `ro`.
    pub(crate) fn token(&self, access: &str, sub: &str) -> String {
        mint_jwt(&self.seed(), access, azinit::util::now() + 3600, Some(sub)).expect("a token")
    }

    /// A node's token (`mint_node_jwt`: read-write, with the node's per-table claim).
    pub(crate) fn node_token(&self, node: &str) -> String {
        mint_node_jwt(&self.seed(), azinit::util::now() + 3600, node).expect("a node's token")
    }

    /// AzCtl's connection: a token that writes everything, as AzCtl's own.
    pub(crate) fn ctl(&self) -> Ctl {
        Ctl::with_token(&self.url(), Some(self.token("rw", "ctl")), "trial")
    }

    /// A client of the database with `token` (none: no Authorization header).
    pub(crate) fn client(&self, token: Option<String>) -> ControlClient {
        azinit::util::http::control_client(&self.url(), token)
    }

    /// The stand-in itself, for a test that reads the status of an answer.
    pub(crate) fn standin(&self) -> Arc<Standin> {
        locked(&self.db).0.clone()
    }

    /// A copy of the whole database now (`vacuum into`: one consistent file).
    pub(crate) async fn snapshot(&self) -> Snapshot {
        let n = self.folders.fetch_add(1, Ordering::SeqCst) + 1;
        let dir = self.folder.path().join(format!("snap-{n}"));
        std::fs::create_dir_all(&dir).expect("a snapshot folder");
        let file = dir.join(DATA_FILE);
        self.client(Some(self.token("rw", "snapshot")))
            .execute("vacuum into ?", args![file.display().to_string()])
            .await
            .expect("a snapshot of the database");
        Snapshot(file)
    }

    /// The database is the copy `snap` holds again: what was written since is gone, as when a backup
    /// of an older day is restored under the same address (4.2, the standby copy of a database).
    pub(crate) fn restore(&self, snap: &Snapshot) {
        let n = self.folders.fetch_add(1, Ordering::SeqCst) + 1;
        let live = self.folder.path().join(format!("live-{n}"));
        std::fs::create_dir_all(&live).expect("a folder for the restored file");
        std::fs::copy(&snap.0, live.join(DATA_FILE)).expect("the snapshot's file");
        let seed = self.seed();
        let restored = Standin::open(Some(live.as_path()), Some(seed.identity().verifying_key()))
            .expect("the restored file")
            .turso_model(self.model);
        *locked(&self.db) = (Arc::new(restored), live);
    }
}

/// Runs `f` in what a scenario of AzCtl needs: a run context of its own (no state folder, key store
/// or settings of the machine; the token master of the `trial` environment is `master`), a
/// current-thread runtime and the TLS provider the HTTP client builds with.
pub(crate) fn world<F, Fut>(f: F)
where
    F: FnOnce(MasterKey) -> Fut,
    Fut: Future<Output = ()>,
{
    let dir = tempfile::tempdir().expect("a temp folder");
    let master = MasterKey::new(0, [3; 32]);
    let io = crate::Io::new(std::io::sink(), std::io::sink())
        .with_var("AZLIN_CONFIG_DIR", dir.path().join("config"))
        .with_var("AZLIN_KEYCHAIN", "file")
        .with_var("AZLIN_KEYCHAIN_PASSPHRASE", "a passphrase of the test")
        .with_var("AZLIN_DEV_STATE", dir.path())
        .with_var("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.entry());
    let (_run, _entered) = crate::ctx::begin(io);
    azinit::util::install_crypto_provider();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    rt.block_on(f(master));
}

/// A cluster the way AzCtl makes one: a block, a node, the block's secrets sealed, a bucket and a
/// long-lived key, all written through AzCtl's own functions into `turso`, so a reader reads what
/// the real writer wrote.
pub(crate) struct Cluster {
    pub(crate) ctl: Ctl,
    pub(crate) master: MasterKey,
    pub(crate) block: Signed<Block>,
    pub(crate) toml: NodeToml,
    /// The long-lived key AzCtl made for bucket `bk1`: its id and its secret.
    pub(crate) key_id: String,
    pub(crate) key_secret: String,
}

impl Cluster {
    /// The cluster in `turso`, written by AzCtl with its token.
    pub(crate) async fn make(turso: &Turso, master: &MasterKey) -> Cluster {
        Cluster::on(turso.ctl(), Some(turso.node_token("n1")), master).await
    }

    /// The cluster in the database `ctl` reaches; the node's own token is `node_token`.
    pub(crate) async fn on(ctl: Ctl, node_token: Option<String>, master: &MasterKey) -> Cluster {
        ctl.apply_schema().await.expect("the schema");
        let (block, block_key) = ctl
            .block_create("b1", "http://b1.test", 2, 1, "local")
            .await
            .expect("a block");
        let (_, toml) = ctl
            .node_add(
                &block,
                &block_key,
                0,
                "n1",
                "10.0.0.1:7000",
                "http://n1.test",
                None,
                None,
                node_token,
                Ports::default(),
                Vec::new(),
                None,
                Dev::default(),
            )
            .await
            .expect("a node");
        ctl.block_secrets_rotate(&block, master)
            .await
            .expect("the block's secrets");
        let bucket = ctl
            .bucket_create("bk1", &block, ByteSize::gib(1), false, Days::new(14))
            .await
            .expect("a bucket");
        let (key_id, key_secret) = ctl
            .key_create(&bucket, &block, Perms::Rw, Secs::new(86_400))
            .await
            .expect("a long-lived key");
        Cluster {
            ctl,
            master: master.clone(),
            block,
            toml,
            key_id,
            key_secret,
        }
    }

    /// The node's control cache, polling `turso` with the node's token; `cache` is its file (none:
    /// in memory).
    pub(crate) fn node(&self, turso: &Turso, cache: Option<PathBuf>) -> Control {
        self.node_at(turso.client(Some(turso.node_token("n1"))), cache)
    }

    /// The node's control cache, polling through `client`.
    pub(crate) fn node_at(&self, client: ControlClient, cache: Option<PathBuf>) -> Control {
        Control::new(
            i64::try_from(self.toml.node_id).expect("a node id"),
            Some(client),
            cache,
            self.toml.seed.box_key(),
            Duration::from_secs(3600),
            86_400,
        )
    }
}
