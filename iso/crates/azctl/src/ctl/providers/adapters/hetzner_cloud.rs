//! The provider type `hetzner-cloud`: virtual servers at Hetzner Cloud (`api.hetzner.cloud/v1`, a
//! project's API token). Servers are created (`POST /servers`), booted into the rescue system and
//! reset; a block's servers share one stateful Cloud Firewall (`azlin-<env>-<block>`); their
//! prices come from the server list or finance.toml's `cloud_types`. Recorded answers:
//! `iso/fixtures/hetzner-cloud/`.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::ctl::firewall::{cidr, Inputs};
use crate::ctl::providers::adapter::{
    unsupported, Adapter, FirewallChange, FirewallNode, RentedServer, Rescue, ServerCost,
    ServerKind,
};
use crate::ctl::providers::configured::{secrets_file, Configured};
use crate::ctl::providers::schema::{Capability, FieldSpec, ProviderType};
use crate::ctl::providers::{Api, Auth, Credential, Endpoint};

/// The type: id, label, capabilities, fields.
pub const TYPE: ProviderType = ProviderType {
    id: "hetzner-cloud",
    label: "Hetzner Cloud (virtual servers)",
    help: "Virtual servers at Hetzner Cloud: azctl creates them (`node provision --create`, \
           `overflow up`), boots them into the rescue system, resets them and keeps a Cloud \
           Firewall in front of each block's servers, through a project's API token.",
    capabilities: &[
        Capability::Servers,
        Capability::Create,
        Capability::Firewall,
        Capability::Costs,
    ],
    fields: &[
        FieldSpec::secret(
            "token",
            "API token",
            "A read and write API token of the Cloud project (Console > the project > Security > \
             API tokens); stored encrypted.",
        ),
        FieldSpec::text(
            "location",
            "Location",
            "Where new servers go unless a command names another: fsn1, nbg1, hel1, ash, hil or \
             sin.",
        )
        .optional(),
        FieldSpec::text(
            "server_type",
            "Server type",
            "The type of new servers unless a command names another (cx32, ccx23, ...).",
        )
        .optional(),
        FieldSpec::text(
            "image",
            "First image",
            "The image a new server starts with before its rescue system writes the node's own.",
        )
        .or("ubuntu-24.04"),
    ],
};

/// Its adapter.
pub struct Cloud;

/// The Cloud API with `p`'s token.
fn endpoint(p: &Configured) -> Endpoint {
    Endpoint::new(
        TYPE.id,
        "https://api.hetzner.cloud/v1",
        Auth::Bearer(Credential::Secret {
            file: secrets_file(&p.name),
            key: "token".into(),
        }),
    )
}

/// A server of `GET /servers` (or of a create's answer).
fn server(s: &Value) -> RentedServer {
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    let dc = text(&s["datacenter"]["name"]);
    RentedServer {
        id: s["id"].as_i64().map(|n| n.to_string()).unwrap_or_default(),
        kind: ServerKind::Virtual,
        name: text(&s["name"]),
        ip: text(&s["public_net"]["ipv4"]["ip"]),
        product: text(&s["server_type"]["name"]),
        location: text(&s["datacenter"]["location"]["name"]),
        datacenter: (!dc.is_empty()).then_some(dc),
        status: text(&s["status"]),
        cancelled: false,
    }
}

/// The rules of a block's Cloud Firewall (stateful: no reply rules).
pub fn cloud_rules(i: &Inputs) -> Vec<Value> {
    let anyone = json!(["0.0.0.0/0", "::/0"]);
    let peers: Vec<String> = i.peers.iter().map(|p| cidr(p)).collect();
    let admin: Vec<String> = i.admin_from.iter().map(|p| cidr(p)).collect();
    let tcp = |port: String, from: Value, what: &str| json!({"direction": "in", "protocol": "tcp", "port": port, "source_ips": from, "description": what});
    let mut rules = vec![tcp("443".into(), anyone.clone(), "s3 https")];
    if let Some(p) = i.plain_port {
        rules.push(tcp(p.to_string(), anyone.clone(), "s3 plain, first boot"));
    }
    if !peers.is_empty() {
        rules.push(tcp("7000".into(), json!(peers), "cluster from the block"));
    }
    if !admin.is_empty() {
        rules.push(tcp(
            "9100".into(),
            json!(admin.clone()),
            "admin from the operator",
        ));
        rules.push(tcp(
            "22".into(),
            json!(admin),
            "rescue ssh from the operator",
        ));
    }
    if let Some(p) = i.iroh_port.filter(|p| *p != 0) {
        rules.push(json!({"direction": "in", "protocol": "udp", "port": p.to_string(), "source_ips": anyone.clone(), "description": "s3 over iroh"}));
    }
    rules.push(
        json!({"direction": "in", "protocol": "icmp", "source_ips": anyone, "description": "icmp"}),
    );
    rules
}

