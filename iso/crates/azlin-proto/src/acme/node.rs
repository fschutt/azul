//! A node's own certificate. Each node makes its P-384 key at first boot and keeps it on its data
//! disk; the key never leaves the node. It publishes a CSR in `tls_requests`, signed with its node
//! key, and the token server orders a certificate for it once the signature verifies against the
//! node's signed `nodes` row and the names are the node's own ([`node_names`]). The certificate is
//! public and goes back in `tls_node_certs`; the node serves it only with its own key, so a writer
//! who swaps the row cannot make it serve anything but a certificate for that key.
//!
//! Node and token server compute the names from the same signed rows: the node's and its block's
//! names in every domain of the signed `node_config` key [`TLS_DOMAINS_KEY`]. Unset means no
//! per-node certificates, and the shared `tls_certs` certificate keeps serving.

use serde::{Deserialize, Serialize};

use super::csr::{Csr, MAX_CSR_BYTES};
use crate::args;
use crate::control::valid_domain;
use crate::hrana::Stmt;
use crate::keys::HasStoreKeys;
use crate::nodesig::{NodeReport, NodeSigned, Refused};
use crate::rowsig::Msg;

/// The signed `node_config` key whose value lists the domains nodes get certificates in
/// (`s3.azlin.io,azlin-dns-failover.com`). `azctl cert setup` sets it once the DNS checks pass.
pub const TLS_DOMAINS_KEY: &str = "tls_domains";

/// The most domains [`TLS_DOMAINS_KEY`] may list: each adds two names to every certificate.
pub const MAX_TLS_DOMAINS: usize = 4;

/// The longest CSR PEM a request row may carry (a P-384 request is under 1 KiB).
pub const MAX_CSR_PEM_BYTES: crate::units::ByteSize =
    crate::units::ByteSize::new(2 * MAX_CSR_BYTES.get());

/// The domains of a [`TLS_DOMAINS_KEY`] value: comma separated, lower case, without a trailing
/// dot, each a real domain (two labels or more), no repeats, at most [`MAX_TLS_DOMAINS`].
pub fn parse_domains(value: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for d in value.split(',') {
        let d = d.trim().trim_end_matches('.').to_ascii_lowercase();
        if valid_domain(&d) && !out.contains(&d) && out.len() < MAX_TLS_DOMAINS {
            out.push(d);
        }
    }
    out
}

/// The names a node's certificate covers: `<node>.<d>` and `<block>.<d>` for each domain, in that
/// order. A label that would not make a DNS name is left out.
pub fn node_names(node_name: &str, block_name: Option<&str>, domains: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for d in domains {
        for label in std::iter::once(node_name).chain(block_name) {
            let name = format!("{}.{d}", label.trim().to_ascii_lowercase());
            if valid_domain(&name) && !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

/// A `tls_requests` row: a node's CSR for its own certificate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TlsRequest {
    pub node_id: i64,
    /// The PKCS#10 request (PEM) for the node's P-384 key.
    pub csr_pem: String,
    /// Hex SHA-256 of the request's public key: a changed key is a new request (and a new order).
    pub key_sha256: String,
    /// The names it asks for, comma separated, as [`node_names`] made them.
    pub names: String,
    /// When the node made the request (its key, or its names, changed then).
    pub created_at: i64,
    /// The node key's signature over [`request_msg`] (base64).
    pub sig: String,
}

/// What a `tls_requests` row's signature covers: the node, the SHA-256 of the CSR as stored, its
/// key hash, the names and the time.
pub fn request_msg(
    node_id: i64,
    csr_pem: &str,
    key_sha256: &str,
    names: &str,
    created_at: i64,
) -> Vec<u8> {
    Msg::new("tls_requests")
        .int(node_id)
        .text(&crate::hex(&crate::sha256(csr_pem.as_bytes())))
        .text(key_sha256)
        .text(names)
        .int(created_at)
        .bytes()
}

/// A `tls_requests` row's signed payload ([`NodeReport`]; the message is [`request_msg`]).
struct RequestReport<'a> {
    node_id: i64,
    csr_pem: &'a str,
    key_sha256: &'a str,
    names: &'a str,
    created_at: i64,
}

impl NodeReport for RequestReport<'_> {
    const TABLE: &'static str = "tls_requests";

    fn node_id(&self) -> u64 {
        // a negative id is no node: it matches none
        u64::try_from(self.node_id).unwrap_or(u64::MAX)
    }

    fn message(&self) -> Vec<u8> {
        request_msg(
            self.node_id,
            self.csr_pem,
            self.key_sha256,
            self.names,
            self.created_at,
        )
    }
}

