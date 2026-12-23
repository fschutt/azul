//! `ctl`'s side of the admin plane (§4.6, §7.3): the schema, blocks, nodes, buckets, keys, block secrets,
//! node tokens. Everything here writes the tables `ctl` owns; nodes and the token server own the rest.

use std::collections::BTreeMap;

use azlin_proto::args;
use azlin_proto::control::rows::row_generation;
use azlin_proto::control::*;
use azlin_proto::creds::{self, KeyRights, Perms};
use azlin_proto::hrana::{Check, JwtClaims, Row, Stmt, Tx, TxError, Value};
use azlin_proto::keys::{self, BoxKey, Seed};
use azlin_proto::master::{AccessKeyFields, GenerationRow, MasterKey, Pin};
use azlin_proto::node_toml::{Dev, NodeToml, Ports};
use azlin_proto::outcome::MayHaveApplied;
use azlin_proto::rowsig;
use azlin_proto::units::{ByteSize, Days};

use super::config::{secret_name, CtlConfig};
use super::keychain;
use super::operation::Operation;
use azinit::s3d::cluster::net::id_of;
use azinit::s3d::control::{row_block, row_bucket, row_node};
use azinit::util::http::{control_client, ControlClient};
use azinit::util::now;
use azlin_proto::control::rows::row_status;

/// Every table of the set: the five schema files in one script (`azlin_proto::schema::all()`), the schema of the ONE physical
/// database that holds all of it, which is what `schema apply` makes until the physical split (ARCH29 9.12.4). Azlin's own VAT
/// records (iso/docs/PRICES.md §31) are `biz.sql`'s.
pub const SCHEMA_SQL: &str = azlin_proto::schema::all();

/// A long-lived key just made ([`Ctl::key_create_for`]): the one time its secret is known.
pub struct NewKey {
    pub id: String,
    pub secret: azlin_proto::Secret<String>,
    /// When it ends.
    pub expires_at: azlin_proto::units::UnixSecs<azlin_proto::units::OperatorClock>,
}

/// `(table, column, type)` added since the first schema; `schema apply` adds the missing ones.
pub const MIGRATIONS: &[(&str, &str, &str)] = &[
    ("nodes", "site", "text"),
    ("nodes", "profile", "text"),
    ("block_secrets", "sig", "text"),
    ("access_keys", "sig", "text"),
    ("checkouts", "claim_key", "text"),
    // AZLINSEC17 fix 5: every row a node trusts is signed (azlin_proto::rowsig)
    ("blocks", "sig", "text"),
    ("nodes", "version", "integer not null default 0"),
    ("nodes", "sig", "text"),
    ("buckets", "version", "integer not null default 0"),
    ("buckets", "sig", "text"),
    ("revocations", "sig", "text"),
    ("access_keys", "revoked_sig", "text"),
    ("link_blocks", "sig", "text"),
    ("node_config", "version", "integer not null default 0"),
    ("node_config", "sig", "text"),
    ("restore_requests", "sig", "text"),
    // ARCH31-4R (9.11): the leader signs its report with its node key; the token server's latch (restore_outcomes) is the state
    ("restore_requests", "report_node", "integer"),
    ("restore_requests", "report_sig", "text"),
    // AZLINSEC17 F25: the token server's own rows carry a token master's MAC (rowsig::row_mac)
    ("drive_tokens", "mac", "text"),
    // a family's current token not presented yet: the token before it may refresh again
    ("drive_tokens", "current_used", "integer not null default 1"),
    // why a bucket is read-only (unpaid | lockdown_pending | operator); none: unpaid
    ("buckets", "read_only_reason", "text"),
    ("drives", "recovery_mac", "text"),
    // AZLINSEC17 F24: period tokens need the issue key of the sealed signup
    ("checkouts", "issue_key_hash", "text"),
    // CONTRACT ban v1: a drive banned with a grace period, MAC'd (rowsig::ban_msg)
    ("drives", "ban_reason", "text"),
    ("drives", "ban_until", "integer"),
    ("drives", "ban_mac", "text"),
    ("buckets", "ban_until", "integer"),
    // ARCH27 K1-1: who holds a bucket read-only, each writer its own reason (rowsig::Holds)
    ("buckets", "read_only_holds", "text"),
    // the building a node stands in (as its provider names it): the failure domain of `block placement`
    ("nodes", "datacenter", "text"),
    // the digest of the node's signing keys on the links between the servers (libs/mesh)
    ("nodes", "mesh_id", "text not null default ''"),
    // RCONTROL17 RC7: the node reports when its Turso token ends; the watcher pages before
    ("node_status", "token_until", "integer"),
    // the alerts: what the node reports about itself, and the pages' delivery and clear times
    ("node_status", "conditions", "text"),
    // ARCH27 K8-5, K8-9: the heartbeat on this database's clock (azlin_proto::control::Heard)
    ("node_status", "received_at", "integer"),
    ("pages", "class", "text"),
    ("pages", "node_id", "integer"),
    ("pages", "severity", "text"),
    ("pages", "delivered_at", "integer"),
    ("pages", "resolved_sent_at", "integer"),
    ("pages", "clear_since", "integer"),
    // ARCH31-4P (version 5): the ban's lock moment (a field of the ban's MAC) and the two columns of the token tick's counters
    ("drives", "ban_locked_at", "integer"),
    ("service_status", "value", "integer"),
    ("service_status", "detail", "text"),
    // version 7: a token master's MAC of the rows that decide about money (azlin_token::money_seal)
    ("checkouts", "mac", "text"),
    ("vouchers", "mac", "text"),
    ("issuer_keys", "mac", "text"),
];

/// A sentence when this computer's clock differs from the control database's by more than the lead of
/// a revocation (`creds::REVOCATION_LEAD_SECS`), else none: what an operator-side writer stamps is the
/// database's second, and the person who ran it is told that theirs is not (EDGE2-1).
pub fn clock_note(
    db: azlin_proto::units::UnixSecs<azlin_proto::units::DbClock>,
    operator: azlin_proto::units::UnixSecs<azlin_proto::units::OperatorClock>,
) -> Option<String> {
    let skew = operator.get().saturating_sub(db.get());
    (skew.abs() > azlin_proto::creds::REVOCATION_LEAD_SECS.to_i64()).then(|| {
        format!(
            "this computer's clock is {} s {} the control database's: what is written is dated by the database's clock, and this computer's should be set",
            skew.abs(),
            if skew < 0 { "behind" } else { "ahead of" }
        )
    })
}

/// How long a rotation waits after the activation before it signs every row once more (AZLINSEC17
/// F34): longer than any token-server request, far shorter than the overlap (13 h; dev nodes 30 s).
pub fn sign_again_secs(dev: bool) -> azlin_proto::units::Secs {
    azlin_proto::units::Secs::new(if dev { 5 } else { 60 })
}

/// The signed `node_config` row noting that the rows from before the signatures and MACs were
/// adopted, and when (AZLINSEC17 F25, F33): written by the root's publication, which is the one
/// moment they are adopted. It replaces a keychain note (`<env>/rows-adopted`) that was per
/// computer: a new Mac, a reset keychain or a keychain read that failed adopted again (C1-3).
pub const ROWS_ADOPTED_KEY: &str = "rows_adopted";

/// Why a rekey's transaction is planned again: a long-lived key of the block appeared after its
/// read (ARCH27 K2-10).
const REKEY_KEYS_CHANGED: &str = "a long-lived key of the block was made meanwhile";

/// A `master_generations` row, written once (§4.9, ARCH27 K2-9): a generation another run wrote
/// first is a conflict, never replaced; control.sql's triggers refuse an update or a delete.
const INSERT_GENERATION: &str = "insert into master_generations(gen, pubkey, vouched_by, vouch, activated_at, created_at) values(?,?,?,?,?,?)";

fn generation_args(g: &GenerationRow) -> Vec<Value> {
    args![
        g.gen,
        g.pubkey.clone(),
        g.vouched_by,
        g.vouch.clone(),
        g.activated_at,
        now()
    ]
}

/// What [`Ctl::block_rekey`] sealed again (M11).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Rekeyed {
    /// Nodes the new key was sealed to.
    pub nodes: usize,
    pub epochs: usize,
    pub access_keys: usize,
    pub certs: usize,
    pub config: usize,
}

/// What [`Ctl::seal_cluster_keys`] sealed (REVIEW27 R03).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct ClusterKeys {
    /// The `block_keys` rows written: the block's name and the node it was sealed to.
    pub sealed: Vec<(String, i64)>,
    /// Blocks of the cluster whose key this keychain does not hold, or may not seal (a
    /// `blocks.box_pubkey` that is not the keychain's): the servers of the other blocks refuse
    /// their buckets' credentials until a run from the keychain that holds it seals it.
    pub missing: Vec<String>,
    /// Servers whose `nodes` row no token master of this keychain signed: nothing is sealed to
    /// them.
    pub unsigned: Vec<i64>,
}

pub struct Ctl {
    pub client: ControlClient,
    pub env: String,
    pub url: String,
    /// The value of the token server's `DRIVE_MAC_REQUIRED` this environment deploys ([`super::workers::deployed_drive_mac_setting`]:
    /// wrangler.toml's with the environment's own settings over it), as the text it is; none where no token server is deployed - the local
    /// stack, a [`Ctl::with_token`]. What a drive row's MAC is read against beside the knob's row ([`Ctl::drive_macs`], X-DELTA-MONEY11-4).
    pub drive_mac_setting: Option<String>,
    /// Whether the other databases of the set (`ops`, `accounts`, `biz`) have providers of their own (ARCH29 9.12.4): this connection is then to `ctl`
    /// alone, and its schema is `ctl`'s file ([`Ctl::schema_sql`]) and not the whole set in one database.
    pub split: bool,
}

/// Whether a row of ours is `r`, read as `n`: one of `counts` signed it, or the database is one
/// before signatures.
fn ours(counts: Option<&[MasterKey]>, n: &Node, r: Row<'_>) -> bool {
    counts.is_none_or(|held| rowsig::node_signed(held, n, &azlin_proto::control::rows::row_sig(r)))
}

/// The box key a new node's row names: the strong one where its block's key is strong, else the
/// X25519 one every node of the block has.
fn box_public(seed: &Seed, block: &BoxKey) -> String {
    if block.is_strong() {
        seed.strong_public()
    } else {
        seed.public_keys().1
    }
}

impl Ctl {
    /// Connects with the environment's Turso URL and the ctl token from the keychain (or the env vars).
    pub fn connect(cfg: &CtlConfig, env: &str) -> anyhow::Result<Ctl> {
        // live takes no AZLIN_TURSO_* variable, and says so (n10, [`super::env::live_refusal`])
        let kind = super::env::Env::of(env);
        if let Some(m) = super::env::live_refusal(kind) {
            return Err(super::out::err(super::out::USAGE, m));
        }
        let url = cfg.turso_url(env).ok_or_else(|| {
            let or_var = if kind.is_live() {
                ""
            } else {
                " or set AZLIN_TURSO_URL"
            };
            super::out::err(
                super::out::NOT_CONFIGURED,
                format!("no Turso URL for env {env}: run `azctl init`{or_var}"),
            )
        })?;
        let token = match cfg.turso_token(env) {
            Some(t) => Some(t),
            // Local sqld: mint a full-access token from the environment's JWT seed.
            None => jwt_seed_read(env)?
                .map(|s| mint_jwt(&s, "rw", now() + 30 * 86_400, None))
                .transpose()?,
        };
        // a database named by the shell (outside live: `AZLIN_TURSO_URL`) is sent the environment's
        // OWN token - the keychain's - only when it is on this computer: that token to an address a
        // variable names is the credential's leak. A token given beside it (`AZLIN_TURSO_TOKEN`, CI)
        // is the caller's own choice. The rule of `AZLIN_PROVIDER_API` (C2-11), one helper
        // (X-DELTA-OPS-CMD-26).
        if token.is_some()
            && super::env::var(kind, "AZLIN_TURSO_URL").is_some()
            && super::env::var(kind, "AZLIN_TURSO_TOKEN").is_none()
        {
            super::providers::stand_in_here(
                "AZLIN_TURSO_URL",
                "Turso token",
                "libsql://127.0.0.1:<port>?tls=0",
                &url,
            )?;
        }
        Ok(Ctl {
            client: control_client(&url, token),
            env: env.to_string(),
            url,
            drive_mac_setting: super::workers::deployed_drive_mac_setting(cfg, env)?,
            split: super::dbcheck::is_split(cfg, env),
        })
    }

    /// A control database at `url` that no token server of this environment is deployed against ([`Ctl::drive_mac_setting`] is none): the
    /// local stack and the tests.
    pub fn with_token(url: &str, token: Option<String>, env: &str) -> Ctl {
        Ctl {
            client: control_client(url, token),
            env: env.into(),
            url: url.into(),
            drive_mac_setting: None,
            split: false,
        }
    }

