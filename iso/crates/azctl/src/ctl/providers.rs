//! Hetzner (Robot, Cloud, DNS) and Cloudflare from `ctl` (§7.9, §7.12, D31). Every call goes through a
//! `Transport`: the live API (never in tests), a `--dry-run` that prints what would be sent, or
//! recorded fixtures (`iso/fixtures/<provider>/<METHOD> <path>.json`) that the tests replay. Anything
//! that costs money or deletes something asks for confirmation (`--yes` only against test accounts).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::{json, Value};

use super::config::{confirm, CtlConfig};
use super::control::Ctl;
use super::secrets;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Robot,
    Cloud,
    HetznerDns,
    Cloudflare,
}

impl Provider {
    fn base(&self) -> &'static str {
        match self {
            Provider::Robot => "https://robot-ws.your-server.de",
            Provider::Cloud => "https://api.hetzner.cloud/v1",
            Provider::HetznerDns => "https://dns.hetzner.com/api/v1",
            Provider::Cloudflare => "https://api.cloudflare.com/client/v4",
        }
    }
    fn dir(&self) -> &'static str {
        match self {
            Provider::Robot => "hetzner-robot",
            Provider::Cloud => "hetzner-cloud",
            Provider::HetznerDns => "hetzner-dns",
            Provider::Cloudflare => "cloudflare",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Call {
    pub provider: Provider,
    pub method: String,
    pub path: String,
    pub body: Option<Value>,
}

pub enum Transport {
    /// The real APIs, with credentials from the secrets repo. Never used by tests.
    Live { http: reqwest::Client },
    /// A stand-in server for every provider (`AZLIN_PROVIDER_API=<base>`, a local mock): each call
    /// goes to `<base>/<provider folder><path>` (`/hetzner-robot/server`, the fixtures' folder
    /// names), with the environment's credentials when it has them. Never the real APIs.
    Mock { base: String, http: reqwest::Client },
    /// Prints every call and answers with the fixture when one exists, else an empty object.
    DryRun,
    /// Recorded answers from `iso/fixtures/`; the calls are kept for assertions.
    Fixtures { dir: PathBuf },
}

/// The transport [`Api::new`] picks.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pick {
    Fixtures(PathBuf),
    Mock(String),
    DryRun,
    Live,
}

/// The transport from `AZLIN_PROVIDER_FIXTURES` (`fixtures`), `AZLIN_PROVIDER_API` (`mock`),
/// `--dry-run` and whether the environment is the dev one.
fn pick_transport(
    fixtures: Option<String>,
    mock: Option<String>,
    dry_run: bool,
    dev: bool,
) -> Pick {
    let mock = mock
        .map(|m| m.trim().trim_end_matches('/').to_string())
        .filter(|m| !m.is_empty());
    match (fixtures, mock) {
        (Some(dir), _) => Pick::Fixtures(PathBuf::from(dir)),
        _ if dry_run => Pick::DryRun,
        (None, Some(base)) => Pick::Mock(base),
        (None, None) if dev => Pick::DryRun,
        (None, None) => Pick::Live,
    }
}

/// Where a call goes: the stand-in server's `<base>/<provider folder><path>` when one is named
/// (`mock`), else the provider's own API.
fn call_url(p: Provider, mock: Option<&str>, path: &str) -> String {
    match mock {
        Some(base) => format!("{}/{}{path}", base.trim_end_matches('/'), p.dir()),
        None => format!("{}{path}", p.base()),
    }
}

pub struct Api {
    pub transport: Transport,
    pub cfg: CtlConfig,
    pub env: String,
    pub calls: Mutex<Vec<Call>>,
}

impl Api {
    pub fn new(cfg: CtlConfig, env: String, dry_run: bool) -> Api {
        let transport = match pick_transport(
            std::env::var("AZLIN_PROVIDER_FIXTURES").ok(),
            std::env::var("AZLIN_PROVIDER_API").ok(),
            dry_run,
            super::dev::is_dev(&env),
        ) {
            Pick::Fixtures(dir) => Transport::Fixtures { dir },
            Pick::Mock(base) => Transport::Mock {
                base,
                http: super::testing::http_client(),
            },
            Pick::DryRun => Transport::DryRun,
            Pick::Live => Transport::Live {
                http: super::testing::http_client(),
            },
        };
        Api {
            transport,
            cfg,
            env,
            calls: Mutex::new(Vec::new()),
        }
    }

