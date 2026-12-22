//! Answers of a server, whole, cut and wrong.

use super::*;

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
