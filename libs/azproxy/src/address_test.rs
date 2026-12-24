use super::*;

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

#[test]
fn an_address_is_counted_as_itself_when_it_is_ipv4_and_by_its_64_block_when_it_is_ipv6() {
    assert_eq!(address_key(ip("203.0.113.7")), ip("203.0.113.7"));
    assert_eq!(address_key(ip("::ffff:203.0.113.7")), ip("203.0.113.7"), "an IPv4 client that reached an IPv6 socket is the IPv4 address");
    assert_eq!(address_key(ip("2001:db8:1:2:aaaa:bbbb:cccc:dddd")), ip("2001:db8:1:2::"));
    assert_eq!(address_text(ip("203.0.113.7")), "203.0.113.7");
    assert_eq!(address_text(ip("2001:db8:1:2:aaaa:bbbb:cccc:dddd")), "2001:db8:1:2::/64");
}
