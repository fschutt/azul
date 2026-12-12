//! The table of providers: how a name server and a seller are recognised, what a search link
//! looks like, and that the table itself is sound (unique ids, links on the provider's own hosts).

use crate::{
    domain_connect::KNOWN_PROVIDERS,
    presets::{by_id, choices, dns_host, pattern_matches, search_link, seller, seller_cards, Api, Choice, DnsHost, PRESETS},
};

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn a_pattern_fits_label_by_label_and_a_star_never_crosses_a_dot() {
    assert!(pattern_matches("ns*.domaincontrol.com", "ns12.domaincontrol.com"));
    assert!(pattern_matches("ns*.domaincontrol.com", "NS01.DomainControl.com."));
    assert!(pattern_matches("*.ns.cloudflare.com", "ada.ns.cloudflare.com"));
    assert!(!pattern_matches("*.ns.cloudflare.com", "ns.cloudflare.com"), "a label is missing");
    assert!(!pattern_matches("*.ns.cloudflare.com", "a.b.ns.cloudflare.com"), "a star is one label");
    assert!(!pattern_matches("ns*.domaincontrol.com", "ns1.domaincontrol.com.evil.example"));
    assert!(!pattern_matches("ns*.domaincontrol.com", "xns1.domaincontrol.com"));
    assert!(!pattern_matches("ns*.domaincontrol.com", "ns1.domaincontrol.org"));
    assert!(pattern_matches("ns*.inwx.de", "ns.inwx.de"), "a star may be empty");
    assert!(!pattern_matches("*.ns.cloudflare.com", ".ns.cloudflare.com"), "an empty label is no name");
    assert!(!pattern_matches("ns*.domaincontrol.com", ""));
}

#[test]
fn every_provider_is_found_by_the_name_servers_it_is_known_for() {
    let cases: [(&str, &[&str]); 12] = [
        ("cloudflare", &["matteo.ns.cloudflare.com", "ada.ns.cloudflare.com"]),
        ("godaddy", &["ns17.domaincontrol.com", "ns18.domaincontrol.com"]),
        ("namecheap", &["dns1.registrar-servers.com", "dns2.registrar-servers.com"]),
        ("porkbun", &["curitiba.ns.porkbun.com", "fortaleza.ns.porkbun.com"]),
        ("gandi", &["ns-123-a.gandi.net", "ns-45-b.gandi.net", "ns-67-c.gandi.net"]),
        ("ionos", &["ns1076.ui-dns.com", "ns1090.ui-dns.biz", "ns1011.ui-dns.de", "ns1104.ui-dns.org"]),
        ("hetzner", &["hydrogen.ns.hetzner.com", "oxygen.ns.hetzner.com", "helium.ns.hetzner.de"]),
        ("ovh", &["dns100.ovh.net", "ns100.ovh.net", "dns12.anycast.me"]),
        ("squarespace", &["ns01.squarespacedns.com", "ns04.squarespacedns.com", "ns-cloud-a1.googledomains.com"]),
        ("strato", &["docks12.rzone.de", "shades06.rzone.de"]),
        ("inwx", &["ns.inwx.de", "ns2.inwx.de", "ns3.inwx.eu"]),
        ("hostinger", &["ns1.dns-parking.com", "ns2.dns-parking.com"]),
    ];
    for (id, hosts) in cases {
        for host in hosts {
            match dns_host(&names(&[host])) {
                DnsHost::Known(preset) => assert_eq!(preset.id, id, "{host}"),
                other => panic!("{host} should be {id}, got {other:?}"),
            }
        }
    }
}

#[test]
fn name_servers_of_two_providers_or_of_none_are_shown_and_not_guessed() {
    let mixed = names(&["ada.ns.cloudflare.com", "ns1.domaincontrol.com"]);
    assert_eq!(dns_host(&mixed), DnsHost::Unknown(mixed.clone()));
    let own = names(&["ns1.example.org", "ns2.example.org"]);
    assert_eq!(dns_host(&own), DnsHost::Unknown(own.clone()));
    assert_eq!(dns_host(&[]), DnsHost::None);
    assert_eq!(dns_host(&names(&["", "  "])), DnsHost::None);
    // trailing dots and capitals do not matter
    assert!(matches!(dns_host(&names(&["ADA.NS.CLOUDFLARE.COM."])), DnsHost::Known(p) if p.id == "cloudflare"));
}

#[test]
fn the_seller_is_found_by_the_iana_id_then_by_a_part_of_the_name() {
    assert_eq!(seller(Some(1068), "whatever").map(|p| p.id), Some("namecheap"));
    assert_eq!(seller(Some(895), "").map(|p| p.id), Some("squarespace"));
    assert_eq!(seller(Some(3827), "").map(|p| p.id), Some("squarespace"));
    assert_eq!(seller(None, "GoDaddy.com, LLC").map(|p| p.id), Some("godaddy"));
    assert_eq!(seller(None, "STRATO AG").map(|p| p.id), Some("strato"), "Strato has no id in the list");
    assert_eq!(seller(Some(999_999), "Gandi SAS").map(|p| p.id), Some("gandi"), "an unknown id falls back to the name");
    assert_eq!(seller(None, "Some Small Registrar Ltd"), None);
    assert_eq!(seller(None, "   "), None);
}

