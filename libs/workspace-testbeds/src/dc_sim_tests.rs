//! The Domain Connect provider simulator: what it answers for the settings and the probe, which
//! links it refuses (and why), what approve and cancel do to the zone, and where each flavour
//! differs. The links are built by the app's own code and signed by the real signing service; the
//! cases the service would never sign are signed by hand with the test key.

use azworkspace_core::{
    dns_records::{DkimAlgorithm, DkimKey, DmarcPolicy, MailSpec},
    domain_connect::{apply_url, discover, mail_variables, percent_encode, ApplyRequest, Discovery, Route, Service, SignatureOrder, TemplateState, REDIRECT_URI},
    limits::Limits,
};
use azworkspace_signer::{
    rs256::{base64_encode, PrivateKey},
    throwaway::{key_one, key_two},
};

use crate::{
    browser::Browser,
    dc_sim::{Behaviour, Config, Event, Flavour},
    dns_server::Rdata,
    lab::{Lab, DOMAIN, SERVER_IP},
};

fn lab(config: Config) -> Lab {
    Lab::new(config).unwrap()
}

fn spec() -> MailSpec {
    MailSpec {
        domain: DOMAIN.to_string(),
        server_ip: Some(SERVER_IP.to_string()),
        dkim: vec![
            DkimKey { selector: "azlin1".to_string(), algorithm: DkimAlgorithm::Rsa, public_key: "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAtV2Ghjm".to_string() },
            DkimKey { selector: "azlined1".to_string(), algorithm: DkimAlgorithm::Ed25519, public_key: "e4EJRGw57q5WFRZ9L9ruOYs3qfbptpUx3HC8KIYjUxA=".to_string() },
        ],
        dmarc: DmarcPolicy::None,
    }
}

fn found(lab: &Lab, service: Service) -> Discovery {
    discover(&lab.dns, &lab.net, DOMAIN, service, &Limits::default()).unwrap()
}

/// The link the app builds for the mail template, signed by the real service.
fn mail_link(lab: &Lab, order: SignatureOrder, groups: Option<&str>) -> String {
    let discovery = found(lab, Service::MailStalwart);
    let variables = mail_variables(&spec()).unwrap();
    let request = ApplyRequest {
        settings: discovery.settings.as_ref().unwrap(),
        service: Service::MailStalwart,
        zone: &discovery.zone,
        host: None,
        variables: &variables,
        groups,
        state: Some("s-1"),
        order,
    };
    apply_url(&request, Some(&lab.url_signer())).unwrap()
}

fn page(lab: &Lab, url: &str) -> crate::browser::Page {
    Browser::new(&lab.net).get(url).unwrap()
}

/// The query of a mail link with these changes, sorted and encoded the way the app writes it.
fn mail_query(change: impl Fn(&mut Vec<(String, String)>)) -> String {
    let mut pairs: Vec<(String, String)> = [
        ("domain", DOMAIN),
        ("redirect_uri", REDIRECT_URI),
        ("state", "s-1"),
        ("ip", SERVER_IP),
        ("dkimselector", "azlin1"),
        ("dkimrsakey", "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAtV2Ghjm"),
        ("dkimedselector", "azlined1"),
        ("dkimedkey", "e4EJRGw57q5WFRZ9L9ruOYs3qfbptpUx3HC8KIYjUxA="),
        ("dmarcpolicy", "none"),
    ]
    .iter()
    .map(|(n, v)| ((*n).to_string(), (*v).to_string()))
    .collect();
    change(&mut pairs);
    pairs.sort();
    pairs.iter().map(|(n, v)| format!("{}={}", percent_encode(n), percent_encode(v))).collect::<Vec<_>>().join("&")
}

/// A link signed by hand with `key`: the cases the signing service refuses to sign.
fn hand_link(lab: &Lab, key: &PrivateKey, query: &str, key_name: &str) -> String {
    let sig = percent_encode(&base64_encode(&key.sign(query.as_bytes()).unwrap()));
    format!("{}/v2/domainTemplates/providers/azlin.io/services/mail-stalwart/apply?{query}&key={key_name}&sig={sig}", lab.provider.config().url_sync_ux())
}

fn rejected(lab: &Lab, url: &str) -> &'static str {
    let reply = page(lab, url);
    assert_eq!(reply.status, 400, "{}", reply.body);
    assert!(reply.body.contains("Something went wrong"));
    match lab.provider.events().last() {
        Some(Event::Rejected(code)) => code,
        other => panic!("{other:?}"),
    }
}

