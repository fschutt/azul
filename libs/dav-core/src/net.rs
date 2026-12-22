//! [`Http`] over ureq and rustls, as the mail program and the bridge connect: the certificates the app
//! trusts, the hybrid key exchange for every host, and the older one only for a host the account names
//! (with the person's reason, in the log on every use). No redirect is followed, no compressed answer is
//! asked for (a proxy that compresses changes the entity tags, and then no change could be sent).

use std::{sync::Arc, time::Duration};

use azlin_tls::{
    agents::Agents,
    trust::{Blocked, Trust as Believed},
    ClientTls,
};

use crate::http::{Http, NetError, Request, Response};

/// A request, its answer's body included, may take this long.
const TIMEOUT: Duration = Duration::from_secs(90);
/// A connection may take this long to be made.
const CONNECT: Duration = Duration::from_secs(20);
/// How many hosts the client remembers the key exchange of.
const TLS_MEMORY_HOSTS: usize = 16;
/// What this client calls itself.
pub const USER_AGENT: &str = "Azlin-DAV/1.0";

/// The HTTPS client of one account.
#[derive(Debug, Clone)]
pub struct Net {
    agents: Agents,
}

/// What a client trusts and allows.
#[derive(Debug, Clone, Default)]
pub struct Trust {
    /// The roots the app trusts as PEM text (`TrustRoots::get_certificates_pem`); `None`: the public ones.
    pub roots: Option<Vec<String>>,
    /// The hosts an older key exchange is allowed for, because the person said so.
    pub older_encryption: Vec<String>,
}

fn root_certs(pems: &[String]) -> Result<ureq::tls::RootCerts, NetError> {
    let mut all = Vec::new();
    for pem in pems {
        let before = all.len();
        for item in ureq::tls::parse_pem(pem.as_bytes()) {
            match item {
                Ok(ureq::tls::PemItem::Certificate(cert)) => all.push(cert),
                Ok(_) => {}
                Err(e) => return Err(NetError::Certificate(format!("a trusted root does not parse: {e}"))),
            }
        }
        if all.len() == before {
            return Err(NetError::Certificate(String::from("a trusted root holds no certificate")));
        }
    }
    Ok(ureq::tls::RootCerts::Specific(Arc::new(all)))
}

impl Net {
    /// A client that trusts and allows `trust`.
    ///
    /// # Errors
    ///
    /// A root that does not parse (the client then connects nowhere, it does not fall back to others).
    pub fn new(trust: &Trust) -> Result<Net, NetError> {
        let roots = match &trust.roots {
            Some(pems) => root_certs(pems)?,
            None => Believed::public().roots,
        };
        let now = azlin_tls::unix_now();
        // The roots come from the app; what the person has blocked may also be an intermediate, which no list of roots has.
        let mut tls = ClientTls::strict();
        for host in &trust.older_encryption {
            tls = tls
                .allowing(host, "the person allowed the older encryption for this contacts and calendar server", "azlin-dav-core", now)
                .map_err(|e| NetError::Other(format!("{host}: {e:?}")))?;
        }
        let believed = Believed { roots, blocked: Blocked::of_this_person() };
        let agents = Agents::trusting(&believed, tls, |tls| {
            let config = ureq::Agent::config_builder()
                .tls_config(tls)
                .http_status_as_error(false)
                .max_redirects(0)
                .user_agent(USER_AGENT)
                .accept_encoding("identity")
                .timeout_global(Some(TIMEOUT))
                .timeout_connect(Some(CONNECT))
                .build();
            ureq::Agent::with_parts(
                config,
                azlin_tls::agents::connector(TLS_MEMORY_HOSTS),
                ureq::unversioned::resolver::DefaultResolver::default(),
            )
        });
        Ok(Net { agents })
    }

    fn error(&self, url: &str, error: &ureq::Error) -> NetError {
        if let Some(refusal) = self.agents.refusal(url, error) {
            eprintln!("[azlin-dav] {refusal}");
            return NetError::OldEncryption(azlin_tls::agents::host_of(url).unwrap_or_default());
        }
        let tls = |e: &rustls::Error| match e {
            rustls::Error::InvalidCertificate(_) => NetError::Certificate(e.to_string()),
            other => NetError::Other(other.to_string()),
        };
        match error {
            ureq::Error::Timeout(_) => NetError::Timeout,
            ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => NetError::Offline(error.to_string()),
            ureq::Error::BodyExceedsLimit(_) => NetError::TooLarge,
            ureq::Error::Rustls(e) => tls(e),
            ureq::Error::Io(io) => match io.get_ref().and_then(|inner| inner.downcast_ref::<rustls::Error>()) {
                Some(e) => tls(e),
                None => NetError::Offline(io.to_string()),
            },
            other => NetError::Other(other.to_string()),
        }
    }
}

impl Http for Net {
    fn send(&self, request: &Request) -> Result<Response, NetError> {
        let url = request.url.to_string();
        let agent = self.agents.for_url(&url);
        let mut builder = ureq::http::Request::builder().method(request.method).uri(&url);
        for (name, value) in &request.headers {
            // an entity tag may hold letters outside of ASCII
            builder = builder.header(*name, value.as_bytes());
        }
        if !request.content_type.is_empty() {
            builder = builder.header("Content-Type", request.content_type);
        }
        let bad = |e: ureq::http::Error| NetError::Other(e.to_string());
        let answer = if request.body.is_empty() {
            let request = builder.body(()).map_err(bad)?;
            agent.run(agent.configure_request(request).allow_non_standard_methods(true).build())
        } else {
            let request = builder.body(request.body.as_slice()).map_err(bad)?;
            agent.run(agent.configure_request(request).allow_non_standard_methods(true).build())
        }
        .map_err(|e| self.error(&url, &e))?;
        let status = answer.status().as_u16();
        let headers = answer
            .headers()
            .iter()
            .filter_map(|(name, value)| value.to_str().ok().map(|v| (name.as_str().to_string(), v.to_string())))
            .collect();
        let body = answer
            .into_body()
            .into_with_config()
            .limit(request.max_answer)
            .read_to_vec()
            .map_err(|e| self.error(&url, &e))?;
        Ok(Response { status, headers, body })
    }
}

#[cfg(test)]
#[path = "net_test.rs"]
mod net_test;
