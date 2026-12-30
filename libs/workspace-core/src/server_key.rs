//! What the workspace knows of the key with which the mail server adds copies to the storage.
//!
//! The key itself goes to the server with an order ([`crate::server_orders::drive`]), and nothing on this computer keeps it.
//!
//! It adds objects under `.azlin/drop/`, where each copy is sealed to the public key of the drive. It reads no mail, lists nothing and deletes nothing.
//! The server tries what lies outside, and does not keep a key with more rights. The one thing it cannot see is whether the storage lets the key write
//! over a copy: Amazon S3 can forbid that ([`policy_text`]), elsewhere versions of the objects help.

use serde::{Deserialize, Serialize};

use crate::server_orders::drive::Key;

/// The longest access key id and secret that are taken.
pub const MAX_KEY_CHARS: usize = Key::MOST;

/// Which key the server has. Nothing of it opens anything.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyNote {
    /// The last four characters of the access key id, to tell one key from another.
    pub tail: String,
    /// The id of the server it is on.
    pub server: String,
    /// Unix seconds: when it was put on the server.
    pub since: u64,
}

impl KeyNote {
    #[must_use]
    pub fn of(key: &Key, server: &str, now: u64) -> KeyNote {
        let id = key.id.expose();
        let from = id.char_indices().rev().nth(3).map_or(0, |(at, _)| at);
        KeyNote { tail: id[from..].to_string(), server: server.to_string(), since: now }
    }
}

/// The rights the key needs, as the policy text of an S3 storage: for a storage where the person makes the
/// key. `None` for a bucket name that cannot stand in it.
///
/// On Amazon S3 the rights also say that an object is only made, never written over ("Enforce conditional
/// writes" in Amazon's guide: a write has to carry `If-None-Match`, and the steps of an upload in parts, which
/// cannot carry it, make no object). Other storages may refuse a policy with conditions they do not know, so
/// they get the plain rights.
#[must_use]
pub fn policy_text(bucket: &str, endpoint: &str) -> Option<String> {
    let fine = !bucket.is_empty() && bucket.len() <= 63 && bucket.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-'));
    if !fine {
        return None;
    }
    let host = endpoint.split_once("://").map_or(endpoint, |(_, rest)| rest);
    let host = host.split(['/', ':']).next().unwrap_or_default().to_ascii_lowercase();
    let amazon = [".amazonaws.com", ".amazonaws.com.cn"].iter().any(|end| host.ends_with(end));
    let allow = |action: &str, condition: &str| format!("    {{\n      \"Effect\": \"Allow\",\n      \"Action\": \"{action}\",\n      \"Resource\": \"arn:aws:s3:::{bucket}/.azlin/drop/*\"{condition}\n    }}");
    let mut statements = Vec::new();
    if amazon {
        statements.push(allow("s3:PutObject", ",\n      \"Condition\": { \"Null\": { \"s3:if-none-match\": \"false\" } }"));
        statements.push(allow("s3:PutObject", ",\n      \"Condition\": { \"Bool\": { \"s3:ObjectCreationOperation\": \"false\" } }"));
    } else {
        statements.push(allow("s3:PutObject", ""));
    }
    statements.push(allow("s3:AbortMultipartUpload", ""));
    Some(format!("{{\n  \"Version\": \"2012-10-17\",\n  \"Statement\": [\n{}\n  ]\n}}\n", statements.join(",\n")))
}

#[cfg(test)]
#[path = "server_key_test.rs"]
mod server_key_test;
