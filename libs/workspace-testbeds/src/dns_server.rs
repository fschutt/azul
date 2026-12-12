//! An authoritative DNS server on the loopback, written from RFC 1035 (messages), RFC 2181 and 8020
//! (NXDOMAIN and NODATA), RFC 6891 (EDNS0), RFC 7766 (TCP) and RFC 1034 (CNAME).
//!
//! It answers UDP and TCP on one port of `127.0.0.1` (not 53). The zone behind it is shared and
//! changes while it runs: a simulated provider adds the records of a template to it, a test removes
//! one, a record can appear only after some questions or some time (propagation). A [`Behaviour`]
//! makes the server slow, silent, wrong or truncating, for the cases a real network brings.
//!
//! Known deviations from a real server: no DNSSEC, no wildcard records, no zone transfer, no
//! compression of names inside answers beyond the pointer to the question, one SOA per zone made
//! up. The packet code is written for this server; the builder of the stand-in in the tests of the
//! `microdns` crate (`tests/common/mod.rs` of branch `release-0.2.0`, the same owner, MIT OR
//! Apache-2.0) is the model for what to cover.

use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// The record types the server holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rdata {
    A(Ipv4Addr),
    Aaaa(Ipv6Addr),
    /// The strings of one TXT record (each at most 255 bytes on the wire).
    Txt(Vec<String>),
    Cname(String),
    Mx(u16, String),
    Ns(String),
    Ptr(String),
    /// Priority, weight, port and target of a service record (RFC 2782).
    Srv(u16, u16, u16, String),
    /// Flags, tag and value of a certificate authority line (RFC 8659).
    Caa(u8, String, String),
    /// Key tag, algorithm, digest type and digest of a delegation signer line (RFC 4034): the
    /// parent's mark that the zone is signed. The server holds it, it does not sign anything.
    Ds(u16, u8, u8, Vec<u8>),
}

impl Rdata {
    /// The type number on the wire.
    #[must_use]
    pub const fn code(&self) -> u16 {
        match self {
            Rdata::A(_) => 1,
            Rdata::Ns(_) => 2,
            Rdata::Cname(_) => 5,
            Rdata::Ptr(_) => 12,
            Rdata::Mx(..) => 15,
            Rdata::Txt(_) => 16,
            Rdata::Aaaa(_) => 28,
            Rdata::Srv(..) => 33,
            Rdata::Ds(..) => 43,
            Rdata::Caa(..) => 257,
        }
    }

    /// A TXT record of one value, cut into strings of 255 bytes.
    #[must_use]
    pub fn txt(value: &str) -> Rdata {
        let mut strings = Vec::new();
        let mut rest = value;
        while !rest.is_empty() {
            let mut cut = rest.len().min(255);
            while !rest.is_char_boundary(cut) {
                cut -= 1;
            }
            let (head, tail) = rest.split_at(cut);
            strings.push(head.to_string());
            rest = tail;
        }
        if strings.is_empty() {
            strings.push(String::new());
        }
        Rdata::Txt(strings)
    }
}

/// How the server behaves towards every question.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Behaviour {
    /// Answers as the zone says.
    #[default]
    Normal,
    /// Reads the question and never answers (a timeout for the client).
    Silent,
    /// Answers SERVFAIL.
    ServFail,
    /// Answers with another transaction id than the question's (the client must ignore it).
    WrongId,
    /// Waits this many milliseconds before it answers.
    Slow(u64),
    /// Answers every UDP question with the TC bit and no records (the client must ask over TCP).
    AlwaysTruncate,
}

struct Entry {
    data: Rdata,
    ttl: u32,
    /// The record is not shown to the next this-many questions about its name and type.
    hidden_questions: u32,
    /// The record is not shown before this moment.
    hidden_until: Option<Instant>,
}

#[derive(Default)]
struct Inner {
    /// The zones this server is the authority of (`example.org`), lower case, no trailing dot.
    apexes: Vec<String>,
    records: BTreeMap<String, Vec<Entry>>,
    questions: u64,
    behaviour: Behaviour,
}

/// The records behind the server. Clones share the same zone.
#[derive(Clone, Default)]
pub struct Zone {
    inner: Arc<Mutex<Inner>>,
}

