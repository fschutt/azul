//! The nodes' network on AzCtl's pages: which Hetzner DNS API holds the zones and the check that
//! says so (Settings); what stands in front of every node, with a warning badge on a node and its
//! block when neither Hetzner's firewall nor the node's own does (Network, and the Overview's
//! blocks once checked); the vSwitch's fields, its plan and every node's state; the names the
//! nodes serve from a stale answer, each with a Forget that asks in the operator's words.

use azul::prelude::*;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    actions::{ActionKind, ActionRequest},
    forms::{Field, Forms},
    ids,
    l10n::{t_args, tr, Arg},
    model::Body,
    ui::{badge, button, card_with, facts, field, form_row, primary, quiet, table, text, unable, vcol, Row, Tone},
    view::{pending, slot},
    Act, AzCtl,
};

/// The two Hetzner DNS APIs `config set hetzner.dns_api` takes.
pub const DNS_APIS: [&str; 2] = ["legacy", "cloud"];

// ==== the documents ====

/// `dns check`: which API answers the configured token.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DnsCheckDoc {
    /// The API in use (`legacy` or `cloud`).
    pub configured: String,
    /// The failover zone asked for (none: not configured).
    pub zone_id: Option<String>,
    /// The failover domain.
    pub domain: String,
    /// Each API's answer: the table.
    pub apis: Vec<ApiCheck>,
    /// The API to use (none: neither answers).
    pub recommended: Option<String>,
    /// The API in use is the recommended one: the badge.
    pub ok: bool,
    /// What to do, in a sentence, under the table.
    pub advice: String,
}

/// One API's answer in `dns check`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ApiCheck {
    /// Which API was asked.
    pub api: String,
    /// What was asked.
    pub url: String,
    /// `{"state": "answered" | "denied" | "gone" | "error" | "unreachable", ...}`.
    pub answer: Value,
}

/// `firewall status`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FirewallDoc {
    /// One row per node.
    pub nodes: Vec<NodeFirewall>,
    /// Per block the warning; the Overview's badge counts from `nodes`.
    pub blocks: Vec<BlockFirewall>,
    /// Every node has a firewall: the card's badge.
    pub ok: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NodeFirewall {
    /// The node's name (the Overview matches its row by it).
    pub node: String,
    /// Its block (the Overview's card).
    pub block: String,
    /// Its public IPv4.
    pub ip: Option<String>,
    /// `robot`, `cloud` or `none`.
    pub hetzner_kind: String,
    /// Robot's or the Cloud Firewall's state in words.
    pub hetzner_state: String,
    /// Hetzner's firewall is in front of it (none: not known).
    pub hetzner_active: Option<bool>,
    /// node.toml `[firewall] enabled` in azctl's copy.
    pub node_configured: Option<bool>,
    /// What the node says: `on`, `off`, `failed`.
    pub node_state: Option<String>,
    /// Why it is not on, or why the node did not answer.
    pub node_error: Option<String>,
    /// `both`, `hetzner`, `node`, `neither` or `unknown`.
    pub protection: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BlockFirewall {
    /// The block's name.
    pub block: String,
    /// How many nodes it has.
    pub nodes: usize,
    /// How many have no firewall at all.
    pub neither: usize,
    /// The warning shown under the table.
    pub warning: Option<String>,
}

/// `vswitch status`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct VswitchDoc {
    /// One row per node.
    pub nodes: Vec<VswitchRow>,
    /// Every node with a row is on the vSwitch: the card's badge.
    pub ok: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct VswitchRow {
    /// The node's name.
    pub node: String,
    /// The node's id.
    pub node_id: i64,
    /// The signed row's address (none: off).
    pub row: Option<String>,
    /// The VLAN's state the node reports (`off`, `up`, `failed`; none: no answer).
    pub state: Option<String>,
    /// The VLAN link.
    pub iface: Option<String>,
    /// The address it is up with.
    pub address: Option<String>,
    /// The VLAN id.
    pub vlan_id: Option<u64>,
    /// The link's MTU.
    pub mtu: Option<u64>,
    /// Why the VLAN is not up.
    pub error: Option<String>,
    /// The peers dial the node on the vSwitch.
    pub in_use: bool,
}

/// `dns stale`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StaleDoc {
    /// One group of rows per node.
    pub nodes: Vec<NodeStale>,
    /// How many names are served stale (the badge; 0: the empty line).
    pub total: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NodeStale {
    /// The node's name (Forget's `--node`).
    pub node: String,
    /// The node's id.
    pub node_id: i64,
    /// Its admin port answered.
    pub reachable: bool,
    /// Why it did not.
    pub error: Option<String>,
    /// The zones whose names it keeps over an NXDOMAIN.
    pub own_zones: Vec<String>,
    /// The names it serves stale.
    pub names: Vec<StaleName>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StaleName {
    /// The name (Forget's argument).
    pub name: String,
    /// The addresses served for it.
    pub addrs: Vec<String>,
    /// When a resolver last answered it.
    pub answered_at: i64,
    /// Since when it is served stale.
    pub stale_since: i64,
    /// A resolver said it does not exist.
    pub nxdomain: bool,
    /// It is in the operator's own zones.
    pub own: bool,
    /// What the resolvers said last.
    pub error: String,
}

// ==== what the views decide ====

/// An API's answer in words.
#[must_use]
pub fn answer_words(a: &Value) -> String {
    let num = |k: &str| a[k].as_u64().map_or_else(|| "?".to_string(), |n| n.to_string());
    match a["state"].as_str().unwrap_or("") {
        "answered" => format!(
            "answers: {} zone(s){}",
            num("zones"),
            match a["zone_found"].as_bool() {
                Some(true) => ", the failover zone among them",
                Some(false) => ", the failover zone NOT among them",
                None => "",
            }
        ),
        "denied" => "refuses the token".to_string(),
        "gone" => format!("gone ({})", num("status")),
        "error" => format!("answered {}", num("status")),
        "unreachable" => format!("no answer: {}", a["error"].as_str().unwrap_or("?")),
        _ => "-".to_string(),
    }
}

/// The nodes of `block` with neither firewall in front of them.
#[must_use]
pub fn bare_nodes<'a>(d: &'a FirewallDoc, block: &str) -> Vec<&'a str> {
    d.nodes
        .iter()
        .filter(|n| n.block == block && n.protection == "neither")
        .map(|n| n.node.as_str())
        .collect()
}

