//! The question for the addresses of one name, and what a name server answers (RFC 1035). It takes bytes and gives a value, and no input makes it panic. The
//! fuzz target `iso/fuzz/fuzz_targets/init_parse.rs` includes this file as it is, so it uses std alone.
//!
//! An example: `0.pool.ntp.org` is asked for its IPv4 addresses with the number 4660. The answer has the same number and the same question in it, and then
//! `162.159.200.1` and `162.159.200.123`.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// The most addresses that one answer gives.
pub const ADDRESSES_MOST: usize = 8;
/// So many records of an answer are looked at. A name with a few other names on the way to its addresses has less than ten.
const RECORDS_MOST: usize = 64;
const HEAD: usize = 12;
/// `IN`: a name of the internet.
const INTERNET: u16 = 1;

/// Which addresses of a name are asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    V4,
    V6,
}

impl Family {
    pub const ALL: [Family; 2] = [Family::V4, Family::V6];

    pub fn word(self) -> &'static str {
        match self {
            Family::V4 => "v4",
            Family::V6 => "v6",
        }
    }

    /// The type of the record: A or AAAA.
    fn record(self) -> u16 {
        match self {
            Family::V4 => 1,
            Family::V6 => 28,
        }
    }

    /// The address in the bytes of such a record.
    fn address(self, bytes: &[u8]) -> Option<IpAddr> {
        match self {
            Family::V4 => <[u8; 4]>::try_from(bytes)
                .ok()
                .map(|b| Ipv4Addr::from(b).into()),
            Family::V6 => <[u8; 16]>::try_from(bytes)
                .ok()
                .map(|b| Ipv6Addr::from(b).into()),
        }
    }
}

/// A name that can be asked for: parts of letters, digits and `-` with points between them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Name(String);

impl Name {
    pub fn parse(text: &str) -> Option<Name> {
        let text = text.strip_suffix('.').unwrap_or(text);
        let is_part = |part: &str| {
            (1..=63).contains(&part.len())
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        };
        (text.len() <= 253 && text.split('.').all(is_part)).then(|| Name(text.to_ascii_lowercase()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One question to a name server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    /// A number that nobody else knows, and the answer has to have.
    pub number: u16,
    pub family: Family,
    pub name: Name,
}

/// What an answer says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// None: the name is there and has no address of this family.
    Addresses(Vec<IpAddr>),
    /// There is no such name.
    NoSuchName,
    /// It is not the answer to this question, or it cannot be read.
    NotThis(&'static str),
}

impl Asked {
    /// The packet to the name server, which is to ask further servers itself.
    pub fn packet(&self) -> Vec<u8> {
        let mut packet = Vec::with_capacity(HEAD + 32);
        packet.extend_from_slice(&self.number.to_be_bytes());
        // "ask further", one question, and three lists that are empty
        packet.extend_from_slice(&[1, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        packet.extend_from_slice(&self.question());
        packet
    }

    /// The question as it stands in both packets.
    fn question(&self) -> Vec<u8> {
        let mut question = Vec::new();
        for part in self.name.0.split('.') {
            // a part has 63 letters at most
            question.push(u8::try_from(part.len()).unwrap_or(0));
            question.extend_from_slice(part.as_bytes());
        }
        question.push(0);
        question.extend_from_slice(&self.family.record().to_be_bytes());
        question.extend_from_slice(&INTERNET.to_be_bytes());
        question
    }

    /// What `packet` says about this question.
    pub fn answer_in(&self, packet: &[u8]) -> Found {
        let no = Found::NotThis;
        let (Some(number), Some(flags), Some(asked), Some(records)) = (
            two(packet, 0),
            two(packet, 2),
            two(packet, 4),
            two(packet, 6),
        ) else {
            return no("a short packet");
        };
        if number != self.number {
            return no("another number");
        }
        // it is an answer, to an ordinary question
        if flags & 0xF800 != 0x8000 {
            return no("no answer to a question for a name");
        }
        let question = self.question();
        let same = packet
            .get(HEAD..HEAD + question.len())
            .is_some_and(|theirs| theirs.eq_ignore_ascii_case(&question));
        if asked != 1 || !same {
            return no("the answer to another question");
        }
        match flags & 0xF {
            0 => {}
            3 => return Found::NoSuchName,
            _ => return no("the name server has an error"),
        }
        let mut addresses = Vec::new();
        let mut at = HEAD + question.len();
        for _ in 0..usize::from(records).min(RECORDS_MOST) {
            // an answer that was cut short counts as far as it goes
            let Some(record) = Record::at(packet, at) else {
                break;
            };
            at = record.end;
            let is_asked = record.class == INTERNET && record.kind == self.family.record();
            if let Some(address) = is_asked.then(|| self.family.address(record.data)).flatten() {
                addresses.push(address);
            }
            if addresses.len() == ADDRESSES_MOST {
                break;
            }
        }
        Found::Addresses(addresses)
    }
}

/// One record of an answer. Its name is passed over: a name that leads to another one has the addresses of the other one.
struct Record<'a> {
    kind: u16,
    class: u16,
    data: &'a [u8],
    /// Where the next one begins.
    end: usize,
}

impl Record<'_> {
    fn at(packet: &[u8], at: usize) -> Option<Record<'_>> {
        let fixed = after_name(packet, at)?;
        let length = usize::from(two(packet, fixed + 8)?);
        let begin = fixed + 10;
        Some(Record {
            kind: two(packet, fixed)?,
            class: two(packet, fixed + 2)?,
            data: packet.get(begin..begin + length)?,
            end: begin + length,
        })
    }
}

/// Where the name that begins at `at` ends. Each step goes forward: the place to which a short form points is not looked at.
fn after_name(packet: &[u8], mut at: usize) -> Option<usize> {
    loop {
        let first = *packet.get(at)?;
        match first >> 6 {
            0 if first == 0 => return Some(at + 1),
            0 => at += 1 + usize::from(first),
            // "as over there", in two bytes
            3 => return Some(at + 2),
            _ => return None,
        }
    }
}

fn two(packet: &[u8], at: usize) -> Option<u16> {
    let bytes = packet.get(at..at.checked_add(2)?)?;
    Some(u16::from_be_bytes(bytes.try_into().ok()?))
}

#[cfg(test)]
#[path = "names_test.rs"]
mod tests;
