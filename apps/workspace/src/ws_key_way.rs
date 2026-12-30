//! The way to one server for a change of the keys that sign in there: "Replace key", "Put on server", the move to a hybrid key and "Remove old key".
//!
//! ```text
//! a server that takes orders:    LetIn with the old key, OwnConnection with the new one, TakeKeys with the new one
//! one without the program yet:   constant commands in its shell
//! ```
//!
//! Which of the two it is was noted before the press. A server that takes orders gets no command for its shell, also when an order fails.

use std::{path::PathBuf, sync::Arc};

use azworkspace_core::{
    admin_model::TakesOrders,
    limits::Limits,
    ssh::{SshTransport, Target},
    ssh_keys::KeyRef,
    ssh_upgrade::{ByShell, KeyWay},
    words::Outcome,
};

use crate::{
    ws::{Services, Ws},
    ws_jobs::{target_of, WsResult},
    ws_orders::{Came, Door, Place, Way},
};

/// How the server is asked.
#[derive(Clone)]
enum By {
    Orders(Way),
    Shell,
}

/// A server, before it is known which key signs in.
#[derive(Clone)]
pub(crate) struct ToServer {
    by: By,
    target: Target,
    limits: Limits,
    /// The version of its OpenSSH, as the last look found it. Empty: not known.
    pub(crate) openssh: String,
}

impl ToServer {
    /// `None`: the app has no key for the server.
    pub(crate) fn to(ws: &Ws, server: &str) -> Option<ToServer> {
        let entry = ws.workspace.server(server)?;
        let by = match entry.orders {
            TakesOrders::Yes { .. } => By::Orders(Way::to(ws, server)?),
            TakesOrders::NotYet => By::Shell,
        };
        Some(ToServer { by, target: target_of(ws, server)?, limits: ws.limits.clone(), openssh: entry.openssh.clone() })
    }

    /// The same server, signed in with one key. `ssh` holds it or reads the file `path`, and `line` is its public half.
    pub(crate) fn with(&self, ssh: Arc<dyn SshTransport>, path: PathBuf, line: &str) -> WithKey {
        WithKey { by: self.by.clone(), ssh, target: Target { key_path: path, ..self.target.clone() }, line: line.to_string(), limits: self.limits.clone() }
    }

    /// The same with a key that the app keeps or that lies in a file.
    pub(crate) fn with_key(&self, services: &Services, key: &KeyRef) -> WithKey {
        self.with(services.for_key(Some(key)).ssh, PathBuf::from(&key.path), key.public_line.as_deref().unwrap_or_default())
    }

    pub(crate) fn host(&self) -> &str {
        &self.target.host
    }

    /// Tells the window what the server said of itself. Work calls it before it ends.
    pub(crate) fn tell(&self, emit: &mut dyn FnMut(WsResult)) {
        match &self.by {
            By::Orders(way) => way.tell(emit),
            By::Shell => {}
        }
    }
}

/// A server and the key that signs in.
pub(crate) struct WithKey {
    by: By,
    ssh: Arc<dyn SshTransport>,
    target: Target,
    line: String,
    limits: Limits,
}

impl WithKey {
    fn shell(&self) -> ByShell<'_> {
        ByShell { ssh: self.ssh.as_ref(), target: &self.target, own: &self.line, limits: &self.limits }
    }

    /// Gives an order over a connection of this key.
    fn give(&self, way: &Way, order: impl FnOnce(&dyn Door, &Place) -> Came<()>) -> Outcome<()> {
        way.give(|door, at| order(door, &Place { ssh: self.ssh.clone(), target: self.target.clone(), own: self.line.clone(), ..at.clone() }))
    }
}

impl KeyWay for WithKey {
    fn let_in(&self, line: &str) -> Outcome<()> {
        match &self.by {
            By::Orders(way) => self.give(way, |door, at| door.let_key_in(at, line, &self.line)),
            By::Shell => self.shell().let_in(line),
        }
    }

    fn signs_in(&self) -> Outcome<()> {
        match &self.by {
            By::Orders(way) => self.give(way, |door, at| door.opened_by(at, &self.line)),
            By::Shell => self.shell().signs_in(),
        }
    }

    fn take_out(&self, old: &str) -> Outcome<()> {
        match &self.by {
            By::Orders(way) => self.give(way, |door, at| door.take_key_out(at, old, &self.line)),
            By::Shell => self.shell().take_out(old),
        }
    }
}

#[cfg(test)]
#[path = "ws_key_way_test.rs"]
mod ws_key_way_test;
