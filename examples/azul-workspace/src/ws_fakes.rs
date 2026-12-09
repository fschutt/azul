//! The stand-ins of the outside world for a run that may not touch it: the `--sample` run, the
//! scenarios that make the pictures, the tests. Nothing here is used by a run for users.
//!
//! The DNS provider cases the discovery has to tell apart are domains of this file:
//!
//! | domain | what the discovery finds |
//! |---|---|
//! | `example.org` | Cloudflare, Domain Connect on, our template known |
//! | `shop.example` | GoDaddy, Domain Connect on, our template NOT known (404) |
//! | `plain.example` | a provider nobody knows |
//! | `ownns.example` | the company's own name servers |
//!
//! "The signing service cannot be reached" is not a domain but a [`SampleSigner`] that fails.

use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use azul_storage::transport::{HttpCall, HttpReply, Transport};
use azworkspace_core::{
    dns::{DnsLookup, Kind, StaticDns},
    dns_records::Expected,
    domain_connect::{Signed, UrlSigner},
    ssh::{HostKey, SshTransport, Target},
    stalwart_ssh::Reach,
    words::{Outcome, Words},
    zone_net::{ServerEntry, ZoneNet},
};

/// The domain whose provider takes our template.
pub(crate) const CASE_CONNECT: &str = "example.org";
/// The domain whose provider does not know our template.
pub(crate) const CASE_NO_TEMPLATE: &str = "shop.example";
/// The domain at a provider nobody knows.
pub(crate) const CASE_UNKNOWN: &str = "plain.example";
/// The domain on the company's own name servers.
pub(crate) const CASE_OWN_NS: &str = "ownns.example";

/// The host key of the sample server: what the scenarios show on the "Is this your server" page.
pub(crate) const SAMPLE_FINGERPRINT: &str = "SHA256:k3Fq9vL2mN8xP1rT5wZ7cB4hJ6dY0sA9Xc2uE1vW5nM";

/// The DNS the discovery asks in a sample run: the four cases of the table above.
pub(crate) fn discovery_dns() -> StaticDns {
    StaticDns::new()
        .with(CASE_CONNECT, Kind::Ns, &["anna.ns.cloudflare.com", "bob.ns.cloudflare.com"])
        .with(CASE_NO_TEMPLATE, Kind::Ns, &["ns01.domaincontrol.com", "ns02.domaincontrol.com"])
        .with(CASE_UNKNOWN, Kind::Ns, &["ns1.smalldns.example", "ns2.smalldns.example"])
        .with(CASE_OWN_NS, Kind::Ns, &["ns1.ownns.example", "ns2.ownns.example"])
        .with("ns1.ownns.example", Kind::A, &["203.0.113.53"])
        .with("ns2.ownns.example", Kind::A, &["203.0.113.54"])
}

/// A DNS that holds the first `found` of `records` with the value wanted, and nothing else: what
/// the check reads back in a sample run. `found` larger than the list holds them all.
pub(crate) fn dns_answering(records: &[Expected], found: usize) -> StaticDns {
    let mut dns = discovery_dns();
    for record in records.iter().take(found) {
        // two records at one name (the two servers of a page) are two answers: the stand-in keeps one
        dns.set(&record.fqdn, record.kind, &[record.value.as_str()]);
    }
    dns
}

/// The old SPF line a sample zone holds while our own is not there: what the page shows as a line
/// that is in the way.
pub(crate) const OLD_SPF: &str = "v=spf1 mx include:_spf.google.com ~all";

/// The address of the sample zone's second name server, the one that does not answer.
const SILENT_SERVER: [u8; 4] = [192, 0, 2, 54];

/// The zone check of a sample run: the zone has two name servers. The first answers with what the
/// sample DNS holds (the first `found` of the lines, and an old SPF line while ours is not there);
/// the second does not answer. A public resolver answers the same.
#[derive(Clone, Debug)]
pub(crate) struct SampleZone {
    records: Vec<Expected>,
    found: usize,
}

impl SampleZone {
    pub(crate) fn new(records: &[Expected], found: usize) -> SampleZone {
        SampleZone { records: records.to_vec(), found }
    }