    /// The schema this connection applies: the whole set in one database, or `ctl`'s own file once the other databases are split off.
    #[must_use]
    pub fn schema_sql(&self) -> &'static str {
        if self.split {
            azlin_proto::schema::CTL_SET
        } else {
            SCHEMA_SQL
        }
    }

    /// How this environment reads a drive row's MAC: the generations that count (`held`) and the requirement the token server is DEPLOYED
    /// with, which no row of the database lowers - the knob's row can be deleted by whoever writes the database, and AzCtl read it alone
    /// (X-DELTA-MONEY11-4, X-DELTA-SCHEMA-MONEY2-1). Where no token server is deployed ([`Ctl::drive_mac_setting`] none) the knob's row
    /// decides alone, as before.
    ///
    /// # Errors
    /// The deployed setting is none of `0`, `false`, `1`, `true`: a Worker would not start with it, and a row is not read against a guess.
    pub fn drive_macs<'a>(&self, held: &'a [MasterKey]) -> anyhow::Result<rowsig::DriveMacs<'a>> {
        let required = match self.drive_mac_setting.as_deref() {
            None => false,
            Some(setting) => {
                azlin_token::money_switch(azlin_token::DRIVE_MAC_REQUIRED_VAR, Some(setting))
                    .map_err(|why| {
                        super::out::err(
                            super::out::NOT_CONFIGURED,
                            format!("envs.{}.worker_vars.token-server: {why}", self.env),
                        )
                    })?
            }
        };
        Ok(rowsig::DriveMacs::new(held, required))
    }

    /// The schema files of the set ([`SCHEMA_SQL`]), then the schema's version (M51, [`super::schema::VERSION`]) once
    /// they applied.
    pub async fn apply_schema(&self) -> anyhow::Result<usize> {
        self.copy_target_columns().await?;
        let n = self.client.apply_schema(self.schema_sql()).await?;
        self.client
            .execute_many(&[super::schema::record_version(now())])
            .await?;
        Ok(n)
    }

    /// `nodes.target` and `sites.target` became `profile` (a hardware profile's slug). The value
    /// is copied into `profile` in its place, so a signed nodes row keeps verifying (the signature
    /// covers the value). `target` stays (M51: the schema only adds, so an older build that reads
    /// it still runs after a rollback); it goes once no build that reads it is left.
    pub async fn copy_target_columns(&self) -> anyhow::Result<()> {
        for table in ["nodes", "sites"] {
            let cols: Vec<String> = self
                .rows(&format!("pragma table_info({table})"), vec![])
                .await?
                .iter()
                .filter_map(|r| r.get("name").cloned())
                .collect();
            let has = |c: &str| cols.iter().any(|x| x == c);
            if !has("target") {
                continue;
            }
            let mut stmts = Vec::new();
            if !has("profile") {
                stmts.push(Stmt::new(
                    format!("alter table {table} add column profile text"),
                    vec![],
                ));
            }
            stmts.push(Stmt::new(
                format!(
                    "update {table} set profile = target where (profile is null or profile = '') \
                     and target is not null"
                ),
                vec![],
            ));
            self.client.execute_many(&stmts).await?;
        }
        Ok(())
    }

    /// Columns added after the first release (§7.7 rule 1: only additions). Each `alter table` runs on
    /// its own and a "duplicate column" answer is fine. Returns how many were added now.
    pub async fn apply_migrations(&self) -> anyhow::Result<usize> {
        let mut added = 0;
        for (table, col, ty) in MIGRATIONS {
            // a split `ctl` does not hold the tables that moved: their columns are the other databases' schema files' (fresh)
            if self.split
                && azlin_proto::authority::home_of(table)
                    != azlin_proto::authority::Home::One(azlin_proto::q::Db::Ctl)
            {
                continue;
            }
            let has: bool = self
                .rows(&format!("pragma table_info({table})"), vec![])
                .await?
                .iter()
                .any(|r| r.get("name").map(|n| n == col).unwrap_or(false));
            if has {
                continue;
            }
            self.client
                .execute(
                    &format!("alter table {table} add column {col} {ty}"),
                    vec![],
                )
                .await?;
            added += 1;
        }
        // CLAIM CONTRACT v1: the handoff from before held plaintext drive tokens; it is dropped
        if azlin_token::payments::migrate_handoff(&self.client).await? {
            say!("signup_handoff: dropped its plaintext table from before CLAIM CONTRACT v1");
        }
        Ok(added)
    }

    pub async fn blocks(&self) -> anyhow::Result<Vec<Block>> {
        Ok(self
            .client
            .query("select * from blocks order by id", vec![])
            .await?
            .iter()
            .map(row_block)
            .collect())
    }

    pub async fn block_by_name(&self, name: &str) -> anyhow::Result<Block> {
        let r = self
            .client
            .query("select * from blocks where name = ?", args![name])
            .await?;
        r.first()
            .map(row_block)
            .ok_or_else(|| super::out::err(super::out::NOT_FOUND, format!("no block named {name}")))
    }

    pub async fn nodes(&self, block_id: Option<i64>) -> anyhow::Result<Vec<Node>> {
        let rows = match block_id {
            Some(b) => {
                self.client
                    .query(
                        "select * from nodes where block_id = ? order by slot",
                        args![b],
                    )
                    .await?
            }
            None => {
                self.client
                    .query("select * from nodes order by block_id, slot", vec![])
                    .await?
            }
        };
        Ok(rows.iter().map(row_node).collect())
    }

    pub async fn node_by_name(&self, name: &str) -> anyhow::Result<Node> {
        let r = self
            .client
            .query("select * from nodes where name = ?", args![name])
            .await?;
        r.first()
            .map(row_node)
            .ok_or_else(|| super::out::err(super::out::NOT_FOUND, format!("no node named {name}")))
    }

    /// The `nodes` row of `id`, for a step that signs what the row says once more (a map names the
    /// server's keys): only a row that one of ours signed, or that is in a database from before
    /// signatures.
    ///
    /// # Errors
    ///
    /// There is no such row, nobody of ours signed it, or the rows or the keys could not be read.
    pub async fn signed_node(&self, id: i64) -> anyhow::Result<Node> {
        let found = self
            .client
            .query("select * from nodes where id = ?", args![id])
            .await?;
        let row = found
            .first()
            .ok_or_else(|| super::out::err(super::out::NOT_FOUND, format!("no node {id}")))?;
        let node = row_node(row);
        if ours(self.row_signers().await?.as_deref(), &node, row) {
            return Ok(node);
        }
        Err(super::out::err(
            super::out::REFUSED,
            format!("the row of node {id} carries no signature of this keychain's token master, so nothing is signed from it (`azctl secrets status`)"),
        ))
    }

    /// The `nodes` row named `name`: none when there is no such row, and only then. A read that
    /// failed is the error: whether the row is there is not known, and a step that makes the node
    /// when there is none (a seed, a row) must not make it then (X-DELTA-OPS-CMD-6: a failed read
    /// was taken for "no such row" and the kept seed was overwritten).
    pub async fn node_row(&self, name: &str) -> anyhow::Result<Option<Node>> {
        match self.node_by_name(name).await {
            Ok(n) => Ok(Some(n)),
            Err(e) if super::out::kind_of(&e) == super::out::NOT_FOUND => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// [`Ctl::node_row`] for a block.
    pub async fn block_row(&self, name: &str) -> anyhow::Result<Option<Block>> {
        match self.block_by_name(name).await {
            Ok(b) => Ok(Some(b)),
            Err(e) if super::out::kind_of(&e) == super::out::NOT_FOUND => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub async fn buckets(&self, block_id: Option<i64>) -> anyhow::Result<Vec<Bucket>> {
        let rows = match block_id {
            Some(b) => {
                self.client
                    .query(
                        "select * from buckets where block_id = ? order by name",
                        args![b],
                    )
                    .await?
            }
            None => {
                self.client
                    .query("select * from buckets order by name", vec![])
                    .await?
            }
        };
        Ok(rows.iter().map(row_bucket).collect())
    }

    /// The control database's clock now (`DB_NOW_SQL`), as a stamp that says whose it is. The
    /// writers of a time that a Worker or a node judges take their second from here, in the same
    /// call as their other reads, and never from this computer's clock (a VM resumed from a
    /// snapshot, a laptop before its first sync after wake): `payment_events.at` is the Worker's
    /// stamp and a revocation's `not_before` is compared with credentials the Workers mint
    /// (MONEY3-6, EDGE2-1).
    pub async fn db_now(
        &self,
    ) -> anyhow::Result<azlin_proto::units::UnixSecs<azlin_proto::units::DbClock>> {
        let sql = format!("select {} as now", azlin_proto::control::DB_NOW_SQL);
        let rows = self.client.query(&sql, vec![]).await?;
        let Some(secs) = rows.first().and_then(|r| r.opt_i64("now")) else {
            anyhow::bail!("the control database gave no clock");
        };
        Ok(azlin_proto::units::UnixSecs::new(secs))
    }

    /// Every node's heartbeat, with its age on the control database's clock
    /// ([`NodeStatus::heard_age`]): this computer's clock is not read against a node's.
    pub async fn statuses(&self) -> anyhow::Result<Vec<NodeStatus>> {
        let sql = format!(
            "select *, {} as db_now from node_status",
            azlin_proto::control::DB_NOW_SQL
        );
        Ok(self
            .client
            .query(&sql, vec![])
            .await?
            .iter()
            .map(row_status)
            .collect())
    }

    /// Creates a block with a fresh X25519 key; the secret half goes to the keychain
    /// (`<env>/block/<name>/box-secret`) - stored before the block's row names its public half
    /// (ARCH27 K3-5, stash then publish): a run that stops in between leaves a pending secret no
    /// row names, never a row whose secret exists nowhere. A run again after a stop past the row
    /// finishes it ([`Ctl::finish_rekey`]) and answers the block.
    ///
    /// Whether the row is there is read three ways ([`Ctl::block_row`]), and so is the pending
    /// secret: a read that failed stops the run, a pending secret a stopped run left (no row
    /// names it) is the one this run publishes, and a new key is made only where none is kept
    /// (X-DELTA-OPS-CMD-6: a failed read of either was taken for "none" and the kept key was
    /// overwritten, then deleted).
    pub async fn block_create(
        &self,
        name: &str,
        endpoint: &str,
        k: u32,
        m: u32,
        backend: &str,
    ) -> anyhow::Result<(Block, BoxKey)> {
        let master = self.token_master()?;
        if let Some(existing) = self.block_row(name).await? {
            // a run that stopped after its row: its pending key is the row's
            self.finish_rekey(&existing)?;
            let exists =
                || super::out::err(super::out::REFUSED, format!("block {name} exists already"));
            let key = match self.block_key(name) {
                Ok(k) if k.public_b64() == existing.box_pubkey.trim() => k,
                _ => return Err(exists()),
            };
            // the row this run would have written, and nothing else: a row of other settings is
            // another block's, never signed on this run's word
            let same = existing.endpoint == endpoint
                && existing.k == k
                && existing.m == m
                && existing.backend == backend;
            if !same {
                return Err(exists());
            }
            // and signed: a run that stopped before its signature left a row every node refuses
            // (TESTREVIEW27 control.rs:399; before, the run again answered the unsigned row)
            if !self.block_row_signed(&existing, &master).await? {
                rowsig::sign_block(&self.client, &master, &existing).await?;
            }
            return Ok((self.block_by_name(name).await?, key));
        }
        let pending = secret_name(&self.env, &format!("block/{name}/box-secret-pending"));
        // the strict read: a read that failed stops here (`seen`), and only an `Absent` makes a key.
        // `kept` is the proof that the pending key is there, from the read or from `create`.
        let (key, kept, fresh) =
            match keychain::seen(&pending, &format!("the pending box secret of block {name}"))? {
                // no row names it (just read): a stopped run's key, published now
                keychain::Seen::Found(held, kept) => (
                    BoxKey::from_b64(&held).map_err(|e| {
                        anyhow::anyhow!("the pending box secret of block {name} is no key: {e}")
                    })?,
                    kept,
                    false,
                ),
                keychain::Seen::Absent(none) => {
                    let key = BoxKey::generate();
                    let kept = keychain::create(none, &pending, &key.to_b64())
                        .map_err(|e| anyhow::anyhow!("keychain: {e}"))?;
                    (key, kept, true)
                }
            };
        let inserted = self
            .client
            .execute("insert into blocks(name, endpoint, box_pubkey, k, m, backend, created_at) values(?,?,?,?,?,?,?)", args![name, endpoint, key.public_b64(), k, m, backend, now()])
            .await;
        if let Err(e) = inserted {
            // no row names it: the pending key this run made goes (the error said nothing went
            // in); a key a stopped run kept stays for the run after this one
            if fresh && !e.may_have_applied() {
                if let Err(gone) = keychain::remove(&kept) {
                    say!("block {name}: the pending box secret stays in the keychain ({gone}); the next run publishes it");
                }
            }
            return Err(e.into());
        }
        // the box secret is made (or written over a stale one of a block of this name that is
        // gone) after a strict read of it: a keychain that cannot say stops here, with the key
        // still kept as box-secret-pending
        keychain::put(
            &secret_name(&self.env, &format!("block/{name}/box-secret")),
            &format!("the box secret of block {name}"),
            &key.to_b64(),
        )
        .map_err(|e| e.context("the key is kept as box-secret-pending"))?;
        if let Err(gone) = keychain::remove(&kept) {
            say!("block {name}: the pending box secret stays in the keychain ({gone}); it is the box secret too");
        }
        // signed as this run wrote it (AZLINSEC17 fix 5): nodes refuse a block row no generation
        // signed, and one a writer of the database changed since the insert
        let block = Block {
            name: name.to_string(),
            endpoint: endpoint.to_string(),
            box_pubkey: key.public_b64(),
            k,
            m,
            backend: backend.to_string(),
            ..self.block_by_name(name).await?
        };
        rowsig::sign_block(&self.client, &master, &block).await?;
        Ok((block, key))
    }

    /// Whether `block`'s row as Turso holds it carries `master`'s signature over what it says.
    async fn block_row_signed(&self, block: &Block, master: &MasterKey) -> anyhow::Result<bool> {
        let found = self
            .client
            .query("select * from blocks where id = ?", args![block.id])
            .await?;
        Ok(found.first().is_some_and(|r| {
            let sig = azlin_proto::control::rows::row_sig(r);
            rowsig::block_signed(std::slice::from_ref(master), &row_block(r), &sig)
        }))
    }

    /// The masters one of which must have signed a row azctl trusts: the keychain's and the next
    /// one of an unfinished rotation. None for a database before generations.
    pub async fn row_signers(&self) -> anyhow::Result<Option<Vec<MasterKey>>> {
        if self.generations().await?.is_empty() {
            return Ok(None);
        }
        let mut held = self.token_masters()?;
        held.extend(self.token_master_next());
        Ok(Some(held))
    }

    /// Who signs a row azctl changes, and whose signature it must carry before
    /// ([`rowsig::Signer`]).
    pub async fn signer(&self) -> anyhow::Result<rowsig::SignerKeys> {
        Ok(rowsig::SignerKeys {
            master: self.token_master()?,
            counts: self.row_signers().await?,
        })
    }

    pub fn block_key(&self, name: &str) -> anyhow::Result<BoxKey> {
        // gate:keychain::get_lenient( allow: read to use: none, or a key store that cannot be read (said), is the error that names the block, and nothing is made or written from it [X-DELTA-STRUCT-KIT-9]
        let s = keychain::get_lenient(&secret_name(&self.env, &format!("block/{name}/box-secret")))
            .ok_or_else(|| anyhow::anyhow!("no box secret for block {name} in the keychain"))?;
        BoxKey::from_b64(&s).map_err(|e| anyhow::anyhow!("{e}"))
    }

    /// Whether `block`'s box key is one `azctl` may seal a secret to (RCONTROL17 RC1): the public
    /// half of the keychain's `block/<name>/box-secret` when it holds one, else a `blocks` row
    /// one of the keychain's masters signed (a database that holds no generation yet: any; one
    /// without the table refuses). A Turso writer
    /// who swapped `blocks.box_pubkey` gets an error that names the block, never a secret.
    pub async fn check_sealing_key(&self, block: &Block) -> anyhow::Result<()> {
        // a rekey that stopped after its transaction: its key first
        self.finish_rekey(block)?;
        let refused = |why: String| super::out::err(super::out::REFUSED, why);
        if let Ok(key) = self.block_key(&block.name) {
            if key.public_b64() != block.box_pubkey.trim() {
                return Err(refused(format!(
                    "block {}: its box key in Turso is not the keychain's (a Turso writer changed blocks.box_pubkey?); nothing sealed (`azctl secrets status`)",
                    block.name
                )));
            }
            return Ok(());
        }
        if self.generations().await?.is_empty() {
            return Ok(());
        }
        let found = self
            .client
            .query("select * from blocks where id = ?", args![block.id])
            .await?;
        let r = found
            .first()
            .ok_or_else(|| anyhow::anyhow!("block {}: no blocks row", block.name))?;
        let (row, sig) = (row_block(r), azlin_proto::control::rows::row_sig(r));
        let mut held = self.token_masters()?;
        held.extend(self.token_master_next());
        if row != *block || !rowsig::block_signed(&held, &row, &sig) {
            return Err(refused(format!(
                "block {}: its row carries no signature of this keychain's token master (it may have been changed in Turso); nothing sealed",
                block.name
            )));
        }
        Ok(())
    }

    /// The keychain's token master (`<env>/token-master`: `g<N>:<base64>`, a bare base64 key being
    /// generation 0; in dev the state file's list, newest first).
    pub fn token_master(&self) -> anyhow::Result<MasterKey> {
        Ok(self.token_masters()?[0].clone())
    }

    /// Every token-master generation the keychain holds, newest first.
    ///
    /// Read three ways (C1-8): a keychain that could not be read is its own error with the
    /// keychain's reason, not "no token-master secret: run `azctl init`" (which sends a person to
    /// make another), and nothing that signs goes on without the master.
    pub fn token_masters(&self) -> anyhow::Result<Vec<MasterKey>> {
        let s = match keychain::read(&secret_name(&self.env, "token-master")) {
            keychain::Read::Found(s) => s,
            keychain::Read::Absent => {
                return Err(super::out::err(
                    super::out::NOT_CONFIGURED,
                    "no token-master secret: run `azctl init`",
                ))
            }
            keychain::Read::Failed(why) => {
                return Err(keychain::not_read("the token master", &why))
            }
        };
        MasterKey::parse_list(&s).map_err(|e| anyhow::anyhow!("token-master: {e}"))
    }

    /// The public halves of the keychain's newest token-master generation and of the next one an
    /// unfinished rotation left: what checks a row's signature, read without unlocking a master.
    pub fn master_pins(&self) -> (Option<Pin>, Option<Pin>) {
        let first = |name: &str| {
            let list = keychain::public(&secret_name(&self.env, name))?;
            list.split(',').find_map(|a| Pin::parse_anchor(a).ok())
        };
        (first("token-master"), first("token-master-next"))
    }

    /// [`Ctl::master_pins`] that tells a keychain that could not be read (its error) from one
    /// that holds no master: what the admin row check reads, which must not take an unreadable
    /// keychain for a fresh install (TESTREVIEW27 report 5).
    pub fn master_pins_checked(&self) -> Result<(Option<Pin>, Option<Pin>), String> {
        let first = |name: &str| -> Result<Option<Pin>, String> {
            let list = keychain::public_checked(&secret_name(&self.env, name))?;
            Ok(list.and_then(|l| l.split(',').find_map(|a| Pin::parse_anchor(a).ok())))
        };
        Ok((first("token-master")?, first("token-master-next")?))
    }

    /// The new master an interrupted `secrets rotate token-master` left (`<env>/token-master-next`),
    /// none when the keychain holds none or could not be read: for a check that takes more masters
    /// as held (more only accepts what a held master signed). A step that decides on it reads
    /// [`Ctl::token_master_next_read`].
    pub fn token_master_next(&self) -> Option<MasterKey> {
        self.token_master_next_read().ok().flatten()
    }

    /// [`Ctl::token_master_next`] read three ways.
    ///
    /// # Errors
    /// The keychain could not be read, or what it holds is no master: whether a rotation was
    /// interrupted is not known, and a rotation that took that for "none" would make a new master
    /// beside one Turso may already name (C1-2).
    pub fn token_master_next_read(&self) -> anyhow::Result<Option<MasterKey>> {
        let name = secret_name(&self.env, "token-master-next");
        match keychain::read(&name) {
            keychain::Read::Found(s) => MasterKey::parse(&s)
                .map(Some)
                .map_err(|e| anyhow::anyhow!("{name}: {e}")),
            keychain::Read::Absent => Ok(None),
            keychain::Read::Failed(why) => Err(keychain::not_read(
                "the token master an interrupted rotation left",
                &why,
            )),
        }
    }

    /// `master_generations`, oldest first. An empty list is a database that has no generation yet
    /// (the first `ctl` publishes the root, [`Ctl::ensure_generations`]); a table the database lacks
    /// is a refusal and no "before generations" (X-AR3-N6): every caller reads an empty list as
    /// "every row counts" - the sealing key of a block, a node row, a node token, an archive's
    /// signer - so a dropped or never-made table would have turned each of those guards off in
    /// silence. Every database `schema apply` made has the table (control.sql's version 1).
    pub async fn generations(&self) -> anyhow::Result<Vec<GenerationRow>> {
        let sql = "select * from master_generations order by gen";
        let rows = self.client.query(sql, vec![]).await.map_err(|e| {
            super::schema::hint(e, "the token-master generations' table is missing")
        })?;
        Ok(rows.iter().map(row_generation).collect())
    }

    /// The previous, the current and the next epoch: what a block's secrets are sealed for.
    fn sealed_epochs() -> Vec<u32> {
        let current = creds::epoch_of(now());
        vec![current.saturating_sub(1), current, current + 1]
    }

    /// The statements that seal and sign `master`'s block secrets of `epochs` for `block`: each
    /// valid from 7 days before its window to 30 days after it (the previous epoch stays accepted).
    pub fn seal_statements(
        &self,
        block: &Block,
        master: &MasterKey,
        epochs: &[u32],
        replace: bool,
    ) -> anyhow::Result<Vec<Stmt>> {
        let verb = if replace {
            "insert or replace"
        } else {
            "insert or ignore"
        };
        let sql = format!(
            "{verb} into block_secrets(block_id, epoch, sealed, not_before, not_after, sig) \
             values(?,?,?,?,?,?)"
        );
        let id = block.id as u32;
        let mut out = Vec::new();
        for &epoch in epochs {
            // the row as the token server's upkeep builds it too (RCONTROL17 RC22)
            let row =
                azlin_proto::master::BlockSecretRow::new(master, id, &block.box_pubkey, epoch)?;
            out.push(Stmt::new(sql.clone(), row.args()));
        }
        Ok(out)
    }

    /// Seals and signs the block secrets of the previous, the current and the next epoch for the
    /// newest generation (§4.9: the next is created 7 days ahead); what is sealed already stays.
    /// The first run with generations publishes the root ([`Ctl::ensure_generations`]).
    pub async fn block_secrets_rotate(
        &self,
        block: &Block,
        master: &MasterKey,
    ) -> anyhow::Result<Vec<i64>> {
        if let Some(note) = self.ensure_generations(master).await? {
            say!("{note}");
        }
        self.seal_block_secrets(block, master, false).await
    }

    async fn seal_block_secrets(
        &self,
        block: &Block,
        master: &MasterKey,
        replace: bool,
    ) -> anyhow::Result<Vec<i64>> {
        let epochs = Self::sealed_epochs();
        self.check_sealing_key(block).await?;
        let stmts = self.seal_statements(block, master, &epochs, replace)?;
        self.client.execute_many(&stmts).await?;
        Ok(epochs.iter().map(|e| *e as i64).collect())
    }

    /// REVIEW27 R03: every server of a cluster fronts S3 for each of the cluster's buckets (design
    /// §8.3), so each holds the key of every block a server of the cluster stands in: its own
    /// block's from `node add`, the others' sealed here, to the box key of its signed `nodes`
    /// row. `servers` are the ids of the cluster map's servers, whose blocks are the cluster's, and
    /// `members` the ones that get the keys; what is sealed already stays.
    pub async fn seal_cluster_keys(
        &self,
        servers: &[i64],
        members: &[i64],
    ) -> anyhow::Result<ClusterKeys> {
        let mut done = ClusterKeys::default();
        if servers.is_empty() {
            return Ok(done);
        }
        let list = servers
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let found = self
            .client
            .query(&format!("select * from nodes where id in ({list})"), vec![])
            .await?;
        // a node row a Turso writer added or changed gets no key (RCONTROL17 RC2)
        let counts = self.row_signers().await?;
        let mut nodes = Vec::new();
        for r in found.iter() {
            let n = row_node(r);
            if ours(counts.as_deref(), &n, r) {
                nodes.push(n);
            } else {
                done.unsigned.push(n.id);
            }
        }
        let mut block_ids: Vec<i64> = nodes.iter().map(|n| n.block_id).collect();
        block_ids.sort_unstable();
        block_ids.dedup();
        if block_ids.len() < 2 {
            // a cluster of one block: `node add` sealed its key to each of its nodes
            return Ok(done);
        }
        let have: std::collections::HashSet<(i64, i64)> = self
            .client
            .query(
                &format!("select block_id, node_id from block_keys where node_id in ({list})"),
                vec![],
            )
            .await?
            .iter()
            .map(|r| (r.i64("block_id"), r.i64("node_id")))
            .collect();
        let mut stmts = Vec::new();
        for block in self.blocks().await? {
            if !block_ids.contains(&block.id) {
                continue;
            }
            let lacking: Vec<&Node> = nodes
                .iter()
                .filter(|n| members.contains(&n.id) && !have.contains(&(block.id, n.id)))
                .collect();
            if lacking.is_empty() {
                continue;
            }
            let key = match self.block_key(&block.name) {
                Ok(k) => k,
                Err(_) => {
                    done.missing.push(block.name.clone());
                    continue;
                }
            };
            // a `blocks.box_pubkey` a Turso writer swapped: nothing sealed (RCONTROL17 RC1)
            if self.check_sealing_key(&block).await.is_err() {
                done.missing.push(block.name.clone());
                continue;
            }
            for n in lacking {
                // a strong key sealed to a node's X25519 key would be worth no more than that one
                if key.is_strong() && !keys::is_strong(&n.box_pubkey) {
                    say!("block {}: its key is not sealed to {}, which has no strong key yet: `azctl secrets rotate box-keys`", block.name, n.name);
                    done.missing.push(block.name.clone());
                    continue;
                }
                let sealed = keys::seal_to_b64(&n.box_pubkey, &key.secret())?;
                // only to a node still there with the key it was sealed to (K2-11)
                stmts.push(azlin_proto::stmts::block_key_sealed(
                    block.id,
                    n.id,
                    &n.box_pubkey,
                    &sealed,
                ));
                done.sealed.push((block.name.clone(), n.id));
            }
        }
        if !stmts.is_empty() {
            self.client.execute_many(&stmts).await?;
        }
        Ok(done)
    }

    /// The other blocks whose key `node` holds (`block_keys`): its cluster's (REVIEW27 R03). A
    /// fenced node keeps them as it keeps its own block's, so a replace gives each a new key too
    /// (M11). Read before the fence deletes the rows.
    pub async fn held_cluster_blocks(&self, node: &Node) -> anyhow::Result<Vec<Block>> {
        let ids: Vec<i64> = self
            .client
            .query(
                "select block_id from block_keys where node_id = ? and block_id != ?",
                args![node.id, node.block_id],
            )
            .await?
            .iter()
            .map(|r| r.i64("block_id"))
            .collect();
        Ok(self
            .blocks()
            .await?
            .into_iter()
            .filter(|b| ids.contains(&b.id))
            .collect())
    }

    /// M11: a fenced node keeps the block's box key, which opens every secret sealed to the block
    /// after it. `block` gets a new key: sealed to each of its nodes now (`block_keys`), the
    /// block's row with the new public half signed, and everything sealed to the old key sealed
    /// again to the new one (the block secrets of the sealed epochs, the active long-lived keys of
    /// its buckets, its TLS keys, a remote-S3 secret), each signed row at its next version; one
    /// transaction. The nodes take it on their next poll. The keychain holds the new secret as
    /// `box-secret-next` until the transaction is in, then as `box-secret` (a run that stopped in
    /// between is finished by the next seal, [`Ctl::finish_rekey`]).
    ///
    /// The transaction holds only while the block's row still names the old key (another rekey
    /// that came first refuses it) and no long-lived key it did not re-seal is there (ARCH27
    /// K2-10: one the token server made after the read, sealed to the old key, would open with the
    /// key a fenced node holds); then it is planned again.
    ///
    /// One rekey of a block at a time ([`super::operation::OpKind::BlockRekey`], keyed by the block's name; ARCH28
    /// RF22, X-AR1-7): two at once would each make a key, and the second's transaction would be
    /// refused after the first's keychain write made its key the block's. The transaction holds
    /// only while the lease is this run's.
    pub async fn block_rekey(&self, block: &Block) -> anyhow::Result<Rekeyed> {
        super::command_spec::within(
            self,
            "block rekey",
            &block.name,
            false,
            |admitted| async move { self.block_rekey_under(block, admitted.held()?).await },
        )
        .await
    }

    /// [`Ctl::block_rekey`] under the lease of the run that calls it: `block rekey` takes it by its
    /// admission, before its arm runs; a replace that re-keys the blocks of the node it fences takes
    /// it through [`Ctl::block_rekey`].
    pub async fn block_rekey_under(
        &self,
        block: &Block,
        op: &Operation,
    ) -> anyhow::Result<Rekeyed> {
        self.check_sealing_key(block).await?;
        let old = self.block_key(&block.name)?;
        let master = self.token_master()?;
        // strong when every server that holds the block's key has a strong key itself: sealed to an
        // X25519 key of one of them it would be worth no more than that one. A block with an older
        // server in it is still rekeyed (a fence must go through), in the older form
        let (holders, planted) = self.key_holders(block).await?;
        for name in &planted {
            say!("block {}: the row of server {name} carries no signature of ours (a writer of the database added or changed it?): it gets no key (`azctl secrets status`)", block.name);
        }
        let strong = holders.iter().all(|n| keys::is_strong(&n.box_pubkey));
        let new = if strong {
            BoxKey::generate()
        } else {
            BoxKey::generate_x25519()
        };
        let secret = |leaf: &str| secret_name(&self.env, &format!("block/{}/{leaf}", block.name));
        // the next key is kept before the transaction: made, or written over the next key of a
        // rekey that never committed (the next one replaces it), after a strict read of it
        let next_kept = keychain::put(
            &secret("box-secret-next"),
            &format!("the next box secret of block {}", block.name),
            &new.to_b64(),
        )?;
        for _ in 0..rowsig::CAS_TRIES {
            op.checkpoint()?;
            let (mut tx, done) = self.rekey_plan(block, &old, &new, &master).await?;
            tx.check(op.held(), "the rekey's lease is not this run's any more");
            match self.client.commit(&tx).await {
                Ok(_) => {
                    keychain::put(
                        &secret("box-secret"),
                        &format!("the box secret of block {}", block.name),
                        &new.to_b64(),
                    )
                    .map_err(|e| e.context("the new key is kept as box-secret-next"))?;
                    if let Err(gone) = keychain::remove(&next_kept) {
                        say!("block {}: box-secret-next stays in the keychain ({gone}); it is the box secret too", block.name);
                    }
                    return Ok(done);
                }
                Err(TxError::Refused(why)) if why == REKEY_KEYS_CHANGED => continue,
                Err(TxError::Refused(why)) => {
                    return Err(super::out::err(
                        super::out::REFUSED,
                        format!("block {}: {why}; nothing changed", block.name),
                    ))
                }
                Err(TxError::Failed(e)) => return Err(e.into()),
            }
        }
        Err(rowsig::conflict(&format!("the rekey of block {}", block.name)).into())
    }

    /// A `block rekey` whose transaction went in but whose keychain write did not: the new secret
    /// is still `box-secret-next`, and the block's row names its public half. Finished here - it
    /// becomes the block's `box-secret` - before anything is sealed to the block, so the run's
    /// key is never lost and no seal is refused for good. A next secret the row does not name is
    /// left (a rekey that has not committed, or never will; the next one replaces it).
    pub fn finish_rekey(&self, block: &Block) -> anyhow::Result<()> {
        let name = |leaf: &str| secret_name(&self.env, &format!("block/{}/{leaf}", block.name));
        // a rekey's next key, or a new block's pending one (`block create`, K3-5)
        for leaf in ["box-secret-next", "box-secret-pending"] {
            // a read that failed is no key that is not there: this is the function that keeps the
            // run's key, and skipping it leaves the next seal refused (X-AR3-N4b)
            let (next, kept) = match keychain::seen(
                &name(leaf),
                &format!("the {leaf} of block {}", block.name),
            )? {
                keychain::Seen::Found(v, kept) => (v, kept),
                keychain::Seen::Absent(_) => continue,
            };
            let key = BoxKey::from_b64(&next)
                .map_err(|e| anyhow::anyhow!("{leaf} of block {}: {e}", block.name))?;
            if key.public_b64() == block.box_pubkey.trim() {
                keychain::put(
                    &name("box-secret"),
                    &format!("the box secret of block {}", block.name),
                    &next,
                )?;
                if let Err(gone) = keychain::remove(&kept) {
                    say!(
                        "block {}: {leaf} stays in the keychain ({gone}); it is the box secret too",
                        block.name
                    );
                }
            }
        }
        Ok(())
    }

    /// The servers that hold `block`'s key: its nodes, and those of the cluster's other blocks
    /// (REVIEW27 R03). A fenced node's rows are gone already. A row nobody of ours signed is
    /// none of them (its name comes back beside them): sealed to every row that is there, a new key
    /// went to whoever had written one.
    async fn key_holders(&self, block: &Block) -> anyhow::Result<(Vec<Node>, Vec<String>)> {
        let found = self
            .client
            .query(
                "select * from nodes where block_id = ? or id in (select node_id from block_keys where block_id = ?) order by block_id, slot",
                args![block.id, block.id],
            )
            .await?;
        let counts = self.row_signers().await?;
        let (mut holders, mut planted) = (Vec::new(), Vec::new());
        for r in found.iter() {
            let n = row_node(r);
            if ours(counts.as_deref(), &n, r) {
                holders.push(n);
            } else {
                planted.push(n.name);
            }
        }
        Ok((holders, planted))
    }

    /// The transaction of one try of [`Ctl::block_rekey`], from the rows as they are now, and
    /// what it re-seals.
    async fn rekey_plan(
        &self,
        block: &Block,
        old: &BoxKey,
        new: &BoxKey,
        master: &MasterKey,
    ) -> anyhow::Result<(Tx, Rekeyed)> {
        let mut row = block.clone();
        row.box_pubkey = new.public_b64();
        let pubkey = row.box_pubkey.clone();
        let reseal = |sealed: &str, what: &str| -> anyhow::Result<String> {
            let plain = old
                .unseal_b64(sealed)
                .map_err(|e| anyhow::anyhow!("{what} does not open with the block's key: {e}"))?;
            Ok(keys::seal_to_b64(&pubkey, &plain)?)
        };
        // Every row below is signed again with its new seal, so only a row one of ours signed is
        // taken: a long-lived key a writer of the database had planted became a good one with the
        // next rekey. Such a row stays as it is, refused by the nodes and sealed to the old key.
        let counts = self.row_signers().await?;
        let ours = |msg: Vec<u8>, r: Row<'_>, what: &str| {
            let sig = r.opt_str("sig");
            let good = counts
                .as_deref()
                .is_none_or(|held| rowsig::signed_by_any(held, &msg, sig.as_deref()));
            if !good {
                say!("block {}: {what} carries no signature of ours (a writer of the database added or changed it?): left as it is", block.name);
            }
            good
        };
        let mut done = Rekeyed::default();
        let mut tx = Tx::new();
        // the row still names the old key: another rekey that came first refuses this one
        tx.cas(
            Stmt::new(
                "update blocks set box_pubkey = ?, sig = ? where id = ? and box_pubkey = ?",
                args![
                    pubkey.clone(),
                    master.sign_row(&rowsig::block_msg(&row)),
                    block.id,
                    block.box_pubkey.clone()
                ],
            ),
            "another rekey changed the block's key meanwhile",
        );
        let mut stmts = Vec::new();
        for n in self.key_holders(block).await?.0 {
            if new.is_strong() && !keys::is_strong(&n.box_pubkey) {
                return Err(super::out::err(
                    super::out::REFUSED,
                    format!(
                        "block {}: {} joined meanwhile without a strong key; nothing changed: run the rekey again",
                        block.name, n.name
                    ),
                ));
            }
            let sealed = keys::seal_to_b64(&n.box_pubkey, &new.secret())?;
            // only to a node still there with the key it was sealed to (K2-11)
            stmts.push(azlin_proto::stmts::block_key_sealed(
                block.id,
                n.id,
                &n.box_pubkey,
                &sealed,
            ));
            done.nodes += 1;
        }
        let epochs = Self::sealed_epochs();
        stmts.extend(self.seal_statements(&row, master, &epochs, true)?);
        done.epochs = epochs.len();
        let active = self
            .client
            .query(
                "select k.* from access_keys k join buckets b on b.name = k.bucket \
                 where b.block_id = ? and k.revoked_at is null",
                args![block.id],
            )
            .await?;
        let mut resealed = Vec::new();
        for r in active.iter() {
            let (id, bucket, perms) = (r.str("id"), r.str("bucket"), r.str("perms"));
            resealed.push(id.clone());
            let was = r.str("secret_sealed");
            let msg = azlin_proto::master::access_key_message(&AccessKeyFields {
                id: &id,
                bucket: &bucket,
                perms: &perms,
                created_at: r.i64("created_at"),
                expires_at: r.i64("expires_at"),
                secret_sealed: &was,
            });
            if !ours(msg, r, &format!("long-lived key {id}")) {
                continue;
            }
            let sealed = reseal(&was, &format!("long-lived key {id}"))?;
            let sig = master.sign_access_key(&AccessKeyFields {
                id: &id,
                bucket: &bucket,
                perms: &perms,
                created_at: r.i64("created_at"),
                expires_at: r.i64("expires_at"),
                secret_sealed: &sealed,
            });
            stmts.push(Stmt::new(
                "update access_keys set secret_sealed = ?, sig = ? where id = ?",
                args![sealed, sig, id],
            ));
            done.access_keys += 1;
        }
        let certs = self
            .client
            .query(
                "select * from tls_certs where block_id = ?",
                args![block.id],
            )
            .await?;
        for r in certs.iter() {
            let msg = rowsig::tls_cert_msg(
                block.id,
                &r.str("cert_pem"),
                &r.str("key_sealed"),
                r.i64("not_after"),
                r.i64("version"),
            );
            if !ours(msg, r, "the TLS certificate") {
                continue;
            }
            let sealed = reseal(&r.str("key_sealed"), "the TLS key")?;
            stmts.push(rowsig::tls_cert_upsert(
                master,
                block.id,
                &r.str("cert_pem"),
                &sealed,
                r.i64("not_after"),
                r.i64("version") + 1,
            ));
            done.certs += 1;
        }
        let domains = self
            .client
            .query(
                "select * from tls_domain_certs where block_id = ?",
                args![block.id],
            )
            .await?;
        for r in domains.iter() {
            let domain = r.str("domain");
            let msg = rowsig::tls_domain_cert_msg(
                block.id,
                &domain,
                &r.str("cert_pem"),
                &r.str("key_sealed"),
                r.i64("not_after"),
                r.i64("version"),
            );
            if !ours(msg, r, &format!("the TLS certificate of {domain}")) {
                continue;
            }
            let sealed = reseal(&r.str("key_sealed"), &format!("the TLS key of {domain}"))?;
            stmts.push(rowsig::tls_domain_cert_upsert(
                master,
                block.id,
                &domain,
                &r.str("cert_pem"),
                &sealed,
                r.i64("not_after"),
                r.i64("version") + 1,
            ));
            done.certs += 1;
        }
        let remote = format!("remote_s3:{}:secret_sealed", block.id);
        let config = self
            .client
            .query(
                "select value, version, sig from node_config where key = ?",
                args![remote.clone()],
            )
            .await?;
        let signed = |r: &Row<'_>| {
            let msg = rowsig::config_msg(&remote, &r.str("value"), r.i64("version"));
            ours(msg, *r, "the remote-S3 secret")
        };
        if let Some(r) = config.first().filter(signed) {
            let sealed = reseal(&r.str("value"), "the remote-S3 secret")?;
            stmts.push(rowsig::config_stmt(
                master,
                &remote,
                &sealed,
                r.i64("version"),
                now(),
            ));
            done.config += 1;
        }
        tx.extend(stmts);
        // no long-lived key of the block left that this try did not re-seal (K2-10)
        let marks = vec!["?"; resealed.len()].join(", ");
        let mut q = String::from(
            "select 1 from access_keys k join buckets b on b.name = k.bucket where b.block_id = ? and k.revoked_at is null",
        );
        if !resealed.is_empty() {
            q.push_str(&format!(" and k.id not in ({marks})"));
        }
        let mut a = args![block.id];
        a.extend(resealed.into_iter().map(azlin_proto::hrana::Value::from));
        tx.check(Check::Absent(q, a), REKEY_KEYS_CHANGED);
        Ok((tx, done))
    }

    /// `update access_keys set sig = ?` by `master` for every active long-lived key one of `held`
    /// signed, and an unsigned one only when `adopt` (AZLINSEC17 F35: a key a Turso writer planted
    /// with a made-up signature stays refused). Also how many it left.
    pub async fn access_key_signatures(
        &self,
        held: &[MasterKey],
        master: &MasterKey,
        adopt: bool,
    ) -> anyhow::Result<(Vec<Stmt>, usize)> {
        let rows = self
            .client
            .query(
                "select id, bucket, secret_sealed, perms, created_at, expires_at, sig from access_keys where revoked_at is null and expires_at > ?",
                args![now()],
            )
            .await?;
        let (mut out, mut left) = (Vec::new(), 0);
        for r in rows.iter() {
            let (id, bucket) = (r.str("id"), r.str("bucket"));
            let (sealed, perms) = (r.str("secret_sealed"), r.str("perms"));
            let fields = AccessKeyFields {
                id: &id,
                bucket: &bucket,
                perms: &perms,
                created_at: r.i64("created_at"),
                expires_at: r.i64("expires_at"),
                secret_sealed: &sealed,
            };
            let msg = azlin_proto::master::access_key_message(&fields);
            let old = r.opt_str("sig");
            if !rowsig::resign_ok(held, &msg, old.as_deref(), adopt) {
                left += 1;
                continue;
            }
            let sig = master.sign_access_key(&fields);
            let sql = "update access_keys set sig = ? where id = ?";
            out.push(Stmt::new(sql, args![sig, id]));
        }
        Ok((out, left))
    }

    /// Whether this signing adopts the rows from before the signatures and MACs (AZLINSEC17 F25,
    /// F33): the root's publication (`first`), dev, or `AZLIN_ADOPT_ROWS=1` (a trial setup upgraded
    /// out of order; live takes no variable left in a shell, K10-6) - and nothing else. A row
    /// without a signature is what a Turso writer plants; signing it makes it the operator's. The
    /// rule used to add "or this computer has no keychain note of an earlier adoption": a note is
    /// per computer, so a new Mac, a restored or reset keychain, or a keychain read that failed
    /// (the read warned and said none) signed every unsigned row at the next rollout (REVIEW28 C1-3).
    /// Also whether this is dev.
    fn adoption(&self, first: bool) -> (bool, bool) {
        let dev = super::env::Env::of(&self.env).is_dev();
        // live never adopts on a variable left in a shell (K10-6)
        let forced = super::env::var(super::env::Env::of(&self.env), "AZLIN_ADOPT_ROWS")
            .is_some_and(|v| v == "1");
        (first || dev || forced, dev)
    }

    /// Generations (§4.9): the first `ctl` with them publishes `master` as the root - the current
    /// epochs of every block re-sealed and signed from it, the active long-lived keys signed, then
    /// the root row, so a node that sees the root finds every row it covers signed. A later run
    /// checks that Turso's newest generation is the keychain's. `Some(note)` when it published.
    pub async fn ensure_generations(&self, master: &MasterKey) -> anyhow::Result<Option<String>> {
        let gens = self.generations().await?;
        if gens.is_empty() {
            for b in self.blocks().await? {
                self.seal_block_secrets(&b, master, true).await?;
            }
            let held = std::slice::from_ref(master);
            let (keys, _) = self.access_key_signatures(held, master, true).await?;
            let signed = keys.len();
            self.client.execute_many(&keys).await?;
            // every other row the nodes trust too (AZLINSEC17 fix 5), before the root makes them
            // look for signatures
            let rows = self.sign_rows(held, master, true).await?;
            let root = GenerationRow::root(master, now());
            self.client
                .execute(INSERT_GENERATION, generation_args(&root))
                .await?;
            // the adoption happened here and only here: recorded, signed, where every computer
            // reads it (the root is published once, so a failure is said, not retried by a rerun)
            let recorded = rowsig::set_config(
                &self.client,
                master,
                ROWS_ADOPTED_KEY,
                &now().to_string(),
                now(),
            )
            .await;
            let note = match recorded {
                Ok(_) => String::new(),
                Err(e) => {
                    format!("; the adoption could not be recorded as {ROWS_ADOPTED_KEY} ({e})")
                }
            };
            return Ok(Some(format!(
                "token-master generation {} published as the root ({signed} long-lived keys and {} rows signed){note}",
                master.gen,
                rows.total()
            )));
        }
        let ours = gens
            .iter()
            .any(|g| g.gen == master.gen && g.pubkey == master.public_b64());
        let newest = gens.iter().map(|g| g.gen).max().unwrap_or(0);
        if !ours || newest > master.gen {
            let what = if ours {
                "an older one"
            } else {
                "a key Turso does not name"
            };
            let why = format!(
                "Turso's newest token-master generation is {newest}; the keychain holds generation {} ({what}): another machine rotated, or someone wrote master_generations (`azctl secrets status`)",
                master.gen
            );
            return Err(super::out::err(super::out::REFUSED, why));
        }
        Ok(None)
    }

    /// Activates `next`, vouched for by `prev`, in ONE transaction (§4.9): its sealed and signed
    /// secrets of `epochs` for every block, every active long-lived key re-signed by it, and its
    /// `master_generations` row; the transaction holds only while `lease` (the rotation's) is still
    /// this run's. Returns how many keys were re-signed, and the activation's signing passes owed
    /// after it are [`Ctl::finish_activation`]'s.
    pub async fn activate_generation(
        &self,
        prev: &MasterKey,
        next: &MasterKey,
        blocks: &[Block],
        epochs: &[u32],
        activated_at: i64,
        lease: Check,
    ) -> anyhow::Result<usize> {
        let mut stmts = Vec::new();
        for b in blocks {
            // a block whose box key a Turso writer swapped stops the rotation (RCONTROL17 RC1)
            self.check_sealing_key(b).await?;
            stmts.extend(self.seal_statements(b, next, epochs, true)?);
        }
        let held = self.held_for_activation(prev, next)?;
        let (adopt, _) = self.adoption(false);
        let (keys, _) = self.access_key_signatures(&held, next, adopt).await?;
        let resigned = keys.len();
        stmts.extend(keys);
        let row = GenerationRow::vouched(prev, next, activated_at);
        stmts.push(Stmt::new(INSERT_GENERATION, generation_args(&row)));
        let mut tx = Tx::new();
        tx.check(
            lease,
            "the rotation's lease is not this run's any more: nothing was activated",
        );
        tx.extend(stmts);
        match self.client.commit(&tx).await {
            Ok(_) => {}
            Err(TxError::Refused(why)) => {
                return Err(super::out::err(super::out::REFUSED, why));
            }
            Err(TxError::Failed(e)) => return Err(e.into()),
        }
        self.finish_activation(&held, next, azlin_proto::units::UnixSecs::new(activated_at))
            .await?;
        Ok(resigned)
    }

    /// The masters whose signatures an activation of `next` after `prev` re-signs: the new one, the
    /// previous, and whatever else the keychain holds (K5: masters the keychain could not give are
    /// no "no older masters": a key signed by one would be left unsigned by the rotation and
    /// refused by every node after it).
    pub fn held_for_activation(
        &self,
        prev: &MasterKey,
        next: &MasterKey,
    ) -> anyhow::Result<Vec<MasterKey>> {
        let mut held = vec![next.clone(), prev.clone()];
        held.extend(self.token_masters()?);
        Ok(held)
    }

    /// What an activation owes after its transaction (AZLINSEC17 fix 5, F25, F34): every other row
    /// the nodes trust signed by `next` and the token server's rows MAC'd, then once more
    /// [`sign_again_secs`] after the activation (`activated_at`) - a token-server write that began
    /// before it (a pool refill, an approval) lands with the previous generation's signature after
    /// the first pass, and once the keychain keeps only the new master nothing could take it again.
    /// A run that finishes an activation hours later (C1-2: an interrupted rotation) does the first
    /// pass at once and does not wait for the time that is long gone. The signatures of the
    /// previous generation count for the overlap (nodes judge rows by the generations they read
    /// after the rows), so this need not be in the activation's transaction. Idempotent: a row
    /// `next` signed is signed again with the same signature.
    ///
    /// Returns what the late pass left: `left` counts rows no held master signed (a Turso
    /// writer's, refused by the nodes).
    pub async fn finish_activation(
        &self,
        held: &[MasterKey],
        next: &MasterKey,
        activated_at: azlin_proto::units::UnixSecs<azlin_proto::units::OperatorClock>,
    ) -> anyhow::Result<rowsig::Resigned> {
        let rows = self.sign_rows(held, next, false).await?;
        say!("{} rows re-signed by generation {}", rows.total(), next.gen);
        let n = rows.token_rows.families + rows.token_rows.recovery_keys;
        say!("{n} token rows MAC'd again by generation {}", next.gen);
        let again = sign_again_secs(super::env::Env::of(&self.env).is_dev()).to_i64();
        let wait = activated_at
            .get()
            .saturating_add(again)
            .saturating_sub(now())
            .clamp(0, again);
        tokio::time::sleep(std::time::Duration::from_secs(wait.unsigned_abs())).await;
        let late = self.sign_rows(held, next, false).await?;
        let macs = &late.token_rows;
        let n = late.total() + macs.families + macs.recovery_keys;
        let gen = next.gen;
        say!("{n} rows signed again by generation {gen} after {again} s");
        Ok(late)
    }

    /// Registers a node: seed, node.toml, the sealed block key, its Turso token.
    #[allow(clippy::too_many_arguments)]
    pub async fn node_add(
        &self,
        block: &Block,
        box_secret: &BoxKey,
        slot: u32,
        name: &str,
        cluster_addr: &str,
        public_url: &str,
        ipv4: Option<&str>,
        ipv6: Option<&str>,
        node_token: Option<String>,
        ports: Ports,
        data_dirs: Vec<String>,
        control_url_override: Option<String>,
        dev: Dev,
    ) -> anyhow::Result<(Node, NodeToml)> {
        self.node_add_at(
            block,
            box_secret,
            slot,
            name,
            cluster_addr,
            public_url,
            ipv4,
            ipv6,
            node_token,
            ports,
            data_dirs,
            control_url_override,
            dev,
            false,
        )
        .await
    }

    /// The seed [`Ctl::node_add_at`] kept for `node` (ARCH27 K3-5) when it is the one the node's
    /// row names: its add stopped before its node.toml, and the same add run again finishes it.
    /// None when no seed is kept, or the kept one is not the row's.
    ///
    /// # Errors
    /// The keychain did not read, or what it holds is no seed: whether a seed is kept is not
    /// known, and a run that took that for "none" refused a node it could finish (or made a
    /// seed over the kept one: X-DELTA-OPS-CMD-6).
    pub fn kept_seed(&self, node: &Node) -> anyhow::Result<Option<Seed>> {
        let pending = secret_name(&self.env, &format!("node/{}/seed-pending", node.name));
        match keychain::read(&pending) {
            keychain::Read::Found(s) => {
                let seed = Seed::from_b64(&s)
                    .map_err(|e| anyhow::anyhow!("the kept seed of node {}: {e}", node.name))?;
                Ok(Some(seed).filter(|seed| seed.public_keys().0 == node.sign_pubkey))
            }
            keychain::Read::Absent => Ok(None),
            keychain::Read::Failed(why) => Err(keychain::not_read(
                &format!("the kept seed of node {}", node.name),
                &why,
            )),
        }
    }

    /// [`Ctl::node_add`]; `beyond_layout`: a server of a v1 cluster joins the cluster's block
    /// (its S3 identity: secrets, buckets, the servers of its endpoint) at a slot past the
    /// block-store layout. The map, not the slots, places its shards and names the metadata
    /// group's voters, and the block store's membership takes no row outside its layout (RC11),
    /// so the slot only keeps the node rows apart (REVIEW27 R03).
    #[allow(clippy::too_many_arguments)]
    pub async fn node_add_at(
        &self,
        block: &Block,
        box_secret: &BoxKey,
        slot: u32,
        name: &str,
        cluster_addr: &str,
        public_url: &str,
        ipv4: Option<&str>,
        ipv6: Option<&str>,
        node_token: Option<String>,
        ports: Ports,
        data_dirs: Vec<String>,
        control_url_override: Option<String>,
        dev: Dev,
        beyond_layout: bool,
    ) -> anyhow::Result<(Node, NodeToml)> {
        // RC11: a block is one node per slot of its layout; more servers are a new block
        anyhow::ensure!(
            beyond_layout || block.has_slot(slot),
            "block {} is {}+{}: its slots are 0..{}; slot {slot} does not exist (more servers are a new block: `block create`; a node in a slot is swapped with `node replace`)",
            block.name,
            block.k,
            block.m,
            block.slots().saturating_sub(1)
        );
        // the node's identity is kept before its row names its public keys (ARCH27 K3-5, stash
        // then publish): a run that stops after the row is finished by the same `node add` run
        // again from the kept seed, never left with a row whose seed exists nowhere. Whether the
        // row and the kept seed are there is read three ways (X-DELTA-OPS-CMD-6): a read that
        // failed stops the run, it is never "no such row" over which a new seed is kept
        let pending = secret_name(&self.env, &format!("node/{name}/seed-pending"));
        let resumed = match self.node_row(name).await? {
            Some(existing) => match self.kept_seed(&existing)? {
                Some(seed) => Some((seed, existing)),
                None => anyhow::bail!("a node named {name} exists already"),
            },
            None => None,
        };
        let (seed, mut node) = match resumed {
            Some(found) => found,
            None => {
                // no row (just read): a seed a stopped run kept is the one this run publishes, and
                // a new one is made only where none is kept
                let seed = match keychain::seen(&pending, &format!("the kept seed of node {name}"))?
                {
                    keychain::Seen::Found(kept, _) => Seed::from_b64(&kept).map_err(|e| {
                        anyhow::anyhow!("the kept seed of node {name} is no seed: {e}")
                    })?,
                    keychain::Seen::Absent(none) => {
                        let seed = Seed::generate();
                        keychain::create(none, &pending, &seed.to_b64())
                            .map_err(|e| anyhow::anyhow!("keychain: {e}"))?;
                        seed
                    }
                };
                let (sign_pub, box_pub) = (seed.public_keys().0, box_public(&seed, box_secret));
                self.client
                    .execute(
                        "insert into nodes(block_id, slot, name, sign_pubkey, mesh_id, box_pubkey, cluster_addr, public_url, ipv4, ipv6, created_at) values(?,?,?,?,?,?,?,?,?,?,?)",
                        args![block.id, slot, name, sign_pub, id_of(&seed).to_string(), box_pub, cluster_addr, public_url, ipv4, ipv6, now()],
                    )
                    .await?;
                (seed, self.node_by_name(name).await?)
            }
        };
        let box_pub = box_public(&seed, box_secret);
        // signed (AZLINSEC17 fix 5): peers and the node itself refuse an unsigned row
        let master = self.token_master()?;
        // The row was written without a signature a moment ago, so what is signed is what this run
        // knows, not what the row says now. The key is the one its block's key is sealed to below:
        // a stopped run may have named the older one before the block's key became strong
        let first = rowsig::Signer {
            master: &master,
            counts: None,
        };
        rowsig::update_node(&self.client, first, node.id, now(), |n| {
            n.block_id = block.id;
            n.slot = slot;
            n.name = name.to_string();
            n.sign_pubkey = seed.public_keys().0;
            n.mesh_id = id_of(&seed).to_string();
            n.box_pubkey = box_pub.clone();
            n.cluster_addr = cluster_addr.to_string();
            n.public_url = public_url.to_string();
            n.ipv4 = ipv4.map(str::to_string);
            n.ipv6 = ipv6.map(str::to_string);
        })
        .await?;
        node = self.node_by_name(name).await?;
        let sealed = keys::seal_to_b64(&box_pub, &box_secret.secret())?;
        let seal = azlin_proto::stmts::block_key_sealed(block.id, node.id, &box_pub, &sealed);
        self.client.execute(&seal.sql, seal.args).await?;
        let control_token = match node_token {
            Some(t) => t,
            // the node's tables alone, as Turso's Platform API mints it (C04)
            None => jwt_seed_read(&self.env)?
                .map(|s| {
                    let days = seed_token_days(&self.url);
                    mint_node_jwt(&s, now().saturating_add(days.secs().to_i64()), name)
                })
                .transpose()?
                .unwrap_or_default(),
        };
        let admin_token = azlin_proto::b64url(&azlin_proto::random_vec(24));
        keychain::put(
            &secret_name(&self.env, &format!("node/{name}/admin-token")),
            &format!("the admin token of node {name}"),
            &admin_token,
        )?;
        let toml = NodeToml {
            node_id: node.id as u64,
            seed,
            control_token: control_token.into(),
            control_url: control_url_override,
            admin_token_sha256: Some(azinit::util::sha256_hex(admin_token.as_bytes())),
            admin_token_set_at: Some(azinit::util::now()),
            // the token-master generation the node trusts from the start (§4.9): no trust on first use
            master_keys: self
                .token_master()
                .map(|m| vec![m.anchor()])
                .unwrap_or_default(),
            net: vec![azlin_proto::node_toml::Net {
                iface: "eth0".into(),
                dhcp: true,
                ..Default::default()
            }],
            dns: vec![],
            dns_fallback: vec![],
            // none named: the node's defaults (azlin_proto::node_toml::DEFAULT_NTP); `node
            // provision` writes the environment's `ntp`
            ntp: vec![],
            ports,
            data_dirs,
            bind: None,
            dev,
            iroh: Default::default(),
            tls: Default::default(),
            firewall: Default::default(),
            vswitch: None,
            map: Default::default(),
            meta: Default::default(),
            offsite: Default::default(),
            memory: Default::default(),
        };
        // the seed stays kept until the caller wrote the node.toml it gets back (its seed with
        // it): a caller that fails before (a site that does not exist, a provider that does not
        // answer) is finished by the same run again from the kept seed ([`Ctl::node_toml_written`])
        Ok((node, toml))
    }

    /// The node.toml of node `name` is written: its kept seed ([`Ctl::node_add`]) goes. Every
    /// caller of `node_add` calls it right after the write, never before (TESTREVIEW27
    /// rf5_tests.rs:718: the seed was dropped inside `node_add`, before its callers' fallible
    /// work, and a run stopped there left a row whose seed existed nowhere).
    pub fn node_toml_written(&self, name: &str) {
        let pending = secret_name(&self.env, &format!("node/{name}/seed-pending"));
        // a removal names what it removes: the kept seed is read first, and a keychain that cannot
        // say, or will not take the removal, leaves the seed where it is (said)
        match keychain::seen(&pending, &format!("the kept seed of node {name}")) {
            Ok(keychain::Seen::Found(_, kept)) => {
                if let Err(e) = keychain::remove(&kept) {
                    say!("node {name}: its kept seed stays in the keychain ({e}); node.toml holds it");
                }
            }
            Ok(keychain::Seen::Absent(_)) => {}
            Err(e) => {
                say!(
                    "node {name}: its kept seed stays in the keychain ({e:#}); node.toml holds it"
                );
            }
        }
    }

    pub fn node_admin_token(&self, name: &str) -> Option<String> {
        // gate:keychain::get_lenient( allow: read to use: the token goes with a call, and none (or a key store that cannot be read, said) is a call the node refuses; a rotation that makes a token reads pending_token_read, never this [X-DELTA-STRUCT-KIT-9]
        keychain::get_lenient(&secret_name(&self.env, &format!("node/{name}/admin-token")))
    }

    pub async fn bucket_create(
        &self,
        name: &str,
        block: &Block,
        quota: ByteSize,
        canary: bool,
        retention: Days,
    ) -> anyhow::Result<Bucket> {
        // signed (AZLINSEC17 fix 5): nodes refuse a bucket row no generation signed
        let master = self.token_master()?;
        let row = Bucket {
            name: name.to_string(),
            block_id: block.id,
            quota_bytes: quota_column(quota)?,
            read_only: false,
            canary,
            created_at: now(),
            deleted_at: None,
            retention_days: retention,
            lockdown_until: None,
            ban_until: None,
            read_only_reason: azlin_proto::control::ReadOnlyWhy::Unpaid,
        };
        let insert = rowsig::bucket_insert(&master, &row);
        self.client.execute(&insert.sql, insert.args).await?;
        let r = self
            .client
            .query("select * from buckets where name = ?", args![name])
            .await?;
        r.first()
            .map(row_bucket)
            .ok_or_else(|| anyhow::anyhow!("bucket vanished"))
    }

    pub async fn bucket_set(
        &self,
        name: &str,
        read_only: Option<bool>,
        canary: Option<bool>,
        quota: Option<ByteSize>,
        retention: Option<Days>,
    ) -> anyhow::Result<()> {
        let quota_bytes = quota.map(quota_column).transpose()?;
        let retention_days = retention;
        // The holds column is the writers' bookkeeping and unsigned: a database writer could trim
        // a lesser hold (`operator,unpaid` -> `operator`), and the operator's lift then signed an
        // unpaid bucket writable until the token server's next tick held it again (TESTREVIEW27
        // control.rs:1351). A lift keeps the unpaid hold its drive's status calls for, read in
        // the same transaction as the write (RF5: a drive paid meanwhile refuses it, run again).
        let mut with = Tx::new();
        let mut unpaid = false;
        if read_only == Some(false) {
            // the drive's status as its MAC vouches for it (WO-1): a row that does not verify is no
            // payment - a writer's `active` does not lift the unpaid hold - so the hold stays
            let held = self.token_masters()?;
            // against the requirement the token server is deployed with beside the knob's row, which a writer can delete (X-DELTA-MONEY11-4)
            let macs = self.drive_macs(&held)?;
            let required = rowsig::drive_mac_required(&self.client, macs).await?;
            let rows = self
                .client
                .query("select * from drives where bucket = ?", args![name])
                .await?;
            let drive = rows.first().map(|r| rowsig::DriveRow::of(&r)).transpose()?;
            let (check, why) = match &drive {
                Some(d) => (
                    Check::Exists(
                        "select 1 from drives where id = ? and version = ? and mac is ?".into(),
                        args![d.fields.id.as_str(), d.version, d.mac.as_deref()],
                    ),
                    "the drive as read",
                ),
                None => (
                    Check::Absent("select 1 from drives where bucket = ?".into(), args![name]),
                    "no drive, as read",
                ),
            };
            with.check(check, why);
            unpaid = drive.as_ref().is_some_and(|d| {
                !d.trust(&held).allows(required) || d.fields.status == "read_only"
            });
        }
        let written = self
            .bucket_change_with(name, &with, |b, holds| {
                if let Some(v) = read_only {
                    // the operator's own freeze, its own hold (K1-1): lifting it leaves an unpaid
                    // period, a lockdown or a lock as they are, and a payment never lifts it
                    holds.set(ReadOnlyWhy::Operator, v);
                }
                if unpaid {
                    holds.hold(ReadOnlyWhy::Unpaid);
                }
                if let Some(v) = canary {
                    b.canary = v;
                }
                if let Some(v) = quota_bytes {
                    b.quota_bytes = v;
                }
                if let Some(v) = retention_days {
                    b.retention_days = v;
                }
            })
            .await?;
        match written {
            rowsig::BucketWrite::Written { .. } => Ok(()),
            rowsig::BucketWrite::NoBucket => anyhow::bail!("no bucket named {name}"),
            rowsig::BucketWrite::Refused(why) => {
                anyhow::bail!("bucket {name}: {why} changed while it was written; run it again")
            }
        }
    }

    pub async fn bucket_delete(&self, name: &str) -> anyhow::Result<()> {
        let t = now();
        self.bucket_change(name, |b, _| b.deleted_at = Some(t))
            .await
    }

    /// Changes a bucket row, signed by the keychain's generation (AZLINSEC17 fix 5): nodes refuse a
    /// bucket row no generation signed, and an older signed version of it. A change sets or lifts
    /// only its own read-only hold (K1-1).
    pub async fn bucket_change(
        &self,
        name: &str,
        change: impl Fn(&mut Bucket, &mut azlin_proto::control::Holds),
    ) -> anyhow::Result<()> {
        let keys = self.signer().await?;
        let found = rowsig::update_bucket(&self.client, keys.signer(), name, change).await?;
        anyhow::ensure!(found, "no bucket named {name}");
        Ok(())
    }

    /// [`Ctl::bucket_change`] in one transaction with `with` (its statements and checks first,
    /// RF5): written only while every check of `with` holds.
    pub async fn bucket_change_with(
        &self,
        name: &str,
        with: &Tx,
        change: impl Fn(&mut Bucket, &mut azlin_proto::control::Holds),
    ) -> anyhow::Result<rowsig::BucketWrite> {
        let keys = self.signer().await?;
        Ok(rowsig::update_bucket_with(&self.client, keys.signer(), name, with, change).await?)
    }

    /// Changes a `nodes` row, signed by the keychain's generation (AZLINSEC17 fix 5).
    pub async fn node_change(&self, id: i64, change: impl Fn(&mut Node)) -> anyhow::Result<()> {
        let keys = self.signer().await?;
        let found = rowsig::update_node(&self.client, keys.signer(), id, now(), change).await?;
        anyhow::ensure!(found, "no node with id {id}");
        Ok(())
    }

    /// [`Ctl::node_change`] in one transaction with `with` (its statements and checks first):
    /// written only while every check of `with` holds, on the row's version. A check that does not
    /// hold is [`rowsig::NodeWrite::Refused`] and nothing is written (a conditional clear: the
    /// rollout's timeout takes `desired_release` off only while the row still names its release).
    pub async fn node_change_with(
        &self,
        id: i64,
        with: &Tx,
        change: impl Fn(&mut Node),
    ) -> anyhow::Result<rowsig::NodeWrite> {
        let keys = self.signer().await?;
        Ok(rowsig::update_node_with(&self.client, keys.signer(), id, now(), with, change).await?)
    }

    /// A link block, signed (AZLINSEC17 fix 5: a lift needs a signature too).
    pub async fn link_block_add(
        &self,
        bucket: &str,
        link_id: Option<&str>,
        object_key: Option<String>,
        reason: &str,
        report_id: Option<i64>,
    ) -> anyhow::Result<()> {
        let master = self.token_master()?;
        let l = LinkBlock {
            id: 0,
            bucket: bucket.to_string(),
            link_id: link_id.map(String::from),
            object_key,
            reason: reason.to_string(),
            report_id,
            created_at: now(),
            lifted_at: None,
        };
        let insert = rowsig::link_block_insert(&master, &l);
        self.client.execute(&insert.sql, insert.args).await?;
        Ok(())
    }

    /// Lifts every active block on `link_id`, each lift signed (AZLINSEC17 fix 5); how many.
    pub async fn link_blocks_lift(&self, link_id: &str) -> anyhow::Result<usize> {
        let master = self.token_master()?;
        let which = args![link_id];
        let n = rowsig::lift_link_blocks(&self.client, &master, "link_id = ?", which, now());
        Ok(n.await?)
    }

    /// Clears every node's desired release, each row signed (the chaos scenarios' undo).
    pub async fn clear_desired_releases(&self) -> anyhow::Result<()> {
        for n in self.nodes(None).await? {
            if n.desired_release.is_some() {
                self.node_change(n.id, |row| row.desired_release = None)
                    .await?;
            }
        }
        Ok(())
    }

    /// Signs every row the nodes trust with the keychain's generation (AZLINSEC17 fix 5): an
    /// anchor, a rollout.
    pub async fn resign(&self) -> anyhow::Result<rowsig::Resigned> {
        let held = self.token_masters()?;
        let master = held[0].clone();
        self.sign_rows(&held, &master, false).await
    }

    /// Signs again, with `master`, the rows the nodes trust and MACs the token server's rows: those
    /// one of `held` signed or MAC'd (AZLINSEC17 fix 5, F25, F33). A row without a signature or a
    /// MAC (from before them) is adopted by the root's publication only (`first`,
    /// [`Ctl::ensure_generations`], which records it as [`ROWS_ADOPTED_KEY`]) and never again: one
    /// after that is a Turso writer's, left as it is and refused. `AZLIN_ADOPT_ROWS=1` adopts
    /// again in trial (an upgrade done out of order, never in live); dev always adopts. Nothing
    /// about this computer or its keychain decides it ([`Ctl::adoption`]).
    pub async fn sign_rows(
        &self,
        held: &[MasterKey],
        master: &MasterKey,
        first: bool,
    ) -> anyhow::Result<rowsig::Resigned> {
        let (adopt, _) = self.adoption(first);
        let mut out = rowsig::resign_all(&self.client, held, master, now(), adopt).await?;
        out.token_rows =
            azlin_proto::private::rows::remac_token_rows(&self.client, held, master, adopt).await?;
        // the orders, vouchers, issuer keys and closings, sealed by the same master: none is adopted
        let money =
            azlin_token::money_seal::reseal(&self.client, &self.client, held, master).await?;
        out.token_rows.money = money.sealed;
        out.token_rows.left += money.left;
        // the drives' entitlement is MAC'd on every row now (WO-1): from here the token server
        // refuses a drive row without a valid MAC, which a writer's change of it would leave. A
        // row left (forged, or unsigned with nothing adopted) keeps the rollout from requiring them
        if out.token_rows.drives_ready {
            // the knob's OWN row, whatever the server holds: set again when a writer deleted it (X-DELTA-MONEY11-4: the other sites read a drive
            // row against the deployed requirement, this one asks whether the row is there)
            let knob = rowsig::DriveMacs::knob_only(held);
            if !rowsig::drive_mac_required(&self.client, knob).await? {
                let key = rowsig::DRIVE_MAC_REQUIRED_KEY;
                rowsig::set_config(&self.client, master, key, "1", now()).await?;
                // the knob lives in the database the token server guards: whoever can write it deletes the row. The
                // requirement the server holds itself is its own flag, which only its owner sets (X-DELTA-SCHEMA-MONEY2-1): said
                // unless this environment deploys it on already
                if !self.drive_macs(held)?.required {
                    say!(
                        "drive MACs are required by the knob in the database now, but this environment's token server does not hold the requirement itself (its DRIVE_MAC_REQUIRED is not 1; wrangler.toml ships 1, so someone set it off or this server is a native one): a writer of the database can delete the knob's row. Set it to 1 (`azctl config set envs.<env>.worker_vars.token-server.DRIVE_MAC_REQUIRED 1`, then `azctl golive worker deploy`, which refuses live without it; a native server: \"drive_mac_required\": true in its token.json)"
                    );
                }
            }
        } else if out.token_rows.drives_left > 0 {
            say!(
                "{} drive row(s) carry no valid MAC and were not adopted: the token server accepts an unsigned one (from before the MACs) and MACs it when it next writes it, and the next signing requires MACs once none is left; a forged one is refused already (a trial setup adopts the unsigned ones with AZLIN_ADOPT_ROWS=1; live never does)",
                out.token_rows.drives_left
            );
        }
        // the long-lived keys too (AZLINSEC17 F35): an anchor, a rollout or a rotation's second
        // pass takes a key the token server made with the previous generation
        let (keys, keys_left) = self.access_key_signatures(held, master, adopt).await?;
        for chunk in keys.chunks(100) {
            self.client.execute_many(chunk).await?;
        }
        out.access_keys = keys.len();
        out.left += keys_left;
        let adopted = out.token_rows.adopted;
        if adopted > 0 {
            say!("{adopted} token rows from before the MACs adopted");
        }
        let left = out.left + out.token_rows.left;
        if left > 0 {
            say!(
                "{left} rows without a valid signature or MAC left as they are: the nodes and the token server refuse them (a Turso writer's, or an older release's after the root's publication: a trial or dev setup adopts them with AZLIN_ADOPT_ROWS=1; live never does)"
            );
        }
        Ok(out)
    }

    /// A long-lived key for the whole bucket ([`Ctl::key_create_for`]): its id and its secret.
    pub async fn key_create(
        &self,
        bucket: &Bucket,
        block: &Block,
        perms: Perms,
        expires: azlin_proto::units::Secs,
    ) -> anyhow::Result<(String, String)> {
        let rights = KeyRights::new(perms, None).map_err(|why| anyhow::anyhow!(why))?;
        let key = self.key_create_for(bucket, block, &rights, expires).await?;
        Ok((key.id, key.secret.expose_owned()))
    }

    /// A long-lived key for third-party tools and backup hosts (§4.9) with `rights`: shown once,
    /// sealed to the block, max 1 year.
    pub async fn key_create_for(
        &self,
        bucket: &Bucket,
        block: &Block,
        rights: &KeyRights,
        expires: azlin_proto::units::Secs,
    ) -> anyhow::Result<NewKey> {
        let akid = format!(
            "{}{}",
            creds::LONG_LIVED_PREFIX,
            azlin_proto::b32(&azlin_proto::random_vec(10)).to_ascii_uppercase()
        );
        let secret = azlin_proto::b64url(&azlin_proto::random_vec(30));
        self.check_sealing_key(block).await?;
        let sealed = keys::seal_to_b64(&block.box_pubkey, secret.as_bytes())?;
        let t = now();
        let expires_at = t + expires
            .min(azlin_proto::units::Secs::hours(366 * 24))
            .to_i64();
        // signed by the keychain's generation: nodes that know generations take no unsigned key
        let perms = rights.text();
        let fields = AccessKeyFields {
            id: &akid,
            bucket: &bucket.name,
            perms: &perms,
            created_at: t,
            expires_at,
            secret_sealed: &sealed,
        };
        // signed, or not made: a keychain that cannot give the master (`.ok()` stored the key
        // unsigned and said created, C1-8) makes no key, and an unsigned key is refused by the nodes
        let sig = self.token_master()?.sign_access_key(&fields);
        let row = azlin_proto::stmts::access_key(&fields, Some(&sig));
        self.client.execute_many(&[row]).await?;
        Ok(NewKey {
            id: akid,
            secret: secret.into(),
            expires_at: azlin_proto::units::UnixSecs::new(expires_at),
        })
    }

    pub async fn key_revoke(&self, id: &str) -> anyhow::Result<()> {
        // a signed revocation (AZLINSEC17 fix 5): nodes keep it even if the row is undone
        let master = self.token_master()?;
        rowsig::revoke_keys(&self.client, &master, "id = ?", args![id], now()).await?;
        Ok(())
    }

    pub async fn revoke(&self, drive: &str, member: Option<&str>) -> anyhow::Result<()> {
        let master = self.token_master()?;
        // leading the cut, as every writer of the row does (X-DELTA-EDGE-1), on the control
        // database's clock, not this computer's (EDGE2-1)
        let at = self.db_now().await?;
        let r = creds::revocation_at(drive, member, at);
        let insert = rowsig::revocation_insert(&master, &r);
        self.client.execute(&insert.sql, insert.args).await?;
        Ok(())
    }

    /// Temporary credentials issued by `ctl` itself (tests, curl): the same code the token server runs.
    pub fn issue_creds(
        &self,
        master: &MasterKey,
        block_id: u32,
        bucket: &str,
        drive: &str,
        perms: Perms,
        member: Option<String>,
    ) -> creds::Credentials {
        Self::issue_creds_at(
            azlin_proto::units::UnixSecs::new(now()),
            master,
            block_id,
            bucket,
            drive,
            perms,
            member,
        )
    }

    /// [`Ctl::issue_creds`] as if issued at `at`: for a test node whose clock was moved.
    pub fn issue_creds_at(
        at: azlin_proto::units::UnixSecs,
        master: &MasterKey,
        block_id: u32,
        bucket: &str,
        drive: &str,
        perms: Perms,
        member: Option<String>,
    ) -> creds::Credentials {
        let p = creds::new_principal(block_id, at.get(), drive, bucket, perms, None, member);
        master.issue(p)
    }

    /// One row of the operator's audit trail (M13): `actor` "ctl" is this operator
    /// (`ctl:<login>`, [`super::drives::operator`]); the row is signed with this machine's audit
    /// key and chained after the newest row. Two writers at once: one of them loses the unique
    /// `prev_hash` and is told so (its caller tries again).
    pub async fn rollout_log(
        &self,
        actor: &str,
        action: &str,
        detail: Option<&str>,
    ) -> anyhow::Result<()> {
        self.rollout_log_with(actor, action, detail, &[]).await
    }

    /// [`Ctl::rollout_log`] with `with`, statements that hold only together with the audit row:
    /// one transaction, so the page about an operator's grant never goes missing while its row
    /// stands, and a page that does not go in takes the row (and the action) with it (ARCH27 C42).
    pub async fn rollout_log_with(
        &self,
        actor: &str,
        action: &str,
        detail: Option<&str>,
        with: &[Stmt],
    ) -> anyhow::Result<()> {
        let (stmts, _) = self.audit_prepare(actor, action, detail, with).await?;
        self.client.transaction(&stmts).await?;
        Ok(())
    }

    /// The statements of one audit row chained after the newest one, and the row's hash: the key
    /// is the machine's, the row is signed and follows the newest row's hash (or the digest of the
    /// rows from before the chain).
    async fn audit_prepare(
        &self,
        actor: &str,
        action: &str,
        detail: Option<&str>,
        with: &[Stmt],
    ) -> anyhow::Result<(Vec<Stmt>, String)> {
        let key = super::audit::audit_key(&self.env)?;
        let who = super::drives::operator();
        let actor = if actor == "ctl" { who.as_str() } else { actor };
        let login = who.trim_start_matches("ctl:");
        let newest = self
            .client
            .query(super::audit::NEWEST_HASH, vec![])
            .await?
            .first()
            .map(|r| r.str("hash"));
        // the chain's first row commits to the rows from before it (TESTREVIEW27
        // audit_tests.rs:149)
        let prev = match newest {
            Some(h) => h,
            None => {
                let before = self
                    .client
                    .query(super::audit::PRE_CHAIN_ROWS, vec![])
                    .await?;
                super::audit::pre_chain_digest(&super::audit::chain_rows(&before))
            }
        };
        let at = now();
        let mut stmts = super::audit::append_stmts(&key, login, &prev, at, actor, action, detail);
        let hash = super::audit::entry_hash(&prev, at, actor, action, detail, &key.id);
        stmts.extend_from_slice(with);
        Ok((stmts, hash))
    }

    /// Whether the audit row with one of `hashes` stands in the chain.
    async fn audit_landed(&self, hashes: &[String]) -> anyhow::Result<bool> {
        if hashes.is_empty() {
            return Ok(false);
        }
        let marks = vec!["?"; hashes.len()].join(", ");
        let args = hashes
            .iter()
            .map(|h| azlin_proto::hrana::Value::from(h.clone()))
            .collect();
        let n = self
            .client
            .query(
                &format!("select count(*) as n from rollout_log where hash in ({marks})"),
                args,
            )
            .await?
            .first()
            .map_or(0, |r| r.i64("n"));
        Ok(n > 0)
    }

    /// A live action's audit row before it runs (M13): without the row, no action.
    pub async fn audit_first(&self, action: &str, detail: Option<&str>) -> anyhow::Result<()> {
        self.audit_first_with(action, detail, &[]).await
    }

    /// [`Ctl::audit_first`] with statements that go in with the row or not at all
    /// ([`Ctl::rollout_log_with`]).
    pub async fn audit_first_with(
        &self,
        action: &str,
        detail: Option<&str>,
        with: &[Stmt],
    ) -> anyhow::Result<()> {
        self.rollout_log_with("ctl", action, detail, with)
            .await
            .map_err(|e| {
                super::out::err(
                    super::out::REFUSED,
                    format!("the audit trail did not take `{action}` ({e:#}): nothing was changed"),
                )
            })
    }

    /// The `rollout_log` row of a change that is DONE: tried three times, and when Turso still
    /// refuses, a warning (said, and for the document) instead of an error: a done change that
    /// answers with an error is done twice by its re-run.
    ///
    /// An attempt whose answer was lost may have landed; the next one asks first, by the hashes of
    /// the rows the earlier attempts tried to append, and appends nothing when one stands (REVIEW28
    /// WO-7: a retry after a lost answer put the same line in the trail twice). An attempt whose
    /// outcome cannot be told is not repeated blind: it is a warning.
    pub async fn log_done(
        &self,
        actor: &str,
        action: &str,
        detail: Option<&str>,
    ) -> Option<String> {
        let mut last = String::new();
        let mut tried: Vec<String> = Vec::new();
        for attempt in 0..3u64 {
            if attempt > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(500 * attempt)).await;
                match self.audit_landed(&tried).await {
                    Ok(true) => return None,
                    Ok(false) => {}
                    Err(e) => {
                        last = format!("{e:#}");
                        continue;
                    }
                }
            }
            match self.audit_prepare(actor, action, detail, &[]).await {
                Ok((stmts, hash)) => {
                    tried.push(hash);
                    match self.client.transaction(&stmts).await {
                        Ok(_) => return None,
                        Err(e) => last = format!("{e:#}"),
                    }
                }
                Err(e) => last = format!("{e:#}"),
            }
        }
        let w = log_warning(action, &last);
        say!("warning: {w}");
        Some(w)
    }

    /// Several `node_config` keys that belong together, each signed by the keychain's
    /// generation, in one transaction: a remote backend is never half-configured (M5).
    pub async fn node_config_set_many(&self, pairs: &[(String, String)]) -> anyhow::Result<()> {
        let master = self.token_master()?;
        let t = now();
        let mut stmts = Vec::with_capacity(pairs.len());
        for (key, value) in pairs {
            let rows = self
                .client
                .query(
                    "select version from node_config where key = ?",
                    args![key.clone()],
                )
                .await?;
            let version = rows.first().map(|r| r.i64("version")).unwrap_or(0);
            stmts.push(rowsig::config_stmt(&master, key, value, version, t));
        }
        self.client.transaction(&stmts).await?;
        Ok(())
    }

    /// Sets a `node_config` key, signed by the keychain's generation (AZLINSEC17 fix 5).
    pub async fn node_config_set(&self, key: &str, value: &str) -> anyhow::Result<()> {
        let master = self.token_master()?;
        rowsig::set_config(&self.client, &master, key, value, now()).await?;
        Ok(())
    }

    pub async fn rows(
        &self,
        sql: &str,
        args: Vec<azlin_proto::hrana::Value>,
    ) -> anyhow::Result<Vec<BTreeMap<String, String>>> {
        let r = self.client.query(sql, args).await?;
        Ok(r.iter()
            .map(|row: Row<'_>| {
                row.cols
                    .iter()
                    .map(|c| (c.clone(), row.opt_str(c).unwrap_or_default()))
                    .collect()
            })
            .collect())
    }
}

