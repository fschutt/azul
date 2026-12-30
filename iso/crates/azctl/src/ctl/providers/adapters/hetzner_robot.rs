//! The provider type `hetzner-robot`: dedicated servers rented at Hetzner, through the Robot web
//! service (`robot-ws.your-server.de`, HTTP basic with the web service user, form bodies). Orders
//! (`/order/server/...`), the rescue system and resets, reverse DNS, cancellations, the stateless
//! Robot firewall (`/firewall/{server}`), and the servers' prices for `finance costs`. Recorded
//! answers: `iso/fixtures/hetzner-robot/`.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{json, Value};

use crate::ctl::firewall::{cidr, cover, Inputs};
use crate::ctl::providers::adapter::{
    named_host_keys, Adapter, FirewallChange, FirewallNode, OrderRequest, Ordered, Product,
    RentedServer, Rescue, ServerCost, ServerKind,
};
use crate::ctl::providers::configured::{secrets_file, Configured};
use crate::ctl::providers::schema::{Capability, FieldSpec, Pager, ProviderType};
use crate::ctl::providers::{Answered, Api, Auth, Credential, Endpoint};
use azlin_proto::outcome::{Classified, Failure};

/// The type: id, label, capabilities, fields.
pub const TYPE: ProviderType = ProviderType {
    id: "hetzner-robot",
    label: "Hetzner Robot (dedicated servers)",
    help: "Dedicated servers rented at Hetzner: azctl orders them, boots them into the rescue \
           system, resets them, sets their reverse DNS and their Robot firewall, and reads their \
           prices, through the Robot web service.",
    capabilities: &[
        Capability::Servers,
        Capability::Order,
        Capability::Firewall,
        Capability::ReverseDns,
        Capability::Costs,
    ],
    // the web service answers every server in one list
    pager: Pager::None,
    fields: &[
        FieldSpec::text(
            "user",
            "Web service user",
            "The Robot web service user (Robot > Settings > Web service and app settings), not \
             the login of the Robot website.",
        ),
        FieldSpec::secret(
            "password",
            "Web service password",
            "The web service user's password, set on the same page; stored encrypted.",
        ),
    ],
};

/// Its adapter.
pub struct Robot;

/// Robot's web service with `p`'s user and password.
fn endpoint(p: &Configured) -> Endpoint {
    Endpoint::new(
        TYPE.id,
        "https://robot-ws.your-server.de",
        Auth::Basic {
            user: Credential::Field {
                provider: p.name.clone(),
                field: "user".into(),
                value: p.field("user"),
            },
            password: Credential::Secret {
                file: secrets_file(&p.name),
                key: "password".into(),
            },
        },
    )
    .with_form()
}

/// Robot's limit of input rules per server.
pub const ROBOT_MAX_INPUT_RULES: usize = 10;

/// Linux's ephemeral ports (32768-60999) inside the range Hetzner's templates use.
const EPHEMERAL: &str = "32768-65535";

/// The net amount of a Robot price (`{"net": "104.00", "gross": ...}`, or a plain amount).
pub fn price_of(v: &Value) -> Option<String> {
    v["net"].as_str().or_else(|| v.as_str()).map(String::from)
}

/// `104.00` as cents.
fn euros_to_cents(s: &str) -> Option<i64> {
    let v: f64 = s.trim().parse().ok()?;
    Some((v * 100.0).round() as i64)
}

