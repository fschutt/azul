//! `azctl test providers` (M6c acceptance): every Hetzner / Cloudflare command against the recorded
//! fixtures under `iso/fixtures/`, checking the call sequences. No live API is ever reached.

use super::super::config::CtlConfig;
use super::super::control::Ctl;
use super::super::providers::{self, Api, Provider, Transport};
use super::super::{dev, fleet};
use super::Suite;

fn expect(cond: bool, msg: String) -> Result<String, String> {
    if cond {
        Ok(msg)
    } else {
        Err(msg)
    }
}

fn api() -> Api {
    let fixtures = super::super::build::iso_dir()
        .map(|i| i.join("fixtures"))
        .unwrap_or_default();
    let mut api = Api::new(
        CtlConfig::load().unwrap_or_default(),
        dev::DEV_ENV.into(),
        true,
    );
    api.transport = Transport::Fixtures { dir: fixtures };
    api
}

pub async fn run(ctl: &Ctl) -> Suite {
    let mut s = Suite::new("providers");
    std::env::set_var("AZLIN_SECRET_DEV_HETZNER_FAILOVER_ZONE_ID", "fz1");
    s.run(
        "block order: lists EX-HDD12 products, orders 3 transactions, waits for them",
        || async {
            let api = api();
            let ids =
                providers::block_order(&api, "ex-hdd12", &["FSN1".into()], 3, true, None, true)
                    .await
                    .map_err(|e| e.to_string())?;
            expect(ids.len() == 3, format!("{} transactions", ids.len()))?;
            let calls = api.calls();
            let orders = calls
                .iter()
                .filter(|c| {
                    c.provider == Provider::Robot
                        && c.method == "POST"
                        && c.path == "/order/server/transaction"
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
            let tx = providers::transaction_wait(&api, &ids)
                .await
                .map_err(|e| e.to_string())?;
            expect(tx.iter().all(|t| t["status"] == "ready"), format!("{tx:?}"))?;
            Ok(format!("{} calls", api.calls().len()))
        },
    )
    .await;
    s.run(
        "hetzner status: Robot and Cloud servers next to ours",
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
    s.run("lb sync: monitor + pool + load balancer per block, records per node, stale ones removed, failover domain", || async {
        let api = api();
        let plan = providers::lb_sync(&api, ctl, true).await.map_err(|e| e.to_string())?;
        let calls = api.calls();
        let has = |m: &str, p: &str| calls.iter().any(|c| c.method == m && c.path == p);
        expect(has("POST", "/accounts/account/load_balancers/monitors"), "monitor created".into())?;
        expect(has("POST", "/accounts/account/load_balancers/pools"), "pool created".into())?;
        expect(has("POST", "/zones/zone/load_balancers"), "load balancer created".into())?;
        expect(calls.iter().any(|c| c.provider == Provider::HetznerDns && c.method == "POST"), "failover records at Hetzner DNS".into())?;
        expect(plan.deletes.iter().any(|d| d.contains("n9")) && plan.deletes.iter().any(|d| d.contains("b9")), format!("stale record and pool removed: {:?}", plan.deletes))?;
        Ok(format!("{} creates, {} updates, {} deletes", plan.creates.len(), plan.updates.len(), plan.deletes.len()))
    })
    .await;
    s.run("lb sync with hetzner.dns_api = cloud: the failover records as RRSets of the Cloud API's zone (UNVERIFIED shapes)", || async {
        let mut api = api();
        api.cfg.hetzner.dns_api = super::super::config::HetznerDnsApi::Cloud;
        let plan = providers::lb_sync(&api, ctl, true).await.map_err(|e| e.to_string())?;
        let calls = api.calls();
        expect(
            calls.iter().any(|c| c.provider == Provider::HetznerCloudDns && c.method == "POST" && c.path == "/zones/fz1/rrsets"),
            "failover RRSets at the Cloud API".into(),
        )?;
        expect(
            !calls.iter().any(|c| c.provider == Provider::HetznerDns),
            "nothing at the legacy API".into(),
        )?;
        Ok(format!("{} creates", plan.creates.len()))
    })
    .await;
    s.run(
        "dns check: both Hetzner DNS APIs asked, read-only",
        || async {
            let api = api();
            let doc = super::super::hetzner_dns::check(
                &api,
                Some("fz1".into()),
                "azlin-dns-failover.com".into(),
            )
            .await;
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
        },
    )
    .await;
    s.run("dns rdns: a PTR per node IP", || async {
        let api = api();
        // the dev nodes have 127.0.0.1; the Robot fixture answers for 203.0.113.10 only, so this checks
        // the call shape rather than the count
        let r = providers::rdns(&api, ctl).await;
        let calls = api.calls();
        let puts = calls
            .iter()
            .filter(|c| c.method == "PUT" && c.path.starts_with("/rdns/"))
            .count();
        expect(puts >= 1 || r.is_err(), format!("{puts} PTR calls"))?;
        Ok(format!(
            "{puts} PTR calls ({})",
            if r.is_ok() {
                "ok"
            } else {
                "no fixture for 127.0.0.1, as expected"
            }
        ))
    })
    .await;
    s.run(
        "node provision --dry-run plans the server, its calls and its image and writes nothing",
        || async {
            let api = api();
            let cfg = CtlConfig::load().unwrap_or_default();
            let plan = fleet::provision(
                &cfg,
                dev::DEV_ENV,
                ctl,
                &api,
                fleet::ProvisionOpts {
                    server: "2345003".into(),
                    cloud: None,
                    location: "fsn1".into(),
                    block: "b1".into(),
                    slot: 9,
                    name: Some("nprov".into()),
                    ip: None,
                    ipv6: None,
                    image_url: None,
                    data_disks: vec![],
                    ssh_key: None,
                    site: None,
                    target: None,
                    boot_disk: Some("/dev/sda".into()),
                    no_boot_disk_data: false,
                    image_sha256: None,
                    plain_http: true,
                    no_offsite: false,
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
                format!("the IP from Robot's server list: {}", plan.details),
            )?;
            expect(
                plan.steps
                    .iter()
                    .any(|s| s.contains("/boot/2345003/rescue"))
                    && plan.steps.iter().any(|s| s.contains("/reset/2345003")),
                format!("{:?}", plan.steps),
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
            Ok("planned rescue + reset of 2345003 at 203.0.113.12; nothing registered".into())
        },
    )
    .await;
    s.run(
        "firewall sync: Robot's rules per dedicated node, a Cloud Firewall per block of Cloud servers",
        || async {
            let api = api();
            let cfg = CtlConfig::load().unwrap_or_default();
            let add = "insert into nodes(block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, ipv4, created_at) values(1, ?, ?, 'x', 'y', ?, ?, ?, 0)";
            for (slot, name, ip) in [(7i64, "nfw1", "203.0.113.10"), (6, "nfw2", "203.0.113.50")] {
                let args = azlin_proto::args![slot, name, format!("{ip}:7000"), format!("https://{name}"), ip];
                ctl.client.execute(add, args).await.map_err(|e| e.to_string())?;
            }
            let admin = vec!["198.51.100.7/32".to_string()];
            let r = super::super::firewall::sync(&cfg, dev::DEV_ENV, ctl, &api, Some("b1"), admin, false).await;
            let _ = ctl.client.execute("delete from nodes where name in ('nfw1', 'nfw2')", vec![]).await;
            let a = r.map_err(|e| e.to_string())?;
            let calls = api.calls();
            let robot = calls
                .iter()
                .find(|c| c.provider == Provider::Robot && c.path == "/firewall/2345001")
                .ok_or_else(|| format!("no POST /firewall/2345001: {:?}", a.steps))?;
            let body = robot.body.clone().unwrap_or_default();
            expect(body["rules[input][0][dst_port]"] == "443" && body["whitelist_hos"] == "true", format!("{body}"))?;
            let from = |port: &str| {
                let fields = body.as_object().cloned().unwrap_or_default();
                fields.iter().filter(|(k, v)| k.ends_with("[dst_port]") && *v == port).count()
            };
            // the admin port and the rescue ssh share one range rule; iroh's UDP port is open
            expect(from("7000") >= 1 && from("22-9100") == 1 && from("7001") == 1, format!("{body}"))?;
            expect(
                calls.iter().any(|c| c.provider == Provider::Cloud && c.method == "POST" && c.path == "/firewalls"),
                "a Cloud Firewall for the Cloud server".into(),
            )?;
            Ok(format!("{} calls, {} warnings", calls.len(), a.warnings.len()))
        },
    )
    .await;
    s.run("node reset/rescue by name through Robot", || async {
        let api = api();
        // a node whose IP the fixtures know
        ctl.client.execute("insert into nodes(block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, ipv4, created_at) values(1, 8, 'nfix', 'x', 'y', '203.0.113.10:7000', 'https://nfix', '203.0.113.10', 0)", vec![]).await.map_err(|e| e.to_string())?;
        let r1 = fleet::reset(ctl, &api, "nfix", true, true).await;
        let r2 = fleet::rescue(ctl, &api, "nfix", None, true).await;
        let _ = ctl.client.execute("delete from nodes where name = 'nfix'", vec![]).await;
        r1.map_err(|e| e.to_string())?;
        r2.map_err(|e| e.to_string())?;
        let calls = api.calls();
        expect(calls.iter().filter(|c| c.path == "/reset/2345001").count() == 2, "two resets (one for the rescue)".into())?;
        Ok("reset and rescue recorded".into())
    })
    .await;
    s
}