/// `azctl node-config` without arguments: the runtime knobs every node reads on its poll.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ConfigListDoc {
    pub knobs: Vec<Knob>,
}

/// One `node_config` row; a sealed value (`*secret*`, `*sealed*`) shows only its size.
#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
pub struct Knob {
    pub key: String,
    pub value: Option<String>,
    pub sealed_bytes: Option<usize>,
    pub version: i64,
    /// A generation signed it (an unsigned row is refused by the nodes, AZLINSEC17 fix 5).
    pub signed: bool,
}

/// The knobs of `select key, value, version, sig is not null as signed from node_config`.
pub fn config_list(rows: &azlin_proto::hrana::Rows) -> ConfigListDoc {
    ConfigListDoc {
        knobs: rows
            .iter()
            .map(|r| {
                let key = r.str("key");
                let value = r.str("value");
                let sealed = key.contains("secret") || key.contains("sealed");
                Knob {
                    sealed_bytes: sealed.then_some(value.len()),
                    value: (!sealed).then_some(value),
                    version: r.i64("version"),
                    signed: r.i64("signed") != 0,
                    key,
                }
            })
            .collect(),
    }
}

pub fn config_list_text(d: &ConfigListDoc) -> String {
    let mut out = format!("{} runtime knob(s)\n", d.knobs.len());
    for k in &d.knobs {
        let value = match (&k.value, k.sealed_bytes) {
            (Some(v), _) => v.clone(),
            (None, Some(n)) => format!("sealed ({n} bytes)"),
            (None, None) => String::new(),
        };
        out.push_str(&format!(
            "  {:<32} {value}  (version {}{})\n",
            k.key,
            k.version,
            if k.signed { "" } else { ", UNSIGNED: refused" }
        ));
    }
    out
}

