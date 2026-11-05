//! The nodes' network on AzCtl's pages: which of the failover domain's DNS provider's APIs holds
//! the zone and the check that says so (Settings); what stands in front of every node, with a
//! warning badge on a node and its block when neither the provider's firewall nor the node's own
//! does (Network, and the Overview's
//! blocks once checked); the vSwitch's fields, its plan and every node's state; the names the
//! nodes serve from a stale answer, each with a Forget that asks in the operator's words.

use azul::prelude::*;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    actions::{ActionKind, ActionRequest},
    forms::{Field, Forms},
    ids,
    l10n::{t, t_args, tr, Arg},
    model::Body,
    ui::{
        badge, button, card_help, facts, field, form_row, primary, quiet, table, text, unable,
        vcol, Row, Tone,
    },
    view::{pending, slot},
    Act, AzCtl,
};

/// Whether the environment `env` has a server provider with an API set up (a provider in azctl's
/// configuration whose type lists servers). Only then are the providers' servers asked for and
/// their cards (ordering, provisioning, the private network) shown; an operator who installs
/// servers by hand does not see a provider's controls that can only fail.
#[must_use]
pub fn providers_set_up(config: Option<&crate::model::ConfigDoc>, env: &str) -> bool {
    env_providers(config, env).iter().any(|p| p.capabilities.contains(&azctl::api::Capability::Servers))
}

/// The providers of `env` as `config show` lists them with their types' capabilities (empty
/// while the configuration read is another environment's).
#[must_use]
pub fn env_providers<'a>(config: Option<&'a crate::model::ConfigDoc>, env: &str) -> &'a [azctl::api::ProviderView] {
    match config {
        Some(c) if c.effective.env == env => &c.providers,
        _ => &[],
    }
}

/// The failover domain's DNS provider of `env`: the one `failover_dns` names, else the only
/// provider whose type keeps DNS records.
#[must_use]
pub fn dns_provider<'a>(config: Option<&'a crate::model::ConfigDoc>, env: &str) -> Option<&'a azctl::api::ProviderView> {
    let list = env_providers(config, env);
    let named = config
        .and_then(|c| c.envs.get(env))
        .and_then(|e| e.failover_dns.as_deref())
        .filter(|n| !n.trim().is_empty());
    if let Some(name) = named {
        return list.iter().find(|p| p.name == name);
    }
    let mut able = list.iter().filter(|p| p.capabilities.contains(&azctl::api::Capability::Dns));
    match (able.next(), able.next()) {
        (Some(p), None) => Some(p),
        _ => None,
    }
}

/// The field of a provider's type that picks one of its APIs (its first choice field), with the
/// choices; none when its type has none.
#[must_use]
pub fn api_choice(p: &azctl::api::ProviderView) -> Option<(&str, &[String])> {
    p.choices.iter().next().map(|(k, v)| (k.as_str(), v.as_slice()))
}

// ==== the documents ====

