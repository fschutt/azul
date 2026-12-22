//! The records in a DNS packet.

use crate::{Answer, Kind, Mx, Record, Srv};

/// The most pointers a name is followed through: a name can point back to itself.
const MOST_JUMPS: usize = 16;
/// The longest name DNS has.
const LONGEST_NAME: usize = 255;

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

/// The (possibly compressed) name at `at`, in small letters, without the dot at its end; empty for the root.
fn name_at(packet: &[u8], mut at: usize) -> Result<String, String> {
    let cut = || String::from("the DNS answer is cut off");
    let mut name = String::new();
    let mut jumps = 0;
    loop {
        let len = usize::from(*packet.get(at).ok_or_else(cut)?);
        if len == 0 {
            return Ok(name);
        }
        if len & 0xC0 == 0xC0 {
            jumps += 1;
            if jumps > MOST_JUMPS {
                return Err(String::from("a name of the DNS answer has no end"));
            }
            at = ((len & 0x3F) << 8) | usize::from(*packet.get(at + 1).ok_or_else(cut)?);
            continue;
        }
        let label = packet.get(at + 1..at + 1 + len).ok_or_else(cut)?;
        if !name.is_empty() {
            name.push('.');
        }
        name.push_str(&String::from_utf8_lossy(label).to_ascii_lowercase());
        if name.len() > LONGEST_NAME {
            return Err(String::from("a name of the DNS answer is too long"));
        }
        at += 1 + len;
    }
}

/// The strings of a TXT record, joined as RFC 6376 3.6.2.2 reads them.
fn text(rdata: &[u8]) -> Result<String, String> {
    let mut text = Vec::new();
    let mut at = 0;
    while at < rdata.len() {
        let len = usize::from(rdata[at]);
        let string = rdata.get(at + 1..at + 1 + len).ok_or_else(|| String::from("a TXT record of the DNS answer is malformed"))?;
        text.extend_from_slice(string);
        at += 1 + len;
    }
    Ok(String::from_utf8_lossy(&text).into_owned())
}

/// What a DNS answer says about records of `kind`; an error for a malformed or truncated answer or a server failure.
pub(crate) fn read(packet: &[u8], kind: Kind) -> Result<Answer, String> {
    if packet.len() < 12 {
        return Err(String::from("the DNS answer is too short"));
    }
    let flags = be16(packet, 2)?;
    if flags & 0x0200 != 0 {
        return Err(String::from("the DNS answer was truncated (too long for one UDP packet)"));
    }
    match flags & 0x000F {
        0 => {}
        3 => return Ok(Answer { exists: false, records: Vec::new() }),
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
        let of = be16(packet, pos)?;
        let length = usize::from(be16(packet, pos + 8)?);
        pos += 10;
        let end = pos + length;
        let rdata = packet.get(pos..end).ok_or_else(|| String::from("the DNS answer is cut off"))?;
        // On the way to the record there can be others (a CNAME).
        if of == kind.code() {
            records.push(match kind {
                Kind::Txt => Record::Txt(text(rdata)?),
                Kind::Mx => Record::Mx(Mx { priority: be16(rdata, 0)?, host: name_at(packet, pos + 2)? }),
                Kind::Srv => Record::Srv(Srv {
                    priority: be16(rdata, 0)?,
                    weight: be16(rdata, 2)?,
                    port: be16(rdata, 4)?,
                    target: name_at(packet, pos + 6)?,
                }),
            });
        }
        pos = end;
    }
    Ok(Answer { exists: true, records })
}

/// The TXT records in a DNS answer (each record's strings joined); none for a name that does not exist (NXDOMAIN); an
/// error for a malformed or truncated answer or a server failure.
pub fn txt_records(packet: &[u8]) -> Result<Vec<String>, String> {
    read(packet, Kind::Txt).map(Answer::txt)
}

#[cfg(test)]
#[path = "answer_test.rs"]
mod answer_test;
