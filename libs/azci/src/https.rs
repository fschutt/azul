//! The HTTPS client of AzCI, in the program: ureq with the TLS policy of `azlin-tls` (the hybrid key exchange groups only, no
//! classical fallback) and the roots of the web. No `curl` is asked. An answer with an error status is an answer; `Err` is no
//! answer. Redirects are followed only as often as the caller allows (never, for the tool store).

use std::time::Duration;

use azlin_tls::agents::{connector, Agents};
use ureq::unversioned::resolver::DefaultResolver;

/// The hosts whose key exchange group the connector remembers, so that a host that takes the second group costs its retry once.
const TLS_MEMORY_HOSTS: usize = 16;

/// One request.
pub struct Call<'a> {
    /// `GET`, `HEAD`, `DELETE`, `POST`, `PUT` or `PATCH`.
    pub method: &'a str,
    pub url: &'a str,
    /// Names and values. A value can hold a token: it is on no command line and in no message.
    pub headers: &'a [(&'a str, String)],
    pub body: Option<&'a [u8]>,
    /// The whole request, connect to last byte.
    pub seconds: u64,
    /// A longer answer is refused.
    pub most: u64,
    /// How many redirects are followed.
    pub redirects: u32,
}

/// What came back.
pub struct Reply {
    pub status: u16,
    /// Seconds, from `Retry-After`.
    pub retry_after: Option<u64>,
    /// The headers of the answer, names in lower case, in the order they came.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Reply {
    /// The value of a header (the name in lower case).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

fn agents(redirects: u32) -> Agents {
    Agents::strict(|provider| {
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .unversioned_rustls_crypto_provider(provider)
            .root_certs(ureq::tls::RootCerts::WebPki)
            .build();
        let config = ureq::Agent::config_builder().tls_config(tls).http_status_as_error(false).max_redirects(redirects).build();
        ureq::Agent::with_parts(config, connector(TLS_MEMORY_HOSTS), DefaultResolver::default())
    })
}

/// Sends the request. The text of an error may name the address: a caller that must not show it hides it.
pub fn send(call: &Call) -> Result<Reply, String> {
    let agents = agents(call.redirects);
    let agent = agents.for_url(call.url);
    let timeout = Some(Duration::from_secs(call.seconds));
    let response = match call.method {
        "GET" | "HEAD" | "DELETE" => {
            let builder = match call.method {
                "GET" => agent.get(call.url),
                "HEAD" => agent.head(call.url),
                _ => agent.delete(call.url),
            };
            let mut request = builder.config().timeout_global(timeout).build();
            for (name, value) in call.headers {
                request = request.header(*name, value.as_str());
            }
            request.call()
        }
        "POST" | "PUT" | "PATCH" => {
            let builder = match call.method {
                "POST" => agent.post(call.url),
                "PUT" => agent.put(call.url),
                _ => agent.patch(call.url),
            };
            let mut request = builder.config().timeout_global(timeout).build();
            for (name, value) in call.headers {
                request = request.header(*name, value.as_str());
            }
            request.send(call.body.unwrap_or(&[]))
        }
        other => return Err(format!("a {other} request is not sent")),
    }
    .map_err(|why| agents.describe(call.url, &why))?;
    let status = response.status().as_u16();
    let retry_after = response.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok());
    let headers: Vec<(String, String)> = response
        .headers()
        .iter()
        .filter_map(|(name, value)| value.to_str().ok().map(|v| (name.as_str().to_ascii_lowercase(), v.to_string())))
        .collect();
    let body = if call.method == "HEAD" {
        Vec::new()
    } else {
        response
            .into_body()
            .into_with_config()
            .limit(call.most)
            .read_to_vec()
            .map_err(|why| format!("the answer is not read: {why} (at most {} bytes are taken)", call.most))?
    };
    Ok(Reply { status, retry_after, headers, body })
}

#[cfg(test)]
#[path = "https_test.rs"]
mod tests;
