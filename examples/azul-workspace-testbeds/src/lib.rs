//! Simulators for the tests of Azlin Workspace. Each is written from public documentation and
//! says in its module what it implements and where it differs from the real service. The README
//! lists the sources, the deviations and the tests that use each one.
//!
//! | module | what it simulates |
//! |---|---|
//! | [`dns_server`] | an authoritative DNS server on the loopback (UDP and TCP, a zone that changes) |
//! | [`net`] | a network with no sockets: calls go to the simulator of their host, and are listed |
//! | [`cloudflare_sim`] | the Cloudflare API: token, zones, records, batch; can mirror into the DNS server |

pub mod cloudflare_sim;
pub mod dns_server;
pub mod net;

#[cfg(test)]
mod cloudflare_sim_tests;
#[cfg(test)]
mod dns_adapter_tests;
#[cfg(test)]
mod dns_server_tests;
