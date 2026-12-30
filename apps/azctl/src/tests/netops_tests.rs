//! The network views' documents, read from the fixtures the fake azctl answers with, and what the
//! views decide from them: the warning for the nodes with neither firewall, the vSwitch form's
//! plan, the Forget of a stale name, the DNS provider's choice of API (`providers set`), which
//! provider is the failover domain's. No azul types.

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
    let _words = crate::l10n::in_english();
    let Body::DnsCheck(d) = body(fixture!("dns-check.json")) else {
        panic!("dns check reads into its own view");
    };
    assert_eq!((d.configured.as_str(), d.recommended.as_deref(), d.ok), ("legacy", Some("cloud"), false));
    assert_eq!((d.provider.as_str(), d.field.as_str()), ("dns1", "api"));
    assert_eq!(d.apis.len(), 2);
    assert_eq!(answer_words(&d.apis[0].answer), "gone (410)");
    assert_eq!(answer_words(&d.apis[1].answer), "answers: 1 zone(s), the failover zone among them");
    assert_eq!(
        answer_words(&serde_json::json!({"state": "denied"})),
        "refuses the token"
    );
    assert_eq!(
        provider_set_args("dns1", "api", "cloud"),
        vec!["providers", "set", "dns1", "--set", "api=cloud"]
    );
    let Body::Config(c) = body(fixture!("config-show.json")) else {
        panic!("config show");
    };
    let p = dns_provider(Some(&c), "dev").expect("the failover domain's DNS provider");
    assert_eq!(p.name, "dns1");
    assert_eq!(p.fields.get("api").map(String::as_str), Some("legacy"), "Settings shows the API in use");
    let (field, choices) = api_choice(p).expect("its type picks one of its APIs");
    assert_eq!(field, "api");
    assert!(choices.iter().any(|c| c == "cloud"), "{choices:?}");
    assert!(dns_provider(Some(&c), "trial").is_none(), "the configuration read is dev's");
}

#[test]
fn a_node_with_neither_firewall_is_named_and_its_block_warned() {
    let Body::Firewall(d) = body(fixture!("firewall-status.json")) else {
        panic!("firewall status reads into its own view");
    };
    assert_eq!(d.nodes.len(), 3);
    assert_eq!(bare_nodes(&d, "b1"), vec!["n3"], "n1 has the provider's, n2 its own");
    assert!(bare_nodes(&d, "b2").is_empty());
    assert!(d.blocks[0].warning.as_deref().unwrap().contains("mutual TLS"));
    assert!(!d.ok);
}

#[test]
fn the_vswitch_form_plans_vswitch_set_and_refuses_what_is_no_vlan_or_subnet() {
    // the refusals are words of the resources
    let _words = crate::l10n::in_english();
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
    let _words = crate::l10n::in_english();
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
        "firewall status asks the providers per server: on a button, not every 30 s"
    );
}

#[test]
fn the_node_firewall_is_always_on_so_a_node_saying_otherwise_is_a_fault() {
    let _words = crate::l10n::in_english();
    let Body::Firewall(d) = body(fixture!("firewall-status.json")) else {
        panic!("firewall status");
    };
    // n1 and n3 say off (an image from before the switch went away), n2 says on
    let faults: Vec<Option<String>> = d.nodes.iter().map(firewall_fault).collect();
    assert_eq!(faults, vec![Some("off".into()), None, Some("off".into())]);
    let failed = NodeFirewall {
        node_state: Some("failed".into()),
        node_error: Some("nft: no such table".into()),
        ..NodeFirewall::default()
    };
    assert_eq!(firewall_fault(&failed).as_deref(), Some("failed: nft: no such table"));
    let silent = NodeFirewall::default();
    assert!(firewall_fault(&silent).is_some(), "no answer is a fault too");
    assert_eq!(admin_from_words(&d.nodes[1]), "198.51.100.7/32");
    assert_eq!(admin_from_words(&silent), "anyone", "an empty admin_from opens the admin port to anyone");
}

/// The providers' cards show, and their servers are asked for, only where the environment has a
/// provider whose type lists servers in azctl's configuration.
#[test]
fn the_providers_cards_show_only_where_a_server_provider_is_set_up() {
    let view = |name: &str, caps: Vec<azctl::api::Capability>| azctl::api::ProviderView {
        name: name.to_string(),
        kind: format!("example-{name}"),
        capabilities: caps,
        ..azctl::api::ProviderView::default()
    };
    let mut c = crate::model::ConfigDoc::default();
    c.effective.env = "trial".to_string();
    assert!(!providers_set_up(Some(&c), "trial"), "nothing set up");
    assert!(!providers_set_up(None, "trial"), "no configuration read yet");
    c.providers.push(view("bucket1", vec![azctl::api::Capability::ObjectStorage]));
    assert!(!providers_set_up(Some(&c), "trial"), "a bucket lists no servers");
    c.providers.push(view("dc1", vec![azctl::api::Capability::Servers, azctl::api::Capability::Order]));
    assert!(providers_set_up(Some(&c), "trial"));
    assert!(!providers_set_up(Some(&c), "live"), "per environment: the configuration read is trial's");
    let mut f = Filters::default();
    let keys = |f: &Filters| Page::Capacity.fetches(f).into_iter().map(|x| x.key).collect::<Vec<_>>();
    assert!(!keys(&f).contains(&"providers".to_string()));
    f.providers = true;
    assert!(keys(&f).contains(&"providers".to_string()));
}

/// ARCH27 C47: the DNS APIs' answers, the MTU error and the devices count were English literals,
/// so a German window showed them in English. Each is a key that both languages have, with
/// words of their own.
#[test]
fn c47_the_dns_answers_are_words_of_both_languages() {
    let _words = crate::l10n::in_english();
    let value = |src: &str, key: &str| -> Option<String> {
        src.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix(" = ").map(str::to_string))
    };
    for key in [
        "azctl-netops-api-zones",
        "azctl-netops-api-zones-found",
        "azctl-netops-api-zones-missing",
        "azctl-netops-api-denied",
        "azctl-netops-api-gone",
        "azctl-netops-api-error",
        "azctl-netops-api-unreachable",
        "azctl-form-mtu",
        "azctl-connections-active-of",
        "azctl-servers-terms-hint",
        "azctl-local-name-hint",
    ] {
        let en = value(crate::l10n::EN, key).unwrap_or_else(|| panic!("{key} in en.ftl"));
        let de = value(crate::l10n::DE, key).unwrap_or_else(|| panic!("{key} in de.ftl"));
        assert_ne!(en, de, "{key}: German words of its own");
    }
    assert_eq!(
        answer_words(&serde_json::json!({"state": "unreachable", "error": "timeout"})),
        "no answer: timeout"
    );
}
