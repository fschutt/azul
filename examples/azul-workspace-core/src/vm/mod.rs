//! Getting a server: the user has a domain and no server, and orders one at a provider with the
//! provider's own account. Everything the user pays for goes to the provider through the user's
//! own token. The app takes no payment and keeps no token in a file.
//!
//! | module | what it holds |
//! |---|---|
//! | [`model`] | providers, places, sizes, prices, offers and what a server looks like |
//! | [`api`] | the web side the providers share: the token header, caps, the list of failures |
//! | [`provider`] | [`provider::VmProvider`]: what the app asks of a provider, as one trait |
//! | [`hetzner`], [`vultr`], [`digitalocean`], [`linode`] | the four providers with a programming interface |
//! | [`order`] | the billed actions: confirmation, caps, journal, receipt, one open order, delete |
//! | [`token`] | the token in the keyring, and the sentence that says which permission to give it |
//! | [`facts`] | what the picker says in plain words before ordering: port 25, reverse name, IPv4, taxes |
//! | [`picker`] | the rows of the "Get a server" page: filter, sort, cheapest, the facts per row |
//! | [`guided`] | BuyVM: no programming interface, so the order page opens in the browser and the address is pasted back |
//! | [`stock`] | BuyVM: the polite reader of the public order page and the watcher that tells when a plan is back |
//!
//! The providers differ in their JSON and nothing else: each is one implementation of the trait
//! behind the `Transport` seam of the storage crate, so a test (or the local stack of the
//! testbeds) answers the calls without a network. Every call that starts a bill goes through
//! [`order::Orderer`].

pub mod api;
pub mod digitalocean;
pub mod facts;
pub mod guided;
pub mod hetzner;
pub mod linode;
pub mod model;
pub mod order;
pub mod picker;
pub mod provider;
pub mod stock;
pub mod token;
pub mod vultr;

#[cfg(test)]
#[path = "stub_net_test.rs"]
mod stub_net_test;
#[cfg(test)]
#[path = "api_test.rs"]
mod api_test;
#[cfg(test)]
#[path = "token_test.rs"]
mod token_test;
