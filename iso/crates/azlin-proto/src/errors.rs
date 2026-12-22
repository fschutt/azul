//! Azlin's stable error codes (`x-azlin-error`) and how they map to S3 errors, and the request
//! IDs.

/// The codes are the shared contract's (azul's `examples/azlin-contract`): the nodes, the token
/// server and the apps read and write one enum.
pub use azlin_contract::AzlinError;

/// The oldest client the services answer, the same rule for the nodes and the token server.
pub use azlin_contract::{client_too_old, ClientTooOld, CLIENT_HEADER, MIN_CONTRACT};

/// `<node>-<sequence>`: the request ID format `ctl trace` understands (§6).
pub fn request_id(node_name: &str, seq: u64) -> String {
    format!("{node_name}-{seq}")
}

pub fn parse_request_id(id: &str) -> Option<(String, u64)> {
    let (node, seq) = id.rsplit_once('-')?;
    Some((node.to_string(), seq.parse().ok()?))
}
