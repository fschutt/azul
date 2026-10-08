//! `ctl`'s side of the admin plane (§4.6, §7.3): the schema, blocks, nodes, buckets, keys, block secrets,
//! node tokens. Everything here writes the tables `ctl` owns; nodes and the token server own the rest.

use std::collections::BTreeMap;

use azlin_proto::args;
use azlin_proto::control::*;
use azlin_proto::creds::{self, Perms, EPOCH_LEAD_SECS, EPOCH_SECS};
use azlin_proto::hrana::{JwtClaims, Row, Stmt};
use azlin_proto::keys::{self, BoxKey, Seed};
use azlin_proto::node_toml::{Dev, NodeToml, Ports};

use super::config::{secret_name, CtlConfig};
use super::keychain;
use azinit::s3d::control::{row_block, row_bucket, row_node};
use azinit::util::http::{control_client, ControlClient};
use azinit::util::now;
use azlin_proto::control::rows::row_status;

pub const SCHEMA_SQL: &str = include_str!("../../../../schema/control.sql");

/// `(table, column, type)` added since the first schema; `schema apply` adds the missing ones.
pub const MIGRATIONS: &[(&str, &str, &str)] =
    &[("nodes", "site", "text"), ("nodes", "target", "text")];

pub struct Ctl {
    pub client: ControlClient,
    pub env: String,
    pub url: String,
}

impl Ctl {
    /// Connects with the environment's Turso URL and the ctl token from the keychain (or the env vars).
    pub fn connect(cfg: &CtlConfig, env: &str) -> anyhow::Result<Ctl> {
        let url = cfg.turso_url(env).ok_or_else(|| {
            super::out::err(
                super::out::NOT_CONFIGURED,
                format!("no Turso URL for env {env}: run `azctl init` or set AZLIN_TURSO_URL"),
            )
        })?;
        let token = cfg.turso_token(env).or_else(|| {
            // Local sqld: mint a full-access token from the environment's JWT seed.
            jwt_seed(env).map(|s| mint_jwt(&s, "rw", now() + 30 * 86_400, None))
        });
        Ok(Ctl {
            client: control_client(&url, token),
            env: env.to_string(),
            url,
        })
    }

    pub fn with_token(url: &str, token: Option<String>, env: &str) -> Ctl {
        Ctl {
            client: control_client(url, token),
            env: env.into(),
            url: url.into(),
        }
    }

    pub async fn apply_schema(&self) -> anyhow::Result<usize> {
        Ok(self.client.apply_schema(SCHEMA_SQL).await?)
    }

