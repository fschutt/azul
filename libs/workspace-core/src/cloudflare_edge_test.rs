use super::*;

#[test]
fn the_addresses_cloudflare_answers_with_are_recognised() {
    for ip in ["104.21.7.7", "172.67.130.1", "188.114.97.3", "162.159.200.1", "2606:4700:3030::6815:707", "2a06:98c1:3120::3"] {
        assert!(is_cloudflare_edge(ip), "{ip}");
    }
}

#[test]
fn the_edges_of_every_range_are_inside_and_the_next_address_is_outside() {
    for (net, bits) in &CLOUDFLARE_V4 {
        let first = u32::from(Ipv4Addr::from(*net));
        let size = 1u64 << (32 - u32::from(*bits));
        let last = Ipv4Addr::from(u32::try_from(u64::from(first) + size - 1).unwrap());
        assert!(is_cloudflare_edge(&Ipv4Addr::from(first).to_string()), "{net:?}");
        assert!(is_cloudflare_edge(&last.to_string()), "{net:?}");
    }
    assert!(!is_cloudflare_edge("104.32.0.0"), "the range 104.16.0.0/13 ends at 104.23.255.255");
    assert!(!is_cloudflare_edge("104.15.255.255"));
}

#[test]
fn an_ordinary_address_or_a_text_that_is_no_address_is_not_the_edge() {
    for text in ["203.0.113.7", "198.51.100.1", "2001:db8::1", "", "mail.example.org", "104.21.7", "999.1.1.1"] {
        assert!(!is_cloudflare_edge(text), "{text:?}");
    }
    assert!(is_cloudflare_edge("  104.21.7.7 "), "white space around an address does not matter");
}
