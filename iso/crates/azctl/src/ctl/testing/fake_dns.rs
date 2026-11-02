//! A DNS server for the chaos suite (`dns-outage`): answers A queries for the names it was given
//! over UDP on the loopback, and can go silent (a resolver outage). No crate: a query is a header and
//! one question, the answer copies them and adds one A record (RFC 1035 §4).

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

/// The TTL of every answer: short, so the node's resolver (its minimum TTL a dev knob) asks again.
pub const TTL_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(1);

const TYPE_A: u16 = 1;
const CLASS_IN: u16 = 1;

/// The answer to the DNS message `query` for `names` (lower case, no trailing dot): an A record
/// for a known name, an empty NOERROR for another type of a known name, NXDOMAIN for any other;
/// none for a message that is no single-question query.
pub fn answer(query: &[u8], names: &[(String, Ipv4Addr)]) -> Option<Vec<u8>> {
    let header = query.get(..12)?;
    let flags = u16::from_be_bytes([*header.get(2)?, *header.get(3)?]);
    let qdcount = u16::from_be_bytes([*header.get(4)?, *header.get(5)?]);
    if flags & 0x8000 != 0 || qdcount != 1 {
        return None;
    }
    // the question: labels up to the root, then type and class
    let mut at = 12usize;
    let mut labels: Vec<String> = Vec::new();
    loop {
        let len = *query.get(at)? as usize;
        at += 1;
        if len == 0 {
            break;
        }
        if len > 63 {
            return None; // a compression pointer has no place in a question
        }
        let label = query.get(at..at + len)?;
        labels.push(String::from_utf8_lossy(label).to_ascii_lowercase());
        at += len;
    }
    let qtype = u16::from_be_bytes([*query.get(at)?, *query.get(at + 1)?]);
    let question_end = at + 4;
    let question = query.get(12..question_end)?;
    let name = labels.join(".");
    let found = names.iter().find(|(n, _)| *n == name).map(|(_, ip)| *ip);
    let rd = flags & 0x0100;
    let (rcode, record) = match found {
        Some(ip) if qtype == TYPE_A => (0u16, Some(ip)),
        Some(_) => (0, None),
        None => (3, None),
    };
    let mut out = Vec::with_capacity(question_end + 16);
    out.extend_from_slice(header.get(..2)?); // the id
    out.extend_from_slice(&(0x8080 | rd | rcode).to_be_bytes()); // QR, RA, RD as asked
    out.extend_from_slice(&1u16.to_be_bytes()); // one question
    out.extend_from_slice(&u16::from(record.is_some()).to_be_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]); // no authority, no additional
    out.extend_from_slice(question);
    if let Some(ip) = record {
        out.extend_from_slice(&[0xc0, 0x0c]); // the name: a pointer to the question's
        out.extend_from_slice(&TYPE_A.to_be_bytes());
        out.extend_from_slice(&CLASS_IN.to_be_bytes());
        out.extend_from_slice(&(TTL_SECS.get() as u32).to_be_bytes());
        out.extend_from_slice(&4u16.to_be_bytes());
        out.extend_from_slice(&ip.octets());
    }
    Some(out)
}

/// The running server: its address, its switch, how many queries it answered.
pub struct FakeDns {
    pub addr: SocketAddr,
    answering: Arc<AtomicBool>,
    answered: Arc<AtomicU64>,
    task: tokio::task::JoinHandle<()>,
}

impl FakeDns {
    /// Listens on `127.0.0.1:<any port>` for `names`.
    pub async fn start(names: Vec<(String, Ipv4Addr)>) -> std::io::Result<FakeDns> {
        let sock = tokio::net::UdpSocket::bind("127.0.0.1:0").await?;
        let addr = sock.local_addr()?;
        let answering = Arc::new(AtomicBool::new(true));
        let answered = Arc::new(AtomicU64::new(0));
        let (on, count) = (answering.clone(), answered.clone());
        let task = tokio::spawn(async move {
            let mut buf = [0u8; 1500];
            loop {
                let Ok((n, from)) = sock.recv_from(&mut buf).await else {
                    return;
                };
                if !on.load(Ordering::Relaxed) {
                    continue; // an outage: no answer at all
                }
                let Some(reply) = buf.get(..n).and_then(|q| answer(q, &names)) else {
                    continue;
                };
                if sock.send_to(&reply, from).await.is_ok() {
                    count.fetch_add(1, Ordering::Relaxed);
                }
            }
        });
        Ok(FakeDns {
            addr,
            answering,
            answered,
            task,
        })
    }

