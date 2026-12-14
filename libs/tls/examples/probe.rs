//! Asks hosts whether they take a hybrid key exchange group, from the machine this runs on.
//!
//! `cargo run -p azlin-tls --features ureq --example probe` asks the hosts the programs of Azlin
//! reach by default. `... --example probe -- host host` asks the hosts it is given. Each answer is
//! one line that starts with `PROBE`: the host, and either "hybrid ok" with the status of the
//! answer, or the refusal (the host, the groups, the setting) or the error as it was.

use azlin_tls::agents::Agents;

/// The hosts of the named allowances, and the hosts the programs reach by default that took a
/// hybrid group when this was written.
static HOSTS: [&str; 30] = [
    "github.com",
    "api.github.com",
    "codeload.github.com",
    "ghcr.io",
    "objects.githubusercontent.com",
    "raw.githubusercontent.com",
    "login.microsoftonline.com",
    "graph.microsoft.com",
    "api.pcloud.com",
    "eapi.pcloud.com",
    "accounts.google.com",
    "oauth2.googleapis.com",
    "api.dropboxapi.com",
    "www.dropbox.com",
    "api.box.com",
    "gitlab.com",
    "codeberg.org",
    "huggingface.co",
    "tiles.openfreemap.org",
    "tile.openstreetmap.org",
    "valhalla1.openstreetmap.de",
    "api.transitous.org",
    "download.geofabrik.de",
    "api.telegram.org",
    "api.anthropic.com",
    "api.fastmail.com",
    "autoconfig.thunderbird.net",
    "hc-ping.com",
    "s3.amazonaws.com",
    "index.crates.io",
];

fn main() {
    let given: Vec<String> = std::env::args().skip(1).collect();
    let hosts: Vec<String> = if given.is_empty() {
        HOSTS.iter().map(|host| (*host).to_owned()).collect()
    } else {
        given
    };
    let agents = Agents::strict(|provider| {
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .unversioned_rustls_crypto_provider(provider)
            .root_certs(ureq::tls::RootCerts::WebPki)
            .build();
        let config = ureq::Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .timeout_global(Some(std::time::Duration::from_secs(20)))
            .max_redirects(0)
            .build();
        ureq::Agent::with_parts(
            config,
            azlin_tls::agents::connector(8),
            ureq::unversioned::resolver::DefaultResolver::default(),
        )
    });
    for host in hosts {
        let url = format!("https://{host}/");
        match agents.for_url(&url).get(&url).call() {
            Ok(r) => println!("PROBE {host}: hybrid ok, status {}", r.status().as_u16()),
            Err(e) => {
                let words: String = agents.describe(&url, &e).chars().take(110).collect();
                println!("PROBE {host}: {words}");
            }
        }
    }
}