    /// What the answering server holds.
    fn dns(&self) -> StaticDns {
        let mut dns = dns_answering(&self.records, self.found);
        if let Some(spf) = self.records.iter().find(|r| r.kind == Kind::Txt && r.value.starts_with("v=spf1")) {
            if dns.lookup(&spf.fqdn, Kind::Txt).map_or(true, |found| found.is_empty()) {
                dns.set(&spf.fqdn, Kind::Txt, &[OLD_SPF]);
            }
        }
        dns
    }
}

impl ZoneNet for SampleZone {
    fn name_servers(&self, zone: &str) -> Outcome<Vec<ServerEntry>> {
        Ok(vec![
            ServerEntry { host: format!("ns1.{zone}"), addresses: vec![SocketAddr::from(([192, 0, 2, 53], 53))] },
            ServerEntry { host: format!("ns2.{zone}"), addresses: vec![SocketAddr::from((SILENT_SERVER, 53))] },
        ])
    }

    fn ask(&self, addresses: &[SocketAddr], _recursion: bool) -> Box<dyn DnsLookup> {
        if addresses.iter().any(|a| a.ip() == IpAddr::from(SILENT_SERVER)) {
            let mut down = StaticDns::new();
            down.down = true;
            return Box::new(down);
        }
        Box::new(self.dns())
    }

    fn public_servers(&self) -> Vec<ServerEntry> {
        vec![ServerEntry { host: "203.0.113.250".to_string(), addresses: vec![SocketAddr::from(([203, 0, 113, 250], 53))] }]
    }
}

/// The key of the sample Cloudflare account: what a scenario types into the field of the key.
pub(crate) const SAMPLE_CF_TOKEN: &str = "sample-cloudflare-key-0000000000000000";

/// The web of a sample run: the Domain Connect settings of the two providers and the probe of
/// our template at each (Cloudflare knows it, GoDaddy does not), the registry, and a Cloudflare
/// account with one zone (`example.org`, with an old mail line of the user's in the way). The
/// account is one value that every clone shares: what was written is there at the next call.
#[derive(Clone)]
pub(crate) struct SampleHttp {
    cloudflare: azworkspace_testbeds::net::VirtualNet,
}

impl Default for SampleHttp {
    fn default() -> SampleHttp {
        let account = azworkspace_testbeds::cloudflare_sim::CloudflareSim::new();
        account.add_token(SAMPLE_CF_TOKEN);
        let zone = account.add_zone(CASE_CONNECT, "active");
        // a line of the user's own, not Azlin's: it stays unless the user says to replace it
        account.put_record(&zone, "TXT", CASE_CONNECT, OLD_SPF, None, None);
        let net = azworkspace_testbeds::net::VirtualNet::new();
        net.add("api.cloudflare.com", Arc::new(account));
        SampleHttp { cloudflare: net }
    }
}

