use super::*;

fn asked(family: Family) -> Asked {
    Asked {
        number: 0x1234,
        family,
        name: Name::parse("0.pool.ntp.org").unwrap(),
    }
}

fn questions() -> [Question; 4] {
    [
        Question::Lease(u32::MAX),
        Question::Time(u64::MAX),
        Question::Names(asked(Family::V4)),
        Question::Names(asked(Family::V6)),
    ]
}

/// The acknowledgement of a DHCP server for 192.0.2.10 with these options.
fn ack(number: u32, options: &[u8]) -> Vec<u8> {
    let mut packet = vec![0u8; 240];
    packet[0] = 2;
    packet[4..8].copy_from_slice(&number.to_be_bytes());
    packet[16..20].copy_from_slice(&[192, 0, 2, 10]);
    packet[236..240].copy_from_slice(&parse::DHCP_MAGIC);
    packet.extend_from_slice(&[53, 1, 5]);
    packet.extend_from_slice(options);
    packet.push(255);
    packet
}

fn time_answer(number: u64) -> [u8; 48] {
    let mut packet = [0u8; 48];
    packet[0] = 0x24;
    packet[1] = 2;
    packet[24..32].copy_from_slice(&number.to_be_bytes());
    packet[32..40].copy_from_slice(&7u64.to_be_bytes());
    packet[40..48].copy_from_slice(&9u64.to_be_bytes());
    packet
}

fn v4(text: &str) -> Ipv4Addr {
    text.parse().unwrap()
}

#[test]
fn the_program_understands_every_question_that_init_asks() {
    for question in questions() {
        assert_eq!(Question::parse(&question.words()), Some(question));
    }
    for other in [
        &[][..],
        &["time"],
        &["time", "-1"],
        &["lease", "4294967296"],
        &["names", "1", "v5", "a"],
        &["names", "1", "v4", "a b"],
        &["time", "1", "2"],
    ] {
        let words: Vec<String> = other.iter().map(|word| word.to_string()).collect();
        assert_eq!(Question::parse(&words), None, "{other:?}");
    }
}

/// RED when init starts a program for a packet that is for somebody else: anybody can send a thousand of those in a second.
#[test]
fn a_packet_with_another_number_starts_no_program() {
    let lease = ack(77, &[]);
    assert!(Question::Lease(77).has_its_number(&lease));
    assert!(!Question::Lease(78).has_its_number(&lease));
    let time = time_answer(77);
    assert!(Question::Time(77).has_its_number(&time));
    assert!(!Question::Time(78).has_its_number(&time));
    let names = Question::Names(asked(Family::V4));
    assert!(names.has_its_number(&asked(Family::V4).packet()));
    assert!(!names.has_its_number(&[0x12, 0x35]));
    for question in questions() {
        for short in [&b""[..], b"x"] {
            assert!(!question.has_its_number(short));
            let why = ask(&question, short).unwrap_err().to_string();
            assert_eq!(why, "a packet with another number");
        }
    }
}

#[test]
fn a_packet_says_what_stands_in_it_and_no_more() {
    let options = [
        1, 4, 255, 255, 255, 128, 3, 4, 192, 0, 2, 1, 6, 8, 192, 0, 2, 2, 192, 0, 2, 3, 51, 4, 0,
        0, 0, 60, 54, 4, 192, 0, 2, 1,
    ];
    let offer = Offer {
        kind: Kind::Ack,
        addr: v4("192.0.2.10"),
        mask: v4("255.255.255.128"),
        router: Some(v4("192.0.2.1")),
        dns: vec![v4("192.0.2.2"), v4("192.0.2.3")],
        server: Some(v4("192.0.2.1")),
        seconds: 60,
    };
    let said = read(&Question::Lease(5), &ack(5, &options));
    assert_eq!(said, Said::Lease(offer.clone()));
    // init makes the same lease of it as the parser does alone
    assert_eq!(as_lease(offer), parse::dhcp_reply(&ack(5, &options), 5));

    let said = read(&Question::Time(5), &time_answer(5));
    let times = Said::Time {
        received: 7,
        transmit: 9,
    };
    assert_eq!(said, times);

    let question = asked(Family::V4);
    let mut packet = question.packet();
    packet[2] = 0x81;
    packet[3] = 0x83;
    let said = read(&Question::Names(question), &packet);
    assert_eq!(said, Said::NoSuchName);
    for question in questions() {
        for bad in [&b""[..], &[0xFF; PACKET_MOST]] {
            let said = read(&question, bad);
            assert!(matches!(said, Said::NotThis(_)), "{question:?}: {said:?}");
        }
    }
}

