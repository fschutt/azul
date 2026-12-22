//! The signed list of Azlin's servers.
//!
//! ```text
//! azci-hosted-nodes 1 suite 3
//! serial 2026122201
//! issued 1797900000
//! expires 1800492000
//! entry 3 <hex>
//! ticket 3 <hex>
//! node <id, 64 hex> linux-x86-64 16 65536 3 <hex> 203.0.113.7:7447 [2001:db8::7]:7447
//! ```
//!
//! `entry` is the key that signs placements, `ticket` the token server's. A `node` has its id on the network, its class, its
//! cores, its memory in MiB, its key, and one to four addresses. The RELEASE key signs the file (its bytes, a detached
//! signature), as it signs the list of the cache: the same root, and no trust in the server the file came from. A list has an
//! end, so a server that was taken off cannot come back with an old file, and a serial, so an older list than the one seen
//! is refused before that.

use std::net::SocketAddr;

use azlin_credits::server::request::is_device_id;

use crate::keys::Public;

/// The domain of the release key's signatures over files (`azlin_sign`, the install scripts, the cache's pool list).
pub const DOMAIN_RELEASE: &str = "azlin-install-manifest v1";
/// The largest list that is read, in bytes.
pub const MAX_LIST_BYTES: usize = 1 << 20;
/// The most servers of a list.
pub const MAX_NODES: usize = 128;
/// The most addresses of a server.
pub const MAX_ADDRESSES: usize = 4;
/// The most cores of a server that is believed.
pub const MAX_CORES: u32 = 1024;

const FIRST_LINE: &str = "azci-hosted-nodes 1 suite 3";

/// One server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    /// Its id on the network: the connection proves it.
    pub id: String,
    /// `linux-x86-64`.
    pub class: String,
    pub cores: u32,
    pub memory_mb: u64,
    /// What it signs its requests to the token server and the entry with.
    pub key: Public,
    pub addresses: Vec<SocketAddr>,
}

/// The list, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeList {
    pub serial: u64,
    pub issued_at: u64,
    pub expires_at: u64,
    pub entry: Public,
    pub ticket: Public,
    pub nodes: Vec<Node>,
}

/// Whether `text` is the class of a server: lower case letters, digits and hyphens.
#[must_use]
pub fn is_class(text: &str) -> bool {
    (3..=40).contains(&text.len())
        && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !text.starts_with('-')
        && !text.ends_with('-')
}

impl NodeList {
    /// The text that is signed.
    #[must_use]
    pub fn text(&self) -> String {
        let mut out = format!(
            "{FIRST_LINE}\nserial {}\nissued {}\nexpires {}\nentry {} {}\nticket {} {}\n",
            self.serial, self.issued_at, self.expires_at, self.entry.suite, self.entry.keys, self.ticket.suite, self.ticket.keys
        );
        for n in &self.nodes {
            let addresses: Vec<String> = n.addresses.iter().map(ToString::to_string).collect();
            out.push_str(&format!(
                "node {} {} {} {} {} {} {}\n",
                n.id,
                n.class,
                n.cores,
                n.memory_mb,
                n.key.suite,
                n.key.keys,
                addresses.join(" ")
            ));
        }
        out
    }

    /// Reads a list the release key signed. `floor`: the highest serial seen, and at least the one this build was made with.
    ///
    /// # Errors
    /// Why it is not taken, as a sentence.
    pub fn read(text: &str, signature: &str, release: &Public, floor: u64, now_s: u64) -> Result<NodeList, String> {
        if text.len() > MAX_LIST_BYTES {
            return Err(format!("the list of servers has more than {MAX_LIST_BYTES} bytes"));
        }
        if !release.signed(DOMAIN_RELEASE, text.as_bytes(), signature, now_s) {
            return Err("the list of servers is not signed by the release key".to_string());
        }
        let list = NodeList::parse(text).ok_or("the list of servers does not read")?;
        if list.serial < floor {
            return Err(format!("this list of servers is older ({}) than one that was seen ({floor})", list.serial));
        }
        if now_s >= list.expires_at {
            return Err("this list of servers has ended".to_string());
        }
        Ok(list)
    }

    /// Every line in its order, and nothing else: what is written again is the same text.
    fn parse(text: &str) -> Option<NodeList> {
        let mut lines = text.strip_suffix('\n')?.split('\n');
        if lines.next()? != FIRST_LINE {
            return None;
        }
        let mut word = |name: &str| lines.next()?.strip_prefix(name)?.strip_prefix(' ').map(str::to_string);
        let serial = word("serial")?.parse().ok()?;
        let issued_at = word("issued")?.parse().ok()?;
        let expires_at = word("expires")?.parse().ok()?;
        let key = |text: String| {
            let (suite, keys) = text.split_once(' ')?;
            Some(Public { suite: suite.parse().ok()?, keys: keys.to_string() })
        };
        let entry = key(word("entry")?)?;
        let ticket = key(word("ticket")?)?;
        let mut nodes = Vec::new();
        for line in lines {
            if nodes.len() >= MAX_NODES {
                return None;
            }
            nodes.push(node(line.strip_prefix("node ")?)?);
        }
        let list = NodeList { serial, issued_at, expires_at, entry, ticket, nodes };
        let once = list.nodes.iter().enumerate().all(|(at, n)| list.nodes[..at].iter().all(|m| m.id != n.id));
        (once && list.issued_at < list.expires_at && list.text() == text).then_some(list)
    }

    #[must_use]
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }
}

fn node(line: &str) -> Option<Node> {
    let mut words = line.split(' ');
    let node = Node {
        id: words.next().filter(|id| is_device_id(id))?.to_string(),
        class: words.next().filter(|class| is_class(class))?.to_string(),
        cores: words.next()?.parse().ok().filter(|cores| (1..=MAX_CORES).contains(cores))?,
        memory_mb: words.next()?.parse().ok().filter(|mb| *mb > 0)?,
        key: Public { suite: words.next()?.parse().ok()?, keys: words.next()?.to_string() },
        addresses: words.map(|a| a.parse().ok()).collect::<Option<Vec<SocketAddr>>>()?,
    };
    (1..=MAX_ADDRESSES).contains(&node.addresses.len()).then_some(node)
}

#[cfg(test)]
#[path = "nodes_test.rs"]
mod tests;