/// `dns check`: which of the DNS provider's APIs answers its token.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct DnsCheckDoc {
    /// The DNS provider (its name in the environment).
    pub provider: String,
    /// Its type.
    #[serde(rename = "type")]
    pub kind: String,
    /// The provider's field that picks the API (empty: one API).
    pub field: String,
    /// The API the field picks now.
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
    /// The provider whose server it is (its name), or `none`.
    pub provider: String,
    /// The provider's firewall's state in words.
    pub provider_state: String,
    /// The provider's firewall is in front of it (none: not known).
    pub provider_active: Option<bool>,
    /// What the node says: `on` (always, since the firewall has no switch), else `off` or
    /// `failed` on an image from before.
    pub node_state: Option<String>,
    /// Where the admin port answers from (IPv4 CIDRs); empty: anyone.
    pub admin_from: Vec<String>,
    /// Why it is not on, or why the node did not answer.
    pub node_error: Option<String>,
    /// `both`, `provider`, `node`, `neither` or `unknown`.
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
        "answered" => t_args(
            match a["zone_found"].as_bool() {
                Some(true) => "azctl-netops-api-zones-found",
                Some(false) => "azctl-netops-api-zones-missing",
                None => "azctl-netops-api-zones",
            },
            &[("zones", Arg::from(num("zones")))],
        ),
        "denied" => t("azctl-netops-api-denied"),
        "gone" => t_args("azctl-netops-api-gone", &[("status", Arg::from(num("status")))]),
        "error" => t_args("azctl-netops-api-error", &[("status", Arg::from(num("status")))]),
        "unreachable" => t_args(
            "azctl-netops-api-unreachable",
            &[("error", Arg::from(a["error"].as_str().unwrap_or("?")))],
        ),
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
            .map_err(|_| t("azctl-form-vlan"))?;
        let subnet = forms.get(Field::VswitchSubnet).trim();
        if !subnet.contains('/') {
            return Err(t("azctl-form-subnet"));
        }
        let mtu: u16 = match forms.get(Field::VswitchMtu).trim() {
            "" => 1400,
            m => m
                .parse()
                .map_err(|_| t("azctl-form-mtu"))?,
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

/// Why a node's firewall is a fault: the node's own firewall is always on, so a node saying
/// `off` or `failed`, or not answering, needs the operator (an old image, a ruleset that did
/// not apply, a node that is down). None: it is on.
#[must_use]
pub fn firewall_fault(n: &NodeFirewall) -> Option<String> {
    match (n.node_state.as_deref(), &n.node_error) {
        (Some("on"), _) => None,
        (Some(state), Some(e)) => Some(format!("{state}: {e}")),
        (Some(state), None) => Some(state.to_string()),
        (None, Some(e)) => Some(e.clone()),
        (None, None) => Some(crate::l10n::t("azctl-keys-no-answer")),
    }
}

/// Where a node's admin port answers from: the CIDRs of `admin_from`, or anyone (a fault to
/// fix: the token alone guards the port then).
#[must_use]
pub fn admin_from_words(n: &NodeFirewall) -> String {
    if n.admin_from.is_empty() {
        crate::l10n::t("azctl-network-admin-anyone")
    } else {
        n.admin_from.join(", ")
    }
}


/// "Forget" on a stale name: `dns forget <name> --node <node>`, planned (the plan's question is
/// the operator's: this name really does not exist any more - forget it).
pub fn forget_request(name: &str, node: &str) -> Result<ActionRequest, String> {
    if name.trim().is_empty() || node.trim().is_empty() {
        return Err(t("azctl-form-name-and-node"));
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

/// The label of the change `providers set` (what the outcome and the status bar call it).
pub const PROVIDERS_SET: &str = "providers set";

/// `providers set <provider> --set <field>=<value>`: one field of a provider that is no secret.
#[must_use]
pub fn provider_set_args(provider: &str, field: &str, value: &str) -> Vec<String> {
    vec![
        "providers".into(),
        "set".into(),
        provider.to_string(),
        "--set".into(),
        format!("{field}={value}"),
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
    pub const VSWITCH: &str = "vswitch";
    pub const VSWITCH_VLAN: &str = "vswitch-vlan";
    pub const VSWITCH_SUBNET: &str = "vswitch-subnet";
    pub const VSWITCH_MTU: &str = "vswitch-mtu";
    pub const VSWITCH_BLOCK: &str = "vswitch-block";
    pub const VSWITCH_PLAN: &str = "vswitch-plan";
    pub const VSWITCH_OFF: &str = "vswitch-off";
    pub const STALE: &str = "dns-stale";
}

/// Settings: the failover domain's DNS provider, the API its type's choice field picks, the
/// buttons that set it, and `dns check`.
pub fn settings_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let config = match s.doc("config").map(|d| &d.body) {
        Some(Body::Config(c)) => Some(c),
        _ => None,
    };
    let Some(provider) = dns_provider(config, s.env_or_dev()) else {
        col.add_child(card_help(
            "azctl-network-dns-api",
            "azctl-network-dns-api-tip",
            Vec::new(),
            quiet(tr("azctl-network-dns-no-provider")),
        ));
        return;
    };
    let mut body = vcol("min-width: 0px;", Vec::new());
    let name = provider.name.as_str();
    let choice = api_choice(provider);
    let current = choice
        .map(|(field, choices)| {
            provider
                .fields
                .get(field)
                .cloned()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| choices.first().cloned().unwrap_or_default())
        })
        .unwrap_or_default();
    body.add_child(facts(vec![
        ("azctl-network-dns-provider", format!("{name} ({})", provider.label)),
        ("azctl-network-in-use", if current.is_empty() { "-".to_string() } else { current.clone() }),
        ("azctl-network-it-carries", t("azctl-network-carries-value")),
    ]));
    let mut row = Vec::new();
    if let Some((field, choices)) = choice {
        for api in choices {
            let stem = format!("{}-{api}", id::DNS_API_SET);
            let label = t_args("azctl-network-use-api", &[("api", Arg::from(api.as_str()))]);
            row.push(if current == *api {
                unable(&label, "azctl-network-api-in-use", &stem)
            } else {
                let act = Act::SetProviderField {
                    provider: name.to_string(),
                    field: field.to_string(),
                    value: api.clone(),
                };
                crate::ui::button_with_tip(&label, &stem, app, act, t("azctl-network-use-api-tip"))
            });
        }
    }
    row.push(if s.fetching("dns-check") {
        unable("azctl-network-check-api", "azctl-network-check-runs", id::DNS_CHECK_RUN)
    } else {
        primary("azctl-network-check-api", id::DNS_CHECK_RUN, app, Act::DnsCheck)
    });
    body.add_child(form_row(row));
    let mut head = Vec::new();
    let mut check = vcol("min-width: 0px;", Vec::new());
    if let Some(Body::DnsCheck(d)) = slot(s, app, "dns-check", "azctl-network-dns-check-slot", &mut check).map(|d| &d.body) {
        let rows = d
            .apis
            .iter()
            .map(|a| Row::texts(vec![a.api.clone(), answer_words(&a.answer), a.url.clone()]))
            .collect();
        check.add_child(table(
            "dns-check",
            &[
                ("azctl-network-col-api", 12.0),
                ("azctl-network-col-answer", 50.0),
                ("azctl-network-col-asked", 38.0),
            ],
            rows,
            app,
        ));
        check.add_child(quiet(d.advice.clone()));
        head.push(if d.ok {
            badge(tr("azctl-network-api-holds-zone"), Tone::Ok)
        } else {
            badge(tr("azctl-network-switch-api"), Tone::Warn)
        });
    }
    if s.slots.contains_key("dns-check") {
        body.add_child(check);
    }
    col.add_child(
        card_help("azctl-network-dns-api", "azctl-network-dns-api-tip", head, body)
            .with_id(ids::id(id::DNS_API)),
    );
}

fn protection_badge(p: &str) -> Dom {
    match p {
        "both" => badge(tr("azctl-network-both"), Tone::Ok),
        "provider" => badge(tr("azctl-network-providers"), Tone::Ok),
        "node" => badge(tr("azctl-network-the-nodes"), Tone::Ok),
        "neither" => badge(tr("azctl-network-neither"), Tone::Bad),
        _ => badge(tr("azctl-word-unknown"), Tone::Warn),
    }
}

/// The firewalls of every node, on a button (it asks the provider per server): the node's own
/// firewall is always on, so the card shows its state, where the admin port answers from and
/// what the provider puts in front; a node not filtering is a fault, not a choice.
fn firewall_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    body.add_child(form_row(vec![if s.fetching("firewall") {
        unable("azctl-network-check-firewalls", "azctl-network-check-runs", id::FIREWALL_RUN)
    } else {
        primary("azctl-network-check-firewalls", id::FIREWALL_RUN, app, Act::FirewallCheck)
    }]));
    let mut head = Vec::new();
    if let Some(Body::Firewall(d)) = slot(s, app, "firewall", "azctl-network-firewalls-slot", &mut body).map(|d| &d.body) {
        let rows = d
            .nodes
            .iter()
            .map(|n| {
                let state = match firewall_fault(n) {
                    None => badge(tr("azctl-network-fw-on"), Tone::Ok),
                    Some(why) => crate::ui::note(
                        t_args("azctl-network-fw-fault", &[("why", Arg::from(why))]),
                        Tone::Bad,
                    ),
                };
                let admin = if n.admin_from.is_empty() {
                    badge(tr("azctl-network-admin-anyone"), Tone::Warn)
                } else {
                    text(admin_from_words(n))
                };
                let provider = if n.provider == "none" || n.provider.is_empty() {
                    quiet(tr("azctl-network-provider-none"))
                } else {
                    text(format!("{} {}", n.provider, n.provider_state))
                };
                Row {
                    label: format!("{} {}", n.node, n.protection),
                    cells: vec![
                        text(n.node.clone()),
                        text(n.block.clone()),
                        state,
                        admin,
                        provider,
                        protection_badge(&n.protection),
                    ],
                    pick: None,
                    picked: false,
                    values: vec![
                        n.node.clone(),
                        n.block.clone(),
                        n.node_state.clone().unwrap_or_default(),
                        n.admin_from.join(", "),
                        format!("{} {}", n.provider, n.provider_state),
                        n.protection.clone(),
                    ],
                    menu: crate::ui::node_menu(&n.node),
                }
            })
            .collect();
        body.add_child(table(
            "firewall-nodes",
            &[
                ("azctl-overview-col-node", 10.0),
                ("azctl-overview-col-block", 8.0),
                ("azctl-network-col-node-firewall", 24.0),
                ("azctl-network-col-admin-from", 22.0),
                ("azctl-network-col-provider", 24.0),
                ("azctl-network-col-in-front", 12.0),
            ],
            rows,
            app,
        ));
        for b in &d.blocks {
            if let Some(w) = &b.warning {
                body.add_child(crate::ui::note(w.clone(), Tone::Bad));
            }
        }
        let faults = d.nodes.iter().filter(|n| firewall_fault(n).is_some()).count();
        head.push(if faults == 0 && d.ok {
            badge(tr("azctl-network-every-node-filters"), Tone::Ok)
        } else {
            badge(
                t_args("azctl-network-nodes-not-filtering", &[("n", Arg::from(faults.max(usize::from(!d.ok))))]),
                Tone::Bad,
            )
        });
    }
    col.add_child(
        card_help("azctl-network-firewalls", "azctl-network-firewalls-tip", head, body)
            .with_id(ids::id(id::FIREWALL)),
    );
}

/// The vSwitch: its fields, the plans on and off, every node's state.
fn vswitch_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    body.add_child(form_row(vec![
        field("azctl-network-vlan", Field::VswitchVlan, s, app, id::VSWITCH_VLAN, "4000", 80.0),
        field("azctl-network-subnet", Field::VswitchSubnet, s, app, id::VSWITCH_SUBNET, "10.42.0.0/24", 140.0),
        field("azctl-network-mtu", Field::VswitchMtu, s, app, id::VSWITCH_MTU, "1400", 70.0),
        field("azctl-network-block", Field::VswitchBlock, s, app, id::VSWITCH_BLOCK, "b1", 90.0),
    ]));
    body.add_child(form_row(vec![
        primary("azctl-network-onto-vswitch", id::VSWITCH_PLAN, app, Act::PlanVswitch(false)),
        button("azctl-network-off-vswitch", id::VSWITCH_OFF, app, Act::PlanVswitch(true)),
    ]));
    let mut head = Vec::new();
    if let Some(Body::Vswitch(d)) = slot(s, app, "vswitch", "azctl-network-vswitch-slot", &mut body).map(|d| &d.body) {
        let rows = d
            .nodes
            .iter()
            .map(|r| Row {
                label: format!("{} {}", r.node, r.state.as_deref().unwrap_or("unknown")),
                cells: vec![
                    text(r.node.clone()),
                    text(r.row.clone().unwrap_or_else(|| "-".to_string())),
                    match r.state.as_deref() {
                        Some("up") => badge(tr("azctl-word-up"), Tone::Ok),
                        Some("failed") => badge(tr("azctl-word-failed"), Tone::Bad),
                        Some(other) => badge(other.to_string(), Tone::Muted),
                        None => badge(tr("azctl-keys-no-answer"), Tone::Warn),
                    },
                    text(format!(
                        "{} {}",
                        r.iface.as_deref().unwrap_or(""),
                        r.address.as_deref().unwrap_or("")
                    )),
                    text(t(if r.in_use { "azctl-network-on-vswitch" } else { "azctl-network-public-address" })),
                    text(r.error.clone().unwrap_or_default()),
                ],
                pick: None,
                picked: false,
                values: Vec::new(),
                menu: Vec::new(),
            })
            .collect();
        body.add_child(table(
            "vswitch-nodes",
            &[
                ("azctl-overview-col-node", 8.0),
                ("azctl-network-col-row", 14.0),
                ("azctl-network-col-vlan", 10.0),
                ("azctl-network-col-link", 22.0),
                ("azctl-network-col-peers-dial", 16.0),
                ("", 30.0),
            ],
            rows,
            app,
        ));
        if d.nodes.iter().any(|r| r.row.is_some()) {
            head.push(if d.ok {
                badge(tr("azctl-network-in-use-badge"), Tone::Ok)
            } else {
                badge(tr("azctl-network-vlan-down"), Tone::Bad)
            });
        }
    }
    col.add_child(
        card_help("azctl-network-vswitch", "azctl-network-vswitch-tip", head, body)
            .with_id(ids::id(id::VSWITCH)),
    );
}

