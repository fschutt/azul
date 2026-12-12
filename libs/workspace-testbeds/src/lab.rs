//! A lab: everything of the Domain Connect flow in one value. A test DNS server with the zone of
//! the user's domain (`example.org`, served by the provider's name servers) and the zone that
//! holds our public key records (`azlin.io`), one provider simulator that hosts the domain, the
//! signing service with a throw-away key, and the virtual network that routes the app's calls to
//! all of it. Nothing leaves the machine.

use std::{net::Ipv4Addr, sync::Arc};

use azworkspace_core::{dns::MicroDns, signer_client::HttpSigner};
use azworkspace_signer::{
    in_process::InProcessSigner,
    rs256::Algorithm,
    service::{KeyEntry, Mode, SignerService, DEFAULT_KEY_NAME},
    throwaway::key_one,
};

use crate::{
    dc_sim::{Config, DcProvider, Flavour, ZoneKeys},
    dns_server::{DnsServer, Rdata, Zone},
    handler_site::HandlerSite,
    net::VirtualNet,
};

/// The domain of the user in every lab.
pub const DOMAIN: &str = "example.org";
/// The address of the mail server in every lab (a documentation address).
pub const SERVER_IP: &str = "203.0.113.7";

/// The lab.
pub struct Lab {
    pub net: VirtualNet,
    pub server: DnsServer,
    /// The zone behind the DNS server: the user's domain and our key domain.
    pub zone: Zone,
    pub provider: DcProvider,
    pub signer: Arc<SignerService>,
    /// The app's DNS client, pointed at the test DNS server.
    pub dns: MicroDns,
}

impl Lab {
    /// A lab whose provider has this configuration.
    ///
    /// # Errors
    ///
    /// The signing service cannot be set up, or the test DNS server cannot listen on the loopback.
    pub fn new(config: Config) -> Result<Lab, String> {
        let zone = Zone::new(&[DOMAIN, "azlin.io"]);
        let name_servers: &[&str] = match config.flavour {
            Flavour::Cloudflare => &["ada.ns.cloudflare.com", "matteo.ns.cloudflare.com"],
            Flavour::GoDaddy => &["ns1.domaincontrol.com", "ns2.domaincontrol.com"],
            Flavour::Other => &["ns1.dns-example.net", "ns2.dns-example.net"],
        };
        for ns in name_servers {
            zone.add(DOMAIN, Rdata::Ns((*ns).to_string()));
        }
        zone.add_txt(&format!("_domainconnect.{DOMAIN}"), &config.discovery_value());

        let entry = KeyEntry { name: DEFAULT_KEY_NAME.to_string(), algorithm: Algorithm::RsaSha256, private: key_one() };
        let signer = Arc::new(SignerService::new(vec![entry], 1000, Mode::Dev).map_err(|why| format!("the signing service: {why}"))?);
        for (name, records) in signer.dns_records().map_err(|why| format!("the key records: {why}"))? {
            for record in records {
                zone.add_txt(&format!("{name}.azlin.io"), &record);
            }
        }

        let provider = DcProvider::new(config, Arc::new(ZoneKeys(zone.clone())));
        provider.host_domain(DOMAIN, zone.clone());
        let net = VirtualNet::new();
        provider.install(&net);
        // The service is where the app looks for it: workspace.azlin.io (it also serves the return page and the logo).
        net.add("workspace.azlin.io", Arc::new(HandlerSite::new(signer.clone(), "lab")));

        let server = DnsServer::start(zone.clone()).map_err(|why| format!("the DNS server: {why}"))?;
        let dns = MicroDns { timeout_secs: 1, ..MicroDns::with_servers(vec![server.address().to_string()]) };
        Ok(Lab { net, server, zone, provider, signer, dns })
    }

    /// The signer in the process, without HTTP.
    #[must_use]
    pub fn url_signer(&self) -> InProcessSigner {
        InProcessSigner::new(self.signer.clone(), "lab")
    }

    /// The app's real client of the signing service, over the virtual network.
    #[must_use]
    pub fn http_signer(&self) -> HttpSigner {
        HttpSigner::production(Arc::new(self.net.clone()))
    }

    /// The address of the mail server.
    #[must_use]
    pub fn server_ip() -> Ipv4Addr {
        Ipv4Addr::new(203, 0, 113, 7)
    }
}
