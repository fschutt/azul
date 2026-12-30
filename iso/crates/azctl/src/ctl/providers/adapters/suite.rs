//! `azctl test providers` (M6c acceptance): every command that calls a provider's API, against
//! the recorded answers of the adapters here (`iso/fixtures/<type id>*/`) and Cloudflare's,
//! checking the call sequences. The dev environment gets one provider of each type with an API
//! for the run (`dedicated`, `cloud`, `dns`), in memory. No live API is ever reached.

use std::collections::BTreeMap;

use crate::ctl::config::CtlConfig;
use crate::ctl::control::Ctl;
use crate::ctl::providers::{self, configured, Api, Capability, ProviderConfig, Transport};
use crate::ctl::testing::Suite;
use crate::ctl::{dev, fleet};

fn expect(cond: bool, msg: String) -> Result<String, String> {
    if cond {
        Ok(msg)
    } else {
        Err(msg)
    }
}

/// The dev environment's providers for the run: the three types with an API.
fn with_providers(mut cfg: CtlConfig, dns_api: &str) -> CtlConfig {
    let e = cfg.envs.entry(dev::DEV_ENV.to_string()).or_default();
    let add = |kind: &str, fields: &[(&str, &str)]| ProviderConfig {
        kind: kind.to_string(),
        fields: fields
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect::<BTreeMap<_, _>>(),
    };
    e.providers.insert(
        "dedicated".into(),
        add(super::hetzner_robot::TYPE.id, &[("user", "suite")]),
    );
    e.providers.insert(
        "cloud".into(),
        add(super::hetzner_cloud::TYPE.id, &[("location", "fsn1")]),
    );
    e.providers.insert(
        "dns".into(),
        add(
            super::hetzner_dns::TYPE.id,
            &[("api", dns_api), ("zone_id", "fz1")],
        ),
    );
    e.failover_dns = None;
    // Cloudflare's ids the recorded answers are filed under (`zones_zone_...`): `lb sync` refuses a
    // zone or an account it was not given (REVIEW28 C2-14), so the suite gives them
    e.cloudflare_zone = Some("zone".into());
    cfg
}

fn api_with(dns_api: &str) -> Api {
    let fixtures = crate::ctl::build::iso_dir()
        .map(|i| i.join("fixtures"))
        .unwrap_or_default();
    let cfg = with_providers(CtlConfig::load().unwrap_or_default(), dns_api);
    crate::ctx::set_var("AZLIN_SECRET_DEV_CLOUDFLARE_ACCOUNT_ID", "account");
    let mut api = Api::new(cfg, dev::DEV_ENV.into(), true);
    api.transport = Transport::Fixtures { dir: fixtures };
    api
}

fn api() -> Api {
    api_with("legacy")
}

const ROBOT: &str = super::hetzner_robot::TYPE.id;
const CLOUD: &str = super::hetzner_cloud::TYPE.id;
const DNS: &str = super::hetzner_dns::TYPE.id;
const CLOUD_DNS: &str = "hetzner-cloud-dns";

