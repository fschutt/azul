use std::sync::{atomic::AtomicBool, Arc};

use super::*;

fn me(name: &str) -> Announcement {
    Announcement { program: "azproxy".to_string(), name: name.to_string(), ssh_port: 22, port: 8080, version: "0.1.0".to_string() }
}

fn loopback() -> SocketAddr {
    "127.0.0.1:0".parse().unwrap()
}

#[test]
fn an_announcement_and_a_question_are_read_back_and_nothing_else_is() {
    let one = me("pi");
    assert_eq!(parse(one.to_text().as_bytes()), Some(Message::Announce(one.clone())));
    assert_eq!(parse(QUERY.as_bytes()), Some(Message::Query));
    let text = one.to_text();
    let bad: Vec<String> = vec![
        String::new(),
        "azlin-lan 2\nkind query\n".to_string(),
        format!("{QUERY}more\n"),
        text.replace("kind announce", "kind other"),
        format!("{text}extra 1\n"),
        text.replace("name pi", "name ../pi"),
        text.replace("name pi", "name "),
        text.replace("ssh-port 22", "ssh-port 0"),
        text.replace("ssh-port 22", "ssh-port 70000"),
        text.replace("port 8080", "port x"),
        text.replace("program azproxy", "program AzProxy"),
        text.replace("version 0.1.0", "version 0.1 0"),
        text.replace("version 0.1.0", "version "),
        text.replacen("name pi\nssh-port 22\n", "ssh-port 22\nname pi\n", 1),
        text.replace("kind announce\n", ""),
    ];
    for one in &bad {
        assert_eq!(parse(one.as_bytes()), None, "{one:?}");
    }
    assert_eq!(parse(&[0xff, 0xfe, 0x00]), None);
    assert_eq!(parse(&vec![b'a'; MAX_DATAGRAM + 1]), None);
    let long = Announcement { version: "9".repeat(41), ..me("pi") };
    assert_eq!(parse(long.to_text().as_bytes()), None);
}

#[test]
fn only_an_address_of_a_local_network_is_one() {
    for yes in ["127.0.0.1", "10.1.2.3", "172.16.0.9", "172.31.255.1", "192.168.1.20", "169.254.3.4", "::1", "fe80::1", "fd12:3456::1", "::ffff:192.168.0.2"] {
        assert!(is_lan_address(yes.parse().unwrap()), "{yes}");
    }
    for no in ["8.8.8.8", "172.32.0.1", "100.64.0.1", "193.168.1.1", "2001:db8::1", "::ffff:8.8.8.8", "0.0.0.0"] {
        assert!(!is_lan_address(no.parse().unwrap()), "{no}");
    }
}

#[test]
fn a_question_is_answered_and_the_answer_is_found_once() {
    let socket = UdpSocket::bind(loopback()).unwrap();
    let address = socket.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let announcer = std::thread::spawn(move || announce_on(socket, false, 30, &me("pi"), &flag, &mut |_| {}));
    // Two targets that are one address: two questions, two answers, one machine.
    let settings = DiscoverSettings { targets: vec![address, address], bind: loopback(), wait: Duration::from_millis(700) };
    let found = discover(&settings).unwrap();
    stop.store(true, Ordering::Relaxed);
    let done = announcer.join().unwrap().unwrap();
    assert_eq!(found, vec![Found { address: "127.0.0.1".parse().unwrap(), announcement: me("pi") }]);
    assert_eq!((done.questions, done.answers, done.joined_group, done.address), (2, 2, false, address));
}

#[test]
fn nobody_answering_is_an_empty_list_and_not_a_failure() {
    let quiet = UdpSocket::bind(loopback()).unwrap();
    let settings = DiscoverSettings { targets: vec![quiet.local_addr().unwrap()], bind: loopback(), wait: Duration::from_millis(150) };
    assert_eq!(discover(&settings).unwrap(), Vec::new());
    let none = DiscoverSettings { targets: Vec::new(), ..settings };
    assert_eq!(discover(&none).unwrap_err().code, "lan-send");
}

#[test]
fn an_announcer_answers_a_burst_of_questions_only_up_to_its_cap_and_ignores_what_is_no_question() {
    let socket = UdpSocket::bind(loopback()).unwrap();
    let address = socket.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let announcer = std::thread::spawn(move || announce_on(socket, false, 30, &me("pi"), &flag, &mut |_| {}));
    let asker = UdpSocket::bind(loopback()).unwrap();
    asker.send_to(b"hello", address).unwrap();
    asker.send_to(me("other").to_text().as_bytes(), address).unwrap();
    let burst = REPLIES_PER_SECOND + 10;
    for _ in 0..burst {
        asker.send_to(QUERY.as_bytes(), address).unwrap();
    }
    std::thread::sleep(Duration::from_millis(600));
    stop.store(true, Ordering::Relaxed);
    let done = announcer.join().unwrap().unwrap();
    assert!(done.questions <= burst && done.questions > 0, "{done:?}");
    assert!(done.answers >= 1 && done.answers < burst, "{done:?}");
}

#[test]
fn a_name_that_cannot_be_announced_and_a_port_in_use_are_refused_with_a_sentence() {
    let stop = AtomicBool::new(false);
    let settings = AnnounceSettings { bind: loopback(), join_group: false, seconds: 1 };
    let bad = announce(&settings, &me("../x"), &stop, &mut |_| {}).unwrap_err();
    assert_eq!(bad.exit, 64);
    let held = UdpSocket::bind(loopback()).unwrap();
    let taken = announce(&AnnounceSettings { bind: held.local_addr().unwrap(), ..settings }, &me("pi"), &stop, &mut |_| {}).unwrap_err();
    assert_eq!((taken.exit, taken.code.as_str()), (2, "lan-port-taken"));
}

#[test]
fn the_default_settings_ask_the_group_and_the_broadcast_address_on_the_port_of_the_protocol() {
    let settings = DiscoverSettings::lan(Duration::from_secs(1));
    assert_eq!(settings.targets, vec![SocketAddr::from((GROUP, PORT)), SocketAddr::from((Ipv4Addr::BROADCAST, PORT))]);
    assert!(GROUP.is_multicast() && !GROUP.is_loopback());
    assert_eq!(AnnounceSettings::lan(5).bind.port(), PORT);
}

#[test]
fn what_discover_found_is_printed_as_lines_with_the_next_command_and_as_json() {
    assert_eq!(found_text(&[], 3), "nobody answered in 3 seconds\nNext: on the other machine run: azproxy announce\n");
    let found = vec![Found { address: "192.168.1.20".parse().unwrap(), announcement: me("pi") }, Found { address: "10.0.0.5".parse().unwrap(), announcement: Announcement { port: 0, ssh_port: 2222, ..me("studio") } }];
    let text = found_text(&found, 3);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "pi               192.168.1.20     ssh 22  proxy on port 8080  azproxy 0.1.0");
    assert_eq!(lines[1], "studio           10.0.0.5         ssh 2222  azproxy 0.1.0");
    assert_eq!(lines[2], "Next: azproxy install --ssh USER@pi --lan");
    let json = found_json(&found, 3);
    assert_eq!((json["seconds"].as_u64(), json["found"][0]["name"].as_str(), json["found"][0]["address"].as_str(), json["found"][1]["ssh_port"].as_u64()), (Some(3), Some("pi"), Some("192.168.1.20"), Some(2222)));
}