fn all_flavours() -> [Config; 3] {
    [Config::cloudflare(), Config::godaddy(), Config::other()]
}

#[test]
fn each_flavour_answers_the_settings_and_the_probe_the_way_the_app_reads_them() {
    for config in all_flavours() {
        let lab = lab(config.clone());
        let discovery = found(&lab, Service::MailStalwart);
        assert_eq!(discovery.zone, DOMAIN);
        assert_eq!(discovery.endpoint.as_deref(), Some(config.discovery_value().as_str()));
        let settings = discovery.settings.as_ref().unwrap();
        assert_eq!(settings.provider_id, config.provider_id);
        let own_name = config.display_name.as_deref().unwrap_or(&config.provider_name);
        let shown = match config.flavour {
            Flavour::Cloudflare | Flavour::GoDaddy => own_name.to_string(),
            // a company that the app does not know: the host of its page stands beside the name that it gives itself
            Flavour::Other => format!("{own_name} ({})", config.ux_host),
        };
        assert_eq!(discovery.provider_name(), Some(shown));
        assert_eq!(settings.url_sync_ux.as_deref(), Some(config.url_sync_ux().as_str()));
        assert_eq!(discovery.template, TemplateState::Known, "{:?}", config.flavour);
        assert_eq!(discovery.route(true), Route::Automatic);
    }
}

#[test]
fn a_domain_the_provider_does_not_host_has_no_settings() {
    let lab = lab(Config::godaddy());
    let reply = Browser::new(&lab.net).get("https://domainconnect.api.godaddy.com/v2/stranger.org/settings").unwrap();
    assert_eq!(reply.status, 404);
}

#[test]
fn a_template_that_is_not_turned_on_answers_404_and_the_link_is_refused() {
    let lab = lab(Config::cloudflare());
    let link = mail_link(&lab, SignatureOrder::KeyThenSig, None);
    lab.provider.set_onboarded("mail-stalwart", false);
    let discovery = found(&lab, Service::MailStalwart);
    assert_eq!(discovery.template, TemplateState::NotOnboarded);
    assert!(matches!(discovery.route(true), Route::Checklist { why } if why.key == "azworkspace-dc-why-no-template"));
    assert_eq!(rejected(&lab, &link), "unknown-template");
    // the other two are still on
    assert_eq!(found(&lab, Service::PagesProxy).template, TemplateState::Known);
    lab.provider.set_onboarded("mail-stalwart", true);
    assert_eq!(found(&lab, Service::MailStalwart).template, TemplateState::Known);
}

#[test]
fn a_provider_that_answers_oddly_is_not_checked_and_never_an_error() {
    let lab = lab(Config::other());
    lab.provider.set_behaviour(Behaviour::ProbeStatus(503));
    let discovery = found(&lab, Service::MailStalwart);
    assert_eq!(discovery.template, TemplateState::NotChecked);
    assert!(discovery.problems.iter().any(|p| p.key == "azworkspace-dc-probe-status"));
    assert!(matches!(discovery.route(true), Route::Checklist { why } if why.key == "azworkspace-dc-why-unchecked"));

    lab.provider.set_behaviour(Behaviour::SettingsStatus(500));
    let discovery = found(&lab, Service::MailStalwart);
    assert!(discovery.settings.is_none());
    assert!(discovery.problems.iter().any(|p| p.key == "azworkspace-dc-settings-status"));
    assert!(matches!(discovery.route(true), Route::Checklist { .. }));
}

#[test]
fn a_provider_that_does_not_answer_at_all_is_a_checklist_not_an_error() {
    let lab = lab(Config::godaddy());
    lab.net.break_host("domainconnect.api.godaddy.com", "timed out");
    let discovery = found(&lab, Service::MailStalwart);
    assert!(discovery.settings.is_none());
    assert!(discovery.problems.iter().any(|p| p.key == "azworkspace-dc-settings-unreachable"));
    assert!(matches!(discovery.route(true), Route::Checklist { why } if why.key == "azworkspace-dc-why-unreadable"));
}

