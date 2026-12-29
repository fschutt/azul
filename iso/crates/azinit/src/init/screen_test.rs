//! The server's own addresses, out of the kernel's tables as they are on a running server.

use super::*;

const FIB_TRIE: &str = "\
Main:
  +-- 0.0.0.0/0 3 0 5
     |-- 0.0.0.0
        /0 universe UNICAST
     +-- 127.0.0.0/8 2 0 2
        +-- 127.0.0.0/31 1 0 0
           |-- 127.0.0.0
              /8 host LOCAL
           |-- 127.0.0.1
              /32 host LOCAL
        |-- 127.255.255.255
           /32 link BROADCAST
     +-- 203.0.113.0/24 2 0 2
        |-- 203.0.113.0
           /24 link UNICAST
        |-- 203.0.113.10
           /32 host LOCAL
        |-- 203.0.113.255
           /32 link BROADCAST
Local:
  +-- 0.0.0.0/0 3 0 5
        |-- 169.254.7.7
           /32 host LOCAL
        |-- 203.0.113.10
           /32 host LOCAL
        |-- 10.0.0.2
           /32 host LOCAL
";

const IF_INET6: &str = "\
00000000000000000000000000000001 01 80 10 80       lo
fe80000000000000505400fffe123456 02 40 20 80     eth0
20010db8000000000000000000000010 02 40 00 80     eth0
";

#[test]
fn the_page_has_the_addresses_at_which_the_server_is_reached() {
    let want: Vec<IpAddr> = ["203.0.113.10", "10.0.0.2", "2001:db8::10"]
        .iter()
        .map(|a| a.parse().unwrap())
        .collect();
    assert_eq!(addresses(FIB_TRIE, IF_INET6), want);
}

/// Before the first address, and with tables that are cut or of another kind, there is none, and no crash:
/// this runs in the process whose end ends the server.
#[test]
fn tables_without_an_address_give_none() {
    let loopback = "Main:\n     |-- 127.0.0.1\n        /32 host LOCAL\n";
    let lo6 = "00000000000000000000000000000001 01 80 10 80       lo\n";
    assert_eq!(addresses(loopback, lo6), Vec::<IpAddr>::new());
    for bad in [
        "",
        "/32 host LOCAL",
        "|-- x\n/32 host LOCAL",
        "zz 02 40 00 80 eth0",
        "1 2 3",
    ] {
        assert_eq!(addresses(bad, bad), Vec::<IpAddr>::new(), "{bad:?}");
    }
}