/// The vSwitch form's plan: `vswitch set --vlan .. --subnet .. --mtu .. [--block ..]`, or with
/// `off` `vswitch set --off [--block ..]`.
pub fn vswitch_request(forms: &Forms, off: bool) -> Result<ActionRequest, String> {
    let mut args: Vec<String> = vec!["vswitch".into(), "set".into()];
    if off {
        args.push("--off".into());
    } else {
        let vlan: u16 = forms
            .get(Field::VswitchVlan)
            .trim()
            .parse()
            .map_err(|_| "the VLAN id is a number (Robot shows it for the vSwitch, 4000-4091)".to_string())?;
        let subnet = forms.get(Field::VswitchSubnet).trim();
        if !subnet.contains('/') {
            return Err("the subnet with its prefix (10.42.0.0/24): each node gets the subnet plus its id".into());
        }
        let mtu: u16 = match forms.get(Field::VswitchMtu).trim() {
            "" => 1400,
            m => m
                .parse()
                .map_err(|_| "the MTU is a number (the vSwitch carries 1400)".to_string())?,
        };
        args.extend([
            "--vlan".to_string(),
            vlan.to_string(),
            "--subnet".to_string(),
            subnet.to_string(),
            "--mtu".to_string(),
            mtu.to_string(),
        ]);
    }
    let block = forms.get(Field::VswitchBlock).trim();
    if !block.is_empty() {
        args.extend(["--block".to_string(), block.to_string()]);
    }
    Ok(ActionRequest {
        kind: ActionKind::VswitchSet,
        args,
    })
}

/// The slot that keeps the last `firewall set` run's document: the Firewalls card shows its
/// result until the next one.
pub const FIREWALL_SET_KEY: &str = "firewall-set";