/// The warning of a done change whose `rollout_log` row Turso refused ([`Ctl::log_done`]).
pub fn log_warning(action: &str, error: &str) -> String {
    format!("done, but its rollout_log row ({action}) was not written: {error}")
}

/// The environment's JWT signing seed (local sqld only; Turso Cloud mints its own tokens), read
/// three ways: none when the keychain holds none.
///
/// # Errors
/// A keychain that could not be read, or an entry that is no seed: a connection or a node.toml
/// made on that would carry no token (X-DELTA-OPS-CMD-25), where the seed is only unread.
pub fn jwt_seed_read(env: &str) -> anyhow::Result<Option<Seed>> {
    let name = secret_name(env, "jwt-seed");
    match keychain::read(&name) {
        keychain::Read::Found(s) => Seed::from_b64(&s)
            .map(Some)
            .map_err(|e| anyhow::anyhow!("{name}: {e}")),
        keychain::Read::Absent => Ok(None),
        keychain::Read::Failed(why) => Err(keychain::not_read("the JWT seed", &why)),
    }
}

/// [`jwt_seed_read`] folded to none for a keychain that could not be read: for a display or a
/// check that the local stack has its seed; a step that connects or hands a token out reads
/// [`jwt_seed_read`].
pub fn jwt_seed(env: &str) -> Option<Seed> {
    jwt_seed_read(env).ok().flatten()
}