/// The name of a block's Cloud Firewall.
fn firewall_name(env: &str, block: &str) -> String {
    format!("azlin-{env}-{block}")
}

/// The block's Cloud Firewall `name`: created with `body`, or its rules and servers replaced.
async fn cloud_firewall(api: &Api, ep: &Endpoint, name: &str, body: &Value) -> anyhow::Result<()> {
    let found = api
        .call(ep, "GET", &format!("/firewalls?name={name}"), None)
        .await?;
    let id = found["firewalls"]
        .as_array()
        .and_then(|f| f.first())
        .and_then(|f| f["id"].as_i64());
    match id {
        None => {
            api.call(ep, "POST", "/firewalls", Some(body.clone()))
                .await?;
        }
        Some(id) => {
            let rules = json!({ "rules": body["rules"] });
            let path = format!("/firewalls/{id}/actions/set_rules");
            api.call(ep, "POST", &path, Some(rules)).await?;
            let apply = json!({ "apply_to": body["apply_to"] });
            let path = format!("/firewalls/{id}/actions/apply_to_resources");
            api.call(ep, "POST", &path, Some(apply)).await?;
        }
    }
    Ok(())
}

/// The cloud servers as costs: each at its type's price in finance.toml (`cloud_types`), else
/// the price the server list names.
pub fn costs_of(servers: &[Value], prices: &BTreeMap<String, i64>) -> Vec<ServerCost> {
    servers
        .iter()
        .map(|s| {
            let kind = s["server_type"]["name"].as_str().unwrap_or("?");
            let name = s["name"].as_str().unwrap_or("?");
            let listed = s["server_type"]["prices"][0]["price_monthly"]["net"].as_str();
            let price = prices
                .get(kind)
                .copied()
                .or_else(|| listed.and_then(euros_to_cents));
            ServerCost {
                name: format!("{name} ({kind})"),
                monthly_cents: price,
                note: price
                    .is_none()
                    .then(|| format!("no price for {kind} in finance.toml")),
            }
        })
        .collect()
}

/// `3.99` as cents.
fn euros_to_cents(s: &str) -> Option<i64> {
    let v: f64 = s.trim().parse().ok()?;
    Some((v * 100.0).round() as i64)
}

#[async_trait::async_trait]
impl Adapter for Cloud {
    async fn servers(&self, api: &Api, p: &Configured) -> anyhow::Result<Vec<RentedServer>> {
        let r = api.call(&endpoint(p), "GET", "/servers", None).await?;
        Ok(r["servers"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[])
            .iter()
            .map(server)
            .collect())
    }

    fn create_spec(
        &self,
        p: &Configured,
        server_type: Option<&str>,
        location: Option<&str>,
    ) -> Result<(String, String), String> {
        let pick = |given: Option<&str>, field: &str, flag: &str| {
            given
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(String::from)
                .or_else(|| p.field(field))
                .ok_or_else(|| {
                    format!(
                        "provider {}: no {field} for a new server ({flag}, or `azctl providers set {} --set {field}=...`)",
                        p.name, p.name
                    )
                })
        };
        Ok((
            pick(server_type, "server_type", "--create <type>")?,
            pick(location, "location", "--location")?,
        ))
    }

    async fn create(
        &self,
        api: &Api,
        p: &Configured,
        name: &str,
        server_type: Option<&str>,
        location: Option<&str>,
    ) -> anyhow::Result<RentedServer> {
        let (kind, at) = self
            .create_spec(p, server_type, location)
            .map_err(|m| crate::ctl::out::err(crate::ctl::out::NOT_CONFIGURED, m))?;
        let image = p.field("image").unwrap_or_else(|| "ubuntu-24.04".into());
        let r = api
            .call(
                &endpoint(p),
                "POST",
                "/servers",
                Some(json!({"name": name, "server_type": kind, "location": at, "image": image, "user_data": "", "start_after_create": true})),
            )
            .await?;
        let mut s = server(&r["server"]);
        if s.id.is_empty() {
            anyhow::bail!("{}: no server id in the answer to the create", p.name);
        }
        if s.product.is_empty() {
            s.product = kind;
        }
        if s.location.is_empty() {
            s.location = at;
        }
        Ok(s)
    }

