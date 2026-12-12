//! The one-click journey over real sockets: the test DNS server, the signing service and the
//! provider simulator each on a port, the app's own code on every step, and the file that says
//! where the stack is, which refuses anything outside this machine.

use azworkspace_core::{
    cloudflare::{Cloudflare, Endpoints},
    dns_records::{mail_records, verify, State},
    domain_connect::{apply_url, discover, mail_variables, ApplyRequest, Service, SignatureOrder},
    limits::Limits,
    stalwart_plan::Secret,
};
use serde_json::{json, Value};

use crate::{
    browser::Browser,
    dc_e2e_tests::spec,
    dc_sim::Config,
    lab::DOMAIN,
    stack::{LocalConfig, LocalStack},
};

fn states(stack: &LocalStack) -> Vec<State> {
    let mut rows = mail_records(&spec());
    verify(&stack.config.dns(), &mut rows);
    rows.into_iter().map(|r| r.state).collect()
}

#[test]
fn the_journey_over_real_sockets_ends_with_the_records_in_dns_for_every_provider() {
    for provider in [Config::cloudflare(), Config::godaddy(), Config::other()] {
        let name = format!("{:?}", provider.flavour);
        let stack = LocalStack::start(provider).unwrap();
        let transport = stack.config.transport().unwrap();
        let dns = stack.config.dns();
        let found = discover(&dns, &transport, DOMAIN, Service::MailStalwart, &Limits::default()).unwrap();
        assert!(states(&stack).iter().all(|s| *s == State::Missing), "{name}: nothing is there yet");

        let variables = mail_variables(&spec()).unwrap();
        let signer = stack.config.signer().unwrap();
        let url = apply_url(
            &ApplyRequest {
                settings: found.settings.as_ref().unwrap(),
                service: Service::MailStalwart,
                zone: &found.zone,
                host: None,
                variables: &variables,
                groups: None,
                state: Some("sock-1"),
                order: SignatureOrder::default(),
            },
            Some(&signer),
        )
        .unwrap();

        let browser = Browser::new(&transport);
        let page = browser.get(&url).unwrap();
        assert_eq!(page.status, 200, "{name}: {}", page.body);
        assert!(states(&stack).iter().all(|s| *s == State::Missing), "{name}: the provider writes nothing before the user says yes");
        let back = browser.post(&page.form_ending("approve").unwrap()).unwrap();
        assert_eq!(back.status, 302, "{name}");
        assert!(back.location.as_deref().unwrap().starts_with("https://workspace.azlin.io/domainconnect/done"), "{name}");
        assert!(states(&stack).iter().all(|s| *s == State::Found), "{name}: {:?}", states(&stack));

        let counters = stack.lab.signer.counters();
        assert_eq!(counters.signed, 1, "{name}: one link, one signature");
    }
}

#[test]
fn the_cloudflare_api_is_there_beside_every_provider_over_a_socket() {
    // for Cloudflare the API and the Domain Connect API are one host; for the others the API has its own port
    for provider in [Config::cloudflare(), Config::godaddy()] {
        let name = format!("{:?}", provider.flavour);
        let stack = LocalStack::start(provider).unwrap();
        let transport = stack.config.transport().unwrap();
        let api = Cloudflare::new(&transport, Secret::new(&stack.config.cloudflare_token), Endpoints::production(), Limits::default());
        assert_eq!(api.verify_token().unwrap().status, "active", "{name}");
        let zone = api.find_zone(DOMAIN).unwrap().unwrap();
        assert_eq!(zone.name, DOMAIN, "{name}");
        // a call with another token is refused the way Cloudflare refuses it
        let other = Cloudflare::new(&transport, Secret::new("not-the-token"), Endpoints::production(), Limits::default());
        assert!(other.verify_token().is_err(), "{name}");
        // and the Domain Connect side of the same host still answers
        let settings = Browser::new(&transport).get(&format!("https://{}{}/v2/{DOMAIN}/settings", stack.lab.provider.config().api_host, stack.lab.provider.config().api_path)).unwrap();
        assert_eq!(settings.status, 200, "{name}: {}", settings.body);
    }
}

#[test]
fn the_return_page_and_the_logo_are_served_under_the_real_name_of_the_site() {
    let stack = LocalStack::start(Config::other()).unwrap();
    let transport = stack.config.transport().unwrap();
    let browser = Browser::new(&transport);
    let done = browser.get("https://workspace.azlin.io/domainconnect/done").unwrap();
    assert_eq!(done.status, 200);
    assert!(done.body.contains("<html"), "{}", done.body);
    let logo = browser.get("https://workspace.azlin.io/logo.svg").unwrap();
    assert_eq!(logo.status, 200);
    assert!(logo.body.contains("<svg"));
    let missing = browser.get("https://workspace.azlin.io/nothing-here").unwrap();
    assert_eq!(missing.status, 404);
}

#[test]
fn a_link_the_policy_refuses_comes_back_as_the_apps_words_over_the_socket() {
    let stack = LocalStack::start(Config::cloudflare()).unwrap();
    let signer = stack.config.signer().unwrap();
    let refused = azworkspace_core::domain_connect::UrlSigner::sign(&signer, "domain=example.org&evil=1").unwrap_err();
    assert_eq!(refused.key, "azworkspace-dc-signer-refused");
    assert_eq!(stack.lab.signer.counters().signed, 0);
}

#[test]
fn the_file_of_a_stack_is_read_back_the_same() {
    let stack = LocalStack::start(Config::godaddy()).unwrap();
    let text = stack.config.to_json();
    let back = LocalConfig::from_json(&text).unwrap();
    assert_eq!(back, stack.config);
    assert_eq!(back.provider, "godaddy");
    assert!(back.routes.iter().any(|(host, _)| host == "workspace.azlin.io"));
}

fn file_with(change: impl FnOnce(&mut Value)) -> String {
    let stack = LocalStack::start(Config::other()).unwrap();
    let mut value: Value = serde_json::from_str(&stack.config.to_json()).unwrap();
    change(&mut value);
    value.to_string()
}

#[test]
fn a_file_that_points_outside_this_machine_is_refused() {
    let https = file_with(|v| v["signer_url"] = json!("https://workspace.azlin.io/domainconnect/sign"));
    assert!(LocalConfig::from_json(&https).unwrap_err().contains("signer_url"));
    let remote_http = file_with(|v| v["signer_url"] = json!("http://192.0.2.1:8787/domainconnect/sign"));
    assert!(LocalConfig::from_json(&remote_http).unwrap_err().contains("signer_url"));
    let resolver = file_with(|v| v["resolver"] = json!("1.1.1.1:53"));
    assert!(LocalConfig::from_json(&resolver).unwrap_err().contains("resolver"));
    let route = file_with(|v| v["routes"][0]["address"] = json!("203.0.113.9:443"));
    assert!(LocalConfig::from_json(&route).unwrap_err().contains("loopback"));
    let word = file_with(|v| v["resolver"] = json!("localhost:53"));
    assert!(LocalConfig::from_json(&word).is_err());
}

#[test]
fn a_file_of_another_format_or_with_a_field_missing_is_refused() {
    let format = file_with(|v| v["format"] = json!(2));
    assert!(LocalConfig::from_json(&format).is_err());
    let missing = file_with(|v| {
        v.as_object_mut().unwrap().remove("domain");
    });
    assert!(LocalConfig::from_json(&missing).unwrap_err().contains("domain"));
    assert!(LocalConfig::from_json("[]").is_err());
    assert!(LocalConfig::from_json("").is_err());
}
