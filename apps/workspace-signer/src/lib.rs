//! The signing service of Azlin Workspace for Domain Connect.
//!
//! A provider shows its consent page for our template only when the link is signed with a key whose
//! public half is in our DNS (`_dcpubkeyv1.azlin.io`). The key must not be in the app the user
//! downloads, so it lives in this service: one small program on a server of ours. The app sends the
//! query of the link, the service checks that it is a link of one of our three templates and signs
//! it. The same code runs in the local test stack with a throw-away key.
//!
//! | module | what |
//! |---|---|
//! | [`rs256`] | RSA PKCS#1 v1.5 with SHA-256 (`azul_crypto::compat::Rs256Key`): the text forms of a key and its errors |
//! | [`dnskey`] | the public key as TXT records `p=1,a=RS256,d=...`, and reading them back like a provider does |
//! | [`policy`] | the allow-list: the form of the query, our three templates, the fixed return address |
//! | [`limiter`] | a rate limit per client |
//! | [`service`] | keys, counts and the HTTP routes |
//! | [`http`] | a small HTTP/1.1 server with caps on every input |
//! | [`site`] | the logo and the return page the providers need |
//! | [`in_process`] | the service as a `UrlSigner` without a socket |
//! | [`throwaway`] | two published test keys; a production service refuses them |

pub mod dnskey;
pub mod http;
pub mod in_process;
pub mod limiter;
pub mod policy;
pub mod rs256;
pub mod service;
pub mod site;
pub mod throwaway;

#[cfg(test)]
mod dnskey_tests;
#[cfg(test)]
mod http_tests;
#[cfg(test)]
mod policy_tests;
#[cfg(test)]
mod policy_vectors_tests;
#[cfg(test)]
mod rs256_fixed_keys_tests;
#[cfg(test)]
mod rs256_tests;
#[cfg(test)]
mod service_tests;