/// What the row's button sets: `false` (Disable) for a node whose firewall is on or failed to
/// apply, `true` (Enable) for one whose firewall is off; without the node's answer, the opposite
/// of azctl's copy of its node.toml.
#[must_use]
pub fn firewall_toggle(n: &NodeFirewall) -> bool {
    match n.node_state.as_deref() {
        Some("on" | "failed") => false,
        Some(_) => true,
        None => n.node_configured != Some(true),
    }
}

/// Enable or Disable on a node's row: `firewall set --node <node> --enabled <true|false>`,
/// planned (the confirm shows the plan: what opens, to whom, and what goes away).
pub fn firewall_set_request(node: &str, enabled: bool) -> Result<ActionRequest, String> {
    let node = node.trim();
    if node.is_empty() {
        return Err("which node".into());
    }
    Ok(ActionRequest {
        kind: ActionKind::FirewallSet,
        args: vec![
            "firewall".into(),
            "set".into(),
            "--node".into(),
            node.to_string(),
            "--enabled".into(),
            enabled.to_string(),
        ],
    })
}

/// The last `firewall set` run in lines, one per node it reached: its state, where the admin
/// port answers from, or why the firewall is not on.
#[must_use]
pub fn change_lines(a: &crate::model::ActionDoc) -> Vec<String> {
    let nodes = a.result["nodes"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    nodes
        .iter()
        .map(|n| {
            let node = n["node"].as_str().unwrap_or("?");
            let state = n["state"].as_str().unwrap_or("unknown");
            if let Some(e) = n["error"].as_str() {
                return format!("{node}: {state}: {e}");
            }
            if state != "on" {
                return format!("{node}: {state}");
            }
            let from: Vec<&str> = n["admin_from"]
                .as_array()
                .map(|l| l.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            let from = if from.is_empty() {
                "anyone (the token guards it)".to_string()
            } else {
                from.join(", ")
            };
            let peers = n["peers"].as_u64().unwrap_or(0);
            format!("{node}: on, the admin port from {from}, the cluster port from {peers} peer(s)")
        })
        .collect()
}

/// "Forget" on a stale name: `dns forget <name> --node <node>`, planned (the plan's question is
/// the operator's: this name really does not exist any more - forget it).
pub fn forget_request(name: &str, node: &str) -> Result<ActionRequest, String> {
    if name.trim().is_empty() || node.trim().is_empty() {
        return Err("a name and its node".into());
    }
    Ok(ActionRequest {
        kind: ActionKind::DnsForget,
        args: vec![
            "dns".into(),
            "forget".into(),
            name.trim().to_string(),
            "--node".into(),
            node.trim().to_string(),
        ],
    })
}

/// `config set hetzner.dns_api <api>`.
#[must_use]
pub fn dns_api_args(api: &str) -> Vec<String> {
    vec![
        "config".into(),
        "set".into(),
        "hetzner.dns_api".into(),
        api.to_string(),
    ]
}

// ==== the views ====

/// The element ids of these views (the E2E scripts find them).
pub mod id {
    pub const DNS_API: &str = "dns-api";
    pub const DNS_API_SET: &str = "dns-api-set";
    pub const DNS_CHECK_RUN: &str = "dns-check-run";
    pub const FIREWALL: &str = "firewall";
    pub const FIREWALL_RUN: &str = "firewall-run";
    /// A row's Enable / Disable: `firewall-set-<node>-on` or `-off`.
    pub const FIREWALL_SET: &str = "firewall-set";
    pub const VSWITCH: &str = "vswitch";
    pub const VSWITCH_VLAN: &str = "vswitch-vlan";
    pub const VSWITCH_SUBNET: &str = "vswitch-subnet";
    pub const VSWITCH_MTU: &str = "vswitch-mtu";
    pub const VSWITCH_BLOCK: &str = "vswitch-block";
    pub const VSWITCH_PLAN: &str = "vswitch-plan";
    pub const VSWITCH_OFF: &str = "vswitch-off";
    pub const STALE: &str = "dns-stale";
}

fn the_api_in_use(s: &AzCtl) -> String {
    match s.doc("config").map(|d| &d.body) {
        Some(Body::Config(c)) if !c.hetzner.dns_api.is_empty() => c.hetzner.dns_api.clone(),
        _ => "legacy".to_string(),
    }
}

/// Settings: the Hetzner DNS API in use, the buttons that set it, and `dns check`.
pub fn settings_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    let current = the_api_in_use(s);
    body.add_child(facts(vec![
        ("In use", current.clone()),
        (
            "It carries",
            "lb sync's failover records and the failover certificate's DNS-01 records".to_string(),
        ),
    ]));
    let mut row = Vec::new();
    for api in DNS_APIS {
        let stem = format!("{}-{api}", id::DNS_API_SET);
        let label = format!("Use {api}");
        row.push(if current == api {
            unable(&label, "in use", &stem)
        } else {
            button(&label, &stem, app, Act::SetDnsApi(api))
        });
    }
    row.push(if s.fetching("dns-check") {
        unable("Check which API answers", "a check runs", id::DNS_CHECK_RUN)
    } else {
        primary("Check which API answers", id::DNS_CHECK_RUN, app, Act::DnsCheck)
    });
    body.add_child(form_row(row));
    body.add_child(quiet(
        "Hetzner moved DNS into the Cloud API and announced the end of the old one. The check asks \
         both with the configured token; it reads, it changes nothing.",
    ));
    if s.doc("dns-api-set").is_some() {
        body.add_child(quiet("Set. The page shows it at its next refresh."));
    }
    let mut head = Vec::new();
    let mut check = vcol("min-width: 0px;", Vec::new());
    if let Some(Body::DnsCheck(d)) = slot(s, "dns-check", "the DNS API check", &mut check).map(|d| &d.body) {
        let rows = d
            .apis
            .iter()
            .map(|a| Row::texts(vec![a.api.clone(), answer_words(&a.answer), a.url.clone()]))
            .collect();
        check.add_child(table(
            "dns-check",
            &[("API", 12.0), ("Answer", 50.0), ("Asked", 38.0)],
            rows,
            app,
        ));
        check.add_child(quiet(d.advice.clone()));
        head.push(if d.ok {
            badge("the API in use holds the zone", Tone::Ok)
        } else {
            badge("switch the API", Tone::Warn)
        });
    }
    if s.slots.contains_key("dns-check") {
        body.add_child(check);
    }
    col.add_child(card_with("Hetzner DNS API", head, body).with_id(ids::id(id::DNS_API)));
}

fn protection_badge(p: &str) -> Dom {
    match p {
        "both" => badge("both", Tone::Ok),
        "hetzner" => badge("Hetzner's", Tone::Ok),
        "node" => badge("the node's", Tone::Ok),
        "neither" => badge("neither", Tone::Bad),
        _ => badge("unknown", Tone::Warn),
    }
}

/// The firewalls of every node: on a button (it asks Robot per server).
fn firewall_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    body.add_child(form_row(vec![
        if s.fetching("firewall") {
            unable("Check the firewalls", "a check runs", id::FIREWALL_RUN)
        } else {
            primary("Check the firewalls", id::FIREWALL_RUN, app, Act::FirewallCheck)
        },
        quiet(
            "Per node: Robot's firewall (or the block's Cloud Firewall), the node firewall \
             (node.toml [firewall]) and what stands in front of it. Asks Robot once per server.",
        ),
    ]));
    let mut head = Vec::new();
    if let Some(Body::Firewall(d)) = slot(s, "firewall", "the firewalls", &mut body).map(|d| &d.body) {
        let rows = d
            .nodes
            .iter()
            .map(|n| {
                let enable = firewall_toggle(n);
                let (label, stem) = if enable {
                    ("Enable", format!("{}-{}-on", id::FIREWALL_SET, n.node))
                } else {
                    ("Disable", format!("{}-{}-off", id::FIREWALL_SET, n.node))
                };
                let act = Act::PlanNodeFirewall {
                    node: n.node.clone(),
                    enabled: enable,
                };
                Row {
                    label: format!("{} {}", n.node, n.protection),
                    cells: vec![
                        text(n.node.clone()),
                        text(n.block.clone()),
                        text(format!("{} {}", n.hetzner_kind, n.hetzner_state)),
                        text(match (&n.node_state, n.node_configured) {
                            (Some(st), Some(true)) => format!("{st} (configured on)"),
                            (Some(st), _) => st.clone(),
                            (None, Some(true)) => "configured on, no answer".to_string(),
                            (None, _) => "no answer".to_string(),
                        }),
                        protection_badge(&n.protection),
                        button(label, &stem, app, act),
                        text(n.node_error.clone().unwrap_or_default()),
                    ],
                    pick: None,
                    picked: false,
                }
            })
            .collect();
        body.add_child(table(
            "firewall-nodes",
            &[
                ("Node", 8.0),
                ("Block", 7.0),
                ("Hetzner", 26.0),
                ("Node firewall", 18.0),
                ("In front", 11.0),
                ("", 10.0),
                ("", 20.0),
            ],
            rows,
            app,
        ));
        body.add_child(quiet(
            "Enable or Disable changes the node's own firewall (node.toml [firewall]) while it \
             runs. The plan asks first and says what opens, to whom, and what goes away.",
        ));
        for b in &d.blocks {
            if let Some(w) = &b.warning {
                body.add_child(quiet(format!("Warning: {w}")));
            }
        }
        head.push(if d.ok {
            badge("every node has one", Tone::Ok)
        } else {
            badge("a node has none", Tone::Bad)
        });
    }
    // the last Enable / Disable: its result per node, until the next one
    if let Some(Body::Action(a)) = s.doc(FIREWALL_SET_KEY).map(|d| &d.body) {
        let title = if a.done {
            format!("Last change: {}", a.summary)
        } else {
            format!("Last change, not done: {}", a.summary)
        };
        body.add_child(text(title));
        for line in change_lines(a) {
            body.add_child(quiet(line));
        }
    }
    col.add_child(card_with("Firewalls", head, body).with_id(ids::id(id::FIREWALL)));
}