    pub fn fixtures_dir(&self) -> PathBuf {
        match &self.transport {
            Transport::Fixtures { dir } => dir.clone(),
            _ => super::build::iso_dir()
                .map(|i| i.join("fixtures"))
                .unwrap_or_else(|_| PathBuf::from("fixtures")),
        }
    }

    fn fixture(&self, p: Provider, method: &str, path: &str) -> Option<Value> {
        let name = format!(
            "{method} {}.json",
            path.trim_start_matches('/').replace(['/', '?'], "_")
        );
        let f = self.fixtures_dir().join(p.dir()).join(name);
        std::fs::read(&f)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
    }

    fn auth(&self, p: Provider) -> anyhow::Result<(Option<(String, String)>, Option<String>)> {
        let env = self.env.clone();
        match p {
            Provider::Robot => {
                let u = secrets::provider(&self.cfg, &env, "hetzner", "robot_user").ok_or_else(
                    || anyhow::anyhow!("no {env}/hetzner.robot_user in the secrets repo"),
                )?;
                let pw = secrets::provider(&self.cfg, &env, "hetzner", "robot_password")
                    .ok_or_else(|| anyhow::anyhow!("no {env}/hetzner.robot_password"))?;
                Ok((Some((u, pw)), None))
            }
            Provider::Cloud => Ok((
                None,
                Some(
                    secrets::provider(&self.cfg, &env, "hetzner", "cloud_token")
                        .ok_or_else(|| anyhow::anyhow!("no {env}/hetzner.cloud_token"))?,
                ),
            )),
            Provider::HetznerDns => Ok((
                None,
                Some(
                    secrets::provider(&self.cfg, &env, "hetzner", "dns_token")
                        .ok_or_else(|| anyhow::anyhow!("no {env}/hetzner.dns_token"))?,
                ),
            )),
            Provider::Cloudflare => Ok((
                None,
                Some(
                    secrets::provider(&self.cfg, &env, "cloudflare", "token")
                        .ok_or_else(|| anyhow::anyhow!("no {env}/cloudflare.token"))?,
                ),
            )),
        }
    }