/// Mints an sqld / Turso-style JWT (`a`: `ro` | `rw`, EdDSA; sqld knows no other value).
pub fn mint_jwt(seed: &Seed, access: &str, exp: i64, sub: Option<&str>) -> anyhow::Result<String> {
    sign_jwt(
        seed,
        &JwtClaims {
            a: access.into(),
            exp,
            iat: Some(now()),
            sub: sub.map(String::from),
            fine_grained_permissions: None,
        },
    )
}

/// How long a node's token from the environment's JWT seed lives: on this computer's own
/// database (the local stack, which no upkeep renews and nobody fences) a year, as azctl's own;
/// on a self-hosted sqld elsewhere as long as Turso's ([`azlin_token::upkeep::NODE_TOKEN_DAYS`],
/// ARCH27 C17: a fenced node's token reaches its tables until it ends).
pub fn seed_token_days(control_url: &str) -> Days {
    let rest = control_url
        .split_once("://")
        .map_or(control_url, |(_, r)| r);
    let host = match rest.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => rest.split(['/', ':', '?']).next().unwrap_or(""),
    };
    if matches!(host, "127.0.0.1" | "localhost" | "::1") {
        LOCAL_NODE_TOKEN_DAYS
    } else {
        azlin_token::upkeep::NODE_TOKEN_DAYS
    }
}

