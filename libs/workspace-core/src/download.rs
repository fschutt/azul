//! Files that the app fetches for a server. The hash of each was known before, so it does not matter where the file comes from.

use azul_crypto::hash::{hash, HashAlg};
use azul_storage::transport::{CallLimits, ExpectedBody, HttpCall, Method, RequestTimeout, Transport, TRANSFER_BASE, TRANSFER_MIN_RATE};

/// What came of one address.
pub(crate) enum Fetched {
    Whole(Vec<u8>),
    /// A file with another hash.
    Other,
    Nothing,
}

/// The SHA-256 of a file, as the lists have it.
pub(crate) fn sha256_of(bytes: &[u8]) -> String {
    hash(HashAlg::Sha256, bytes).bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Gets the file with this hash from `address`. No more than `most` bytes are taken in.
pub(crate) fn fetch(http: &dyn Transport, address: &str, sha256: &str, most: u64) -> Fetched {
    let call = HttpCall {
        method: Method::Get,
        url: address.to_string(),
        headers: vec![("User-Agent".to_string(), "azlin-workspace".to_string())],
        body: Vec::new(),
        content_type: String::new(),
        limits: CallLimits {
            timeout: RequestTimeout::Throughput { base: TRANSFER_BASE, min_rate: TRANSFER_MIN_RATE },
            answer: ExpectedBody::Stream { max: most },
        },
    };
    match http.send(&call) {
        Ok(reply) if reply.status == 200 => if sha256_of(&reply.body) == sha256 { Fetched::Whole(reply.body) } else { Fetched::Other },
        Ok(_) | Err(_) => Fetched::Nothing,
    }
}