/// The vSwitch: its fields, the plans on and off, every node's state.
fn vswitch_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    body.add_child(form_row(vec![
        field("VLAN id", Field::VswitchVlan, s, app, id::VSWITCH_VLAN, "4000", 80.0),
        field("Subnet", Field::VswitchSubnet, s, app, id::VSWITCH_SUBNET, "10.42.0.0/24", 140.0),
        field("MTU", Field::VswitchMtu, s, app, id::VSWITCH_MTU, "1400", 70.0),
        field("Block (empty: every block)", Field::VswitchBlock, s, app, id::VSWITCH_BLOCK, "b1", 90.0),
    ]));
    body.add_child(form_row(vec![
        primary("Plan: onto the vSwitch", id::VSWITCH_PLAN, app, Act::PlanVswitch(false)),
        button("Plan: off the vSwitch", id::VSWITCH_OFF, app, Act::PlanVswitch(true)),
    ]));
    body.add_child(quiet(
        "Opt-in. Order the vSwitch in Robot and add every server of the block to it first; each \
         node gets the subnet plus its id. The nodes dial each other there only when both have \
         an address on it and it answers; nothing changes for a node without one.",
    ));
    let mut head = Vec::new();
    if let Some(Body::Vswitch(d)) = slot(s, "vswitch", "the vSwitch", &mut body).map(|d| &d.body) {
        let rows = d
            .nodes
            .iter()
            .map(|r| Row {
                label: format!("{} {}", r.node, r.state.as_deref().unwrap_or("unknown")),
                cells: vec![
                    text(r.node.clone()),
                    text(r.row.clone().unwrap_or_else(|| "-".to_string())),
                    match r.state.as_deref() {
                        Some("up") => badge("up", Tone::Ok),
                        Some("failed") => badge("failed", Tone::Bad),
                        Some(other) => badge(other.to_string(), Tone::Muted),
                        None => badge("no answer", Tone::Warn),
                    },
                    text(format!(
                        "{} {}",
                        r.iface.as_deref().unwrap_or(""),
                        r.address.as_deref().unwrap_or("")
                    )),
                    text(if r.in_use { "on the vSwitch" } else { "public address" }),
                    text(r.error.clone().unwrap_or_default()),
                ],
                pick: None,
                picked: false,
            })
            .collect();
        body.add_child(table(
            "vswitch-nodes",
            &[
                ("Node", 8.0),
                ("Row", 14.0),
                ("VLAN", 10.0),
                ("Link", 22.0),
                ("Peers dial", 16.0),
                ("", 30.0),
            ],
            rows,
            app,
        ));
        if d.nodes.iter().any(|r| r.row.is_some()) {
            head.push(if d.ok {
                badge("in use", Tone::Ok)
            } else {
                badge("a VLAN is down", Tone::Bad)
            });
        }
    }
    col.add_child(card_with("vSwitch", head, body).with_id(ids::id(id::VSWITCH)));
}