    pub async fn call(
        &self,
        p: Provider,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> anyhow::Result<Value> {
        self.calls.lock().expect("lock").push(Call {
            provider: p,
            method: method.into(),
            path: path.into(),
            body: body.clone(),
        });
        match &self.transport {
            Transport::DryRun => {
                println!(
                    "[dry-run] {method} {}{path}{}",
                    p.base(),
                    body.as_ref().map(|b| format!(" {b}")).unwrap_or_default()
                );
                Ok(self.fixture(p, method, path).unwrap_or_else(|| json!({})))
            }
            Transport::Fixtures { .. } => self.fixture(p, method, path).ok_or_else(|| {
                anyhow::anyhow!(
                    "no fixture for {method} {path} under {}",
                    self.fixtures_dir().join(p.dir()).display()
                )
            }),
            Transport::Live { http } | Transport::Mock { http, .. } => {
                let mock = match &self.transport {
                    Transport::Mock { base, .. } => Some(base.as_str()),
                    _ => None,
                };
                // A stand-in server gets the environment's credentials when it has them.
                let (basic, bearer) = match mock {
                    Some(_) => self.auth(p).unwrap_or((None, None)),
                    None => self.auth(p)?,
                };
                let url = call_url(p, mock, path);
                let mut req = http.request(reqwest::Method::from_bytes(method.as_bytes())?, &url);
                if let Some((u, pw)) = basic {
                    req = req.basic_auth(u, Some(pw));
                }
                if let Some(t) = bearer {
                    if p == Provider::HetznerDns {
                        req = req.header("Auth-API-Token", t);
                    } else {
                        req = req.bearer_auth(t);
                    }
                }
                if let Some(b) = body {
                    req = if p == Provider::Robot {
                        req.form(&flatten_form(&b))
                    } else {
                        req.json(&b)
                    };
                }
                let r = req.send().await?;
                let st = r.status();
                let v: Value = r.json().await.unwrap_or(Value::Null);
                anyhow::ensure!(st.is_success(), "{method} {path}: {st} {v}");
                Ok(v)
            }
        }
    }

    pub fn calls(&self) -> Vec<Call> {
        self.calls.lock().expect("lock").clone()
    }
}

/// Robot takes form bodies; lists become `key[]=v`.
fn flatten_form(v: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(o) = v.as_object() {
        for (k, v) in o {
            match v {
                Value::Array(a) => out.extend(a.iter().map(|x| {
                    (
                        format!("{k}[]"),
                        x.as_str()
                            .map(String::from)
                            .unwrap_or_else(|| x.to_string()),
                    )
                })),
                Value::String(s) => out.push((k.clone(), s.clone())),
                other => out.push((k.clone(), other.to_string())),
            }
        }
    }
    out
}

// ---- Hetzner Robot: ordering, rescue, reset, rDNS ----------------------------------------------------

pub async fn block_order(
    api: &Api,
    server_type: &str,
    locations: &[String],
    count: u32,
    uplink_10g: bool,
    ssh_key: Option<&str>,
    yes: bool,
) -> anyhow::Result<Vec<String>> {
    let products = api
        .call(Provider::Robot, "GET", "/order/server/product", None)
        .await?;
    let wanted = server_type.to_ascii_uppercase().replace('-', "");
    let matching: Vec<Value> = products
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.get("product").cloned().unwrap_or(p))
        .filter(|p| {
            p["name"]
                .as_str()
                .map(|n| {
                    n.to_ascii_uppercase()
                        .replace(['-', ' '], "")
                        .contains(&wanted)
                })
                .unwrap_or(false)
        })
        .filter(|p| {
            locations.is_empty()
                || p["location"]
                    .as_array()
                    .map(|l| {
                        l.iter()
                            .any(|x| locations.iter().any(|w| x.as_str() == Some(w)))
                    })
                    .unwrap_or(true)
        })
        .collect();
    anyhow::ensure!(
        !matching.is_empty(),
        "no product matches {server_type} in {locations:?}"
    );
    println!("{:<12} {:<40} {:<10} locations", "id", "name", "price/mo");
    for p in &matching {
        println!(
            "{:<12} {:<40} {:<10} {}",
            p["id"].as_str().unwrap_or(""),
            p["name"].as_str().unwrap_or(""),
            p["price"]["net"]
                .as_str()
                .unwrap_or(&p["price"].to_string()),
            p["location"]
                .as_array()
                .map(|l| l
                    .iter()
                    .filter_map(|x| x.as_str())
                    .collect::<Vec<_>>()
                    .join(","))
                .unwrap_or_default()
        );
    }
    let product = &matching[0];
    let location = locations
        .first()
        .cloned()
        .or_else(|| {
            product["location"]
                .as_array()
                .and_then(|l| l.first())
                .and_then(|x| x.as_str().map(String::from))
        })
        .unwrap_or_default();
    let addons: Vec<&str> = if uplink_10g {
        vec!["10G_uplink"]
    } else {
        vec![]
    };
    anyhow::ensure!(
        confirm(
            &format!(
                "order {count} x {} in {location}{} (costs money)?",
                product["name"].as_str().unwrap_or(""),
                if uplink_10g {
                    " with the 10G uplink"
                } else {
                    ""
                }
            ),
            yes
        )?,
        "cancelled"
    );
    let mut ids = Vec::new();
    for _ in 0..count {
        let mut body = json!({"product_id": product["id"], "location": location, "dist": "Rescue system", "lang": "en"});
        if let Some(k) = ssh_key {
            body["authorized_key"] = json!([k]);
        }
        if !addons.is_empty() {
            body["addon"] = json!(addons);
        }
        let r = api
            .call(
                Provider::Robot,
                "POST",
                "/order/server/transaction",
                Some(body),
            )
            .await?;
        let id = r["transaction"]["id"].as_str().unwrap_or("?").to_string();
        println!(
            "transaction {id}: {}",
            r["transaction"]["status"].as_str().unwrap_or("?")
        );
        ids.push(id);
    }
    Ok(ids)
}

pub async fn transaction_wait(api: &Api, ids: &[String]) -> anyhow::Result<Vec<Value>> {
    let mut out = Vec::new();
    for id in ids {
        let r = api
            .call(
                Provider::Robot,
                "GET",
                &format!("/order/server/transaction/{id}"),
                None,
            )
            .await?;
        out.push(r["transaction"].clone());
    }
    Ok(out)
}

pub async fn robot_servers(api: &Api) -> anyhow::Result<Vec<Value>> {
    let r = api.call(Provider::Robot, "GET", "/server", None).await?;
    Ok(r.as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.get("server").cloned().unwrap_or(s))
        .collect())
}