/// [`seed_token_days`] on this computer's own database.
pub const LOCAL_NODE_TOKEN_DAYS: Days = Days::new(365);

/// A node's token from the environment's JWT seed (a local environment): the node's tables
/// alone, the permissions Turso's Platform API mints a node's token with on Turso Cloud
/// ([`azlin_token::upkeep::node_permissions`], M10). The local stand-in holds it to them, so a
/// statement of the node on a table without a grant fails on the local stack as on Turso (C04).
pub fn mint_node_jwt(seed: &Seed, exp: i64, node: &str) -> anyhow::Result<String> {
    mint_scoped_jwt(seed, exp, node, &azlin_token::upkeep::node_permissions())
}

/// A token from the environment's JWT seed that reaches only the tables `permissions` names (its
/// `fine_grained_permissions`, as Turso's Platform API takes them): a node's ([`mint_node_jwt`]),
/// the local stack's watcher's (ARCH27 C41).
pub fn mint_scoped_jwt(
    seed: &Seed,
    exp: i64,
    sub: &str,
    permissions: &serde_json::Value,
) -> anyhow::Result<String> {
    let grants = permissions
        .get("fine_grained_permissions")
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("{sub}'s permissions name no tables"))?;
    sign_jwt(
        seed,
        &JwtClaims {
            a: "rw".into(),
            exp,
            iat: Some(now()),
            sub: Some(sub.to_string()),
            fine_grained_permissions: Some(grants),
        },
    )
}

