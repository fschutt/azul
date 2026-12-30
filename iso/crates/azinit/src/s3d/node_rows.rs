//! The control database, apart from the store.
//!
//! The store reads what strangers send. So it does not have the token of the database any more, no
//! address of it, and no SQL that counts: it asks a program of its own, `azinit rows`, by the names of
//! the statements ([`statement`]). init starts both and gives each one end of a line. [`talk`] is what
//! goes over it, [`way`] the store's end and [`program`] the other one.
//!
//! What a store can still do that somebody took over: ask what a server may ask, and write what a server
//! may write about itself and its block. It no longer reads other tables, does not carry the token away,
//! and makes no statement of its own.
//!
//! A server of the local test cluster has no init. There the store answers itself, through the same list.

pub mod program;
pub mod statement;
pub mod talk;
mod way;

use std::sync::Arc;

use azlin_proto::node_toml::NodeToml;
use azlin_proto::Secret;
use serde::{Deserialize, Serialize};

pub use program::{Taken, Then, TokenFrom};
pub use way::Way;

use super::BuildKind;
use crate::util::dns::NodeResolver;
use crate::util::http::{control_client_trusting, rows_client, ControlClient, Reqwest};
use program::Program;
use statement::Tests;

/// What the program is started with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RowsSettings {
    /// The number of the server. The program takes no other one in a report.
    pub node_id: u64,
    /// node.toml's `control_url`, which counts in a dev build only.
    pub control_url: Option<String>,
    #[serde(serialize_with = "azlin_proto::secret::exposed")]
    pub token: Secret<String>,
    /// The roots (PEM) the certificate of the database must chain to. Empty: the compiled-in ones.
    pub control_roots: Vec<String>,
    pub dns: Vec<String>,
    pub dns_fallback: Vec<String>,
}

impl RowsSettings {
    /// The part of `node` for this program.
    #[must_use]
    pub fn of(node: &NodeToml) -> RowsSettings {
        RowsSettings {
            node_id: node.node_id,
            control_url: node.control_url.clone(),
            token: node.control_token.clone(),
            control_roots: node.tls.control_roots.clone(),
            dns: node.dns.clone(),
            dns_fallback: node.dns_fallback.clone(),
        }
    }

    /// The address of the database. None: neither this build nor node.toml has one.
    #[must_use]
    pub fn address(&self, kind: BuildKind) -> Option<String> {
        super::control_url(kind, self.control_url.as_deref())
    }

    /// The program itself, which finds the database through `dns`. None: there is no database.
    fn program(&self, dns: &NodeResolver, kind: BuildKind) -> Option<Program<Reqwest>> {
        let address = self.address(kind)?;
        let client = control_client_trusting(
            &address,
            Some(self.token.expose_owned()),
            Some(dns),
            &self.control_roots,
        );
        let tests = if kind.is_dev() {
            Tests::Allowed
        } else {
            Tests::No
        };
        Some(Program::new(client, self.node_id, tests))
    }
}

/// How the store gets to the control database.
pub enum Rows {
    /// Through the program that init started beside it. `opens` makes the connection of one question.
    Beside(Arc<dyn talk::Opens>),
    /// By itself, with the settings of that program: a server of the local test cluster.
    Itself(RowsSettings),
}

impl Rows {
    /// The client of the store. None: this server has no control database.
    #[must_use]
    pub fn client(self, dns: &NodeResolver, kind: BuildKind) -> Option<ControlClient> {
        let way = match self {
            Rows::Beside(opens) => Way::there(opens),
            Rows::Itself(settings) => Way::here(Arc::new(settings.program(dns, kind)?)),
        };
        Some(rows_client(way))
    }
}
