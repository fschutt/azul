//! The network that an app belongs to, for the runner: the name of the folder in which the proxy keeps everything of that network.
//!
//! A server that goes from one network to another serves the sites of both for a while. The same host can be in both, with other files, other uploads
//! and other secrets. So the runner has a home for each network (`HOME/networks/NAME`), and each call and each request of a visitor says in the
//! header [`HEADER`] which one it means. The proxy makes the name; the runner takes it as it is, and compares it with nothing but itself.

use std::fmt;

/// Names the network of a call or of a visitor's request.
pub static HEADER: &str = "X-Azrun-Network";

/// The folder with the networks, in the home of the runner and in the folder of the proxy.
pub static FOLDER: &str = "networks";

/// The name of the folder of one network: `ID.NUMBER`, or `local-ID.NUMBER` for a server that is in no network. `ID` is 32 lower-case hex digits, `NUMBER` counts
/// from 1.
///
/// It becomes a part of a path, so there is no other way to make one than [`Network::parse`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Network(String);

impl Network {
    /// The folder with the number `number` of the network with this id.
    #[must_use]
    pub fn of(id: &[u8; 16], number: u64) -> Network {
        Network(format!("{}.{}", digits(id), number.max(1)))
    }

    /// The folder with the number `number` of a server that is in no network; `id` is drawn by lot.
    #[must_use]
    pub fn of_none(id: &[u8; 16], number: u64) -> Network {
        Network(format!("local-{}.{}", digits(id), number.max(1)))
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Network> {
        let (id, number) = text.strip_prefix("local-").unwrap_or(text).split_once('.')?;
        let is_id = id.len() == 32 && id.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        let is_number = number.parse::<u64>().is_ok_and(|read| read > 0 && read.to_string() == number);
        (is_id && is_number).then(|| Network(text.to_string()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn digits(id: &[u8; 16]) -> String {
    id.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl fmt::Display for Network {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.0)
    }
}

#[cfg(test)]
#[path = "network_test.rs"]
mod tests;