/// `claims` signed with the seed's key (EdDSA), as sqld and the local stand-in check them.
fn sign_jwt(seed: &Seed, claims: &JwtClaims) -> anyhow::Result<String> {
    let key = seed.identity();
    let enc = jsonwebtoken::EncodingKey::from_ed_der(&keys::ed::pkcs8_der(&key));
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::EdDSA),
        claims,
        &enc,
    )
    .map_err(|e| anyhow::anyhow!("the sqld token: {e}"))
}

/// The public key file sqld reads (`--auth-jwt-key-file`): PEM SPKI.
pub fn jwt_public_pem(seed: &Seed) -> String {
    keys::ed::spki_pem(&seed.identity().verifying_key())
}

pub fn parse_layout(s: &str) -> anyhow::Result<(u32, u32)> {
    let (k, m) = s
        .split_once('+')
        .ok_or_else(|| anyhow::anyhow!("layout must be k+m, e.g. 2+1 or 4+2"))?;
    Ok((k.parse()?, m.parse()?))
}

/// `100GB`, `1TB`, `12TiB`, `500MB`, or plain bytes ([`ByteSize::parse`]): read exactly. It went
/// through f64 (ARCH27 K8 PATTERN), so `8.2GB` was a byte short and a size past i64 became
/// i64::MAX.
pub fn parse_size(s: &str) -> anyhow::Result<ByteSize> {
    ByteSize::parse(s).map_err(anyhow::Error::msg)
}

