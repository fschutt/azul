//! Simulators for the tests of Azlin Workspace. Each is written from public documentation and
//! says in its module what it implements and where it differs from the real service. The README
//! lists the sources, the deviations and the tests that use each one.
//!
//! | module | what it simulates |
//! |---|---|
//! | [`dns_server`] | an authoritative DNS server on the loopback (UDP and TCP, a zone that changes) |
//! | [`net`] | a network with no sockets: calls go to the simulator of their host, and are listed |
//! | [`cloudflare_sim`] | the Cloudflare API: token, zones, records, batch; can mirror into the DNS server |
//! | [`dc_sim`] | a Domain Connect provider (Cloudflare, GoDaddy or another): settings, template probe, the signed link, approve or cancel, the records written into the zone |
//! | [`handler_site`] | a handler of the signer crate's HTTP server (the signing service) behind a host of the virtual network |
//! | [`browser`] | the user's browser for the provider's page: open, read the forms, press a button |
//! | [`lab`] | all of the above in one value: DNS server, zones, provider, signing service, network |

pub mod browser;
pub mod cloudflare_sim;
pub mod dc_sim;
pub mod dns_server;
pub mod handler_site;
pub mod lab;
pub mod net;

#[cfg(test)]
mod cloudflare_sim_tests;
#[cfg(test)]
mod dc_e2e_tests;
#[cfg(test)]
mod dc_sim_tests;
#[cfg(test)]
mod dns_adapter_tests;
#[cfg(test)]
mod dns_server_tests;
