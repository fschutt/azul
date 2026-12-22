//! Answers of a server, whole, cut and wrong.

use super::*;

const DNS_TYPE_TXT: u16 = 16;

/// A DNS answer for `name`: one question, the given (type, rdata) answers, `flags` as the
/// server set them.
fn answer(name: &str, flags: u16, records: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let mut packet = Vec::new();
    packet.extend_from_slice(&0x1234_u16.to_be_bytes());
    packet.extend_from_slice(&flags.to_be_bytes());
    packet.extend_from_slice(&1_u16.to_be_bytes());
    packet.extend_from_slice(&(records.len() as u16).to_be_bytes());
    packet.extend_from_slice(&0_u16.to_be_bytes());
    packet.extend_from_slice(&0_u16.to_be_bytes());
    for label in name.split('.') {
        packet.push(label.len() as u8);
        packet.extend_from_slice(label.as_bytes());
    }
    packet.push(0);
    packet.extend_from_slice(&DNS_TYPE_TXT.to_be_bytes());
    packet.extend_from_slice(&1_u16.to_be_bytes());
    for (kind, rdata) in records {
        // The question's name, by a pointer to offset 12.
        packet.extend_from_slice(&[0xC0, 0x0C]);
        packet.extend_from_slice(&kind.to_be_bytes());
        packet.extend_from_slice(&1_u16.to_be_bytes());
        packet.extend_from_slice(&3600_u32.to_be_bytes());
        packet.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
        packet.extend_from_slice(rdata);
    }
    packet
}

/// TXT rdata: each string behind its length byte.
fn txt(strings: &[&str]) -> Vec<u8> {
    let mut rdata = Vec::new();
    for s in strings {
        rdata.push(s.len() as u8);
        rdata.extend_from_slice(s.as_bytes());
    }
    rdata
}

#[test]
fn a_txt_answer_is_read_with_its_strings_joined() {
    let name = "azmail202610._domainkey.example.org";
    let packet = answer(
        name,
        0x8180,
        &[
            (DNS_TYPE_TXT, txt(&["v=DKIM1; k=rsa; ", "p=MIIBkey"])),
            // A CNAME on the way is skipped.
            (5, vec![0xC0, 0x0C]),
            (DNS_TYPE_TXT, txt(&["other"])),
        ],
    );
    assert_eq!(
        txt_records(&packet),
        Ok(vec![
            String::from("v=DKIM1; k=rsa; p=MIIBkey"),
            String::from("other")
        ])
    );
    // NXDOMAIN: no record, not an error.
    assert_eq!(txt_records(&answer(name, 0x8183, &[])), Ok(Vec::new()));
    // Truncated (TC) or a server failure: an error that says so.
    let truncated = txt_records(&answer(name, 0x8380, &[])).unwrap_err();
    assert!(truncated.contains("truncated"), "{truncated}");
    assert!(txt_records(&answer(name, 0x8182, &[])).is_err());
    // Malformed: a length past the end.
    let mut broken = answer(name, 0x8180, &[(DNS_TYPE_TXT, txt(&["abc"]))]);
    let at = broken.len() - 4;
    broken[at] = 200;
    assert!(txt_records(&broken).is_err());
    assert!(txt_records(&[0, 1, 2]).is_err());
}

/// A name as labels, whole.
fn name(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for label in text.split('.').filter(|l| !l.is_empty()) {
        out.push(label.len() as u8);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out
}

fn srv(numbers: [u16; 3], target: &[u8]) -> (u16, Vec<u8>) {
    (33, numbers.iter().flat_map(|n| n.to_be_bytes()).chain(target.iter().copied()).collect())
}

#[test]
fn srv_and_mx_answers_are_read_through_their_compressed_names() {
    // `mail.` and a pointer to the question's name.
    let short = [&[4][..], b"Mail", &[0xC0, 0x0C]].concat();
    let packet = answer("example.org", 0x8180, &[srv([20, 5, 993], &name("slow.example.org")), srv([10, 1, 993], &short), srv([0, 0, 0], &[0])]);
    let read_srv = |packet: &[u8]| read(packet, Kind::Srv).map(|a| a.records);
    let srv = |priority, weight, port, target: &str| Record::Srv(Srv { priority, weight, port, target: String::from(target) });
    assert_eq!(read_srv(&packet), Ok(vec![srv(20, 5, 993, "slow.example.org"), srv(10, 1, 993, "mail.example.org"), srv(0, 0, 0, "")]));
    let mx = |priority: u16, host: &[u8]| (15, [&priority.to_be_bytes()[..], host].concat());
    let packet = answer("example.org", 0x8180, &[mx(10, &short), mx(0, &[0])]);
    let mx = |priority, host: &str| Record::Mx(Mx { priority, host: String::from(host) });
    assert_eq!(read(&packet, Kind::Mx), Ok(Answer { exists: true, records: vec![mx(10, "mail.example.org"), mx(0, "")] }));
    // Another kind is not in it, and a name that is not there is told from one without the record.
    assert_eq!(read(&packet, Kind::Txt), Ok(Answer { exists: true, records: Vec::new() }));
    assert_eq!(read(&answer("example.org", 0x8183, &[]), Kind::Mx), Ok(Answer { exists: false, records: Vec::new() }));
}

#[test]
fn a_name_that_points_to_itself_and_a_record_that_is_cut_are_errors() {
    // The name of the record stands at 12 + 13 + 4 (question) + 12 (head of the record) + 2 (priority) = 43.
    let round = answer("example.org", 0x8180, &[(15, vec![0, 10, 0xC0, 43])]);
    assert!(read(&round, Kind::Mx).unwrap_err().contains("no end"));
    assert!(read(&answer("example.org", 0x8180, &[(33, vec![0, 1])]), Kind::Srv).is_err());
    let mut cut = answer("example.org", 0x8180, &[(15, [&[0, 10][..], &name("mail.example.org")].concat())]);
    cut.truncate(cut.len() - 5);
    assert!(read(&cut, Kind::Mx).is_err());
}