fn clean(name: &str) -> String {
    name.trim().trim_end_matches('.').to_ascii_lowercase()
}

impl Zone {
    /// A zone for `apexes` (the server is the authority of these names and everything below).
    #[must_use]
    pub fn new(apexes: &[&str]) -> Zone {
        let zone = Zone::default();
        if let Ok(mut inner) = zone.inner.lock() {
            inner.apexes = apexes.iter().map(|a| clean(a)).collect();
        }
        zone
    }

    fn with<T>(&self, f: impl FnOnce(&mut Inner) -> T) -> T {
        let mut guard = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut guard)
    }

    /// Adds a record (TTL 300).
    pub fn add(&self, name: &str, data: Rdata) {
        self.add_full(name, data, 300, 0, None);
    }

    /// Adds a TXT record of one value.
    pub fn add_txt(&self, name: &str, value: &str) {
        self.add(name, Rdata::txt(value));
    }

    /// Adds a record that shows only after `questions` questions about its name and type (a
    /// record that has not reached every server yet).
    pub fn add_after_questions(&self, name: &str, data: Rdata, questions: u32) {
        self.add_full(name, data, 300, questions, None);
    }

    /// Adds a record that shows only after `delay`.
    pub fn add_after(&self, name: &str, data: Rdata, delay: Duration) {
        self.add_full(name, data, 300, 0, Some(Instant::now() + delay));
    }

    fn add_full(&self, name: &str, data: Rdata, ttl: u32, hidden_questions: u32, hidden_until: Option<Instant>) {
        let name = clean(name);
        self.with(|inner| inner.records.entry(name).or_default().push(Entry { data, ttl, hidden_questions, hidden_until }));
    }

    /// Takes every record of this type away from `name`; how many went.
    pub fn remove(&self, name: &str, code: u16) -> usize {
        let name = clean(name);
        self.with(|inner| {
            let Some(list) = inner.records.get_mut(&name) else { return 0 };
            let before = list.len();
            list.retain(|e| e.data.code() != code);
            let gone = before - list.len();
            if list.is_empty() {
                inner.records.remove(&name);
            }
            gone
        })
    }

    /// The records of `name` of this type, as they are now (hidden ones included), as zone-file text.
    #[must_use]
    pub fn texts(&self, name: &str, code: u16) -> Vec<String> {
        let name = clean(name);
        self.with(|inner| {
            inner
                .records
                .get(&name)
                .map(|list| list.iter().filter(|e| e.data.code() == code).map(|e| text_of(&e.data)).collect())
                .unwrap_or_default()
        })
    }

    /// How many questions the server has read.
    #[must_use]
    pub fn questions(&self) -> u64 {
        self.with(|inner| inner.questions)
    }

    /// Changes how the server behaves from the next question on.
    pub fn set_behaviour(&self, behaviour: Behaviour) {
        self.with(|inner| inner.behaviour = behaviour);
    }
}

/// The value of a record as the zone-file text of its data.
#[must_use]
pub fn text_of(data: &Rdata) -> String {
    match data {
        Rdata::A(ip) => ip.to_string(),
        Rdata::Aaaa(ip) => ip.to_string(),
        Rdata::Txt(strings) => strings.concat(),
        Rdata::Cname(n) | Rdata::Ns(n) | Rdata::Ptr(n) => n.clone(),
        Rdata::Mx(preference, host) => format!("{preference} {host}"),
        Rdata::Srv(priority, weight, port, target) => format!("{priority} {weight} {port} {target}"),
        Rdata::Caa(flags, tag, value) => format!("{flags} {tag} \"{value}\""),
        Rdata::Ds(tag, algorithm, digest_type, digest) => format!("{tag} {algorithm} {digest_type} {}", digest.iter().map(|b| format!("{b:02x}")).collect::<String>()),
    }
}

/// A question as the server read it.
struct Question {
    id: u16,
    flags: u16,
    name: String,
    /// The name as it stood on the wire (labels), to echo it.
    raw_name: Vec<u8>,
    qtype: u16,
    qclass: u16,
    /// The payload size the client named in its OPT record (EDNS0).
    edns_payload: Option<u16>,
}

