//! The certificate authorities of Azlin's own hosts, one entry for each root: where it was read, when, and until when it
//! holds. A connection to an Azlin host trusts these and no other of the hundred-odd public ones ([`crate::trust`]), so a
//! certificate that some other authority was made to issue for `token.azlin.io` is refused in the handshake.
//!
//! **Which ones, and why.** The two authorities that sign what our hosts serve, all roots of each, and nobody else
//! (decision of 2026-12-22):
//!
//! - Let's Encrypt, four roots: the certificates that our own servers get by themselves (ACME).
//! - Google Trust Services, four roots: the Workers behind Cloudflare. `tools`, `ci`, `proxy` and `cache.azlin.io` were
//!   served under its issuer WE1 on that day. **They go when `*.azlin.io` leaves Cloudflare.**
//!
//! Cloudflare chooses the authority of an edge certificate by itself. Its page
//! <https://developers.cloudflare.com/ssl/reference/certificate-authorities/> (read on 2026-12-22) also names SSL.com, and
//! Sectigo for the backup certificate that it puts in place when a key is revoked. Neither is here: on the day that
//! Cloudflare serves one of them for a host of ours, no installed app reaches that host until it is updated.
//!
//! **Each root** was read from its authority's own site and compared with the set of Mozilla (`webpki-root-certs`
//! 1.0.10): the same bytes. One is not in that set: GTS Root R2. It stands on Google's list
//! (<https://pki.goog/roots.pem>, 2026-12-22), so it is here with the other three. That list also has GlobalSign
//! ECC Root CA R4. It is left out: it does not bear Google's name, and no chain that our hosts served on that day needs it.
//!
//! **How the list changes.** An app that is installed keeps its list until it is updated, so an authority is added long
//! before it is used and removed long after:
//!
//! 1. A new root of one of the two, or a third authority: add the entry, release, and wait until the versions without it
//!    are no longer supported. Only then may a host of ours use it.
//! 2. An authority that is left: first no host uses it, then the entry goes with the next release.
//! 3. `every_root_is_what_its_entry_says_and_lasts` turns red half a year before the first root ends. That is the time for step 1.
//! 4. Before each release: read Cloudflare's page, and look which authority signed what our hosts serve. One that is not
//!    here stops the release.
//!
//! New roots come with an update of the app and in no other way: no file, no variable and no answer of a server adds one. A
//! company that opens TLS on its network is told so ([`crate::trust::words_of_failure`]).

/// One root.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PinnedRoot {
    /// The certificate's own name.
    pub name: &'static str,
    /// Who runs it.
    pub authority: &'static str,
    /// The page it was read from.
    pub source: &'static str,
    /// The certificate, PEM text.
    pub pem: &'static str,
    /// SHA-256 of the certificate (DER), as the authority's page shows it.
    pub sha256: &'static str,
    /// The day it was read and compared.
    pub seen: &'static str,
    /// The last day it holds.
    pub ends: &'static str,
}

const LETS_ENCRYPT: &str = "https://letsencrypt.org/certificates/";
const GOOGLE: &str = "https://pki.goog/repository/";

macro_rules! root {
    ($name:literal, $authority:literal, $source:expr, $file:literal, $sha256:literal, $ends:literal) => {
        PinnedRoot {
            name: $name,
            authority: $authority,
            source: $source,
            pem: include_str!(concat!("../roots/", $file, ".pem")),
            sha256: $sha256,
            seen: "2026-12-22",
            ends: $ends,
        }
    };
}

/// The roots of Azlin's hosts.
pub static AZLIN_ROOTS: [PinnedRoot; 8] = [
    root!("ISRG Root X1", "Let's Encrypt", LETS_ENCRYPT, "ISRGRootX1",
        "96bcec06264976f37460779acf28c5a7cfe8a3c0aae11a8ffcee05c0bddf08c6", "2035-06-04"),
    root!("ISRG Root X2", "Let's Encrypt", LETS_ENCRYPT, "ISRGRootX2",
        "69729b8e15a86efc177a57afb7171dfc64add28c2fca8cf1507e34453ccb1470", "2040-09-17"),
    root!("ISRG Root YE", "Let's Encrypt", LETS_ENCRYPT, "ISRGRootYE",
        "e14ffcad5b0025731006caa43a121a22d8e9700f4fb9cf852f02a708aa5d5666", "2045-09-02"),
    root!("ISRG Root YR", "Let's Encrypt", LETS_ENCRYPT, "ISRGRootYR",
        "e57b7e6f150c419102e8d5c055729ff967b9d1a829bf00cec89ca604ebf4a86f", "2045-09-02"),
    root!("GTS Root R1", "Google Trust Services", GOOGLE, "GTSRootR1",
        "d947432abde7b7fa90fc2e6b59101b1280e0e1c7e4e40fa3c6887fff57a7f4cf", "2036-06-22"),
    root!("GTS Root R2", "Google Trust Services", GOOGLE, "GTSRootR2",
        "8d25cd97229dbf70356bda4eb3cc734031e24cf00fafcfd32dc76eb5841c7ea8", "2036-06-22"),
    root!("GTS Root R3", "Google Trust Services", GOOGLE, "GTSRootR3",
        "34d8a73ee208d9bcdb0d956520934b4e40e69482596e8b6f73c8426b010a6f48", "2036-06-22"),
    root!("GTS Root R4", "Google Trust Services", GOOGLE, "GTSRootR4",
        "349dfa4058c5e263123b398ae795573c4e1313c83fe68f93556cd5e8031b3c7d", "2036-06-22"),
];

/// The PEM texts of [`AZLIN_ROOTS`], for a pool.
static PEMS: [&str; AZLIN_ROOTS.len()] = {
    let mut pems = [""; AZLIN_ROOTS.len()];
    let mut at = 0;
    while at < pems.len() {
        pems[at] = AZLIN_ROOTS[at].pem;
        at += 1;
    }
    pems
};

/// The roots a pool of Azlin's hosts trusts, PEM text.
pub static AZLIN_ROOT_PEMS: &[&str] = &PEMS;

#[cfg(test)]
#[path = "roots_test.rs"]
mod roots_test;