pub async fn rescue(
    api: &Api,
    server: &str,
    ssh_key_fingerprint: Option<&str>,
) -> anyhow::Result<String> {
    let mut body = json!({"os": "linux"});
    if let Some(k) = ssh_key_fingerprint {
        body["authorized_key"] = json!([k]);
    }
    let r = api
        .call(
            Provider::Robot,
            "POST",
            &format!("/boot/{server}/rescue"),
            Some(body),
        )
        .await?;
    Ok(r["rescue"]["password"].as_str().unwrap_or("").to_string())
}

pub async fn reset(api: &Api, server: &str, hard: bool) -> anyhow::Result<()> {
    let kind = if hard { "hw" } else { "sw" };
    api.call(
        Provider::Robot,
        "POST",
        &format!("/reset/{server}"),
        Some(json!({"type": kind})),
    )
    .await?;
    Ok(())
}

pub async fn rdns_set(api: &Api, ip: &str, ptr: &str) -> anyhow::Result<()> {
    api.call(
        Provider::Robot,
        "PUT",
        &format!("/rdns/{ip}"),
        Some(json!({"ptr": ptr})),
    )
    .await?;
    Ok(())
}

pub async fn cancel_server(api: &Api, server: &str, date: &str) -> anyhow::Result<()> {
    api.call(
        Provider::Robot,
        "POST",
        &format!("/server/{server}/cancellation"),
        Some(json!({"cancellation_date": date})),
    )
    .await?;
    Ok(())
}

// ---- Hetzner Cloud -------------------------------------------------------------------------------------

pub async fn cloud_servers(api: &Api) -> anyhow::Result<Vec<Value>> {
    let r = api.call(Provider::Cloud, "GET", "/servers", None).await?;
    Ok(r["servers"].as_array().cloned().unwrap_or_default())
}

pub async fn cloud_create(
    api: &Api,
    name: &str,
    server_type: &str,
    location: &str,
    image: &str,
    user_data: &str,
) -> anyhow::Result<Value> {
    api.call(Provider::Cloud, "POST", "/servers", Some(json!({"name": name, "server_type": server_type, "location": location, "image": image, "user_data": user_data, "start_after_create": true}))).await
}

pub async fn cloud_reset(api: &Api, id: i64, hard: bool) -> anyhow::Result<()> {
    api.call(
        Provider::Cloud,
        "POST",
        &format!(
            "/servers/{id}/actions/{}",
            if hard { "reset" } else { "reboot" }
        ),
        Some(json!({})),
    )
    .await?;
    Ok(())
}

pub async fn cloud_rescue(api: &Api, id: i64, ssh_keys: &[String]) -> anyhow::Result<String> {
    let r = api
        .call(
            Provider::Cloud,
            "POST",
            &format!("/servers/{id}/actions/enable_rescue"),
            Some(json!({"type": "linux64", "ssh_keys": ssh_keys})),
        )
        .await?;
    api.call(
        Provider::Cloud,
        "POST",
        &format!("/servers/{id}/actions/reset"),
        Some(json!({})),
    )
    .await?;
    Ok(r["root_password"].as_str().unwrap_or("").to_string())
}

// ---- Cloudflare: pools, monitors, load balancers, DNS; Hetzner DNS for the failover domain ------------

pub struct LbPlan {
    pub creates: Vec<String>,
    pub updates: Vec<String>,
    pub deletes: Vec<String>,
}