#[test]
fn a_search_link_carries_the_name_and_nothing_else() {
    let porkbun = by_id("porkbun").unwrap();
    assert_eq!(search_link(porkbun, "Example.org.").unwrap(), "https://porkbun.com/checkout/search?q=example.org");
    let godaddy = by_id("godaddy").unwrap();
    assert!(search_link(godaddy, "my-name.de").unwrap().ends_with("domainToCheck=my-name.de"));
    for bad in ["", "nodot", "a b.org", "evil.org/../x", "x.org?y=1", "x.org#a", "x@y.org", "ex\u{e4}mple.org", "a.org&b=c"] {
        assert_eq!(search_link(porkbun, bad), None, "{bad:?} must not make a link");
    }
}

#[test]
fn every_search_page_is_https_on_a_host_of_its_own_provider() {
    for preset in &PRESETS {
        let link = search_link(preset, "example.org").unwrap_or_else(|| panic!("{} has no link", preset.id));
        let rest = link.strip_prefix("https://").unwrap_or_else(|| panic!("{} is not https", preset.id));
        let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let on_own_host = preset.hosts.iter().any(|h| host == *h || host.ends_with(&format!(".{h}")));
        assert!(on_own_host, "{}: {host} is not one of {:?}", preset.id, preset.hosts);
        assert!(!link.contains("{name}"), "{}: the name was not put in", preset.id);
        if preset.search_prefills {
            assert!(preset.search_url.contains("{name}"), "{} says it fills in the name but has no place for it", preset.id);
        }
    }
}

#[test]
fn the_table_is_sound() {
    let mut seen = std::collections::BTreeSet::new();
    for preset in &PRESETS {
        assert!(seen.insert(preset.id), "{} twice", preset.id);
        assert!(!preset.name_servers.is_empty() && !preset.hosts.is_empty(), "{}", preset.id);
        assert!(preset.where_key.starts_with("azworkspace-preset-") && preset.where_key.ends_with("-where"), "{}", preset.id);
        if let Some(trap) = preset.trap_key {
            assert!(trap.ends_with("-trap"), "{}", preset.id);
        }
        for pattern in preset.name_servers {
            assert_eq!(pattern, &pattern.to_ascii_lowercase(), "patterns are lower case");
            assert!(pattern.split('.').all(|label| label.matches('*').count() <= 1), "{pattern}: one star per label");
        }
    }
    assert_eq!(PRESETS[0].id, "cloudflare", "Cloudflare is first: the app writes DNS there");
    assert_eq!(PRESETS.iter().filter(|p| p.api == Api::Native).count(), 1, "one native path in the first release");
}

#[test]
fn no_name_server_belongs_to_two_rows() {
    for preset in &PRESETS {
        for other in &PRESETS {
            if preset.id == other.id {
                continue;
            }
            for pattern in preset.name_servers {
                // use the pattern itself with its stars filled by a letter as a host
                let host: String = pattern.replace('*', "x");
                let hits = other.name_servers.iter().any(|p| pattern_matches(p, &host));
                assert!(!hits, "{host} ({}) is also matched by {}", preset.id, other.id);
            }
        }
    }
}

#[test]
fn the_domain_connect_list_and_the_presets_agree_on_the_two_providers_they_share() {
    for known in &KNOWN_PROVIDERS {
        let preset = PRESETS.iter().find(|p| p.name == known.name).unwrap_or_else(|| panic!("{} is not a preset", known.name));
        for suffix in known.name_server_suffixes {
            assert!(preset.name_servers.iter().any(|pattern| pattern.ends_with(suffix)), "{}: no pattern ends with {suffix}", preset.id);
        }
    }
}

#[test]
fn the_seller_cards_follow_the_table_and_ask_for_a_copy_where_the_name_is_not_filled_in() {
    let cards = seller_cards("example.org");
    assert_eq!(cards.len(), PRESETS.len());
    assert_eq!(cards[0].id, "cloudflare");
    assert!(!cards[0].copy_name, "the Cloudflare page fills in the name");
    let godaddy = cards.iter().find(|c| c.id == "godaddy").unwrap();
    assert!(godaddy.copy_name, "that page was not read, so the user may copy the name");
    assert!(seller_cards("not a domain").is_empty());
}

#[test]
fn the_first_question_has_the_providers_in_order_then_three_plain_lines() {
    let list = choices();
    assert_eq!(list.len(), PRESETS.len() + 3);
    assert!(matches!(&list[0], Choice::Provider(p) if p.id == "cloudflare"));
    assert!(list[0].reason().is_some(), "only Cloudflare says why: you stay in the app");
    assert!(list[1].reason().is_none());
    assert_eq!(list[list.len() - 3], Choice::NoDomainYet);
    assert_eq!(list[list.len() - 2], Choice::DoNotKnow);
    assert_eq!(list[list.len() - 1], Choice::ManageMyself);
    assert_eq!(list[list.len() - 1].words().unwrap().key, "azworkspace-choice-manage-myself");
    assert!(list[0].words().is_none(), "a provider's name is a proper noun");
}
