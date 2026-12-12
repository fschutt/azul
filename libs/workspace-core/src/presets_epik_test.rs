//! Epik in the table of providers: the name servers of its API description find it, the seller id
//! of the IANA list finds it, and the table stays sound with it in.

use super::*;

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn the_two_name_servers_of_epik_find_the_row() {
    for host in ["ns1.epik.com", "ns2.epik.com.", "NS3.EPIK.COM"] {
        match dns_host(&names(&[host])) {
            DnsHost::Known(preset) => assert_eq!(preset.id, "epik", "{host}"),
            other => panic!("{host} should be Epik, got {other:?}"),
        }
    }
    let both = names(&["ns1.epik.com", "ns2.epik.com"]);
    assert!(matches!(dns_host(&both), DnsHost::Known(p) if p.name == "Epik"));
}

#[test]
fn a_look_alike_of_the_name_servers_is_not_epik() {
    for host in ["ns1.epik.com.evil.example", "ns1.notepik.com", "ns1.epik.org", "ns1.a.epik.com", "epik.com"] {
        assert!(!matches!(dns_host(&names(&[host])), DnsHost::Known(p) if p.id == "epik"), "{host}");
    }
    let mixed = names(&["ns1.epik.com", "ada.ns.cloudflare.com"]);
    assert_eq!(dns_host(&mixed), DnsHost::Unknown(mixed.clone()), "two providers are shown, not guessed");
}

#[test]
fn the_seller_of_a_domain_is_epik_by_the_iana_id_and_by_the_name() {
    assert_eq!(seller(Some(617), "").map(|p| p.id), Some("epik"));
    assert_eq!(seller(None, "Epik LLC").map(|p| p.id), Some("epik"));
    assert_eq!(seller(Some(999_999), "EPIK LLC").map(|p| p.id), Some("epik"));
}

#[test]
fn epik_is_a_row_with_a_search_page_a_place_to_click_and_no_second_native_path() {
    let epik = by_id("epik").unwrap();
    assert_eq!(epik.api, Api::Planned);
    assert_eq!(epik.where_key, "azworkspace-preset-epik-where");
    let card = seller_cards("example.org").into_iter().find(|c| c.id == "epik").unwrap();
    assert!(card.link.starts_with("https://www.epik.com/"));
    assert!(card.copy_name, "the page was not read, so the user may copy the name");
}