impl TlsRequest {
    /// The row for `csr_pem`, signed with the node's key; refused when the CSR does not carry
    /// exactly `names`.
    pub fn sign(
        by: &impl HasStoreKeys,
        node_id: i64,
        csr_pem: &str,
        names: &[String],
        created_at: i64,
    ) -> Result<TlsRequest, String> {
        let csr = Csr::from_pem(csr_pem)?;
        csr.check(names)?;
        let key_sha256 = csr.key_sha256();
        let names = names
            .iter()
            .map(|n| n.to_ascii_lowercase())
            .collect::<Vec<_>>()
            .join(",");
        let sig = NodeSigned::sign(
            RequestReport {
                node_id,
                csr_pem,
                key_sha256: &key_sha256,
                names: &names,
                created_at,
            },
            by,
        )
        .sig()
        .to_string();
        Ok(TlsRequest {
            node_id,
            csr_pem: csr_pem.to_string(),
            key_sha256,
            names,
            created_at,
            sig,
        })
    }

    /// The names as a list.
    pub fn name_list(&self) -> Vec<String> {
        self.names
            .split(',')
            .map(|n| n.trim().to_ascii_lowercase())
            .filter(|n| !n.is_empty())
            .collect()
    }

    /// The request's CSR, once the row is bounded, its signature verifies under the node's key
    /// (`nodes.sign_pubkey`), and the CSR carries the key and the names the row says.
    pub fn verify(&self, sign_pubkey: &str) -> Result<Csr, String> {
        if self.csr_pem.len() > MAX_CSR_PEM_BYTES.to_usize() || self.names.len() > 4096 {
            return Err("the request row is too long".into());
        }
        let node =
            u64::try_from(self.node_id).map_err(|_| "the request names no node".to_string())?;
        NodeSigned::new(
            RequestReport {
                node_id: self.node_id,
                csr_pem: &self.csr_pem,
                key_sha256: &self.key_sha256,
                names: &self.names,
                created_at: self.created_at,
            },
            self.sig.as_str(),
        )
        .verify(node, sign_pubkey)
        .map_err(|why| match why {
            Refused::BadSignature => {
                "the request's signature does not verify under the node's key".to_string()
            }
            Refused::NamesAnotherNode => "the request names another node".to_string(),
        })?;
        let csr = Csr::from_pem(&self.csr_pem)?;
        if csr.key_sha256() != self.key_sha256 {
            return Err("the CSR's key is not the one the row names".into());
        }
        csr.check(&self.name_list())?;
        Ok(csr)
    }

    /// The node's row, replaced whole (one request per node).
    pub fn upsert(&self) -> Stmt {
        Stmt::new(
            "insert into tls_requests(node_id, csr_pem, key_sha256, names, created_at, sig) values(?,?,?,?,?,?) on conflict(node_id) do update set csr_pem = excluded.csr_pem, key_sha256 = excluded.key_sha256, names = excluded.names, created_at = excluded.created_at, sig = excluded.sig",
            args![
                self.node_id,
                self.csr_pem.as_str(),
                self.key_sha256.as_str(),
                self.names.as_str(),
                self.created_at,
                self.sig.as_str()
            ],
        )
    }
}

/// A `tls_node_certs` row: the chain the CA issued for a node's request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeCert {
    pub node_id: i64,
    /// The chain, end entity first (PEM). Public.
    pub cert_pem: String,
    /// The request's key hash: the node takes the row only for the key it holds.
    pub key_sha256: String,
    /// The names it covers, as the request listed them: new names are a new certificate.
    pub names: String,
    pub not_before: i64,
    pub not_after: i64,
    pub updated_at: i64,
}

/// The node's certificate row, replaced whole.
pub fn node_cert_upsert(
    node_id: i64,
    cert_pem: &str,
    key_sha256: &str,
    names: &str,
    not_before: i64,
    not_after: i64,
    updated_at: i64,
) -> Stmt {
    Stmt::new(
        "insert into tls_node_certs(node_id, cert_pem, key_sha256, names, not_before, not_after, updated_at) values(?,?,?,?,?,?,?) on conflict(node_id) do update set cert_pem = excluded.cert_pem, key_sha256 = excluded.key_sha256, names = excluded.names, not_before = excluded.not_before, not_after = excluded.not_after, updated_at = excluded.updated_at",
        args![node_id, cert_pem, key_sha256, names, not_before, not_after, updated_at],
    )
}