/// The names the nodes serve from a stale answer, each with a Forget.
fn stale_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    let mut head = Vec::new();
    match slot(s, "dns-stale", "the names served stale", &mut body).map(|d| &d.body) {
        Some(Body::DnsStale(d)) => {
            let mut rows = Vec::new();
            for n in &d.nodes {
                if !n.reachable {
                    rows.push(Row::texts(vec![
                        n.node.clone(),
                        format!("did not answer: {}", n.error.as_deref().unwrap_or("?")),
                    ]));
                    continue;
                }
                for x in &n.names {
                    let stem = format!("forget-{}-{}", n.node, crate::view::slug(&x.name));
                    rows.push(Row {
                        label: format!("{} {}", n.node, x.name),
                        cells: vec![
                            text(n.node.clone()),
                            text(x.name.clone()),
                            text(x.addrs.join(", ")),
                            text(format!(
                                "since {}{}",
                                crate::format::utc(x.stale_since),
                                if x.nxdomain { ", NXDOMAIN" } else { ", no resolver answers" }
                            )),
                            button(
                                "Forget",
                                &stem,
                                app,
                                Act::PlanForget {
                                    name: x.name.clone(),
                                    node: n.node.clone(),
                                },
                            ),
                        ],
                        pick: None,
                        picked: false,
                    });
                }
            }
            if d.total == 0 {
                body.add_child(quiet("No node serves a name from a stale answer."));
            }
            body.add_child(table(
                "dns-stale-names",
                &[
                    ("Node", 8.0),
                    ("Name", 30.0),
                    ("Last answer", 18.0),
                    ("Stale", 30.0),
                    ("", 14.0),
                ],
                rows,
                app,
            ));
            body.add_child(quiet(
                "A node keeps the last answer of a node or block name when the resolvers say it \
                 does not exist (a broken zone is no decision). Forget it when it really does not \
                 exist any more: the plan asks first.",
            ));
            if d.total > 0 {
                head.push(badge(format!("{} stale", d.total), Tone::Warn));
            }
        }
        _ => body.add_child(pending(s, "dns-stale", "the names served stale")),
    }
    col.add_child(card_with("Names served stale", head, body).with_id(ids::id(id::STALE)));
}

