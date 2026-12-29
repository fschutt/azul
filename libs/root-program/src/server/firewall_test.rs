use super::*;

fn rules() -> Rules {
    let port = |protocol, number| Port { protocol, number };
    Rules { ssh: BTreeSet::from([22]), open: BTreeSet::from([port(Protocol::Tcp, 443), port(Protocol::Udp, 53)]) }
}

/// The text, still without the comment in it, was loaded into the kernel by hand on Debian 13 (nft 1.1.3): 22 and 443 could be reached from another
/// machine, 80 and 3306 could not.
#[test]
fn the_rules_are_this_text() {
    let line = r#"{"ssh":[22],"open":[{"protocol":"tcp","number":443},{"protocol":"udp","number":53}]}"#;
    let mark = Rules::mark(line);
    assert!(mark.starts_with("azlin-root ") && mark.len() == 43);
    let text = r#"# azlin-root {"ssh":[22],"open":[{"protocol":"tcp","number":443},{"protocol":"udp","number":53}]}
# azlin-root writes this file anew at each change. It does not change a file that was changed by hand.
table inet azlin_root
delete table inet azlin_root
table inet azlin_root {
	chain input {
		type filter hook input priority -5; policy drop;
		ct state established,related accept comment "MARK"
		iif "lo" accept
		meta l4proto { icmp, ipv6-icmp } accept
		# the address of the server, when its network gives it out
		udp sport 67 udp dport 68 accept
		ip6 saddr fe80::/10 udp dport 546 accept
		tcp dport { 22, 443 } accept
		udp dport { 53 } accept
	}
	chain forward {
		type filter hook forward priority -5; policy accept;
		# a port of the server that Docker leads into a container does not pass the chain above
		ct state new ct status dnat meta l4proto tcp ct original proto-dst != { 22, 443 } drop
		ct state new ct status dnat meta l4proto udp ct original proto-dst != { 53 } drop
	}
}
"#
    .replace("MARK", &mark);
    assert_eq!(rules().text().unwrap(), text);
    assert_eq!(Rules::of(&text), Some(rules()));
}

/// What `nft list chain inet azlin_root input` says. It writes some things in other words than the file: a list of one port without its brackets.
#[test]
fn the_kernel_names_the_file_that_its_rules_came_from() {
    let rules = Rules { ssh: BTreeSet::from([22]), open: BTreeSet::new() };
    let mark = Rules::mark(&serde_json::to_string(&rules).unwrap());
    let chain = format!(
        "table inet azlin_root {{\n\tchain input {{\n\t\ttype filter hook input priority -5; policy drop;\n\
        \t\tct state established,related accept comment \"{mark}\"\n\t\tiif \"lo\" accept\n\t\tmeta l4proto {{ icmp, ipv6-icmp }} accept\n\
        \t\tudp sport 67 udp dport 68 accept\n\t\tip6 saddr fe80::/10 udp dport 546 accept\n\t\ttcp dport 22 accept\n\t}}\n}}\n"
    );
    assert!(rules.are_in(&chain));
    let more = Rules { open: BTreeSet::from([Port { protocol: Protocol::Tcp, number: 443 }]), ..rules.clone() };
    assert!(!more.are_in(&chain), "the rules of another file");
    assert!(!rules.are_in(&chain.replace("\t\ttcp dport 22 accept\n", "\t\ttcp dport 22 accept\n\t\ttcp dport 3306 accept\n")), "one rule more");
    assert!(!rules.are_in(""));
}

#[test]
fn a_list_without_ports_is_left_out_because_nft_refuses_an_empty_one() {
    let text = Rules { ssh: BTreeSet::from([22]), open: BTreeSet::new() }.text().unwrap();
    assert!(!text.contains("udp dport {") && !text.contains("{  }"));
    assert!(text.contains("ct status dnat meta l4proto udp drop\n"));
}

#[test]
fn a_file_that_is_not_ours_to_the_letter_is_none() {
    let text = rules().text().unwrap();
    for bad in [String::new(), text.replace("443", "444").replacen("444", "443", 1), format!("{text}\n"), text.replacen("\"open\"", "\"more\":1,\"open\"", 1)] {
        assert_eq!(Rules::of(&bad), None, "{bad}");
    }
}

#[test]
fn too_many_ports_are_no_rules() {
    let open = (1000..1400).map(|number| Port { protocol: Protocol::Tcp, number }).collect();
    assert!(matches!(Rules { ssh: BTreeSet::from([22]), open }.file(), Err(FirewallNo::TooManyPorts)));
}
