use super::*;

fn asked(family: Family) -> Asked {
    Asked {
        number: 0x1234,
        family,
        name: Name::parse("0.Pool.ntp.org.").unwrap(),
    }
}

/// An answer to `asked` with these records behind the question: type and data, each under the short form of the name.
fn answer(asked: &Asked, records: &[(u16, &[u8])]) -> Vec<u8> {
    let mut packet = asked.packet();
    packet[2..4].copy_from_slice(&[0x81, 0x80]);
    packet[6..8].copy_from_slice(&u16::try_from(records.len()).unwrap().to_be_bytes());
    for (kind, data) in records {
        packet.extend_from_slice(&[0xC0, 12]);
        packet.extend_from_slice(&kind.to_be_bytes());
        packet.extend_from_slice(&[0, 1, 0, 0, 0, 60]);
        packet.extend_from_slice(&u16::try_from(data.len()).unwrap().to_be_bytes());
        packet.extend_from_slice(data);
    }
    packet
}

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

#[test]
fn the_question_is_the_one_of_the_standard() {
    let wanted = b"\x12\x34\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x010\x04pool\x03ntp\x03org\x00\x00\x01\x00\x01";
    assert_eq!(asked(Family::V4).packet(), wanted);
}

/// A name of a pool often leads to another name first.
#[test]
fn an_answer_gives_the_addresses_of_the_family_that_was_asked_for() {
    let other_name = (5, &b"\x01a\xC0\x0E"[..]);
    let (v4, v6) = (asked(Family::V4), asked(Family::V6));
    let one = [162, 159, 200, 1];
    let six = ip("2606:4700:f1::1");
    let IpAddr::V6(bytes) = six else {
        unreachable!()
    };
    let bytes = bytes.octets();
    let records: [(u16, &[u8]); 4] = [other_name, (1, &one), (28, &bytes), (1, &[9, 9])];
    let found = |asked: &Asked| asked.answer_in(&answer(asked, &records));
    assert_eq!(found(&v4), Found::Addresses(vec![ip("162.159.200.1")]));
    assert_eq!(found(&v6), Found::Addresses(vec![six]));
    assert_eq!(v4.answer_in(&answer(&v4, &[])), Found::Addresses(vec![]));
    // more addresses than anybody asks, and a last one that is cut short
    let many = vec![(1, &one[..]); 40];
    let Found::Addresses(all) = v4.answer_in(&answer(&v4, &many)) else {
        panic!("it has addresses");
    };
    assert_eq!(all.len(), ADDRESSES_MOST);
    let mut cut = answer(&v4, &[(1, &one), (1, &one)]);
    cut.pop();
    assert_eq!(
        v4.answer_in(&cut),
        Found::Addresses(vec![ip("162.159.200.1")])
    );
}

/// Somebody who does not see the question sends answers to many numbers.
#[test]
fn only_the_answer_to_this_question_counts() {
    let asked = asked(Family::V4);
    let good = answer(&asked, &[(1, &[1, 2, 3, 4])]);
    let changed = |at: usize, to: u8| {
        let mut packet = good.clone();
        packet[at] = to;
        asked.answer_in(&packet)
    };
    assert_eq!(
        asked.answer_in(&good),
        Found::Addresses(vec![ip("1.2.3.4")])
    );
    // a server may send the letters back in another size
    assert_eq!(changed(15, b'P'), Found::Addresses(vec![ip("1.2.3.4")]));
    for (at, to, what) in [
        (1, 0x35, "another number"),
        (2, 0x01, "a question"),
        (2, 0x89, "an answer to something else"),
        (3, 0x82, "an error of the server"),
        (5, 2, "two questions"),
        (15, b'q', "another name"),
        (29, 28, "the other family"),
    ] {
        assert!(matches!(changed(at, to), Found::NotThis(_)), "{what}");
    }
    assert_eq!(changed(3, 0x83), Found::NoSuchName);
    for length in 0..HEAD {
        let short = good.get(..length).unwrap();
        assert!(matches!(asked.answer_in(short), Found::NotThis(_)));
    }
}

/// Every packet that differs from a good one in one or two bytes, and every one that is cut short: an answer, and an end.
#[test]
fn no_packet_makes_it_panic_or_run_for_ever() {
    let asked = asked(Family::V6);
    let good = answer(&asked, &[(5, b"\x01a\xC0\x0C"), (28, &[7; 16])]);
    for at in 0..good.len() {
        let _ = asked.answer_in(&good[..at]);
        for value in 0..=u8::MAX {
            let mut packet = good.clone();
            packet[at] = value;
            let _ = asked.answer_in(&packet);
            // a length or a short form right behind it
            if let Some(next) = packet.get_mut(at + 1) {
                *next = 0xC0;
            }
            let _ = asked.answer_in(&packet);
        }
    }
}

/// The name goes to the program as a word of its command line, and to the server in a packet.
#[test]
fn a_name_has_only_the_letters_of_a_name() {
    assert_eq!(
        Name::parse("Time.Cloudflare.com").unwrap().as_str(),
        "time.cloudflare.com"
    );
    let long = "a".repeat(64);
    let too_many = vec!["abcdefg"; 32].join(".");
    for wrong in [
        "", ".", "a..b", ".a", "a b", "a/b", "ä.de", "a\0b", &long, &too_many,
    ] {
        assert_eq!(Name::parse(wrong), None, "{wrong:?}");
    }
}