    async fn rescue(
        &self,
        api: &Api,
        p: &Configured,
        s: &RentedServer,
        ssh_key: Option<&str>,
    ) -> anyhow::Result<Rescue> {
        let ep = endpoint(p);
        let keys: Vec<String> = ssh_key.map(String::from).into_iter().collect();
        let r = api
            .call(
                &ep,
                "POST",
                &format!("/servers/{}/actions/enable_rescue", s.id),
                Some(json!({"type": "linux64", "ssh_keys": keys})),
            )
            .await?;
        api.call(
            &ep,
            "POST",
            &format!("/servers/{}/actions/reset", s.id),
            Some(json!({})),
        )
        .await?;
        // the API names no host keys: the first one the rescue system shows holds for the run
        Ok(Rescue {
            password: r["root_password"].as_str().unwrap_or("").into(),
            host_keys: Vec::new(),
        })
    }

    async fn reset(
        &self,
        api: &Api,
        p: &Configured,
        s: &RentedServer,
        hard: bool,
    ) -> anyhow::Result<()> {
        api.call(
            &endpoint(p),
            "POST",
            &format!(
                "/servers/{}/actions/{}",
                s.id,
                if hard { "reset" } else { "reboot" }
            ),
            Some(json!({})),
        )
        .await?;
        Ok(())
    }

    async fn cancel(
        &self,
        _api: &Api,
        p: &Configured,
        _s: &RentedServer,
        _date: &str,
    ) -> anyhow::Result<()> {
        // a cloud server is deleted, not cancelled: that stays the operator's decision
        Err(unsupported(
            p,
            "cancel a server (delete the virtual server in the provider's console)",
        ))
    }

    async fn costs(
        &self,
        api: &Api,
        p: &Configured,
        prices: &BTreeMap<String, i64>,
    ) -> anyhow::Result<Vec<ServerCost>> {
        let r = api.call(&endpoint(p), "GET", "/servers", None).await?;
        let servers = r["servers"].as_array().cloned().unwrap_or_default();
        Ok(costs_of(&servers, prices))
    }

    fn firewall_plan(
        &self,
        _p: &Configured,
        env: &str,
        block: &str,
        nodes: &[FirewallNode],
        all: &Inputs,
    ) -> Result<Vec<FirewallChange>, String> {
        if nodes.is_empty() {
            return Ok(Vec::new());
        }
        let name = firewall_name(env, block);
        let ids: Vec<i64> = nodes
            .iter()
            .filter_map(|n| n.server.id.parse::<i64>().ok())
            .collect();
        let apply: Vec<Value> = ids
            .iter()
            .map(|id| json!({"type": "server", "server": {"id": id}}))
            .collect();
        Ok(vec![FirewallChange {
            step: format!("Cloud Firewall {name} on servers {ids:?}"),
            warnings: Vec::new(),
            method: "PUT-FIREWALL".into(),
            path: name.clone(),
            body: json!({"name": name, "rules": cloud_rules(all), "apply_to": apply}),
        }])
    }

    async fn firewall_apply(
        &self,
        api: &Api,
        p: &Configured,
        change: &FirewallChange,
    ) -> anyhow::Result<()> {
        cloud_firewall(api, &endpoint(p), &change.path, &change.body).await
    }