pub async fn run(ctl: &Ctl) -> Suite {
    let mut s = Suite::new("providers");
    s.run_text(
        "block order: lists EX-HDD12 products, orders 3 servers with the 10G uplink",
        || async {
            let api = api();
            let p = configured::pick(&api.cfg, &api.env, Some("dedicated"), Capability::Order)
                .map_err(|e| e.to_string())?;
            let tx = providers::block_order_tx(
                &api,
                &p,
                "ex-hdd12",
                &["FSN1".into()],
                3,
                true,
                None,
                true,
            )
            .await
            .map_err(|e| e.to_string())?;
            expect(tx.len() == 3, format!("{} orders", tx.len()))?;
            let calls = api.calls();
            let orders = calls
                .iter()
                .filter(|c| {
                    c.dir == ROBOT && c.method == "POST" && c.path == "/order/server/transaction"
                })
                .count();
            expect(orders == 3, format!("{orders} order calls"))?;
            let with_uplink = calls
                .iter()
                .filter(|c| c.path == "/order/server/transaction")
                .all(|c| {
                    c.body
                        .as_ref()
                        .map(|b| {
                            b["addon"]
                                .as_array()
                                .map(|a| a.iter().any(|x| x == "10G_uplink"))
                                .unwrap_or(false)
                        })
                        .unwrap_or(false)
                });
            expect(
                with_uplink,
                "the 10G uplink add-on is on every order".into(),
            )?;
            Ok(format!("{} calls", api.calls().len()))
        },
    )
    .await;
    s.run_text(
        "providers status: the dedicated and the cloud servers next to ours",
        || async {
            let api = api();
            let text = providers::status(&api, ctl)
                .await
                .map_err(|e| e.to_string())?;
            expect(
                text.contains("203.0.113.10") && text.contains("cx22"),
                text.clone(),
            )?;
            Ok(format!("{} lines", text.lines().count()))
        },
    )
    .await;
    s.run_text("lb sync: monitor + pool + load balancer per block, records per node, stale ones removed, failover domain", || async {
        let api = api();
        let plan = providers::lb_sync(&api, ctl, true).await.map_err(|e| e.to_string())?;
        let calls = api.calls();
        let has = |m: &str, p: &str| calls.iter().any(|c| c.method == m && c.path == p);
        expect(has("POST", "/accounts/account/load_balancers/monitors"), "monitor created".into())?;
        expect(has("POST", "/accounts/account/load_balancers/pools"), "pool created".into())?;
        expect(has("POST", "/zones/zone/load_balancers"), "load balancer created".into())?;
        expect(calls.iter().any(|c| c.dir == DNS && c.method == "POST"), "failover records at the DNS provider".into())?;
        expect(plan.deletes.iter().any(|d| d.contains("n9")) && plan.deletes.iter().any(|d| d.contains("b9")), format!("stale record and pool removed: {:?}", plan.deletes))?;
        Ok(format!("{} creates, {} updates, {} deletes", plan.creates.len(), plan.updates.len(), plan.deletes.len()))
    })
    .await;
    s.run_text("lb sync with api = cloud: the failover records as RRSets of the Cloud API's zone (UNVERIFIED shapes)", || async {
        let api = api_with("cloud");
        let plan = providers::lb_sync(&api, ctl, true).await.map_err(|e| e.to_string())?;
        let calls = api.calls();
        expect(
            calls.iter().any(|c| c.dir == CLOUD_DNS && c.method == "POST" && c.path == "/zones/fz1/rrsets"),
            "failover RRSets at the Cloud API".into(),
        )?;
        expect(
            !calls.iter().any(|c| c.dir == DNS),
            "nothing at the legacy API".into(),
        )?;
        Ok(format!("{} creates", plan.creates.len()))
    })
    .await;
    s.run_text("dns check: both DNS APIs asked, read-only", || async {
        let api = api();
        let p = configured::named(&api.cfg, &api.env, "dns").map_err(|e| e.to_string())?;
        let doc = super::hetzner_dns::check(&api, &p, Some("fz1"), "azlin-dns-failover.com").await;
        let calls = api.calls();
        expect(
            calls.iter().all(|c| c.method == "GET"),
            format!("read-only: {calls:?}"),
        )?;
        expect(
            doc.apis.len() == 2,
            format!("{} APIs asked", doc.apis.len()),
        )?;
        Ok(doc.advice)
    })
    .await;
    s.run_text(
        "dns rdns: a PTR per node IP at the server's provider",
        || async {
            let api = api();
            // a node whose IP the fixtures know; the dev nodes' 127.0.0.1 is no provider's
            let added = add_server(ctl, 8, "nptr", "203.0.113.10")
                .await
                .map_err(|e| e.to_string())?;
            let r = providers::rdns(&api, ctl).await;
            drop_server(ctl, added).await.map_err(|e| e.to_string())?;
            let n = r.map_err(|e| e.to_string())?;
            let calls = api.calls();
            expect(
                calls
                    .iter()
                    .any(|c| c.dir == ROBOT && c.method == "PUT" && c.path == "/rdns/203.0.113.10"),
                format!(
                    "{n} PTR records: {:?}",
                    calls
                        .iter()
                        .map(|c| format!("{} {}", c.method, c.path))
                        .collect::<Vec<_>>()
                ),
            )?;
            Ok(format!("{n} PTR records"))
        },
    )
    .await;
    s.run_text(
        "node provision --dry-run plans the server, its calls and its image and writes nothing",
        || async {
            let api = api();
            let cfg = api.cfg.clone();
            let plan = fleet::provision(
                &cfg,
                dev::DEV_ENV,
                ctl,
                &api,
                fleet::ProvisionOpts {
                    server: "2345003".into(),
                    provider: Some("dedicated".into()),
                    create: None,
                    location: None,
                    block: "b1".into(),
                    // a slot of b1's 2+1 layout (RC11, d242ccec: a slot past it is refused before
                    // any plan); n3 holds it, which the plan names as a refusal
                    slot: 2,
                    name: Some("nprov".into()),
                    ip: None,
                    ipv6: None,
                    data_disks: vec![],
                    ssh_key: None,
                    host_key: None,
                    site: None,
                    // a plan names the image, which is the hardware profile's (bdd0534c: never
                    // guessed); a server without a site is given it here
                    profile: Some("kvm-x86-v3-virtio".into()),
                    boot_disk: Some("/dev/sda".into()),
                    no_boot_disk_data: false,
                    meta_disk: None,
                    plain_http: true,
                    no_offsite: false,
                    wipe_labelled: false,
                    dry_run: true,
                    yes: false,
                    replacing: None,
                },
            )
            .await
            .map_err(|e| e.to_string())?;
            expect(plan.dry_run && !plan.done, format!("{plan:?}"))?;
            expect(
                plan.details["server"]["ip"] == "203.0.113.12",
                format!("the IP from the provider's server list: {}", plan.details),
            )?;
            expect(
                plan.steps
                    .iter()
                    .any(|s| s.contains("rescue system") && s.contains("2345003")),
                format!("{:?}", plan.steps),
            )?;
            expect(
                plan.details["refuses"].as_array().is_some_and(|r| {
                    r.iter().any(|x| {
                        x.as_str()
                            .is_some_and(|x| x.contains("slot 2 of b1 is taken"))
                    })
                }),
                format!("the taken slot is a refusal: {}", plan.details["refuses"]),
            )?;
            expect(
                ctl.node_by_name("nprov").await.is_err(),
                "a plan registers no node".into(),
            )?;
            let calls = api.calls();
            expect(
                calls.iter().all(|c| c.method == "GET"),
                format!(
                    "a plan only reads: {:?}",
                    calls
                        .iter()
                        .map(|c| format!("{} {}", c.method, c.path))
                        .collect::<Vec<_>>()
                ),
            )?;
            Ok("planned the rescue system of 2345003 at 203.0.113.12; nothing registered".into())
        },
    )
    .await;
    s.run_text(
        "firewall sync: rules per dedicated node, a firewall per block of cloud servers",
        || async {
            let api = api();
            let cfg = api.cfg.clone();
            let mut added = Vec::new();
            for (slot, name, ip) in [(7u32, "nfw1", "203.0.113.10"), (6, "nfw2", "203.0.113.50")] {
                added.push(
                    add_server(ctl, slot, name, ip)
                        .await
                        .map_err(|e| e.to_string())?,
                );
            }
            let admin = vec!["198.51.100.7/32".to_string()];
            let r =
                crate::ctl::firewall::sync(&cfg, dev::DEV_ENV, ctl, &api, Some("b1"), admin, false)
                    .await;
            for id in added {
                drop_server(ctl, id).await.map_err(|e| e.to_string())?;
            }
            let a = r.map_err(|e| e.to_string())?;
            let calls = api.calls();
            let robot = calls
                .iter()
                .find(|c| c.dir == ROBOT && c.path == "/firewall/2345001")
                .ok_or_else(|| format!("no POST /firewall/2345001: {:?}", a.steps))?;
            let body = robot.body.clone().unwrap_or_default();
            expect(
                body["rules[input][0][dst_port]"] == "443" && body["whitelist_hos"] == "true",
                format!("{body}"),
            )?;
            let from = |port: &str| {
                let fields = body.as_object().cloned().unwrap_or_default();
                fields
                    .iter()
                    .filter(|(k, v)| k.ends_with("[dst_port]") && *v == port)
                    .count()
            };
            // the admin port and the rescue ssh share one range rule; the UDP ports of iroh and azlin/1 are open
            expect(
                from("7000") >= 1
                    && from("22-9100") == 1
                    && from("7001") == 1
                    && from("12611") == 1,
                format!("{body}"),
            )?;
            expect(
                calls
                    .iter()
                    .any(|c| c.dir == CLOUD && c.method == "POST" && c.path == "/firewalls"),
                "a Cloud Firewall for the cloud server".into(),
            )?;
            Ok(format!(
                "{} calls, {} warnings",
                calls.len(),
                a.warnings.len()
            ))
        },
    )
    .await;
    s.run_text(
        "node reset/rescue by name at the server's provider",
        || async {
            let api = api();
            // a node whose IP the fixtures know
            let added = add_server(ctl, 8, "nfix", "203.0.113.10")
                .await
                .map_err(|e| e.to_string())?;
            let r1 = fleet::reset(ctl, &api, "nfix", true, false, true).await;
            let r2 = fleet::rescue(ctl, &api, "nfix", None, false, true).await;
            drop_server(ctl, added).await.map_err(|e| e.to_string())?;
            r1.map_err(|e| e.to_string())?;
            r2.map_err(|e| e.to_string())?;
            let calls = api.calls();
            expect(
                calls
                    .iter()
                    .filter(|c| c.dir == ROBOT && c.path == "/reset/2345001")
                    .count()
                    == 2,
                "two resets (one for the rescue)".into(),
            )?;
            Ok("reset and rescue recorded".into())
        },
    )
    .await;
    s
}