/// A bucket quota as the control database keeps it (an SQL integer): one past i64 is refused,
/// never cut.
pub fn quota_column(quota: ByteSize) -> anyhow::Result<ByteSize> {
    i64::try_from(quota.get()).map(|_| quota).map_err(|_| {
        anyhow::anyhow!(
            "a quota of {} is more than the control database counts",
            quota.iec()
        )
    })
}

#[cfg(test)]
mod schema_tests {
    use super::*;

    /// RCONTROL17 RC13: `schema apply` adds what the schema files name; the hand list is only a check.
    #[test]
    fn the_schema_names_every_column_a_migration_adds() {
        let cols = azlin_proto::hrana::schema_columns(SCHEMA_SQL);
        for (table, col, _) in MIGRATIONS {
            let found = cols
                .iter()
                .any(|(t, c, _)| t.as_str() == *table && c.as_str() == *col);
            assert!(
                found,
                "{table}.{col} is in MIGRATIONS but not in the schema files"
            );
        }
        let has = |t: &str, c: &str| cols.iter().any(|(a, b, _)| a == t && b == c);
        assert!(has("buckets", "retention_days") && has("public_links", "revoked_at"));
        assert!(has("node_status", "failed_disks") && has("vouchers", "voided"));
        assert!(
            has("node_status", "raft_protocol"),
            "the heartbeat's Raft protocol (bucket move, OD21)"
        );
        assert!(has("tax_journal", "prev_hash"), "biz.sql's tax tables too");
        assert!(
            has("drives", "ban_locked_at")
                && has("service_status", "value")
                && has("service_status", "detail"),
            "the three columns of version 5"
        );
    }
}

#[cfg(test)]
#[path = "rekey_tests.rs"]
mod rekey_tests;

#[cfg(test)]
#[path = "cluster_keys_tests.rs"]
mod cluster_keys_tests;

#[cfg(test)]
#[path = "custody_tests.rs"]
mod custody_tests;

#[cfg(test)]
#[path = "rf5_tests.rs"]
mod rf5_tests;

#[cfg(test)]
#[path = "rf5_gate_tests.rs"]
mod rf5_gate_tests;

#[cfg(test)]
#[path = "node_grants_tests.rs"]
mod node_grants_tests;
