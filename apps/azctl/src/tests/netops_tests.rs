//! The network views' documents, read from the fixtures the fake azctl answers with, and what the
//! views decide from them: the warning for the nodes with neither firewall, the vSwitch form's
//! plan, the Forget of a stale name, the Hetzner DNS API's `config set`. No azul types.

use super::*;
use crate::actions::ActionKind;
use crate::model::{parse, Parsed};
use crate::pages::{Filters, Page};

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("../../fixtures/", $name))
    };
}

fn body(text: &str) -> Body {
    match parse(text, Some(0)) {
        Parsed::Doc(d) => d.body,
        other => panic!("not a document: {other:?}"),
    }
}

#[test]
fn the_dns_check_reads_which_api_holds_the_zone_and_what_to_set() {
    let Body::DnsCheck(d) = body(fixture!("dns-check.json")) else {
        panic!("dns check reads into its own view");
    };
    assert_eq!((d.configured.as_str(), d.recommended.as_deref(), d.ok), ("legacy", Some("cloud"), false));
    assert_eq!(d.apis.len(), 2);
    assert_eq!(answer_words(&d.apis[0].answer), "gone (410)");
    assert_eq!(answer_words(&d.apis[1].answer), "answers: 1 zone(s), the failover zone among them");
    assert_eq!(
        answer_words(&serde_json::json!({"state": "denied"})),
        "refuses the token"
    );
    assert_eq!(
        dns_api_args("cloud"),
        vec!["config", "set", "hetzner.dns_api", "cloud"]
    );
    let Body::Config(c) = body(fixture!("config-show.json")) else {
        panic!("config show");
    };
    assert_eq!(c.hetzner.dns_api, "legacy", "Settings shows the API in use");
}

#[test]
fn a_node_with_neither_firewall_is_named_and_its_block_warned() {
    let Body::Firewall(d) = body(fixture!("firewall-status.json")) else {
        panic!("firewall status reads into its own view");
    };
    assert_eq!(d.nodes.len(), 3);
    assert_eq!(bare_nodes(&d, "b1"), vec!["n3"], "n1 has Robot's, n2 its own");
    assert!(bare_nodes(&d, "b2").is_empty());
    assert!(d.blocks[0].warning.as_deref().unwrap().contains("mutual TLS"));
    assert!(!d.ok);
}

#[test]
fn the_vswitch_form_plans_vswitch_set_and_refuses_what_is_no_vlan_or_subnet() {
    let Body::Vswitch(d) = body(fixture!("vswitch-status.json")) else {
        panic!("vswitch status reads into its own view");
    };
    assert!(d.nodes[0].in_use && !d.nodes[1].in_use);
    assert!(d.nodes[1].error.as_deref().unwrap().contains("VLAN_8021Q"));
    let mut f = Forms::default();
    f.set(Field::VswitchVlan, "4000");
    f.set(Field::VswitchSubnet, "10.42.0.0/24");
    f.set(Field::VswitchMtu, "");
    f.set(Field::VswitchBlock, "b1");
    let r = vswitch_request(&f, false).unwrap();
    assert_eq!(r.kind, ActionKind::VswitchSet);
    assert_eq!(
        r.args,
        vec!["vswitch", "set", "--vlan", "4000", "--subnet", "10.42.0.0/24", "--mtu", "1400", "--block", "b1"]
    );
    assert_eq!(r.plan_args().last().map(String::as_str), Some("--dry-run"));
    let off = vswitch_request(&f, true).unwrap();
    assert_eq!(off.args, vec!["vswitch", "set", "--off", "--block", "b1"]);
    f.set(Field::VswitchVlan, "forty");
    assert!(vswitch_request(&f, false).unwrap_err().contains("VLAN"));
    f.set(Field::VswitchVlan, "4000");
    f.set(Field::VswitchSubnet, "");
    assert!(vswitch_request(&f, false).unwrap_err().contains("subnet"));
    f.set(Field::VswitchSubnet, "10.42.0.0/24");
    f.set(Field::VswitchMtu, "big");
    assert!(vswitch_request(&f, false).unwrap_err().contains("MTU"));
}

