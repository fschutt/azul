//! Simulators for the tests of Azlin Workspace. Each is written from public documentation and
//! says in its module what it implements and where it differs from the real service. The README
//! lists the sources, the deviations and the tests that use each one.
//!
//! | module | what it simulates |
//! |---|---|
//! | [`dns_server`] | an authoritative DNS server on the loopback (UDP and TCP, a zone that changes) |

pub mod dns_server;

#[cfg(test)]
mod dns_adapter_tests;
#[cfg(test)]
mod dns_server_tests;
