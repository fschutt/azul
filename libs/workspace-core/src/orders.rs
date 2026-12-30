//! Orders to the program that runs as root on a server, over the SSH transports of this crate.
//!
//! `azlin-orders` has the orders, their signature and the number that only rises. This module brings the connection. The orders are signed with the
//! signing key of this computer ([`crate::signed_doc::signing_keys`]), so whoever has only the SSH key of a server can give none.
//!
//! ```ignore
//! let way = ToServer { ssh, target, limit: Duration::from_secs(60) };
//! let sender = Sender { way: &way, login: Login::of(&target.user), keys: &signing_keys, name: "Anna, laptop" };
//! let sent = sender.frame::<Orders>(&mut known, frame::Order::Look, &[], &mut OsRng);
//! ```

use std::time::Duration;

pub use azlin_orders::send::{bring, Brought, Input, Known, Login, Sender, Sent, Way};

use crate::{
    ssh::{Command, Reached, SshTransport, Target},
    words::Words,
};

/// One server, over one transport.
pub struct ToServer<'a> {
    pub ssh: &'a dyn SshTransport,
    pub target: &'a Target,
    /// How long one order may take, with the file that follows it.
    pub limit: Duration,
}

impl Way for ToServer<'_> {
    type Error = Words;

    fn start(&self, command: Command, input: Input<'_>) -> Reached<Words> {
        match input.whole() {
            Ok(input) => self.ssh.start(self.target, command, input, self.limit),
            Err(_) => Reached::NotStarted(Words::new("azworkspace-ssh-copy-failed").arg("host", &self.target.host)),
        }
    }
}

#[cfg(all(test, unix))]
#[path = "orders_test.rs"]
mod orders_test;