    /// On: it answers; off: it keeps every query unanswered.
    pub fn set_answering(&self, on: bool) {
        self.answering.store(on, Ordering::Relaxed);
    }

    pub fn answered(&self) -> u64 {
        self.answered.load(Ordering::Relaxed)
    }
}

impl Drop for FakeDns {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// A resolver that never answers: a bound UDP socket nobody reads (a query to it times out, where
/// an unbound port would refuse at once).
pub struct BlackHole {
    pub addr: SocketAddr,
    _sock: std::net::UdpSocket,
}

impl BlackHole {
    pub fn bind() -> std::io::Result<BlackHole> {
        let sock = std::net::UdpSocket::bind("127.0.0.1:0")?;
        Ok(BlackHole {
            addr: sock.local_addr()?,
            _sock: sock,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A query for `name` of `qtype` with id 0x1234, RD set.
    fn query(name: &str, qtype: u16) -> Vec<u8> {
        let mut q = vec![0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0];
        for label in name.split('.') {
            q.push(label.len() as u8);
            q.extend_from_slice(label.as_bytes());
        }
        q.push(0);
        q.extend_from_slice(&qtype.to_be_bytes());
        q.extend_from_slice(&1u16.to_be_bytes());
        q
    }

    fn names() -> Vec<(String, Ipv4Addr)> {
        vec![("turso.dns-outage.test".into(), Ipv4Addr::LOCALHOST)]
    }

    #[test]
    fn a_known_name_gets_its_a_record_with_the_question_echoed() {
        let q = query("Turso.DNS-outage.test", 1);
        let r = answer(&q, &names()).unwrap();
        assert_eq!(&r[..2], &[0x12, 0x34], "the id");
        assert_eq!(r[2] & 0x80, 0x80, "a response");
        assert_eq!(r[3] & 0x0f, 0, "NOERROR");
        assert_eq!(u16::from_be_bytes([r[6], r[7]]), 1, "one answer");
        assert_eq!(&r[12..q.len()], &q[12..], "the question as asked");
        assert_eq!(&r[r.len() - 4..], &[127, 0, 0, 1]);
        let ttl = u32::from_be_bytes([
            r[r.len() - 10],
            r[r.len() - 9],
            r[r.len() - 8],
            r[r.len() - 7],
        ]);
        assert_eq!(ttl, TTL_SECS.get() as u32);
    }

    #[test]
    fn another_type_is_empty_and_another_name_does_not_exist() {
        let r = answer(&query("turso.dns-outage.test", 28), &names()).unwrap();
        assert_eq!((r[3] & 0x0f, u16::from_be_bytes([r[6], r[7]])), (0, 0));
        let r = answer(&query("elsewhere.test", 1), &names()).unwrap();
        assert_eq!(r[3] & 0x0f, 3, "NXDOMAIN");
        assert!(answer(&[0, 1, 2], &names()).is_none(), "no header");
        let mut response = query("turso.dns-outage.test", 1);
        response[2] |= 0x80;
        assert!(
            answer(&response, &names()).is_none(),
            "a response is no query"
        );
    }

    #[tokio::test]
    async fn the_server_answers_until_it_goes_silent() {
        let dns = FakeDns::start(names()).await.unwrap();
        let client = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        client
            .send_to(&query("turso.dns-outage.test", 1), dns.addr)
            .await
            .unwrap();
        let mut buf = [0u8; 512];
        let got = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            client.recv_from(&mut buf),
        )
        .await
        .expect("an answer")
        .unwrap();
        assert_eq!(&buf[got.0 - 4..got.0], &[127, 0, 0, 1]);
        dns.set_answering(false);
        client
            .send_to(&query("turso.dns-outage.test", 1), dns.addr)
            .await
            .unwrap();
        let none = tokio::time::timeout(
            std::time::Duration::from_millis(300),
            client.recv_from(&mut buf),
        )
        .await;
        assert!(none.is_err(), "silent");
        assert_eq!(dns.answered(), 1);
    }
}
