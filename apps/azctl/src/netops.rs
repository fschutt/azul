//! The nodes' network on AzCtl's pages: which Hetzner DNS API holds the zones and the check that
//! says so (Settings); what stands in front of every node, with a warning badge on a node and its
//! block when neither Hetzner's firewall nor the node's own does (Network, and the Overview's
//! blocks once checked); the vSwitch's fields, its plan and every node's state; the names the
//! nodes serve from a stale answer, each with a Forget that asks in the operator's words.

use azul::prelude::*;
use serde::Deserialize;
use serde_json::Value;

use crate::{
    actions::ActionRequest,
    forms::{Field, Forms},
    ids,
    model::Body,
    ui::{badge, button, card, card_with, facts, field, form_row, primary, quiet, table, text, unable, vcol, Row, Tone},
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
    pub configured: String,
    pub zone_id: Option<String>,
    pub domain: String,
    pub apis: Vec<ApiCheck>,
    pub recommended: Option<String>,
    pub ok: bool,
    pub advice: String,
}

/// One API's answer in `dns check`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ApiCheck {
    pub api: String,
    pub url: String,
    /// `{"state": "answered" | "denied" | "gone" | "error" | "unreachable", ...}`.
    pub answer: Value,
}

/// `firewall status`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FirewallDoc {
    pub nodes: Vec<NodeFirewall>,
    pub blocks: Vec<BlockFirewall>,
    pub ok: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NodeFirewall {
    pub node: String,
    pub block: String,
    pub ip: Option<String>,
    pub hetzner_kind: String,
    pub hetzner_state: String,
    pub hetzner_active: Option<bool>,
    pub node_configured: Option<bool>,
    pub node_state: Option<String>,
    pub node_error: Option<String>,
    /// `both`, `hetzner`, `node`, `neither` or `unknown`.
    pub protection: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct BlockFirewall {
    pub block: String,
    pub nodes: usize,
    pub neither: usize,
    pub warning: Option<String>,
}

/// `vswitch status`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct VswitchDoc {
    pub nodes: Vec<VswitchRow>,
    pub ok: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct VswitchRow {
    pub node: String,
    pub node_id: i64,
    pub row: Option<String>,
    pub state: Option<String>,
    pub iface: Option<String>,
    pub address: Option<String>,
    pub vlan_id: Option<u64>,
    pub mtu: Option<u64>,
    pub error: Option<String>,
    pub in_use: bool,
}

/// `dns stale`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StaleDoc {
    pub nodes: Vec<NodeStale>,
    pub total: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct NodeStale {
    pub node: String,
    pub node_id: i64,
    pub reachable: bool,
    pub error: Option<String>,
    pub own_zones: Vec<String>,
    pub names: Vec<StaleName>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StaleName {
    pub name: String,
    pub addrs: Vec<String>,
    pub answered_at: i64,
    pub stale_since: i64,
    pub nxdomain: bool,
    pub own: bool,
    pub error: String,
}

// ==== what the views decide ====

/// An API's answer in words.
#[must_use]
pub fn answer_words(a: &Value) -> String {
    let _ = a;
    String::new()
}

/// The nodes of `block` with neither firewall in front of them.
#[must_use]
pub fn bare_nodes<'a>(d: &'a FirewallDoc, block: &str) -> Vec<&'a str> {
    let _ = (d, block);
    Vec::new()
}

/// The vSwitch form's plan: `vswitch set --vlan .. --subnet .. --mtu .. [--block ..]`, or with
/// `off` `vswitch set --off [--block ..]`.
pub fn vswitch_request(forms: &Forms, off: bool) -> Result<ActionRequest, String> {
    let _ = (forms, off);
    Err("not built".into())
}

/// "Forget" on a stale name: `dns forget <name> --node <node>`, planned (the plan's question is
/// the operator's: this name really does not exist any more - forget it).
pub fn forget_request(name: &str, node: &str) -> Result<ActionRequest, String> {
    let _ = (name, node);
    Err("not built".into())
}

/// `config set hetzner.dns_api <api>`.
#[must_use]
pub fn dns_api_args(api: &str) -> Vec<String> {
    let _ = api;
    Vec::new()
}

// ==== the views ====

/// Settings: the Hetzner DNS API in use, the buttons that set it, and `dns check`.
pub fn settings_card(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let _ = (col, s, app);
}

/// Network: the firewalls, the vSwitch, the names served stale.
pub fn network_cards(col: &mut Dom, s: &AzCtl, app: &RefAny) {
    let _ = (col, s, app);
}

/// The Overview block card's badge when a node of `block` has neither firewall (once checked).
#[must_use]
pub fn block_badge(s: &AzCtl, block: &str) -> Option<Dom> {
    let _ = (s, block);
    None
}

/// A node's name in the Overview's table, with the badge when it has neither firewall.
#[must_use]
pub fn node_cell(s: &AzCtl, block: &str, node: &str) -> Dom {
    let _ = (s, block);
    text(node.to_string())
}

#[allow(dead_code)]
fn unused(app: &RefAny) -> Vec<Dom> {
    vec![
        badge("", Tone::Muted),
        button("", "", app, Act::Refresh),
        card("", vcol("", Vec::new())),
        card_with("", Vec::new(), vcol("", Vec::new())),
        facts(Vec::new()),
        form_row(Vec::new()),
        primary("", "", app, Act::Refresh),
        quiet(""),
        unable("", "", ""),
    ]
}

#[allow(dead_code)]
fn unused2(s: &AzCtl, app: &RefAny, col: &mut Dom) -> Option<Dom> {
    let _ = (ids::CONFIG, Field::AzctlPath, Body::Other(Value::Null));
    let _ = slot(s, "", "", col);
    let _ = pending(s, "", "");
    let _ = field("", Field::AzctlPath, s, app, "", "", 1.0);
    Some(table("", &[], Vec::<Row>::new(), app))
}

#[cfg(test)]
#[path = "tests/netops_tests.rs"]
mod tests;