#[test]
fn a_good_link_shows_what_will_change_and_writes_nothing_until_approved() {
    let lab = lab(Config::godaddy());
    let url = mail_link(&lab, SignatureOrder::KeyThenSig, None);
    let opened = page(&lab, &url);
    assert_eq!(opened.status, 200);
    for expect in ["A mail.example.org 203.0.113.7", "MX example.org mail.example.org", "TXT azlin1._domainkey.example.org", "TXT _dmarc.example.org", "TXT _smtp._tls.example.org", "SPFM example.org mx"] {
        assert!(opened.body.contains(expect), "{expect} in {}", opened.body);
    }
    assert_eq!(opened.forms().len(), 2);
    assert!(opened.form_ending("approve").is_some() && opened.form_ending("cancel").is_some());
    assert_eq!(lab.provider.pending().len(), 1);
    assert!(lab.zone.texts("mail.example.org", 1).is_empty());
    assert!(lab.zone.texts("_dmarc.example.org", 16).is_empty());
}

#[test]
fn approve_writes_the_records_and_sends_the_browser_back_with_the_state_and_cancel_writes_nothing() {
    let lab = lab(Config::other());
    let browser = Browser::new(&lab.net);
    let opened = page(&lab, &mail_link(&lab, SignatureOrder::KeyThenSig, None));
    let approved = browser.post(&opened.form_ending("approve").unwrap()).unwrap();
    assert_eq!(approved.status, 302);
    assert_eq!(approved.location.as_deref(), Some("https://workspace.azlin.io/domainconnect/done?state=s-1"));
    assert_eq!(lab.zone.texts("mail.example.org", 1), ["203.0.113.7"]);
    assert_eq!(lab.zone.texts("example.org", 15), ["10 mail.example.org"]);
    assert_eq!(lab.zone.texts("example.org", 16), ["v=spf1 mx ~all"]);
    assert_eq!(lab.zone.texts("_dmarc.example.org", 16), ["v=DMARC1; p=none; rua=mailto:postmaster@example.org"]);
    assert_eq!(lab.zone.texts("_smtp._tls.example.org", 16), ["v=TLSRPTv1; rua=mailto:postmaster@example.org"]);
    assert!(lab.provider.pending().is_empty());
    // the same button twice does nothing the second time
    assert_eq!(browser.post(&opened.form_ending("approve").unwrap()).unwrap().status, 400);
    // and the page the browser lands on is ours, with no script
    let landed = browser.get(approved.location.as_deref().unwrap()).unwrap();
    assert_eq!(landed.status, 200);
    assert!(landed.body.contains("Back to Azlin Workspace") && !landed.body.contains("<script"));

    // cancel on a second lab: nothing is written, the redirect says access_denied
    let other = self::lab(Config::other());
    let opened = page(&other, &mail_link(&other, SignatureOrder::KeyThenSig, None));
    let cancelled = Browser::new(&other.net).post(&opened.form_ending("cancel").unwrap()).unwrap();
    assert_eq!(cancelled.location.as_deref(), Some("https://workspace.azlin.io/domainconnect/done?state=s-1&error=access_denied"));
    assert!(other.zone.texts("mail.example.org", 1).is_empty());
    assert_eq!(other.provider.events().last(), Some(&Event::Cancelled(1)));
}

#[test]
fn a_link_that_was_changed_after_it_was_signed_is_refused() {
    let lab = lab(Config::godaddy());
    let url = mail_link(&lab, SignatureOrder::KeyThenSig, None);
    // somebody points the mail at their own server
    assert_eq!(rejected(&lab, &url.replace("ip=203.0.113.7", "ip=198.51.100.66")), "bad-signature");
    assert!(lab.provider.pending().is_empty());
}

#[test]
fn a_link_signed_with_another_key_than_the_one_in_dns_is_refused() {
    let lab = lab(Config::other());
    let query = mail_query(|_| {});
    assert_eq!(rejected(&lab, &hand_link(&lab, &key_two(), &query, "_dcpubkeyv1")), "bad-signature");
    assert!(page(&lab, &hand_link(&lab, &key_one(), &query, "_dcpubkeyv1")).status == 200, "the same link with the right key passes");
}