/// A product of `GET /order/server/product`.
fn product(p: &Value) -> Product {
    let p = p.get("product").unwrap_or(p);
    Product {
        id: p["id"].as_str().unwrap_or("").to_string(),
        name: p["name"].as_str().unwrap_or("").to_string(),
        price_monthly_net: price_of(&p["price"]),
        price_setup_net: price_of(&p["price_setup"]),
        locations: p["location"]
            .as_array()
            .map(|l| {
                l.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// Robot's products matching `server_type` (`ex-hdd12` matches "EX-HDD12") that are sold in one of
/// `locations` (any case; none: everywhere).
pub fn matching(list: &Value, server_type: &str, locations: &[String]) -> Vec<Product> {
    let wanted = server_type.to_ascii_uppercase().replace('-', "");
    list.as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .map(product)
        .filter(|p| {
            p.name
                .to_ascii_uppercase()
                .replace(['-', ' '], "")
                .contains(&wanted)
        })
        .filter(|p| {
            locations.is_empty()
                || p.locations.is_empty()
                || p.locations
                    .iter()
                    .any(|x| locations.iter().any(|w| x.eq_ignore_ascii_case(w)))
        })
        .collect()
}

/// A server of `GET /server`.
fn server(s: &Value) -> RentedServer {
    let s = s.get("server").unwrap_or(s);
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    let dc = text(&s["dc"]);
    RentedServer {
        id: s["server_number"]
            .as_i64()
            .map(|n| n.to_string())
            .unwrap_or_default(),
        kind: ServerKind::Dedicated,
        name: text(&s["server_name"]),
        ip: text(&s["server_ip"]),
        product: text(&s["product"]),
        location: dc.split("-DC").next().unwrap_or("").to_string(),
        datacenter: (!dc.is_empty()).then_some(dc),
        status: text(&s["status"]),
        cancelled: s["cancelled"].as_bool().unwrap_or(false),
    }
}

/// The IPv4 gateway of a dedicated server's main IP from `GET /ip/{ip}` (`gateway`, else the
/// first address of its `mask`'s network): the subnet is a /26, /27 or smaller.
pub fn gateway_in(doc: &Value, ip: &str) -> Option<String> {
    if let Some(g) = doc["ip"]["gateway"].as_str().filter(|g| !g.is_empty()) {
        return Some(g.to_string());
    }
    let mask = doc["ip"]["mask"]
        .as_u64()
        .filter(|m| (1..=30).contains(m))?;
    let addr: std::net::Ipv4Addr = ip.parse().ok()?;
    let network = u32::from(addr) & (u32::MAX << (32 - mask));
    Some(std::net::Ipv4Addr::from(network + 1).to_string())
}

/// One input rule (Robot's fields; an empty field matches anything).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Rule {
    pub name: String,
    pub protocol: String,
    pub src_ip: Option<String>,
    pub src_port: Option<String>,
    pub dst_port: Option<String>,
    pub tcp_flags: Option<String>,
}

fn rule(name: &str, protocol: &str) -> Rule {
    Rule {
        name: name.into(),
        protocol: protocol.into(),
        ..Default::default()
    }
}

/// The input rules of a Robot server, in order (first match wins), or why they do not fit.
///
/// Robot's firewall is stateless, takes at most 10 input rules, filters IPv4 only and is not
/// available with the 10G uplink; replies to the node's own connections (HTTPS to Turso,
/// downloads, DNS, NTP) need rules of their own. The layout fits ten rules for a block of six
/// (AZINITREVIEW): 443, the iroh UDP port and the UDP port of azlin/1 open; the admin port and the rescue ssh in one
/// `22-9100` range per operator address (nothing else listens in between that the operator may
/// not reach); the replies to the node's own TCP, and DNS and NTP replies in one UDP rule to the
/// ephemeral ports (their sockets use those); icmp (path MTU discovery: a storage node's answers
/// are large). The cluster port gets what is left: a /32 per peer when they fit, else the narrowest
/// ranges that hold them ([`cover`]), which opens 7000 to more addresses than the peers - its mTLS
/// pins every peer's certificate, the firewall is the second wall.
pub fn robot_rules(i: &Inputs) -> Result<Vec<Rule>, String> {
    if i.admin_from.is_empty() {
        return Err(
            "no --admin-from (or envs.<env>.admin_from): the admin port and the rescue system \
             would be closed to the operator too"
                .into(),
        );
    }
    let mut head = vec![Rule {
        dst_port: Some("443".into()),
        ..rule("s3 https", "tcp")
    }];
    if let Some(p) = i.plain_port {
        head.push(Rule {
            dst_port: Some(p.to_string()),
            ..rule("s3 plain, first boot", "tcp")
        });
    }
    for (port, what) in [(i.iroh_port, "s3 over iroh"), (i.door_port, "azlin/1")] {
        if let Some(p) = port.filter(|p| *p != 0) {
            head.push(Rule {
                dst_port: Some(p.to_string()),
                ..rule(what, "udp")
            });
        }
    }
    let mut tail = Vec::new();
    for from in &i.admin_from {
        tail.push(Rule {
            src_ip: Some(cidr(from)),
            dst_port: Some("22-9100".into()),
            ..rule("admin and rescue ssh from the operator", "tcp")
        });
    }
    tail.push(Rule {
        dst_port: Some(EPHEMERAL.into()),
        tcp_flags: Some("ack".into()),
        ..rule("replies to own tcp", "tcp")
    });
    tail.push(Rule {
        dst_port: Some(EPHEMERAL.into()),
        ..rule("replies to own udp (dns, ntp)", "udp")
    });
    tail.push(rule("icmp", "icmp"));
    let fixed = head.len() + tail.len();
    let too_many = || {
        format!(
            "{fixed} input rules before the cluster port, Robot takes {ROBOT_MAX_INPUT_RULES}: \
             fewer --admin-from addresses (a /24 covers several), or Hetzner Cloud firewalls / a \
             vSwitch for the block"
        )
    };
    let budget = ROBOT_MAX_INPUT_RULES
        .checked_sub(fixed)
        .ok_or_else(too_many)?;
    let peers = cover(&i.peers, budget).ok_or_else(|| {
        if budget == 0 {
            too_many()
        } else {
            format!("a peer is not an IPv4 address: {:?}", i.peers)
        }
    })?;
    let mut rules = head;
    for p in peers {
        rules.push(Rule {
            src_ip: Some(p),
            dst_port: Some("7000".into()),
            ..rule("cluster from the block", "tcp")
        });
    }
    rules.extend(tail);
    Ok(rules)
}

/// The form `POST /firewall/{server}` takes: `status`, `filter_ipv6`, `whitelist_hos`, the input
/// rules as `rules[input][N][field]`, one output rule that accepts everything.
pub fn robot_form(rules: &[Rule]) -> Value {
    let mut form = serde_json::Map::new();
    let mut put = |k: String, v: &str| {
        form.insert(k, Value::String(v.to_string()));
    };
    put("status".into(), "active");
    put("filter_ipv6".into(), "false");
    put("whitelist_hos".into(), "true");
    for (n, r) in rules.iter().enumerate() {
        let key = |field: &str| format!("rules[input][{n}][{field}]");
        put(key("name"), &r.name);
        put(key("ip_version"), "ipv4");
        put(key("protocol"), &r.protocol);
        for (field, v) in [
            ("src_ip", &r.src_ip),
            ("src_port", &r.src_port),
            ("dst_port", &r.dst_port),
            ("tcp_flags", &r.tcp_flags),
        ] {
            if let Some(v) = v {
                put(key(field), v);
            }
        }
        put(key("action"), "accept");
    }
    put("rules[output][0][name]".into(), "everything out");
    put("rules[output][0][action]".into(), "accept");
    Value::Object(form)
}

/// The state of a Robot server's firewall from `GET /firewall/{number}` (`status`, `body`):
/// `active`, `disabled`, `in process`, or `unavailable` (no firewall for this server, e.g. the
/// 10G uplink), `unknown` without an answer.
pub fn robot_state(status: Option<u16>, body: &Value) -> (String, Option<bool>) {
    match status {
        Some(200..=299) => {
            let st = body["firewall"]["status"].as_str().unwrap_or("unknown");
            let on = match st {
                "active" | "in process" => Some(true),
                "disabled" => Some(false),
                _ => None,
            };
            (st.to_string(), on)
        }
        // no answer
        None => ("unknown".into(), None),
        Some(s) => match Answered(s).failure() {
            // no credentials, the API refused us: nothing known about the server
            Failure::Denied => ("unknown".into(), None),
            // K5: Robot down or limiting us says nothing about the server's firewall
            Failure::Busy | Failure::NoAnswer => (format!("unknown ({s})"), None),
            Failure::Rejected | Failure::NotSent => {
                let code = body["error"]["code"].as_str().unwrap_or("");
                (format!("unavailable ({s} {code})"), Some(false))
            }
        },
    }
}

/// Robot's servers as costs: each at its product's monthly net price.
pub fn costs_of(servers: &[Value], products: &[Value]) -> Vec<ServerCost> {
    let norm = |s: &str| s.to_ascii_uppercase().replace(['-', ' '], "");
    servers
        .iter()
        .map(|s| s.get("server").unwrap_or(s))
        .map(|s| {
            let kind = s["product"].as_str().unwrap_or("?");
            let name = s["server_name"]
                .as_str()
                .filter(|n| !n.is_empty())
                .map_or_else(|| s["server_number"].to_string(), String::from);
            let want = norm(kind);
            let price = products
                .iter()
                .map(|p| p.get("product").unwrap_or(p))
                .find(|p| {
                    p["name"].as_str().map(norm) == Some(want.clone())
                        || p["id"].as_str().map(norm) == Some(want.clone())
                })
                .and_then(|p| price_of(&p["price"]))
                .and_then(|net| euros_to_cents(&net));
            ServerCost {
                name: format!("{name} ({kind})"),
                monthly_cents: price,
                note: price
                    .is_none()
                    .then(|| format!("no price for {kind} in Robot's product list")),
            }
        })
        .collect()
}

#[async_trait::async_trait]
impl Adapter for Robot {
    async fn servers(&self, api: &Api, p: &Configured) -> anyhow::Result<Vec<RentedServer>> {
        let r = api.call(&endpoint(p), "GET", "/server", None).await?;
        Ok(r.as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[])
            .iter()
            .map(server)
            .collect())
    }

    async fn products(
        &self,
        api: &Api,
        p: &Configured,
        server_type: &str,
        locations: &[String],
    ) -> anyhow::Result<Vec<Product>> {
        let list = api
            .call(&endpoint(p), "GET", "/order/server/product", None)
            .await?;
        Ok(matching(&list, server_type, locations))
    }

    async fn order(
        &self,
        api: &Api,
        p: &Configured,
        o: &OrderRequest<'_>,
    ) -> anyhow::Result<Ordered> {
        let mut body = json!({"product_id": o.product.id, "location": o.location, "dist": "Rescue system", "lang": "en"});
        if let Some(k) = o.ssh_key {
            body["authorized_key"] = json!([k]);
        }
        if o.uplink_10g {
            body["addon"] = json!(["10G_uplink"]);
        }
        let r = api
            .call(
                &endpoint(p),
                "POST",
                "/order/server/transaction",
                Some(body),
            )
            .await?;
        let id = r["transaction"]["id"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| anyhow::anyhow!("Robot answered without a transaction id: {r}"))?;
        Ok(Ordered {
            id,
            status: r["transaction"]["status"]
                .as_str()
                .unwrap_or("?")
                .to_string(),
        })
    }

    async fn rescue(
        &self,
        api: &Api,
        p: &Configured,
        s: &RentedServer,
        ssh_key: Option<&str>,
    ) -> anyhow::Result<Rescue> {
        let mut body = json!({"os": "linux"});
        if let Some(k) = ssh_key {
            body["authorized_key"] = json!([k]);
        }
        let r = api
            .call(
                &endpoint(p),
                "POST",
                &format!("/boot/{}/rescue", s.id),
                Some(body),
            )
            .await?;
        // the rescue system boots at the next start: a hardware reset
        self.reset(api, p, s, true).await?;
        Ok(Rescue {
            password: r["rescue"]["password"].as_str().unwrap_or("").into(),
            // Robot names the rescue system's host keys when it has them (n10)
            host_keys: named_host_keys(&r["rescue"]["host_key"]),
        })
    }

    async fn reset(
        &self,
        api: &Api,
        p: &Configured,
        s: &RentedServer,
        hard: bool,
    ) -> anyhow::Result<()> {
        let kind = if hard { "hw" } else { "sw" };
        api.call(
            &endpoint(p),
            "POST",
            &format!("/reset/{}", s.id),
            Some(json!({"type": kind})),
        )
        .await?;
        Ok(())
    }

    async fn cancel(
        &self,
        api: &Api,
        p: &Configured,
        s: &RentedServer,
        date: &str,
    ) -> anyhow::Result<()> {
        api.call(
            &endpoint(p),
            "POST",
            &format!("/server/{}/cancellation", s.id),
            Some(json!({"cancellation_date": date})),
        )
        .await?;
        Ok(())
    }

    async fn set_rdns(&self, api: &Api, p: &Configured, ip: &str, ptr: &str) -> anyhow::Result<()> {
        api.call(
            &endpoint(p),
            "PUT",
            &format!("/rdns/{ip}"),
            Some(json!({"ptr": ptr})),
        )
        .await?;
        Ok(())
    }

    async fn gateway(&self, api: &Api, p: &Configured, ip: &str) -> Option<String> {
        let doc = api
            .call(&endpoint(p), "GET", &format!("/ip/{ip}"), None)
            .await
            .ok()?;
        gateway_in(&doc, ip)
    }

    async fn costs(
        &self,
        api: &Api,
        p: &Configured,
        _prices: &BTreeMap<String, i64>,
    ) -> anyhow::Result<Vec<ServerCost>> {
        let ep = endpoint(p);
        let servers = api.call(&ep, "GET", "/server", None).await?;
        let servers = servers.as_array().cloned().unwrap_or_default();
        let products = if servers.is_empty() {
            Vec::new()
        } else {
            let list = api.call(&ep, "GET", "/order/server/product", None).await?;
            list.as_array().cloned().unwrap_or_default()
        };
        Ok(costs_of(&servers, &products))
    }

    fn firewall_plan(
        &self,
        _p: &Configured,
        _env: &str,
        _block: &str,
        nodes: &[FirewallNode],
        _all: &crate::ctl::firewall::Inputs,
    ) -> Result<Vec<FirewallChange>, String> {
        let mut out = Vec::new();
        for n in nodes {
            let rules = robot_rules(&n.inputs).map_err(|e| format!("{}: {e}", n.node))?;
            let widened: Vec<String> = rules
                .iter()
                .filter(|r| r.dst_port.as_deref() == Some("7000"))
                .filter_map(|r| r.src_ip.clone())
                .filter(|c| !c.ends_with("/32"))
                .collect();
            let mut warnings = Vec::new();
            if !widened.is_empty() {
                warnings.push(format!(
                    "{}: the block's peers do not fit Robot's {ROBOT_MAX_INPUT_RULES} rules one by one: 7000 is open to {} (mTLS still pins every peer; a vSwitch keeps it private)",
                    n.node,
                    widened.join(", ")
                ));
            }
            out.push(FirewallChange {
                step: format!(
                    "{} (Robot #{}, {}): {} input rules",
                    n.node,
                    n.server.id,
                    n.server.ip,
                    rules.len()
                ),
                warnings,
                method: "POST".into(),
                path: format!("/firewall/{}", n.server.id),
                body: robot_form(&rules),
            });
        }
        Ok(out)
    }

    async fn firewall_apply(
        &self,
        api: &Api,
        p: &Configured,
        change: &FirewallChange,
    ) -> anyhow::Result<()> {
        api.call(
            &endpoint(p),
            &change.method,
            &change.path,
            Some(change.body.clone()),
        )
        .await?;
        Ok(())
    }

    async fn firewall_state(
        &self,
        api: &Api,
        p: &Configured,
        _env: &str,
        _block: &str,
        s: &RentedServer,
    ) -> (String, Option<bool>) {
        let probe = api
            .probe(&endpoint(p), &format!("/firewall/{}", s.id))
            .await;
        robot_state(probe.status, &probe.body)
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
            door_port: Some(12611),
        }
    }

    fn find<'a>(rules: &'a [Rule], port: &str) -> Vec<&'a Rule> {
        rules
            .iter()
            .filter(|r| r.dst_port.as_deref() == Some(port))
            .collect()
    }

    /// Whether `ip` is inside `cidr` (IPv4).
    fn holds(cidr: &str, ip: &str) -> bool {
        let (net, len) = cidr.split_once('/').unwrap();
        let len: u32 = len.parse().unwrap();
        let net: u32 = net.parse::<std::net::Ipv4Addr>().unwrap().into();
        let ip: u32 = ip.parse::<std::net::Ipv4Addr>().unwrap().into();
        let mask = if len == 0 { 0 } else { u32::MAX << (32 - len) };
        net & mask == ip & mask
    }

    #[test]
    fn a_robot_price_is_read_from_its_net_amount() {
        assert_eq!(
            price_of(&json!({"net": "104.00", "gross": "123.76"})),
            Some("104.00".into())
        );
        assert_eq!(price_of(&json!("39.00")), Some("39.00".into()));
        assert_eq!(price_of(&Value::Null), None);
    }

    #[test]
    fn products_match_by_name_and_location_in_any_case() {
        let list = json!([
            {"product": {"id": "EX-HDD", "name": "EX-HDD12", "location": ["FSN1", "NBG1"], "price": {"net": "104.00"}, "price_setup": {"net": "0.00"}}},
            {"product": {"id": "AX42", "name": "AX42", "location": ["FSN1"], "price": {"net": "46.00"}, "price_setup": {"net": "39.00"}}}
        ]);
        let m = matching(&list, "ex-hdd12", &["nbg1".into()]);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].id, "EX-HDD");
        assert_eq!(m[0].price_monthly_net.as_deref(), Some("104.00"));
        assert_eq!(m[0].locations, vec!["FSN1", "NBG1"]);
        assert!(matching(&list, "ex-hdd12", &["hel1".into()]).is_empty());
        assert_eq!(matching(&list, "ax", &[]).len(), 1);
    }

    #[test]
    fn a_robot_server_is_dedicated_and_stands_in_its_dc() {
        let s = server(
            &json!({"server": {"server_ip": "203.0.113.10", "server_number": 2345001, "server_name": "n1", "product": "EX-HDD12", "dc": "FSN1-DC14", "status": "ready", "cancelled": false}}),
        );
        assert_eq!(s.id, "2345001");
        assert_eq!(s.kind, ServerKind::Dedicated);
        assert_eq!(s.ip, "203.0.113.10");
        assert_eq!(s.location, "FSN1");
        assert_eq!(s.datacenter.as_deref(), Some("FSN1-DC14"));
    }

    #[test]
    fn the_gateway_is_robots_for_the_main_ip_not_a_guess() {
        let doc = json!({"ip": {"ip": "123.123.123.123", "gateway": "123.123.123.97",
            "mask": 27, "broadcast": "123.123.123.127", "server_number": 321}});
        assert_eq!(
            gateway_in(&doc, "123.123.123.123").as_deref(),
            Some("123.123.123.97")
        );
        let mask_only = json!({"ip": {"mask": 27}});
        assert_eq!(
            gateway_in(&mask_only, "123.123.123.123").as_deref(),
            Some("123.123.123.97")
        );
        let mask_29 = json!({"ip": {"mask": 29}});
        assert_eq!(
            gateway_in(&mask_29, "10.0.0.13").as_deref(),
            Some("10.0.0.9")
        );
        assert_eq!(gateway_in(&Value::Null, "123.123.123.123"), None);
    }

    #[test]
    fn the_robot_servers_cost_their_products_price() {
        let servers = vec![
            json!({"server": {"server_number": 1, "server_name": "n1", "product": "EX-HDD12"}}),
            json!({"server": {"server_number": 2, "server_name": "", "product": "SX99"}}),
        ];
        let products = vec![
            json!({"product": {"id": "EX-HDD", "name": "EX-HDD12", "price": {"net": "104.00"}}}),
        ];
        let c = costs_of(&servers, &products);
        assert_eq!(c[0].name, "n1 (EX-HDD12)");
        assert_eq!(c[0].monthly_cents, Some(10_400));
        assert_eq!(c[1].name, "2 (SX99)");
        assert_eq!(c[1].monthly_cents, None);
        assert!(c[1].note.as_deref().unwrap_or("").contains("SX99"));
    }

    #[test]
    fn https_and_iroh_are_open_7000_only_to_the_peers_and_22_to_9100_only_to_the_operator() {
        let rules = robot_rules(&inputs()).unwrap();
        let https = find(&rules, "443");
        assert_eq!(https.len(), 1);
        assert_eq!(
            (https[0].protocol.as_str(), &https[0].src_ip),
            ("tcp", &None)
        );
        let iroh = find(&rules, "7001");
        assert_eq!(iroh.len(), 1, "{rules:#?}");
        assert_eq!((iroh[0].protocol.as_str(), &iroh[0].src_ip), ("udp", &None));
        let door = find(&rules, "12611");
        assert_eq!(door.len(), 1, "{rules:#?}");
        assert_eq!((door[0].protocol.as_str(), &door[0].src_ip), ("udp", &None));
        let cluster: Vec<_> = find(&rules, "7000")
            .iter()
            .map(|r| r.src_ip.clone())
            .collect();
        assert_eq!(
            cluster,
            vec![
                Some("203.0.113.11/32".into()),
                Some("203.0.113.12/32".into())
            ],
            "the trial block keeps a rule per peer"
        );
        let admin: Vec<_> = find(&rules, "22-9100")
            .iter()
            .map(|r| (r.protocol.clone(), r.src_ip.clone()))
            .collect();
        assert_eq!(
            admin,
            vec![("tcp".to_string(), Some("198.51.100.7/32".into()))],
            "the admin port and the rescue ssh in one range rule per operator address"
        );
        assert!(
            find(&rules, "9000").is_empty(),
            "no plain port with a certificate"
        );
        assert!(
            rules.iter().any(|r| r.protocol == "icmp"),
            "path MTU discovery"
        );
    }

    #[test]
    fn replies_to_the_nodes_own_connections_get_through_the_stateless_firewall() {
        let rules = robot_rules(&inputs()).unwrap();
        let ack = rules
            .iter()
            .find(|r| r.tcp_flags.as_deref() == Some("ack"))
            .expect("established TCP");
        assert_eq!(ack.dst_port.as_deref(), Some("32768-65535"));
        let udp: Vec<_> = rules
            .iter()
            .filter(|r| r.protocol == "udp" && r.dst_port.as_deref() == Some("32768-65535"))
            .collect();
        assert_eq!(
            udp.len(),
            1,
            "DNS and NTP replies in one rule (their sockets use ephemeral ports): {rules:#?}"
        );
        assert_eq!(udp[0].src_port, None);
        assert!(rules.len() <= ROBOT_MAX_INPUT_RULES);
    }

    #[test]
    fn a_six_node_block_fits_robots_ten_rules_with_iroh_open_and_every_peer_covered() {
        let peers: Vec<String> = [
            "203.0.113.11",
            "203.0.113.12",
            "203.0.113.40",
            "198.51.100.20",
            "192.0.2.9",
        ]
        .map(String::from)
        .to_vec();
        for plain in [None, Some(9000)] {
            let i = Inputs {
                peers: peers.clone(),
                plain_port: plain,
                ..inputs()
            };
            let rules = robot_rules(&i).unwrap();
            assert!(rules.len() <= ROBOT_MAX_INPUT_RULES, "{rules:#?}");
            assert_eq!(find(&rules, "7001").len(), 1);
            assert_eq!(find(&rules, "12611").len(), 1);
            assert!(rules.iter().any(|r| r.protocol == "icmp"));
            let cluster: Vec<String> = find(&rules, "7000")
                .iter()
                .filter_map(|r| r.src_ip.clone())
                .collect();
            for p in &peers {
                assert!(
                    cluster.iter().any(|c| holds(c, p)),
                    "{p} not covered by {cluster:?}"
                );
            }
        }
    }

    #[test]
    fn the_plain_port_is_open_while_the_first_boot_fallback_runs() {
        let i = Inputs {
            plain_port: Some(9000),
            ..inputs()
        };
        let rules = robot_rules(&i).unwrap();
        let plain = find(&rules, "9000");
        assert_eq!(plain.len(), 1);
        assert_eq!(plain[0].src_ip, None);
    }

    #[test]
    fn more_rules_than_robot_takes_are_refused_with_the_reason() {
        let i = Inputs {
            peers: (11..16).map(|n| format!("203.0.113.{n}")).collect(),
            admin_from: (1..7).map(|n| format!("198.51.100.{n}/32")).collect(),
            plain_port: Some(9000),
            iroh_port: Some(7001),
            door_port: Some(12611),
        };
        let err = robot_rules(&i).unwrap_err();
        assert!(err.contains("10"), "{err}");
        assert!(
            robot_rules(&Inputs::default()).is_err(),
            "no --admin-from: no admin access at all"
        );
    }

    #[test]
    fn the_robot_form_names_every_field_and_lets_all_output_through() {
        let rules = robot_rules(&inputs()).unwrap();
        let form = robot_form(&rules);
        assert_eq!(form["status"], "active");
        assert_eq!(form["filter_ipv6"], "false");
        assert_eq!(form["whitelist_hos"], "true");
        assert_eq!(form["rules[input][0][ip_version]"], "ipv4");
        assert_eq!(form["rules[input][0][action]"], "accept");
        assert_eq!(form["rules[input][0][dst_port]"], "443");
        let last = rules.len() - 1;
        assert!(form.get(format!("rules[input][{last}][name]")).is_some());
        assert!(form
            .get(format!("rules[input][{}][name]", last + 1))
            .is_none());
        assert_eq!(form["rules[output][0][action]"], "accept");
        assert!(
            form.get("rules[output][0][protocol]").is_none(),
            "everything out"
        );
        assert!(
            form.as_object().unwrap().values().all(|v| v.is_string()),
            "a form of strings"
        );
    }

    /// K5 (TESTREVIEW27): Robot answering 5xx or 429 leaves the firewall's state unknown;
    /// before the fix it read as "unavailable", a definite "this server has no firewall".
    #[test]
    fn a_robot_outage_leaves_the_firewall_state_unknown() {
        for s in [429u16, 500, 502, 503, 504] {
            let (state, on) = robot_state(Some(s), &json!({"error": {"code": "BUSY"}}));
            assert_eq!(on, None, "K5: {s} reads as a definite answer ({state})");
            assert!(state.starts_with("unknown"), "{state}");
        }
        let none = json!({"error": {"status": 404, "code": "FIREWALL_NOT_AVAILABLE"}});
        assert_eq!(
            robot_state(Some(404), &none).1,
            Some(false),
            "setup: a 404 says it"
        );
    }

    #[test]
    fn robot_says_whether_a_server_s_firewall_is_active_and_a_10g_server_has_none() {
        let active = json!({"firewall": {"server_number": 2345001, "status": "active", "rules": {"input": []}}});
        assert_eq!(
            robot_state(Some(200), &active),
            ("active".to_string(), Some(true))
        );
        let off = json!({"firewall": {"status": "disabled"}});
        assert_eq!(
            robot_state(Some(200), &off),
            ("disabled".to_string(), Some(false))
        );
        let busy = json!({"firewall": {"status": "in process"}});
        assert_eq!(
            robot_state(Some(200), &busy).1,
            Some(true),
            "being applied counts as there"
        );
        let none = json!({"error": {"status": 404, "code": "FIREWALL_NOT_AVAILABLE", "message": "firewall not available"}});
        let (state, on) = robot_state(Some(404), &none);
        assert_eq!(on, Some(false), "no Robot firewall for this server");
        assert!(
            state.contains("unavailable") && state.contains("FIREWALL_NOT_AVAILABLE"),
            "{state}"
        );
        assert_eq!(
            robot_state(None, &Value::Null),
            ("unknown".to_string(), None)
        );
        assert_eq!(
            robot_state(Some(401), &Value::Null).1,
            None,
            "no credentials: not known"
        );
    }

    #[test]
    fn the_type_takes_the_user_in_the_clear_and_the_password_as_a_secret() {
        use crate::ctl::providers::schema::FieldKind;
        assert_eq!(TYPE.field("user").map(|f| f.kind), Some(FieldKind::Text));
        assert_eq!(
            TYPE.field("password").map(|f| f.kind),
            Some(FieldKind::Secret)
        );
        assert!(TYPE.can(Capability::Order) && !TYPE.can(Capability::Create));
    }
}