/// The names the nodes serve from a stale answer, each with a Forget.
fn stale_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let mut body = vcol("min-width: 0px;", Vec::new());
    let mut head = Vec::new();
    match slot(s, app, "dns-stale", "azctl-network-stale-slot", &mut body).map(|d| &d.body) {
        Some(Body::DnsStale(d)) => {
            let mut rows = Vec::new();
            for n in &d.nodes {
                if !n.reachable {
                    rows.push(Row::texts(vec![
                        n.node.clone(),
                        t_args("azctl-network-did-not-answer", &[("error", Arg::from(n.error.as_deref().unwrap_or("?")))]),
                    ]));
                    continue;
                }
                for x in &n.names {
                    let stem = format!("forget-{}-{}", n.node, crate::view::slug(&x.name));
                    let mut since = t_args("azctl-network-since", &[("when", Arg::from(crate::format::utc(x.stale_since)))]);
                    since.push_str(&t(if x.nxdomain { "azctl-network-nxdomain" } else { "azctl-network-no-resolver" }));
                    rows.push(Row {
                        label: format!("{} {}", n.node, x.name),
                        cells: vec![
                            text(n.node.clone()),
                            text(x.name.clone()),
                            text(x.addrs.join(", ")),
                            text(since),
                            button(
                                "azctl-network-forget",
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
                        values: Vec::new(),
                        menu: Vec::new(),
                    });
                }
            }
            if d.total == 0 {
                body.add_child(quiet(tr("azctl-network-no-stale")));
            }
            body.add_child(table(
                "dns-stale-names",
                &[
                    ("azctl-overview-col-node", 8.0),
                    ("azctl-network-col-name", 30.0),
                    ("azctl-network-col-last-answer", 18.0),
                    ("azctl-network-col-stale", 30.0),
                    ("", 14.0),
                ],
                rows,
                app,
            ));
            if d.total > 0 {
                head.push(badge(t_args("azctl-network-n-stale", &[("n", Arg::from(d.total))]), Tone::Warn));
            }
        }
        _ => body.add_child(pending(s, "dns-stale", "azctl-network-stale-slot")),
    }
    col.add_child(
        card_help("azctl-network-stale", "azctl-network-stale-tip", head, body)
            .with_id(ids::id(id::STALE)),
    );
}

/// Network, Firewalls & vSwitch: the firewalls and the vSwitch.
pub fn firewalls(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    firewall_card(col, s, app);
    // the private network between the servers is a provider's
    if s.filters.providers {
        vswitch_card(col, s, app);
    }
}

/// Network, Stale names: the names served stale.
pub fn stale(col: &mut Dom, s: &AzCtl, app: &RefAny) {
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
