//! The client of the signing service (the crate `azlin-workspace-signer`): the app sends the query
//! of an apply link, and gets back one signature per key of the service. The private key is
//! never in this app: a key in a program the user downloads can be taken out, and then anyone
//! could show users a consent page that says "Azlin" and points the mail at a stranger's server.
//!
//! The request is `POST` with `{"format":1,"query":"..."}`. The answer is
//! `{"format":1,"signatures":[{"algorithm":"rsa-sha256","key":"_dcpubkeyv1","sig":"<base64>"}]}`.
//! The list has one entry per key of the service: a second key (the next one when one is rotated,
//! or another algorithm) needs no change of the app, which takes the first signature with an
//! algorithm it knows ([`crate::domain_connect::SIGNATURE_ALGORITHMS`]).
//!
//! The address is https only. A local stack builds its own client ([`HttpSigner::local`]) that may
//! also call plain http on the loopback; that is a different value of the client, never a flag
//! production code can reach by a typo.

use std::{sync::Arc, time::Duration};

use azul_storage::transport::{CallLimits, ExpectedBody, HttpCall, HttpReply, Method, RequestTimeout, Transport};
use serde_json::{json, Value};

use crate::{
    cloudflare::Endpoints,
    domain_connect::{Signed, UrlSigner},
    words::{Outcome, Words},
};

/// The address of the signing service.
pub const SIGNER_URL: &str = "https://workspace.azlin.io/domainconnect/sign";
/// The format number of request and answer.
pub const FORMAT: u64 = 1;
/// The most signatures the app reads from one answer.
const MAX_SIGNATURES: usize = 4;
/// The most characters of one field of a signature (a 4096-bit signature is 684 in base64).
const MAX_FIELD_CHARS: usize = 1024;
/// The most bytes of an answer.
const MAX_ANSWER_BYTES: u64 = 16 * 1024;

/// The client of the signing service.
pub struct HttpSigner {
    http: Arc<dyn Transport>,
    url: String,
    endpoints: Endpoints,
}

impl HttpSigner {
    /// The real service, over https.
    #[must_use]
    pub fn production(http: Arc<dyn Transport>) -> HttpSigner {
        HttpSigner { http, url: SIGNER_URL.to_string(), endpoints: Endpoints::production() }
    }

    /// The signing service the settings name: `setting` is the address the owner of the workspace
    /// wrote (a self-hosted signer), or empty for the real service. Only an https address is
    /// taken: a path of its own is fine, a login in the address, a space or a longer text is not.
    ///
    /// # Errors
    ///
    /// `azworkspace-dc-signer-url-refused`.
    pub fn configured(http: Arc<dyn Transport>, setting: &str) -> Outcome<HttpSigner> {
        let url = setting.trim();
        if url.is_empty() {
            return Ok(HttpSigner::production(http));
        }
        let host = url.strip_prefix("https://").and_then(|rest| rest.split(['/', '?', '#']).next()).unwrap_or_default();
        let fine = !host.is_empty() && !host.contains('@') && url.len() <= 256 && url.bytes().all(|b| b.is_ascii_graphic());
        if !fine || !Endpoints::production().allows(url) {
            return Err(Words::new("azworkspace-dc-signer-url-refused"));
        }
        Ok(HttpSigner { http, url: url.to_string(), endpoints: Endpoints::production() })
    }

    /// A signing service at `url` (`http://127.0.0.1:port/domainconnect/sign`). Only for tests and
    /// the local stack of the testbeds.
    #[must_use]
    pub fn local(http: Arc<dyn Transport>, url: &str) -> HttpSigner {
        HttpSigner { http, url: url.to_string(), endpoints: Endpoints::local(url) }
    }
}

impl UrlSigner for HttpSigner {
    fn sign(&self, query: &str) -> Outcome<Vec<Signed>> {
        if !self.endpoints.allows(&self.url) {
            return Err(Words::new("azworkspace-dc-signer-url-refused"));
        }
        let call = HttpCall {
            method: Method::Post,
            url: self.url.clone(),
            headers: vec![("Accept".to_string(), "application/json".to_string())],
            body: json!({ "format": FORMAT, "query": query }).to_string().into_bytes(),
            content_type: "application/json".to_string(),
            limits: CallLimits { timeout: RequestTimeout::Overall(Duration::from_secs(20)), answer: ExpectedBody::Json { max: MAX_ANSWER_BYTES } },
        };
        let reply = self.http.send(&call).map_err(|_| Words::new("azworkspace-dc-signer-unreachable"))?;
        read_answer(&reply)
    }
}

/// The words for an error answer of the service: `kind` is its `error` field, `reason` the reason
/// word of a refusal.
#[must_use]
pub fn error_words(kind: &str, reason: &str, retry_after: Option<u64>) -> Words {
    match kind {
        "refused" => Words::new("azworkspace-dc-signer-refused").arg("reason", plain(reason)),
        "rate-limited" => Words::new("azworkspace-dc-signer-busy").arg("seconds", retry_after.unwrap_or(60).min(3600)),
        _ => Words::new("azworkspace-dc-signer-failed"),
    }
}

/// A short word of letters, digits and hyphens: what a reason is. Anything else becomes `other`.
fn plain(text: &str) -> String {
    if !text.is_empty() && text.len() <= 40 && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        text.to_string()
    } else {
        "other".to_string()
    }
}

fn text_field<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value.get(name)?.as_str().filter(|t| !t.is_empty() && t.chars().count() <= MAX_FIELD_CHARS)
}

/// Reads the answer of the service.
///
/// # Errors
///
/// A refusal or a wait the service gave (in its words), an answer in a form we cannot read, any
/// other status.
pub fn read_answer(reply: &HttpReply) -> Outcome<Vec<Signed>> {
    let json: Option<Value> = serde_json::from_slice(&reply.body).ok();
    if reply.status != 200 {
        let kind = json.as_ref().and_then(|j| j.get("error")).and_then(Value::as_str).unwrap_or_default();
        let reason = json.as_ref().and_then(|j| j.get("reason")).and_then(Value::as_str).unwrap_or_default();
        let retry = json.as_ref().and_then(|j| j.get("retry_after")).and_then(Value::as_u64);
        return Err(match (reply.status, kind) {
            (400 | 429, "refused" | "rate-limited") => error_words(kind, reason, retry),
            _ => Words::new("azworkspace-dc-signer-status").arg("status", reply.status),
        });
    }
    let unreadable = || Words::new("azworkspace-dc-signer-unreadable");
    let json = json.ok_or_else(unreadable)?;
    if json.get("format").and_then(Value::as_u64) != Some(FORMAT) {
        return Err(unreadable());
    }
    let list = json.get("signatures").and_then(Value::as_array).ok_or_else(unreadable)?;
    if list.is_empty() || list.len() > MAX_SIGNATURES {
        return Err(unreadable());
    }
    let mut out = Vec::with_capacity(list.len());
    for entry in list {
        let algorithm = text_field(entry, "algorithm").filter(|a| a.len() <= 32 && a.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).ok_or_else(unreadable)?;
        let key = text_field(entry, "key").filter(|k| k.len() <= 64 && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).ok_or_else(unreadable)?;
        let sig = text_field(entry, "sig").filter(|s| s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))).ok_or_else(unreadable)?;
        out.push(Signed { algorithm: algorithm.to_string(), signature: sig.to_string(), key: key.to_string() });
    }
    Ok(out)
}
