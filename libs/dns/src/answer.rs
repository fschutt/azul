//! The TXT records in a DNS packet.

/// The type of a TXT record.
const DNS_TYPE_TXT: u16 = 16;

fn be16(packet: &[u8], at: usize) -> Result<u16, String> {
    match packet.get(at..at + 2) {
        Some(b) => Ok(u16::from_be_bytes([b[0], b[1]])),
        None => Err(String::from("the DNS answer is cut off")),
    }
}

/// The position after the (possibly compressed) name at `pos`.
fn skip_name(packet: &[u8], mut pos: usize) -> Result<usize, String> {
    loop {
        let len = *packet
            .get(pos)
            .ok_or_else(|| String::from("the DNS answer is cut off"))? as usize;
        if len == 0 {
            return Ok(pos + 1);
        }
        if len & 0xC0 == 0xC0 {
            // A pointer ends the name.
            return if pos + 1 < packet.len() {
                Ok(pos + 2)
            } else {
                Err(String::from("the DNS answer is cut off"))
            };
        }
        pos += 1 + len;
    }
}

/// The TXT records in a DNS answer (each record's strings joined, as RFC 6376 3.6.2.2 reads
/// them); none for a name that does not exist (NXDOMAIN); an error for a malformed or truncated
/// answer or a server failure.
pub fn txt_records(packet: &[u8]) -> Result<Vec<String>, String> {
    if packet.len() < 12 {
        return Err(String::from("the DNS answer is too short"));
    }
    let flags = be16(packet, 2)?;
    if flags & 0x0200 != 0 {
        return Err(String::from(
            "the DNS answer was truncated (too long for one UDP packet)",
        ));
    }
    match flags & 0x000F {
        0 => {}
        3 => return Ok(Vec::new()),
        code => return Err(format!("the DNS server answered with error {code}")),
    }
    let questions = be16(packet, 4)?;
    let answers = be16(packet, 6)?;
    let mut pos = 12;
    for _ in 0..questions {
        pos = skip_name(packet, pos)? + 4;
    }
    let mut records = Vec::new();
    for _ in 0..answers {
        pos = skip_name(packet, pos)?;
        let kind = be16(packet, pos)?;
        let length = be16(packet, pos + 8)? as usize;
        pos += 10;
        let end = pos + length;
        let rdata = packet
            .get(pos..end)
            .ok_or_else(|| String::from("the DNS answer is cut off"))?;
        if kind == DNS_TYPE_TXT {
            let mut text = Vec::new();
            let mut at = 0;
            while at < rdata.len() {
                let len = rdata[at] as usize;
                let string = rdata
                    .get(at + 1..at + 1 + len)
                    .ok_or_else(|| String::from("a TXT record of the DNS answer is malformed"))?;
                text.extend_from_slice(string);
                at += 1 + len;
            }
            records.push(String::from_utf8_lossy(&text).into_owned());
        }
        pos = end;
    }
    Ok(records)
}

#[cfg(test)]
#[path = "answer_test.rs"]
mod answer_test;