fn parse_question(packet: &[u8]) -> Option<Question> {
    if packet.len() < 12 {
        return None;
    }
    let id = u16::from_be_bytes([packet[0], packet[1]]);
    let flags = u16::from_be_bytes([packet[2], packet[3]]);
    let qd = u16::from_be_bytes([packet[4], packet[5]]);
    let ar = u16::from_be_bytes([packet[10], packet[11]]);
    if flags & 0x8000 != 0 || qd != 1 {
        return None;
    }
    let mut pos = 12usize;
    let mut name = String::new();
    loop {
        let length = usize::from(*packet.get(pos)?);
        if length == 0 {
            pos += 1;
            break;
        }
        if length & 0xC0 != 0 || length > 63 {
            return None;
        }
        let label = packet.get(pos + 1..pos + 1 + length)?;
        if !name.is_empty() {
            name.push('.');
        }
        name.push_str(&String::from_utf8_lossy(label).to_ascii_lowercase());
        pos += 1 + length;
    }
    let raw_name = packet[12..pos].to_vec();
    let qtype = u16::from_be_bytes([*packet.get(pos)?, *packet.get(pos + 1)?]);
    let qclass = u16::from_be_bytes([*packet.get(pos + 2)?, *packet.get(pos + 3)?]);
    pos += 4;
    // the additional section: an OPT record names the payload size
    let mut edns_payload = None;
    for _ in 0..ar {
        let root = *packet.get(pos)?;
        if root != 0 {
            break;
        }
        let kind = u16::from_be_bytes([*packet.get(pos + 1)?, *packet.get(pos + 2)?]);
        let class = u16::from_be_bytes([*packet.get(pos + 3)?, *packet.get(pos + 4)?]);
        let rdlen = usize::from(u16::from_be_bytes([*packet.get(pos + 9)?, *packet.get(pos + 10)?]));
        if kind == 41 {
            edns_payload = Some(class);
        }
        pos += 11 + rdlen;
    }
    Some(Question { id, flags, name, raw_name, qtype, qclass, edns_payload })
}

fn wire_name(name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for label in name.split('.').filter(|l| !l.is_empty()) {
        out.push(u8::try_from(label.len().min(63)).unwrap_or(63));
        out.extend_from_slice(&label.as_bytes()[..label.len().min(63)]);
    }
    out.push(0);
    out
}

fn rdata_bytes(data: &Rdata) -> Vec<u8> {
    match data {
        Rdata::A(ip) => ip.octets().to_vec(),
        Rdata::Aaaa(ip) => ip.octets().to_vec(),
        Rdata::Txt(strings) => {
            let mut out = Vec::new();
            for s in strings {
                let bytes = s.as_bytes();
                let len = bytes.len().min(255);
                out.push(u8::try_from(len).unwrap_or(255));
                out.extend_from_slice(&bytes[..len]);
            }
            out
        }
        Rdata::Cname(n) | Rdata::Ns(n) | Rdata::Ptr(n) => wire_name(n),
        Rdata::Mx(preference, host) => {
            let mut out = preference.to_be_bytes().to_vec();
            out.extend(wire_name(host));
            out
        }
        Rdata::Srv(priority, weight, port, target) => {
            let mut out = priority.to_be_bytes().to_vec();
            out.extend_from_slice(&weight.to_be_bytes());
            out.extend_from_slice(&port.to_be_bytes());
            out.extend(wire_name(target));
            out
        }
        Rdata::Caa(flags, tag, value) => {
            let mut out = vec![*flags, u8::try_from(tag.len().min(255)).unwrap_or(255)];
            out.extend_from_slice(&tag.as_bytes()[..tag.len().min(255)]);
            out.extend_from_slice(value.as_bytes());
            out
        }
        Rdata::Ds(tag, algorithm, digest_type, digest) => {
            let mut out = tag.to_be_bytes().to_vec();
            out.push(*algorithm);
            out.push(*digest_type);
            out.extend_from_slice(digest);
            out
        }
    }
}

