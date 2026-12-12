//! The guided path: the links of the order pages, the plan the link opens, and the address a user
//! pastes back. The stock watcher has its own file (`stock_test.rs`).

use std::net::IpAddr;

use super::*;
use crate::limits::Limits;

#[test]
fn the_group_page_and_the_order_link_are_on_the_shop_and_https() {
    assert_eq!(group_url(38), "https://my.frantech.ca/cart.php?gid=38");
    assert_eq!(order_url(1413), "https://my.frantech.ca/cart.php?a=add&pid=1413");
    assert!(BUYVM_SHOP.starts_with("https://") && BUYVM_SHOP.ends_with(BUYVM_HOST));
}

#[test]
fn every_plan_of_the_table_has_a_known_place_a_price_and_a_size_a_mail_server_fits_in() {
    for plan in &BUYVM_PLANS {
        assert!(region(plan.region).is_some(), "{plan:?}");
        assert!(plan_price(plan).micros() > 0, "{plan:?}");
        assert!(plan.memory_mb >= 1024, "the 512 MB plan is too small for the mail server: {plan:?}");
    }
    let mut pids: Vec<u32> = BUYVM_PLANS.iter().map(|p| p.pid).collect();
    pids.sort_unstable();
    pids.dedup();
    assert_eq!(pids.len(), BUYVM_PLANS.len(), "no plan number twice");
}

#[test]
fn the_smallest_plan_that_is_big_enough_is_the_one_the_link_opens() {
    let plan = plan_for("new-york", 1024).unwrap();
    assert_eq!((plan.pid, plan.price_usd), (1413, "5.00"));
    assert_eq!(plan_for("new-york", 1025).unwrap().pid, 1414);
    assert_eq!(plan_for("miami", 4096).unwrap().pid, 1503);
    assert!(plan_for("miami", 8192).is_none());
    assert!(plan_for("luxembourg", 1).is_none());
}

#[test]
fn the_places_are_the_four_groups_of_the_shop() {
    let ids: Vec<(&str, u32)> = BUYVM_REGIONS.iter().map(|r| (r.id, r.gid)).collect();
    assert_eq!(ids, vec![("las-vegas", 37), ("new-york", 38), ("miami", 48), ("switzerland", 39)]);
    assert!(BUYVM_REGIONS.iter().all(|r| r.country.len() == 2 && r.country.chars().all(|c| c.is_ascii_uppercase())));
}

#[test]
fn a_pasted_address_is_read_with_the_spaces_around_it_ignored() {
    let limits = Limits::default();
    assert_eq!(parse_server_address("  5.75.100.10\n", &limits).unwrap(), "5.75.100.10".parse::<IpAddr>().unwrap());
    assert_eq!(parse_server_address("2a01:4f8:c17:1::1", &limits).unwrap(), "2a01:4f8:c17:1::1".parse::<IpAddr>().unwrap());
    // the documentation ranges are not refused: they are what the simulators hand out
    assert!(parse_server_address("203.0.113.10", &limits).is_ok());
}

#[test]
fn an_address_that_cannot_be_a_server_on_the_internet_is_refused_with_its_kind() {
    let limits = Limits::default();
    for (text, kind) in [
        ("192.168.1.5", "private"),
        ("10.0.0.1", "private"),
        ("172.16.4.4", "private"),
        ("127.0.0.1", "loopback"),
        ("0.0.0.0", "unspecified"),
        ("169.254.1.1", "link-local"),
        ("100.64.0.9", "shared"),
        ("224.0.0.1", "multicast"),
        ("255.255.255.255", "multicast"),
        ("240.0.0.1", "reserved"),
        ("::1", "loopback"),
        ("::", "unspecified"),
        ("fe80::1", "link-local"),
        ("fd00::1", "private"),
        ("ff02::1", "multicast"),
    ] {
        let refused = parse_server_address(text, &limits).unwrap_err();
        assert_eq!(refused.key, "azworkspace-vm-ip-private", "{text}");
        assert_eq!(refused.get("kind"), Some(kind), "{text}");
    }
}

#[test]
fn a_name_a_port_a_url_or_text_is_not_an_address_and_a_long_paste_is_cut_short() {
    let limits = Limits::default();
    for text in ["", "example.org", "5.75.100.10:22", "https://5.75.100.10", "5.75.100", "5.75.100.256", "ssh root@5.75.100.10", "1.2.3.4 5.6.7.8"] {
        let refused = parse_server_address(text, &limits).unwrap_err();
        assert_eq!(refused.key, "azworkspace-vm-ip-not-address", "{text:?}");
    }
    let long = "1".repeat(limits.host_chars + 1);
    assert_eq!(parse_server_address(&long, &limits).unwrap_err().key, "azworkspace-vm-ip-too-long");
    // what is shown back is cut and has no control characters
    let refused = parse_server_address(&format!("a\u{7}{}", "b".repeat(200)), &Limits { host_chars: 400, ..Limits::default() }).unwrap_err();
    let shown = refused.get("text").unwrap();
    assert_eq!(shown.chars().count(), 64);
    assert!(!shown.contains('\u{7}'));
}