/// A server at the address `ip` in the local cluster `b1`, whose row is signed as `azctl` signs it.
/// The recorded answers of the providers name this address.
async fn add_server(ctl: &Ctl, slot: u32, name: &str, ip: &str) -> anyhow::Result<i64> {
    let node = azlin_proto::control::Node {
        id: ctl.next_node_id().await?,
        block_id: 1,
        slot,
        name: name.to_string(),
        sign_pubkey: "x".to_string(),
        mesh_id: String::new(),
        box_pubkey: "y".to_string(),
        cluster_addr: format!("{ip}:7000"),
        public_url: format!("https://{name}"),
        desired_release: None,
        created_at: 0,
        ipv4: Some(ip.to_string()),
        ipv6: None,
        site: None,
        profile: None,
        datacenter: None,
    };
    let insert = azlin_proto::rowsig::node_insert(&ctl.token_master()?, &node, 1);
    ctl.client.transaction(&[insert]).await?;
    Ok(node.id)
}

/// Takes the server that [`add_server`] added away again.
async fn drop_server(ctl: &Ctl, id: i64) -> anyhow::Result<()> {
    ctl.client
        .transaction(&crate::ctl::fleet::remove_node_stmts(id))
        .await?;
    ctl.seen.change(|seen| seen.remove(id)).await
}