#[test]
fn a_stale_name_is_forgotten_on_its_node_after_the_plan_asks_in_the_operator_s_words() {
    let Body::DnsStale(d) = body(fixture!("dns-stale.json")) else {
        panic!("dns stale reads into its own view");
    };
    assert_eq!(d.total, 1);
    let n = &d.nodes[0].names[0];
    assert!(n.nxdomain && n.own);
    assert!(!d.nodes[2].reachable);
    let r = forget_request(&n.name, &d.nodes[0].node).unwrap();
    assert_eq!(r.kind, ActionKind::DnsForget);
    assert_eq!(r.args, vec!["dns", "forget", "n9.s3-trial.azlin.io", "--node", "n1"]);
    assert!(forget_request("", "n1").is_err());
    let Body::Action(plan) = body(fixture!("dns-forget-plan.json")) else {
        panic!("the plan");
    };
    assert!(
        plan.summary.contains("this name really doesn't exist any more - forget it"),
        "the confirm's title: {}",
        plan.summary
    );
    assert!(plan.destructive, "Confirm wears the danger face");
}

#[test]
fn the_network_page_fetches_the_vswitch_and_the_stale_names_and_checks_the_firewalls_on_a_button() {
    let keys: Vec<String> = Page::Network
        .fetches(&Filters::default())
        .into_iter()
        .map(|f| f.key)
        .collect();
    assert!(keys.contains(&"vswitch".to_string()) && keys.contains(&"dns-stale".to_string()), "{keys:?}");
    assert!(
        !keys.contains(&"firewall".to_string()),
        "firewall status asks Robot per server: on a button, not every 30 s"
    );
}

#[test]
fn a_node_s_firewall_goes_on_or_off_from_its_row_after_a_plan_and_the_card_keeps_the_result() {
    let Body::Firewall(d) = body(fixture!("firewall-status.json")) else {
        panic!("firewall status");
    };
    // n1 off (Robot's in front), n2 on, n3 off: n2 offers Disable, the others Enable
    let offers: Vec<bool> = d.nodes.iter().map(firewall_toggle).collect();
    assert_eq!(offers, vec![true, false, true]);
    let failed = NodeFirewall {
        node_state: Some("failed".into()),
        ..NodeFirewall::default()
    };
    assert!(!firewall_toggle(&failed), "enabled but not applied: Disable");
    let unknown = NodeFirewall {
        node_configured: Some(true),
        ..NodeFirewall::default()
    };
    assert!(!firewall_toggle(&unknown), "no answer: the copy says it is on");
    let r = firewall_set_request("n3", true).unwrap();
    assert_eq!(r.kind, ActionKind::FirewallSet);
    assert_eq!(r.args, vec!["firewall", "set", "--node", "n3", "--enabled", "true"]);
    assert_eq!(r.plan_args().last().map(String::as_str), Some("--dry-run"));
    assert_eq!(firewall_set_request("n2", false).unwrap().args[5], "false");
    assert!(firewall_set_request(" ", true).is_err());
    let Body::Action(plan) = body(fixture!("firewall-set-plan.json")) else {
        panic!("the plan");
    };
    assert!(plan.dry_run && plan.summary.contains("n3"), "{}", plan.summary);
    assert!(
        plan.warnings.iter().any(|w| w.contains("198.51.100.7/32")),
        "the confirm says where the admin port still answers from: {:?}",
        plan.warnings
    );
    let Body::Action(done) = body(fixture!("firewall-set-done.json")) else {
        panic!("the result");
    };
    let lines = change_lines(&done);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].starts_with("n3: on"), "{lines:?}");
    assert!(lines[0].contains("198.51.100.7/32"), "{lines:?}");
    assert_eq!(ActionKind::FirewallSet.label(), "firewall set");
}
