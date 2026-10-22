//! Azlin's stable error codes (`x-azlin-error`) and how they map to S3 errors, and the request
//! IDs.

/// The codes are the shared contract's (azul's `examples/azlin-contract`): the nodes, the token
/// server and the apps read and write one enum.
pub use azlin_contract::AzlinError;

/// `<node>-<sequence>`: the request ID format `ctl trace` understands (§6).
pub fn request_id(node_name: &str, seq: u64) -> String {
    format!("{node_name}-{seq}")
}

pub fn parse_request_id(id: &str) -> Option<(String, u64)> {
    let (node, seq) = id.rsplit_once('-')?;
    Some((node.to_string(), seq.parse().ok()?))
}