#[test]
fn a_key_that_was_rotated_away_or_expired_or_damaged_is_refused_with_its_own_reason() {
    let lab = lab(Config::godaddy());
    let url = mail_link(&lab, SignatureOrder::KeyThenSig, None);
    // the link names a key that is not in DNS: the owner published the next one and dropped the old
    assert_eq!(rejected(&lab, &url.replace("key=_dcpubkeyv1", "key=_dcpubkeyv9")), "key-not-found");
    // the records are gone
    let saved = lab.zone.texts("_dcpubkeyv1.azlin.io", 16);
    assert_eq!(lab.zone.remove("_dcpubkeyv1.azlin.io", 16), saved.len());
    assert_eq!(rejected(&lab, &url), "key-not-found");
    // a part is missing
    for (n, record) in saved.iter().enumerate() {
        if n != 1 {
            lab.zone.add_txt("_dcpubkeyv1.azlin.io", record);
        }
    }
    assert_eq!(rejected(&lab, &url), "key-unreadable");
    // a key name that is no label
    assert_eq!(rejected(&lab, &url.replace("key=_dcpubkeyv1", "key=_dc%20pubkey")), "key-unreadable");
}

#[test]
fn a_link_without_a_signature_is_refused_because_the_template_names_a_key_domain() {
    for config in all_flavours() {
        let lab = lab(config);
        let url = mail_link(&lab, SignatureOrder::KeyThenSig, None);
        let unsigned = url.split("&key=").next().unwrap().to_string();
        assert_eq!(rejected(&lab, &unsigned), "signature-required");
    }
}

#[test]
fn cloudflare_wants_the_signature_last_and_the_other_providers_do_not_care() {
    let cloudflare = lab(Config::cloudflare());
    assert_eq!(page(&cloudflare, &mail_link(&cloudflare, SignatureOrder::KeyThenSig, None)).status, 200);
    assert_eq!(rejected(&cloudflare, &mail_link(&cloudflare, SignatureOrder::SigThenKey, None)), "signature-not-last");
    for config in [Config::godaddy(), Config::other()] {
        let lab = lab(config);
        for order in [SignatureOrder::KeyThenSig, SignatureOrder::SigThenKey] {
            assert_eq!(page(&lab, &mail_link(&lab, order, None)).status, 200, "{order:?}");
        }
    }
}

#[test]
fn a_link_for_a_domain_the_provider_does_not_host_or_without_a_variable_is_refused() {
    let lab = lab(Config::other());
    let stranger = mail_query(|p| p.iter_mut().for_each(|(n, v)| if n.as_str() == "domain" { *v = "stranger.org".to_string() }));
    assert_eq!(rejected(&lab, &hand_link(&lab, &key_one(), &stranger, "_dcpubkeyv1")), "unknown-domain");
    let without_ip = mail_query(|p| p.retain(|(n, _)| n != "ip"));
    assert_eq!(rejected(&lab, &hand_link(&lab, &key_one(), &without_ip, "_dcpubkeyv1")), "missing-variable");
    let without_domain = mail_query(|p| p.retain(|(n, _)| n != "domain"));
    assert_eq!(rejected(&lab, &hand_link(&lab, &key_one(), &without_domain, "_dcpubkeyv1")), "missing-parameter");
    let unknown_provider = hand_link(&lab, &key_one(), &mail_query(|_| {}), "_dcpubkeyv1").replace("providers/azlin.io", "providers/evil.example");
    assert_eq!(rejected(&lab, &unknown_provider), "unknown-provider");
}

#[test]
fn a_redirect_to_another_site_is_refused_by_providers_that_follow_the_template_and_not_by_cloudflare() {
    // The signing service would never sign this link. A provider that follows `syncRedirectDomain`
    // refuses it anyway; Cloudflare's page says it ignores that field, so the allow-list of the
    // signer is the only thing between a stranger and a consent page that says "Azlin".
    let query = mail_query(|p| p.iter_mut().for_each(|(n, v)| if n.as_str() == "redirect_uri" { *v = "https://evil.example/done".to_string() }));
    for (config, passes) in [(Config::godaddy(), false), (Config::other(), false), (Config::cloudflare(), true)] {
        let lab = lab(config.clone());
        let url = hand_link(&lab, &key_one(), &query, "_dcpubkeyv1");
        if passes {
            assert_eq!(page(&lab, &url).status, 200, "{:?}", config.flavour);
        } else {
            assert_eq!(rejected(&lab, &url), "redirect-not-allowed", "{:?}", config.flavour);
        }
    }
}