    async fn firewall_state(
        &self,
        api: &Api,
        p: &Configured,
        env: &str,
        block: &str,
        s: &RentedServer,
    ) -> (String, Option<bool>) {
        let name = firewall_name(env, block);
        let probe = api
            .probe(&endpoint(p), &format!("/firewalls?name={name}"))
            .await;
        if probe.status != Some(200) {
            return ("unknown".to_string(), None);
        }
        let id = s.id.parse::<i64>().ok();
        let applied = probe.body["firewalls"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[])
            .iter()
            .flat_map(|f| f["applied_to"].as_array().cloned().unwrap_or_default())
            .any(|a| id.is_some() && a["server"]["id"].as_i64() == id);
        (
            if applied { "applied" } else { "not applied" }.to_string(),
            Some(applied),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs() -> Inputs {
        Inputs {
            peers: vec!["203.0.113.11".into(), "203.0.113.12".into()],
            admin_from: vec!["198.51.100.7/32".into()],
            plain_port: None,
            iroh_port: Some(7001),
        }
    }

    #[test]
    fn a_cloud_firewall_is_stateful_and_opens_the_same_ports() {
        let rules = cloud_rules(&inputs());
        let port = |p: &str| -> Vec<Value> {
            rules
                .iter()
                .filter(|r| r["port"] == p)
                .map(|r| r["source_ips"].clone())
                .collect()
        };
        assert_eq!(port("443"), vec![json!(["0.0.0.0/0", "::/0"])]);
        assert_eq!(
            port("7000"),
            vec![json!(["203.0.113.11/32", "203.0.113.12/32"])]
        );
        assert_eq!(port("9100"), vec![json!(["198.51.100.7/32"])]);
        let iroh: Vec<&Value> = rules.iter().filter(|r| r["port"] == "7001").collect();
        assert_eq!(iroh.len(), 1, "{rules:#?}");
        assert_eq!(iroh[0]["protocol"], "udp");
        assert_eq!(iroh[0]["source_ips"], json!(["0.0.0.0/0", "::/0"]));
        assert!(rules.iter().all(|r| r["direction"] == "in"));
        assert!(rules.iter().all(|r| r["port"] != "32768-65535"), "stateful");
    }

    /// TESTREVIEW27 (hetzner_cloud.rs:419): with no `admin_from` the Cloud Firewall opens neither
    /// the admin port (9100) nor SSH (22) to anyone - no rule for either port, so the stateful
    /// firewall drops them - while S3 and the cluster port stay as before; with one, both open
    /// to it alone.
    #[test]
    fn an_empty_admin_from_opens_neither_the_admin_port_nor_ssh() {
        let mut i = inputs();
        i.admin_from.clear();
        let rules = cloud_rules(&i);
        let tcp_port = |p: &str| {
            rules
                .iter()
                .filter(|r| r["protocol"] == "tcp" && r["port"] == p)
                .count()
        };
        assert_eq!(tcp_port("9100"), 0, "{rules:#?}");
        assert_eq!(tcp_port("22"), 0, "{rules:#?}");
        assert!(
            rules
                .iter()
                .all(|r| r["port"].as_str().is_none_or(|p| !p.contains('-'))),
            "no port range lets them in: {rules:#?}"
        );
        assert_eq!(tcp_port("443"), 1);
        assert_eq!(tcp_port("7000"), 1);
        // given one, each opens to it alone
        let rules = cloud_rules(&inputs());
        for p in ["9100", "22"] {
            let from: Vec<&Value> = rules
                .iter()
                .filter(|r| r["port"] == p)
                .map(|r| &r["source_ips"])
                .collect();
            assert_eq!(from, vec![&json!(["198.51.100.7/32"])], "{p}");
        }
    }

    #[test]
    fn a_cloud_server_is_virtual_and_stands_in_its_datacenter() {
        let s = server(
            &json!({"id": 42, "name": "cx-test-1", "status": "running", "server_type": {"name": "cx22"}, "datacenter": {"name": "fsn1-dc14", "location": {"name": "fsn1"}}, "public_net": {"ipv4": {"ip": "203.0.113.50"}}}),
        );
        assert_eq!(s.id, "42");
        assert_eq!(s.kind, ServerKind::Virtual);
        assert_eq!(s.ip, "203.0.113.50");
        assert_eq!(s.product, "cx22");
        assert_eq!(s.location, "fsn1");
        assert_eq!(s.datacenter.as_deref(), Some("fsn1-dc14"));
    }

    #[test]
    fn a_cloud_server_costs_its_type_s_price_from_finance_toml_or_the_list() {
        let servers = vec![
            json!({"name": "a", "server_type": {"name": "cx22"}}),
            json!({"name": "b", "server_type": {"name": "cx32", "prices": [{"price_monthly": {"net": "6.80"}}]}}),
            json!({"name": "c", "server_type": {"name": "cx52"}}),
        ];
        let prices = BTreeMap::from([("cx22".to_string(), 399)]);
        let c = costs_of(&servers, &prices);
        assert_eq!(c[0].monthly_cents, Some(399));
        assert_eq!(c[1].monthly_cents, Some(680));
        assert_eq!(c[2].monthly_cents, None);
        assert!(c[2].note.as_deref().unwrap_or("").contains("cx52"));
    }
}
