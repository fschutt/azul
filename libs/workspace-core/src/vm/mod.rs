//! Getting a server: a person orders one on the page of a vendor, with an account and a payment of
//! their own. The app shows the vendors, opens the page and takes the address of the new server. It
//! places no order and asks for no access to the account.
//!
//! | module | what it holds |
//! |---|---|
//! | [`vendors`] | the vendors: what a small server costs, where it can stand, the page to open and the steps there |
//! | [`list`] | the list of the page: the vendors with their two lights, in the order the person chose |
//! | [`lights`] | the inbound and outbound light of a vendor for the role of the server, from the facts and from what was measured |
//! | [`unblock`] | per provider: what a new server can reach, how a closed port is opened, the support page, what they ask for, and the ready ticket text |
//! | [`windows`] | the line that makes a Windows server a runner |
//! | [`paste_places`] | where a person puts the public key at a hosting company |
//! | [`address`] | the address typed or pasted back |
//! | [`facts`] | where the reverse DNS of a server is set |
//! | [`ending`] | what is on a server, for the sheet that ends it |
//!
//! An earlier version ordered servers itself, with a token of the provider. What is left of it can
//! only end such a server:
//!
//! | module | what it holds |
//! |---|---|
//! | [`model`] | the five providers of that version |
//! | [`ordered`] | the list of those servers, and deleting one |
//! | [`remove`] | the delete call of each provider |
//! | [`api`] | the web side of that call: the token header, caps, the list of failures |
//! | [`token`] | the tokens in the keyring: read for a delete, taken away when no server needs them |

pub mod address;
pub mod api;
pub mod ending;
pub mod facts;
pub mod leftover;
pub mod lights;
pub mod list;
pub mod model;
pub mod ordered;
pub mod paste_places;
pub mod remove;
pub mod token;
pub mod unblock;
pub mod vendors;
pub mod windows;

#[cfg(test)]
#[path = "stub_net_test.rs"]
mod stub_net_test;
#[cfg(test)]
#[path = "api_test.rs"]
mod api_test;
#[cfg(test)]
#[path = "token_test.rs"]
mod token_test;