/// The longest answer of each kind reaches init whole.
#[test]
fn every_answer_has_room_on_the_line() {
    let long: IpAddr = "2001:db8:ffff:ffff:ffff:ffff:ffff:ffff".parse().unwrap();
    let most = (PACKET_MOST - 240) / 4;
    for said in [
        Said::Lease(Offer {
            kind: Kind::Offer,
            addr: v4("255.255.255.255"),
            mask: v4("255.255.255.255"),
            router: Some(v4("255.255.255.255")),
            dns: vec![v4("255.255.255.255"); NAME_SERVERS_MOST],
            server: Some(v4("255.255.255.255")),
            seconds: u64::MAX,
        }),
        Said::Time {
            received: u64::MAX,
            transmit: u64::MAX,
        },
        Said::Addresses(vec![long; names::ADDRESSES_MOST]),
        Said::NoSuchName,
        Said::NotThis("the server is not synchronised (leap indicator 3)".into()),
    ] {
        let bytes = serde_json::to_vec(&said).unwrap();
        assert!(bytes.len() <= LIMITS.bytes, "{} bytes", bytes.len());
        assert_eq!(serde_json::from_slice::<Said>(&bytes).unwrap(), said);
    }
    // a packet full of name servers
    let mut servers = Vec::new();
    for _ in 0..most / 64 {
        servers.extend_from_slice(&[6, 252]);
        servers.extend([255u8, 255, 255, 254].repeat(63));
    }
    let said = read(&Question::Lease(5), &ack(5, &servers));
    assert!(serde_json::to_vec(&said).unwrap().len() <= LIMITS.bytes);
    let unknown = br#"{"time":{"received":1,"transmit":2,"run":"sh"}}"#;
    assert!(serde_json::from_slice::<Said>(unknown).is_err());
}

/// A packet that takes its program over can say every answer that has the right form. RED when one of them gives the server an address that no computer can have,
/// sends its questions to the server itself, or to everybody.
#[test]
fn init_looks_at_each_number_again() {
    let good = Offer {
        kind: Kind::Ack,
        addr: v4("192.0.2.10"),
        mask: v4("255.255.255.0"),
        router: None,
        dns: vec![],
        server: None,
        seconds: 60,
    };
    assert!(as_lease(good.clone()).is_some());
    for addr in ["0.0.0.0", "127.0.0.1", "224.0.0.1", "255.255.255.255"].map(v4) {
        for kind in [Kind::Offer, Kind::Ack] {
            let bad = Offer {
                addr,
                kind,
                ..good.clone()
            };
            assert_eq!(as_lease(bad), None, "{addr}");
        }
        // a refusal has no address
        let no = Offer {
            addr,
            kind: Kind::Nak,
            ..good.clone()
        };
        assert_eq!(as_lease(no).map(|(kind, _)| kind), Some(6));
        let others = Offer {
            router: Some(addr),
            server: Some(addr),
            dns: vec![addr, v4("192.0.2.2"), addr],
            ..good.clone()
        };
        let (_, lease) = as_lease(others).unwrap();
        assert_eq!((lease.router, lease.server), (None, None), "{addr}");
        assert_eq!(lease.dns, [v4("192.0.2.2")]);
    }
    for mask in ["0.0.0.0", "255.0.255.0"].map(v4) {
        let bad = Offer {
            mask,
            ..good.clone()
        };
        assert_eq!(as_lease(bad), None, "{mask}");
    }
    let many = Offer {
        dns: vec![v4("192.0.2.2"); 300],
        seconds: u64::MAX,
        ..good
    };
    let (_, lease) = as_lease(many).unwrap();
    assert_eq!(lease.dns.len(), NAME_SERVERS_MOST);
    assert_eq!(lease.lease.get(), u64::from(u32::MAX));

    let ips =
        |texts: &[&str]| -> Vec<IpAddr> { texts.iter().map(|t| t.parse().unwrap()).collect() };
    let all = ips(&[
        "192.0.2.1",
        "127.0.0.1",
        "0.0.0.0",
        "2001:db8::1",
        "::1",
        "::",
        "ff02::1",
    ]);
    assert_eq!(
        that_can_be_asked(all.clone(), Family::V4),
        ips(&["192.0.2.1"])
    );
    assert_eq!(that_can_be_asked(all, Family::V6), ips(&["2001:db8::1"]));
    let many = vec![IpAddr::V4(v4("192.0.2.1")); 50];
    let few = that_can_be_asked(many, Family::V4);
    assert_eq!(few.len(), names::ADDRESSES_MOST);
}

/// The words of the program go into the log, so they cannot move the cursor of a terminal or begin a line of their own.
#[test]
fn the_words_of_the_program_are_plain_in_the_log() {
    let said = Said::NotThis(format!(
        "\x1b[2Jno\nsntp: 3 servers agree{}",
        "x".repeat(500)
    ));
    let words = said.is_no_answer().to_string();
    assert!(!words.chars().any(char::is_control), "{words:?}");
    assert!(words.chars().count() <= 200, "{}", words.len());
}

#[test]
fn a_packet_is_handed_over_whole_or_not_at_all() {
    let mut whole = Vec::new();
    let input = as_input(&[7; PACKET_MOST]).unwrap();
    File::from(input).read_to_end(&mut whole).unwrap();
    assert_eq!(whole, [7; PACKET_MOST]);
    let long = as_input(&[7; PACKET_MOST + 1]).unwrap_err();
    assert_eq!(long.kind(), io::ErrorKind::InvalidData);
}