/// `azctl lb sync`: Cloudflare matches Turso. One pool per block (origins = the block's nodes, health
/// check `/health` every 60 s), one DNS-only load balancer `b<N>.s3.<zone>` per block (TTL 30), one A/AAAA
/// record `n<ID>.s3.<zone>` per node (TTL 1 day), and the same node records on the failover domain at
/// Hetzner DNS when `failover_zone_id` is set. Decommissioned nodes and blocks are removed.
pub async fn lb_sync(api: &Api, ctl: &Ctl, yes: bool) -> anyhow::Result<LbPlan> {
    let zone = secrets::provider(&api.cfg, &api.env, "cloudflare", "zone_id")
        .or_else(|| {
            api.cfg
                .envs
                .get(&api.env)
                .and_then(|e| e.cloudflare_zone.clone())
        })
        .unwrap_or_else(|| "zone".into());
    let account = secrets::provider(&api.cfg, &api.env, "cloudflare", "account_id")
        .unwrap_or_else(|| "account".into());
    let domain = api.cfg.domain(&api.env);
    let blocks = ctl.blocks().await?;
    let nodes = ctl.nodes(None).await?;
    let mut plan = LbPlan {
        creates: vec![],
        updates: vec![],
        deletes: vec![],
    };
    let monitors = api
        .call(
            Provider::Cloudflare,
            "GET",
            &format!("/accounts/{account}/load_balancers/monitors"),
            None,
        )
        .await?;
    let monitor_id = match monitors["result"]
        .as_array()
        .and_then(|a| a.iter().find(|m| m["description"] == "azlin /health"))
    {
        Some(m) => m["id"].as_str().unwrap_or("").to_string(),
        None => {
            plan.creates.push("monitor azlin /health".into());
            let r = api.call(Provider::Cloudflare, "POST", &format!("/accounts/{account}/load_balancers/monitors"), Some(json!({"type": "https", "description": "azlin /health", "method": "GET", "path": "/health", "interval": 60, "retries": 2, "timeout": 5, "expected_codes": "200"}))).await?;
            r["result"]["id"].as_str().unwrap_or("new").to_string()
        }
    };
    let pools = api
        .call(
            Provider::Cloudflare,
            "GET",
            &format!("/accounts/{account}/load_balancers/pools"),
            None,
        )
        .await?;
    let existing_pools: Vec<Value> = pools["result"].as_array().cloned().unwrap_or_default();
    let records = api
        .call(
            Provider::Cloudflare,
            "GET",
            &format!("/zones/{zone}/dns_records?per_page=500"),
            None,
        )
        .await?;
    let existing_records: Vec<Value> = records["result"].as_array().cloned().unwrap_or_default();
    let lbs = api
        .call(
            Provider::Cloudflare,
            "GET",
            &format!("/zones/{zone}/load_balancers"),
            None,
        )
        .await?;
    let existing_lbs: Vec<Value> = lbs["result"].as_array().cloned().unwrap_or_default();
    let mut wanted_pools = Vec::new();
    let mut wanted_records: BTreeMap<String, (String, String)> = BTreeMap::new(); // name -> (type, content)
    for b in &blocks {
        let bnodes: Vec<_> = nodes.iter().filter(|n| n.block_id == b.id).collect();
        let origins: Vec<Value> = bnodes
            .iter()
            .filter_map(|n| {
                n.ipv4
                    .clone()
                    .map(|ip| json!({"name": n.name, "address": ip, "enabled": true}))
            })
            .collect();
        let pool_name = format!("azlin-{}-{}", api.env, b.name);
        wanted_pools.push(pool_name.clone());
        let body = json!({"name": pool_name, "origins": origins, "monitor": monitor_id, "enabled": true, "minimum_origins": 1, "description": format!("block {}", b.name)});
        match existing_pools.iter().find(|p| p["name"] == pool_name) {
            Some(p) if p["origins"] != body["origins"] => {
                plan.updates.push(format!("pool {pool_name}"));
                api.call(
                    Provider::Cloudflare,
                    "PUT",
                    &format!(
                        "/accounts/{account}/load_balancers/pools/{}",
                        p["id"].as_str().unwrap_or("")
                    ),
                    Some(body),
                )
                .await?;
            }
            Some(_) => {}
            None => {
                plan.creates.push(format!("pool {pool_name}"));
                let r = api
                    .call(
                        Provider::Cloudflare,
                        "POST",
                        &format!("/accounts/{account}/load_balancers/pools"),
                        Some(body),
                    )
                    .await?;
                let pool_id = r["result"]["id"].as_str().unwrap_or("new").to_string();
                let lb_name = format!("{}.{domain}", b.name);
                if !existing_lbs.iter().any(|l| l["name"] == lb_name) {
                    plan.creates.push(format!("load balancer {lb_name}"));
                    api.call(Provider::Cloudflare, "POST", &format!("/zones/{zone}/load_balancers"), Some(json!({"name": lb_name, "default_pools": [pool_id], "fallback_pool": pool_id, "proxied": false, "ttl": 30, "steering_policy": "random"}))).await?;
                }
            }
        }
        for n in &bnodes {
            if let Some(ip) = &n.ipv4 {
                wanted_records.insert(format!("{}.{domain}", n.name), ("A".into(), ip.clone()));
            }
            if let Some(ip6) = &n.ipv6 {
                wanted_records.insert(format!("{}.{domain}", n.name), ("AAAA".into(), ip6.clone()));
            }
        }
    }
    for (name, (typ, content)) in &wanted_records {
        match existing_records
            .iter()
            .find(|r| r["name"] == *name && r["type"] == *typ)
        {
            Some(r) if r["content"] != *content => {
                plan.updates.push(format!("{typ} {name} -> {content}"));
                api.call(Provider::Cloudflare, "PUT", &format!("/zones/{zone}/dns_records/{}", r["id"].as_str().unwrap_or("")), Some(json!({"type": typ, "name": name, "content": content, "ttl": 86400, "proxied": false}))).await?;
            }
            Some(_) => {}
            None => {
                plan.creates.push(format!("{typ} {name} -> {content}"));
                api.call(Provider::Cloudflare, "POST", &format!("/zones/{zone}/dns_records"), Some(json!({"type": typ, "name": name, "content": content, "ttl": 86400, "proxied": false}))).await?;
            }
        }
    }
    // decommissioned: records and pools of nodes/blocks that no longer exist
    for r in existing_records.iter().filter(|r| {
        r["name"]
            .as_str()
            .map(|n| {
                n.ends_with(&format!(".{domain}"))
                    && n.starts_with('n')
                    && !wanted_records.contains_key(n)
            })
            .unwrap_or(false)
    }) {
        let name = r["name"].as_str().unwrap_or("").to_string();
        if confirm(
            &format!("delete DNS record {name} (node no longer in Turso)?"),
            yes,
        )? {
            plan.deletes.push(format!("record {name}"));
            api.call(
                Provider::Cloudflare,
                "DELETE",
                &format!(
                    "/zones/{zone}/dns_records/{}",
                    r["id"].as_str().unwrap_or("")
                ),
                None,
            )
            .await?;
        }
    }
    for p in existing_pools.iter().filter(|p| {
        p["name"]
            .as_str()
            .map(|n| {
                n.starts_with(&format!("azlin-{}-", api.env))
                    && !wanted_pools.iter().any(|w| w == n)
            })
            .unwrap_or(false)
    }) {
        let name = p["name"].as_str().unwrap_or("").to_string();
        if confirm(
            &format!("delete pool {name} (block no longer in Turso)?"),
            yes,
        )? {
            plan.deletes.push(format!("pool {name}"));
            api.call(
                Provider::Cloudflare,
                "DELETE",
                &format!(
                    "/accounts/{account}/load_balancers/pools/{}",
                    p["id"].as_str().unwrap_or("")
                ),
                None,
            )
            .await?;
        }
    }
    // the failover domain at Hetzner DNS (§7.12): node records only, skipped until configured
    if let Some(fz) = secrets::provider(&api.cfg, &api.env, "hetzner", "failover_zone_id")
        .filter(|z| !z.is_empty())
    {
        let fdomain = api
            .cfg
            .envs
            .get(&api.env)
            .and_then(|e| e.failover_domain.clone())
            .unwrap_or_else(|| "azlin-dns-failover.com".into());
        let existing = api
            .call(
                Provider::HetznerDns,
                "GET",
                &format!("/records?zone_id={fz}"),
                None,
            )
            .await?;
        let existing: Vec<Value> = existing["records"].as_array().cloned().unwrap_or_default();
        for (name, (typ, content)) in &wanted_records {
            let short = name.trim_end_matches(&format!(".{domain}")).to_string();
            match existing
                .iter()
                .find(|r| r["name"] == short && r["type"] == *typ)
            {
                Some(r) if r["value"] != *content => {
                    plan.updates
                        .push(format!("failover {typ} {short}.{fdomain}"));
                    api.call(Provider::HetznerDns, "PUT", &format!("/records/{}", r["id"].as_str().unwrap_or("")), Some(json!({"zone_id": fz, "type": typ, "name": short, "value": content, "ttl": 86400}))).await?;
                }
                Some(_) => {}
                None => {
                    plan.creates
                        .push(format!("failover {typ} {short}.{fdomain}"));
                    api.call(Provider::HetznerDns, "POST", "/records", Some(json!({"zone_id": fz, "type": typ, "name": short, "value": content, "ttl": 86400}))).await?;
                }
            }
        }
    } else {
        println!(
            "failover domain: not configured ({}/hetzner.failover_zone_id empty); skipped (§7.12)",
            api.env
        );
    }
    Ok(plan)
}