fn record_bytes(owner: &[u8], code: u16, ttl: u32, data: &Rdata) -> Vec<u8> {
    let body = rdata_bytes(data);
    let mut out = owner.to_vec();
    out.extend_from_slice(&code.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&ttl.to_be_bytes());
    out.extend_from_slice(&u16::try_from(body.len()).unwrap_or(u16::MAX).to_be_bytes());
    out.extend_from_slice(&body);
    out
}

/// What the server will say to one question.
struct Answer {
    rcode: u8,
    authoritative: bool,
    /// Resource records, already in wire form.
    records: Vec<Vec<u8>>,
    count: u16,
}

fn in_zone(apexes: &[String], name: &str) -> bool {
    apexes.iter().any(|a| name == a || name.ends_with(&format!(".{a}")))
}

fn answer_for(inner: &mut Inner, question: &Question) -> Answer {
    let refused = Answer { rcode: 5, authoritative: false, records: Vec::new(), count: 0 };
    if question.qclass != 1 || !in_zone(&inner.apexes, &question.name) {
        return refused;
    }
    let mut records = Vec::new();
    let mut count = 0u16;
    let mut name = question.name.clone();
    let mut owner = vec![0xC0, 0x0C];
    let now = Instant::now();
    for _ in 0..8 {
        let shown = |e: &mut Entry, wanted: bool| -> bool {
            if !wanted {
                return false;
            }
            if e.hidden_questions > 0 {
                e.hidden_questions -= 1;
                return false;
            }
            e.hidden_until.is_none_or(|t| now >= t)
        };
        let Some(list) = inner.records.get_mut(&name) else { break };
        let mut found_wanted = false;
        let mut cname: Option<String> = None;
        for entry in list.iter_mut() {
            let wanted = entry.data.code() == question.qtype || question.qtype == 255;
            if shown(entry, wanted) {
                records.push(record_bytes(&owner, entry.data.code(), entry.ttl, &entry.data));
                count += 1;
                found_wanted = true;
            } else if let Rdata::Cname(target) = &entry.data {
                if question.qtype != 5 {
                    records.push(record_bytes(&owner, 5, entry.ttl, &entry.data));
                    count += 1;
                    cname = Some(target.clone());
                }
            }
        }
        match (found_wanted, cname) {
            (false, Some(target)) => {
                name = clean(&target);
                owner = wire_name(&name);
            }
            _ => break,
        }
    }
    let exists = inner.records.contains_key(&question.name)
        || inner.records.keys().any(|k| k.ends_with(&format!(".{}", question.name)));
    let rcode = if count > 0 || exists || inner.apexes.contains(&question.name) { 0 } else { 3 };
    Answer { rcode, authoritative: true, records, count }
}

fn build_response(question: &Question, answer: &Answer, id: u16, truncated: bool, udp_limit: Option<usize>) -> Vec<u8> {
    let mut flags: u16 = 0x8000 | (question.flags & 0x0100) | u16::from(answer.rcode);
    if answer.authoritative {
        flags |= 0x0400;
    }
    let mut out = Vec::new();
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&(if truncated { 0 } else { answer.count }).to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&u16::from(question.edns_payload.is_some()).to_be_bytes());
    out.extend_from_slice(&question.raw_name);
    out.extend_from_slice(&question.qtype.to_be_bytes());
    out.extend_from_slice(&question.qclass.to_be_bytes());
    if !truncated {
        for record in &answer.records {
            out.extend_from_slice(record);
        }
    }
    if question.edns_payload.is_some() {
        // OPT: root name, type 41, payload size 1232, extended rcode and flags 0, no options
        out.extend_from_slice(&[0, 0, 41, 0x04, 0xD0, 0, 0, 0, 0, 0, 0]);
    }
    if let Some(limit) = udp_limit {
        if !truncated && out.len() > limit {
            return build_response(question, answer, id, true, Some(limit));
        }
    }
    let flags = if truncated { flags | 0x0200 } else { flags };
    out[2..4].copy_from_slice(&flags.to_be_bytes());
    out
}