impl Transport for SampleHttp {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let url = call.url.as_str();
        if url.contains("api.cloudflare.com/client/v4/") && !url.contains("/domainconnect") {
            return self.cloudflare.send(call);
        }
        let json = |status: u16, body: &str| HttpReply {
            status,
            headers: vec![("Content-Type".to_string(), "application/json".to_string())],
            body: body.as_bytes().to_vec(),
        };
        if url.contains("api.cloudflare.com") {
            if url.contains("/settings") {
                return Ok(json(
                    200,
                    r#"{"providerId":"cloudflare.com","providerName":"Cloudflare","providerDisplayName":"Cloudflare","urlSyncUX":"https://dash.cloudflare.com/domainconnect","urlAPI":"https://api.cloudflare.com/client/v4/dns/domainconnect"}"#,
                ));
            }
            if url.contains("/domainTemplates/providers/") {
                return Ok(json(200, r#"{"version":1}"#));
            }
        }
        if url.contains("domainconnect.api.godaddy.com") {
            if url.contains("/settings") {
                return Ok(json(
                    200,
                    r#"{"providerId":"godaddy.com","providerName":"GoDaddy","providerDisplayName":"GoDaddy","urlSyncUX":"https://dcc.godaddy.com/manage","urlAPI":"https://domainconnect.api.godaddy.com"}"#,
                ));
            }
            if url.contains("/domainTemplates/providers/") {
                return Ok(json(404, "{}"));
            }
        }
        if let Some((_, name)) = url.rsplit_once("/domain/") {
            return Ok(rdap_answer(name));
        }
        Err("no such host in a sample run".to_string())
    }
}

/// The registry of a sample run: `example.org` was sold by Namecheap and its DNS is at Cloudflare
/// (the case the page tells in one sentence), `my-mail.com` is taken, the registry of `my-mail.de`
/// is down, every other name is not registered.
fn rdap_answer(name: &str) -> HttpReply {
    let json = |status: u16, body: &str| HttpReply {
        status,
        headers: vec![("Content-Type".to_string(), "application/rdap+json".to_string())],
        body: body.as_bytes().to_vec(),
    };
    match name {
        "example.org" => json(
            200,
            r#"{"ldhName":"example.org","status":["client transfer prohibited"],"events":[{"eventAction":"registration","eventDate":"2019-05-02T10:00:00Z"},{"eventAction":"expiration","eventDate":"2027-05-02T10:00:00Z"}],"entities":[{"roles":["registrar"],"publicIds":[{"type":"IANA Registrar ID","identifier":"1068"}],"vcardArray":["vcard",[["fn",{},"text","NameCheap, Inc."]]]}],"nameservers":[{"ldhName":"anna.ns.cloudflare.com"},{"ldhName":"bob.ns.cloudflare.com"}]}"#,
        ),
        "my-mail.com" => json(
            200,
            r#"{"ldhName":"my-mail.com","status":["active"],"events":[{"eventAction":"registration","eventDate":"2016-03-11T08:30:00Z"}],"entities":[{"roles":["registrar"],"publicIds":[{"type":"IANA Registrar ID","identifier":"146"}],"vcardArray":["vcard",[["fn",{},"text","GoDaddy.com, LLC"]]]}],"nameservers":[]}"#,
        ),
        // a registry that is down: the page says it cannot tell
        "my-mail.de" => json(503, "{}"),
        _ => json(404, r#"{"errorCode":404}"#),
    }
}

/// A server that shows one host key and cannot run a command (a sample run installs nothing).
#[derive(Clone, Debug, Default)]
pub(crate) struct SampleSsh;

impl SshTransport for SampleSsh {
    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey> {
        Ok(HostKey {
            line: format!("[{host}]:{port} ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIK3Fq9vL2mN8xP1rT5wZ7cB4hJ6dY0sA9Xc2uE1vW5nM"),
            algorithm: "ssh-ed25519".to_string(),
            fingerprint: SAMPLE_FINGERPRINT.to_string(),
        })
    }

    fn run(&self, target: &Target, _script: &str, _timeout: Duration) -> Outcome<azworkspace_core::ssh::Output> {
        Err(Words::new("azworkspace-ssh-unreachable").arg("host", &target.host))
    }
}

/// Every port answers (or none does).
#[derive(Clone, Copy, Debug)]
pub(crate) struct SampleReach(pub(crate) bool);

impl Reach for SampleReach {
    fn can_connect(&self, _host: &str, _port: u16) -> bool {
        self.0
    }
}

/// A signer with a fixed answer, or one that cannot be reached.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SampleSigner {
    pub(crate) works: bool,
}

impl UrlSigner for SampleSigner {
    fn sign(&self, query: &str) -> Outcome<Vec<Signed>> {
        if self.works {
            // not a real signature: the length of the query stands in for one
            Ok(vec![Signed { algorithm: "rsa-sha256".to_string(), signature: format!("c2FtcGxlLXNpZ25hdHVyZS17{}fQ==", query.len()), key: "_dcpubkeyv1".to_string() }])
        } else {
            Err(Words::new("azworkspace-dc-signer-unreachable"))
        }
    }
}

#[cfg(test)]
#[path = "ws_fakes_test.rs"]
mod ws_fakes_test;