    /// Columns added after the first release (§7.7 rule 1: only additions). Each `alter table` runs on
    /// its own and a "duplicate column" answer is fine. Returns how many were added now.
    pub async fn apply_migrations(&self) -> anyhow::Result<usize> {
        let mut added = 0;
        for (table, col, ty) in MIGRATIONS {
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

    pub async fn statuses(&self) -> anyhow::Result<Vec<NodeStatus>> {
        Ok(self
            .client
            .query("select * from node_status", vec![])
            .await?
            .iter()
            .map(row_status)
            .collect())
    }

    /// Creates a block with a fresh X25519 key; the secret half goes to the keychain (`<env>/block/<name>`).
    pub async fn block_create(
        &self,
        name: &str,
        endpoint: &str,
        k: u32,
        m: u32,
        backend: &str,
    ) -> anyhow::Result<(Block, BoxKey)> {
        let key = BoxKey::generate();
        self.client
            .execute("insert into blocks(name, endpoint, box_pubkey, k, m, backend, created_at) values(?,?,?,?,?,?,?)", args![name, endpoint, key.public_b64(), k, m, backend, now()])
            .await?;
        keychain::set(
            &secret_name(&self.env, &format!("block/{name}/box-secret")),
            &key.to_b64(),
        )
        .map_err(|e| anyhow::anyhow!("keychain: {e}"))?;
        Ok((self.block_by_name(name).await?, key))
    }

    pub fn block_key(&self, name: &str) -> anyhow::Result<BoxKey> {
        let s = keychain::get(&secret_name(&self.env, &format!("block/{name}/box-secret")))
            .ok_or_else(|| anyhow::anyhow!("no box secret for block {name} in the keychain"))?;
        BoxKey::from_b64(&s).map_err(|e| anyhow::anyhow!("{e}"))
    }

    pub fn token_master(&self) -> anyhow::Result<[u8; 32]> {
        let s = keychain::get(&secret_name(&self.env, "token-master")).ok_or_else(|| {
            super::out::err(
                super::out::NOT_CONFIGURED,
                "no token-master secret: run `azctl init`",
            )
        })?;
        azlin_proto::b64_decode(&s)
            .and_then(|v| v.try_into().ok())
            .ok_or_else(|| anyhow::anyhow!("token-master is not 32 bytes"))
    }

    /// Seals the block secrets for the current and the next epoch (§4.9: created 7 days ahead);
    /// what is sealed already for an epoch stays.
    pub async fn block_secrets_rotate(
        &self,
        block: &Block,
        master: &[u8; 32],
    ) -> anyhow::Result<Vec<i64>> {
        self.seal_block_secrets(block, master, false).await
    }

    /// [`Ctl::block_secrets_rotate`] replacing what is sealed for those epochs: a rotated token master
    /// takes effect at once (the dev environment's `secrets rotate`; credentials minted with the old
    /// master stop verifying when the nodes poll the new secrets).
    pub async fn block_secrets_reseal(
        &self,
        block: &Block,
        master: &[u8; 32],
    ) -> anyhow::Result<Vec<i64>> {
        self.seal_block_secrets(block, master, true).await
    }

    async fn seal_block_secrets(
        &self,
        block: &Block,
        master: &[u8; 32],
        replace: bool,
    ) -> anyhow::Result<Vec<i64>> {
        let t = now();
        let current = creds::epoch_of(t);
        let mut written = Vec::new();
        let sql = if replace {
            "insert or replace into block_secrets(block_id, epoch, sealed, not_before, not_after) values(?,?,?,?,?)"
        } else {
            "insert or ignore into block_secrets(block_id, epoch, sealed, not_before, not_after) values(?,?,?,?,?)"
        };
        for epoch in [current.saturating_sub(1), current, current + 1] {
            let (start, end) = creds::epoch_window(epoch);
            let secret = creds::derive_block_secret(master, block.id as u32, epoch);
            let sealed = keys::seal_to_b64(&block.box_pubkey, &secret)?;
            // valid from 7 days before its window to 30 days after it (the previous epoch stays accepted)
            self.client
                .execute(
                    sql,
                    args![
                        block.id,
                        epoch as i64,
                        sealed,
                        start - EPOCH_LEAD_SECS,
                        end + EPOCH_SECS
                    ],
                )
                .await?;
            written.push(epoch as i64);
        }
        Ok(written)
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
        let seed = Seed::generate();
        let (sign_pub, box_pub) = seed.public_keys();
        self.client
            .execute(
                "insert into nodes(block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, ipv4, ipv6, created_at) values(?,?,?,?,?,?,?,?,?,?)",
                args![block.id, slot, name, sign_pub, box_pub.clone(), cluster_addr, public_url, ipv4, ipv6, now()],
            )
            .await?;
        let node = self.node_by_name(name).await?;
        let sealed = keys::seal_to_b64(&box_pub, &box_secret.0.to_bytes())?;
        self.client
            .execute(
                "insert or replace into block_keys(block_id, node_id, sealed_key) values(?,?,?)",
                args![block.id, node.id, sealed],
            )
            .await?;
        let control_token = match node_token {
            Some(t) => t,
            None => jwt_seed(&self.env)
                .map(|s| mint_jwt(&s, "rw", now() + 30 * 86_400, Some(name)))
                .unwrap_or_default(),
        };
        let admin_token = azlin_proto::b64url(&azlin_proto::random_vec(24));
        keychain::set(
            &secret_name(&self.env, &format!("node/{name}/admin-token")),
            &admin_token,
        )
        .map_err(|e| anyhow::anyhow!("keychain: {e}"))?;
        let toml = NodeToml {
            node_id: node.id as u64,
            seed,
            control_token,
            control_url: control_url_override,
            admin_token_sha256: Some(azinit::util::sha256_hex(admin_token.as_bytes())),
            master_keys: vec![],
            net: vec![azlin_proto::node_toml::Net {
                iface: "eth0".into(),
                dhcp: true,
                ..Default::default()
            }],
            dns: vec![],
            // none named: the node's defaults (azlin_proto::node_toml::DEFAULT_NTP); `node
            // provision` writes the environment's `ntp`
            ntp: vec![],
            ports,
            data_dirs,
            bind: None,
            dev,
            iroh: Default::default(),
        };
        Ok((node, toml))
    }

    pub fn node_admin_token(&self, name: &str) -> Option<String> {
        keychain::get(&secret_name(&self.env, &format!("node/{name}/admin-token")))
    }

    pub async fn bucket_create(
        &self,
        name: &str,
        block: &Block,
        quota_bytes: i64,
        canary: bool,
        retention_days: i64,
    ) -> anyhow::Result<Bucket> {
        self.client
            .execute(
                "insert into buckets(name, block_id, quota_bytes, read_only, canary, retention_days, created_at) values(?,?,?,0,?,?,?)",
                args![name, block.id, quota_bytes, canary, retention_days, now()],
            )
            .await?;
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
        quota_bytes: Option<i64>,
        retention_days: Option<i64>,
    ) -> anyhow::Result<()> {
        let mut stmts = Vec::new();
        if let Some(v) = read_only {
            stmts.push(Stmt::new(
                "update buckets set read_only = ? where name = ?",
                args![v, name],
            ));
        }
        if let Some(v) = canary {
            stmts.push(Stmt::new(
                "update buckets set canary = ? where name = ?",
                args![v, name],
            ));
        }
        if let Some(v) = quota_bytes {
            stmts.push(Stmt::new(
                "update buckets set quota_bytes = ? where name = ?",
                args![v, name],
            ));
        }
        if let Some(v) = retention_days {
            stmts.push(Stmt::new(
                "update buckets set retention_days = ? where name = ?",
                args![v, name],
            ));
        }
        self.client.execute_many(&stmts).await?;
        Ok(())
    }

    pub async fn bucket_delete(&self, name: &str) -> anyhow::Result<()> {
        self.client
            .execute(
                "update buckets set deleted_at = ? where name = ?",
                args![now(), name],
            )
            .await?;
        Ok(())
    }

    /// A long-lived key for third-party tools (§4.9): shown once, sealed to the block, max 1 year.
    pub async fn key_create(
        &self,
        bucket: &Bucket,
        block: &Block,
        perms: Perms,
        expires_secs: i64,
    ) -> anyhow::Result<(String, String)> {
        let akid = format!(
            "{}{}",
            creds::LONG_LIVED_PREFIX,
            azlin_proto::b32(&azlin_proto::random_vec(10)).to_ascii_uppercase()
        );
        let secret = azlin_proto::b64url(&azlin_proto::random_vec(30));
        let sealed = keys::seal_to_b64(&block.box_pubkey, secret.as_bytes())?;
        let t = now();
        self.client
            .execute(
                "insert into access_keys(id, bucket, secret_sealed, perms, created_at, expires_at) values(?,?,?,?,?,?)",
                args![akid.clone(), bucket.name.clone(), sealed, perms.as_str(), t, t + expires_secs.min(366 * 86_400)],
            )
            .await?;
        Ok((akid, secret))
    }

    pub async fn key_revoke(&self, id: &str) -> anyhow::Result<()> {
        self.client
            .execute(
                "update access_keys set revoked_at = ? where id = ?",
                args![now(), id],
            )
            .await?;
        Ok(())
    }

    pub async fn revoke(&self, drive: &str, member: Option<&str>) -> anyhow::Result<()> {
        let t = now();
        self.client
            .execute(
                "insert into revocations(drive, member, not_before, created_at) values(?,?,?,?)",
                args![drive, member, t, t],
            )
            .await?;
        Ok(())
    }

    /// Temporary credentials issued by `ctl` itself (tests, curl): the same code the token server runs.
    pub fn issue_creds(
        &self,
        master: &[u8; 32],
        block_id: u32,
        bucket: &str,
        drive: &str,
        perms: Perms,
        member: Option<String>,
    ) -> creds::Credentials {
        let t = now();
        let p = creds::new_principal(block_id, t, drive, bucket, perms, None, member);
        let secret = creds::derive_block_secret(master, block_id, p.epoch);
        creds::issue(&secret, &p)
    }

    pub async fn rollout_log(
        &self,
        actor: &str,
        action: &str,
        detail: Option<&str>,
    ) -> anyhow::Result<()> {
        self.client
            .execute(
                "insert into rollout_log(at, actor, action, detail) values(?,?,?,?)",
                args![now(), actor, action, detail],
            )
            .await?;
        Ok(())
    }

    pub async fn node_config_set(&self, key: &str, value: &str) -> anyhow::Result<()> {
        self.client
            .execute(
                "insert or replace into node_config(key, value) values(?,?)",
                args![key, value],
            )
            .await?;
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

/// The environment's JWT signing seed (local sqld only; Turso Cloud mints its own tokens).
pub fn jwt_seed(env: &str) -> Option<Seed> {
    keychain::get(&secret_name(env, "jwt-seed")).and_then(|s| Seed::from_b64(&s).ok())
}

/// Mints an sqld / Turso-style JWT (`a`: `ro` | `rw`, EdDSA; sqld knows no other value).
pub fn mint_jwt(seed: &Seed, access: &str, exp: i64, sub: Option<&str>) -> String {
    let key = seed.identity();
    let claims = JwtClaims {
        a: access.into(),
        exp,
        iat: Some(now()),
        sub: sub.map(String::from),
    };
    let enc = jsonwebtoken::EncodingKey::from_ed_der(&keys::ed::pkcs8_der(&key));
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::EdDSA),
        &claims,
        &enc,
    )
    .expect("jwt")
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

/// `100GB`, `1TB`, `12TiB`, `500MB`, or plain bytes.
pub fn parse_size(s: &str) -> anyhow::Result<i64> {
    let s = s.trim();
    let idx = s
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(s.len());
    let (num, unit) = s.split_at(idx);
    let n: f64 = num.parse().map_err(|_| anyhow::anyhow!("bad size {s}"))?;
    let mult: f64 = match unit.trim().to_ascii_uppercase().as_str() {
        "" | "B" => 1.0,
        "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        "KIB" => 1024.0,
        "MIB" => 1024.0 * 1024.0,
        "GIB" => 1024.0 * 1024.0 * 1024.0,
        "TIB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        other => anyhow::bail!("unknown size unit {other}"),
    };
    Ok((n * mult) as i64)
}