fn respond(zone: &Zone, packet: &[u8], over_tcp: bool) -> Option<Vec<u8>> {
    let question = parse_question(packet)?;
    let (answer, behaviour) = zone.with(|inner| {
        inner.questions += 1;
        let behaviour = inner.behaviour;
        (answer_for(inner, &question), behaviour)
    });
    match behaviour {
        Behaviour::Silent => return None,
        Behaviour::Slow(ms) => thread::sleep(Duration::from_millis(ms)),
        _ => {}
    }
    let answer = if behaviour == Behaviour::ServFail { Answer { rcode: 2, authoritative: false, records: Vec::new(), count: 0 } } else { answer };
    let id = if behaviour == Behaviour::WrongId { question.id.wrapping_add(1) } else { question.id };
    if over_tcp {
        return Some(build_response(&question, &answer, id, false, None));
    }
    let limit = usize::from(question.edns_payload.unwrap_or(512).clamp(512, 1232));
    if behaviour == Behaviour::AlwaysTruncate {
        return Some(build_response(&question, &answer, id, true, None));
    }
    Some(build_response(&question, &answer, id, false, Some(limit)))
}

/// The running server. Dropping it stops both listeners.
pub struct DnsServer {
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
    zone: Zone,
}

impl DnsServer {
    /// Starts the server on a free port of `127.0.0.1`, UDP and TCP on the same number.
    ///
    /// # Errors
    ///
    /// No pair of free ports could be bound.
    pub fn start(zone: Zone) -> std::io::Result<DnsServer> {
        let mut last = None;
        for _ in 0..50 {
            let udp = UdpSocket::bind("127.0.0.1:0")?;
            let port = udp.local_addr()?.port();
            match TcpListener::bind(("127.0.0.1", port)) {
                Ok(tcp) => return Ok(Self::run(zone, udp, tcp)),
                Err(error) => last = Some(error),
            }
        }
        Err(last.unwrap_or_else(|| std::io::Error::other("no free port")))
    }

    fn run(zone: Zone, udp: UdpSocket, tcp: TcpListener) -> DnsServer {
        let address = udp.local_addr().unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], 0)));
        let stop = Arc::new(AtomicBool::new(false));
        let _ = udp.set_read_timeout(Some(Duration::from_millis(50)));
        let _ = tcp.set_nonblocking(true);
        let udp_thread = {
            let (zone, stop) = (zone.clone(), stop.clone());
            thread::spawn(move || {
                let mut buffer = [0u8; 4096];
                while !stop.load(Ordering::Relaxed) {
                    let Ok((size, from)) = udp.recv_from(&mut buffer) else { continue };
                    let zone = zone.clone();
                    let packet = buffer[..size].to_vec();
                    // one thread per question: a slow answer does not hold the next one
                    if let Ok(socket) = udp.try_clone() {
                        thread::spawn(move || {
                            if let Some(answer) = respond(&zone, &packet, false) {
                                let _ = socket.send_to(&answer, from);
                            }
                        });
                    }
                }
            })
        };
        let tcp_thread = {
            let (zone, stop) = (zone.clone(), stop.clone());
            thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    match tcp.accept() {
                        Ok((stream, _)) => {
                            let zone = zone.clone();
                            thread::spawn(move || serve_tcp(&zone, stream));
                        }
                        Err(_) => thread::sleep(Duration::from_millis(20)),
                    }
                }
            })
        };
        DnsServer { address, stop, threads: vec![udp_thread, tcp_thread], zone }
    }

    /// The address to ask (`127.0.0.1:port`).
    #[must_use]
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The zone behind the server.
    #[must_use]
    pub fn zone(&self) -> &Zone {
        &self.zone
    }
}

fn serve_tcp(zone: &Zone, mut stream: TcpStream) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    loop {
        let mut size = [0u8; 2];
        if stream.read_exact(&mut size).is_err() {
            return;
        }
        let mut packet = vec![0u8; usize::from(u16::from_be_bytes(size))];
        if stream.read_exact(&mut packet).is_err() {
            return;
        }
        let Some(answer) = respond(zone, &packet, true) else { return };
        let length = u16::try_from(answer.len()).unwrap_or(u16::MAX);
        if stream.write_all(&length.to_be_bytes()).is_err() || stream.write_all(&answer).is_err() {
            return;
        }
    }
}

impl Drop for DnsServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}
