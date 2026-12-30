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
//! | [`loopback`] | an HTTP client over a real socket to the loopback, with names routed to ports |
//! | [`socket_site`] | a simulator (or the signing service) on a real port of the loopback |
//! | [`stack`] | the lab with real sockets, and the dev-only file that says where it is |
//! | [`registrar_sim`] | the Cloudflare Registrar: check, register (201, 202, polling), a ledger of what it charged |
//! | [`cloudflare_account`] | one account on the virtual network: the DNS API and the Registrar behind one host and one set of tokens |
//! | [`cloudflare_oauth_sim`] | Cloudflare's sign-in: the consent page (approve, say no, turn a scope off), the token endpoint (PKCE, a code that works once, a refresh token that rotates) and the revoke endpoint |
//! | [`move_dns_sim`] | the zone calls of the move (make a zone, activation check, import), the parent zone that names the name servers, and the network of the app |
//! | [`curl`] | the `curl` of a computer as an HTTP client, with everything of a call on its standard input |
//! | [`hand_in`] | a mail server that hands a letter to another one at port 25 |
//! | [`trial`] | what the programs that try the app on a real computer have in common: the way in, the orders, the questions to its mail server |
//! | [`owner`] | who gives the orders to a computer that is meant for a trial: a signing key and what is remembered of the server, in a folder |
//! | [`provider_sims`] | the DNS APIs of Porkbun, Gandi, Hetzner, GoDaddy, Epik, Hostinger, IONOS and OVHcloud, each in its own dialect, and the Epik registrar, with a store of records, a refused key, a rate limit, a failure after some writes and slow actions |
//! | [`vm_sim`] | the delete call for servers and keys of Hetzner Cloud, Vultr, DigitalOcean and Linode, each in its own dialect, with a refusal and a failure after the work was done |
//! | [`smtp_relay_sim`] | an SMTP relay on the loopback: the greeting, the list of EHLO, the login, the mail dialogue, a login that is refused or delayed, a recipient that is deferred or refused, a port where nothing listens |
//! | [`faults`] | a network that loses calls on purpose: never arrived, or handled and the answer lost |
//! | [`host_sim`] | a Linux machine: `/proc`, `df`, `systemctl`, `ss` and the journal as the monitor reads them, with a clock and counters that grow |
//! | `server_sim` (tests only) | a server that answers the app's orders for the graphs: the machine, the mail server's queue and certificate, the mail to the drive, and the REAL `azdrive monitor` timer writing a real ring file |
//! | [`workload_sim`] | scripted stand-ins for the pages, the runners and the storage account |
//! | [`drive_store_sim`] | the storage of a drive: signed S3 calls, keys with rights (everything, read, only add), a key that is revoked, an outage |
//! | [`test_cert`] | a small certificate chain made at run time (an authority and a server certificate), for the TLS side of the relay simulator and for the look at a relay |

pub mod browser;
pub mod cloudflare_account;
pub mod cloudflare_oauth_sim;
pub mod cloudflare_sim;
pub mod curl;
pub mod dc_sim;
pub mod dns_server;
pub mod drive_store_sim;
pub mod faults;
pub mod hand_in;
pub mod handler_site;
pub mod host_sim;
pub mod lab;
pub mod loopback;
#[cfg(any(test, feature = "mailcopy"))]
pub mod mail_copy_line;
pub mod move_dns_sim;
pub mod net;
pub mod owner;
pub mod provider_sims;
pub mod registrar_sim;
pub mod smtp_relay_sim;
pub mod socket_site;
pub mod stack;
pub mod test_cert;
pub mod trial;
pub mod vm_sim;
pub mod workload_sim;

// the server simulator runs the real `azdrive monitor` code, which only the tests link
#[cfg(test)]
pub mod server_sim;

#[cfg(test)]
mod agent_ssh_tests;
#[cfg(test)]
mod cf_one_record_test;
#[cfg(test)]
mod cloudflare_sim_tests;
#[cfg(test)]
mod connect_sim_test;
#[cfg(test)]
mod dc_e2e_tests;
#[cfg(test)]
mod dc_sim_tests;
#[cfg(test)]
mod dns_adapter_tests;
#[cfg(test)]
mod dns_hostile_tests;
#[cfg(test)]
mod dns_server_tests;
#[cfg(test)]
mod dns_srv_tests;
#[cfg(test)]
mod drive_store_sim_test;
#[cfg(test)]
mod host_sim_test;
#[cfg(test)]
mod loopback_tests;
#[cfg(all(test, unix))]
mod mail_files_tests;
#[cfg(all(test, unix))]
mod removed_person_test;
#[cfg(test)]
mod reputation_tests;
#[cfg(test)]
mod russh_loopback_tests;
#[cfg(test)]
mod monitor_e2e_test;
#[cfg(test)]
mod server_sim_test;
#[cfg(test)]
mod stack_tests;
#[cfg(test)]
mod zone_check_tests;