#[test]
fn a_provider_with_a_broken_page_shows_an_error_page_and_writes_nothing() {
    let lab = lab(Config::godaddy());
    let url = mail_link(&lab, SignatureOrder::KeyThenSig, None);
    lab.provider.set_behaviour(Behaviour::ApplyErrorPage);
    let reply = page(&lab, &url);
    assert_eq!(reply.status, 500);
    assert!(reply.body.contains("Internal Server Error"));
    assert!(lab.zone.texts("mail.example.org", 1).is_empty());
    lab.net.break_host("dcc.godaddy.com", "timed out");
    assert_eq!(Browser::new(&lab.net).get(&url).unwrap_err(), "timed out");
}

#[test]
fn only_the_groups_of_the_link_are_written() {
    let lab = lab(Config::godaddy());
    let opened = page(&lab, &mail_link(&lab, SignatureOrder::KeyThenSig, Some("server,mail")));
    assert!(opened.body.contains("A mail.example.org") && opened.body.contains("MX example.org") && opened.body.contains("SPFM"));
    assert!(!opened.body.contains("_dmarc") && !opened.body.contains("_domainkey"), "{}", opened.body);
    Browser::new(&lab.net).post(&opened.form_ending("approve").unwrap()).unwrap();
    assert_eq!(lab.zone.texts("mail.example.org", 1), ["203.0.113.7"]);
    assert!(lab.zone.texts("_dmarc.example.org", 16).is_empty());
}

#[test]
fn an_spf_record_that_is_there_gets_our_mechanism_merged_in_and_stays_one_record() {
    let lab = lab(Config::godaddy());
    lab.zone.add_txt("example.org", "v=spf1 include:_spf.example.net -all");
    lab.zone.add_txt("example.org", "google-site-verification=abc");
    let opened = page(&lab, &mail_link(&lab, SignatureOrder::KeyThenSig, None));
    Browser::new(&lab.net).post(&opened.form_ending("approve").unwrap()).unwrap();
    let texts = lab.zone.texts("example.org", 16);
    assert_eq!(texts.iter().filter(|t| t.starts_with("v=spf1")).collect::<Vec<_>>(), ["v=spf1 include:_spf.example.net mx -all"]);
    assert!(texts.contains(&"google-site-verification=abc".to_string()), "a record that is no SPF stays");
}

#[test]
fn a_page_template_replaces_the_address_at_its_name_and_adds_two_for_two_servers() {
    let lab = lab(Config::other());
    lab.zone.add("docs.example.org", Rdata::A("198.51.100.1".parse().unwrap()));
    let discovery = found(&lab, Service::PagesProxyTwo);
    let variables = vec![("ip".to_string(), "203.0.113.7".to_string()), ("ip2".to_string(), "203.0.113.8".to_string())];
    let url = apply_url(
        &ApplyRequest { settings: discovery.settings.as_ref().unwrap(), service: Service::PagesProxyTwo, zone: DOMAIN, host: Some("docs"), variables: &variables, groups: None, state: None, order: SignatureOrder::KeyThenSig },
        Some(&lab.url_signer()),
    )
    .unwrap();
    let opened = page(&lab, &url);
    assert_eq!(opened.status, 200, "{}", opened.body);
    let approved = Browser::new(&lab.net).post(&opened.form_ending("approve").unwrap()).unwrap();
    assert_eq!(approved.location.as_deref(), Some(REDIRECT_URI), "no state, no error: the plain address");
    let mut now = lab.zone.texts("docs.example.org", 1);
    now.sort();
    assert_eq!(now, ["203.0.113.7", "203.0.113.8"], "the old address is gone, both new ones are there");
}

#[test]
fn what_the_provider_did_is_listed_in_order() {
    let lab = lab(Config::cloudflare());
    let opened = page(&lab, &mail_link(&lab, SignatureOrder::KeyThenSig, None));
    Browser::new(&lab.net).post(&opened.form_ending("approve").unwrap()).unwrap();
    let events = lab.provider.events();
    assert!(matches!(events[0], Event::Settings(ref d) if d == DOMAIN), "{events:?}");
    assert!(matches!(events[1], Event::Probe { status: 200, .. }));
    assert_eq!(events[2], Event::Opened { session: 1 });
    assert!(matches!(&events[3], Event::Approved { session: 1, changes } if changes.iter().any(|c| c == "add A mail.example.org 203.0.113.7")), "{events:?}");
}