/// Network: the firewalls, the vSwitch, the names served stale.
pub fn network_cards(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    firewall_card(col, s, app);
    vswitch_card(col, s, app);
    stale_card(col, s, app);
}

fn firewall_doc(s: &AzCtl) -> Option<&FirewallDoc> {
    match s.doc("firewall").map(|d| &d.body) {
        Some(Body::Firewall(d)) => Some(d),
        _ => None,
    }
}

/// The Overview block card's badge when a node of `block` has neither firewall (once checked).
#[must_use]
pub fn block_badge(s: &AzCtl, block: &str) -> Option<Dom> {
    let bare = bare_nodes(firewall_doc(s)?, block);
    (!bare.is_empty()).then(|| {
        badge(
            t_args("azctl-overview-no-firewall-count", &[("count", Arg::from(bare.len()))]),
            Tone::Bad,
        )
    })
}

/// A node's name in the Overview's table, with the badge when it has neither firewall.
#[must_use]
pub fn node_cell(s: &AzCtl, block: &str, node: &str) -> Dom {
    let bare = firewall_doc(s).is_some_and(|d| bare_nodes(d, block).contains(&node));
    if bare {
        crate::ui::hrow(
            "gap: 6px; align-items: center;",
            vec![text(node.to_string()), badge(tr("azctl-overview-no-firewall"), Tone::Bad)],
        )
    } else {
        text(node.to_string())
    }
}

#[cfg(test)]
#[path = "tests/netops_tests.rs"]
mod tests;