/// `azctl dns rdns`: PTR records for every node IP (Robot for dedicated servers; Cloud servers carry
/// theirs in the server object).
pub async fn rdns(api: &Api, ctl: &Ctl) -> anyhow::Result<u32> {
    let domain = api.cfg.domain(&api.env);
    let mut n = 0;
    for node in ctl.nodes(None).await? {
        if let Some(ip) = &node.ipv4 {
            rdns_set(api, ip, &format!("{}.{domain}", node.name)).await?;
            n += 1;
        }
        if let Some(ip6) = &node.ipv6 {
            rdns_set(api, ip6, &format!("{}.{domain}", node.name)).await?;
            n += 1;
        }
    }
    Ok(n)
}

/// `azctl hetzner status`: Robot's and Cloud's view next to ours.
pub async fn status(api: &Api, ctl: &Ctl) -> anyhow::Result<String> {
    let mut out = String::new();
    let nodes = ctl.nodes(None).await?;
    if let Ok(servers) = robot_servers(api).await {
        out.push_str("dedicated (Robot):\n");
        for s in servers {
            let ip = s["server_ip"].as_str().unwrap_or("");
            let ours = nodes
                .iter()
                .find(|n| n.ipv4.as_deref() == Some(ip))
                .map(|n| n.name.clone())
                .unwrap_or_else(|| "-".into());
            out.push_str(&format!(
                "  #{:<8} {:<16} {:<14} {:<8} status {:<10} cancelled {}  ours: {ours}\n",
                s["server_number"],
                ip,
                s["product"].as_str().unwrap_or(""),
                s["dc"].as_str().unwrap_or(""),
                s["status"].as_str().unwrap_or(""),
                s["cancelled"]
            ));
        }
    }
    if let Ok(servers) = cloud_servers(api).await {
        out.push_str("cloud:\n");
        for s in servers {
            let ip = s["public_net"]["ipv4"]["ip"].as_str().unwrap_or("");
            let ours = nodes
                .iter()
                .find(|n| n.ipv4.as_deref() == Some(ip))
                .map(|n| n.name.clone())
                .unwrap_or_else(|| "-".into());
            out.push_str(&format!(
                "  #{:<8} {:<16} {:<14} {:<8} status {:<10}  ours: {ours}\n",
                s["id"],
                ip,
                s["server_type"]["name"].as_str().unwrap_or(""),
                s["datacenter"]["location"]["name"].as_str().unwrap_or(""),
                s["status"].as_str().unwrap_or("")
            ));
        }
    }
    let calls = api.calls();
    out.push_str(&format!("({} API calls)\n", calls.len()));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOCK: &str = "http://127.0.0.1:8099";

    #[test]
    fn a_named_stand_in_server_takes_the_calls_even_in_the_dev_environment() {
        assert_eq!(
            pick_transport(None, Some(format!("{MOCK}/")), false, true),
            Pick::Mock(MOCK.to_string())
        );
        assert_eq!(
            pick_transport(None, Some(MOCK.to_string()), false, false),
            Pick::Mock(MOCK.to_string())
        );
        assert_eq!(
            pick_transport(None, Some(MOCK.to_string()), true, false),
            Pick::DryRun,
            "--dry-run still sends nothing"
        );
        assert_eq!(
            pick_transport(Some("fx".into()), Some(MOCK.to_string()), false, false),
            Pick::Fixtures(PathBuf::from("fx")),
            "recorded fixtures win"
        );
        assert_eq!(
            pick_transport(None, Some("  ".into()), false, true),
            Pick::DryRun
        );
        assert_eq!(pick_transport(None, None, false, false), Pick::Live);
    }

    #[test]
    fn a_stand_in_server_is_asked_under_the_providers_fixture_folder() {
        assert_eq!(
            call_url(Provider::Robot, Some(MOCK), "/order/server/product"),
            "http://127.0.0.1:8099/hetzner-robot/order/server/product"
        );
        assert_eq!(
            call_url(Provider::Cloudflare, Some(MOCK), "/zones/z/dns_records"),
            "http://127.0.0.1:8099/cloudflare/zones/z/dns_records"
        );
        assert_eq!(
            call_url(Provider::Cloud, None, "/servers"),
            "https://api.hetzner.cloud/v1/servers"
        );
    }
}
