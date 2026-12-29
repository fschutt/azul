//! What Azlin Workspace does for a company, without azul types: the app shows it, a headless
//! process can run it.
//!
//! | module | what it holds |
//! |---|---|
//! | [`words`] | a problem or a line to show, as a localization key and its arguments |
//! | [`local_account`] | whether a password is the one of the account that somebody uses this computer with (PAM on Linux) |
//! | [`local_account_terminal`] | the question for that password in a terminal: nothing is shown, and it ends when nobody answers |
//! | [`limits`] | the realistic caps of every input, with one place to override them |
//! | [`checks`] | the check list: one row per thing looked at, with its level and the fix the app offers |
//! | [`dns`] | DNS lookups through the `microdns` crate, behind the [`dns::DnsLookup`] seam |
//! | [`dns_records`] | the records a domain has to hold, and the check that they are there |
//! | [`dns_path`] | which way the lines are written (token, provider page, rows) and the calm sentence for the rows |
//! | [`dns_writer`] | one way to put those records into a zone: Cloudflare, Domain Connect, or rows to copy |
//! | [`cloudflare`] | the Cloudflare API with a pasted token: check, zones, records, one batch |
//! | [`cloudflare_signin`] | "Continue with Cloudflare": OAuth with PKCE, the refresh token in the key store, sign-out; dormant until the owner has made the client |
//! | [`cloudflare_edge`] | the addresses of Cloudflare's own servers, to tell a proxied (orange cloud) answer from a real one |
//! | [`connect`] | "Connect" of a page: the provider of a host, the token, the records, DNS, the site and its certificate, step by step; the seam to azproxy |
//! | [`connect_fake`] | the stand-in of that seam for the tests and the sample run |
//! | [`domain_connect`] | Domain Connect: discovery, the apply link, the templates |
//! | [`presets`] | the table of DNS providers: name servers, sellers, where to click, search pages |
//! | [`signer_client`] | the client of the signing service: the apply link is signed there, the key is never in the app |
//! | [`rdap`] | RDAP: who holds a name, read from the registry; the pacing of the calls |
//! | [`upgrade`] | the upgrade card, read only: installed and newest version, system updates, the certificate |
//! | [`upgrade_run`] | the upgrade itself: look, pause port 25, copy, replace, start, compare with the baseline, and go back by itself when it fails |
//! | [`zone_net`] | asking the zone's own name servers one by one whether the records are there |
//! | [`advanced`] | the Advanced page: rows, Copy all, the zone-file text, Check now, the reverse name |
//! | [`domain_facts`] | "I do not know", "no domain yet" and the waiting screen: who looks after a domain, is a name free |
//! | [`drift`] | what a look at the server found, as rows: done, needed, different, and the buttons |
//! | [`ssh_keys`] | SSH key pairs: made here or given by the user |
//! | [`key_store`] | where a private key lives: the key store of the system, behind one seam; the key is never in a file |
//! | [`ssh_agent`] | a key held in memory only, given to the computer's OpenSSH through a private agent of its own |
//! | `ssh_russh` | the pure-Rust SSH client of the phones (feature `russh`): the key in memory, the post-quantum rule, the host key pinned |
//! | [`ssh`] | the connection to a server: the host key is confirmed first, then pinned |
//! | [`policy`] | the post-quantum key exchange rule and the exception one server may get |
//! | [`record`] | the header every stored record starts with (kind, version, suite, key id) |
//! | [`mail_relay`] | sending the mail of a domain through a relay: eight services with cited facts and "My own relay", the choice per domain, the secret in the key store, the plan for Stalwart, the SPF include as a check |
//! | [`mail_relay_probe`] | "Test the relay": a look from the server (connect, greeting, protection, login) without sending mail, and what a reply of the relay means |
//! | [`mail_relay_apply`] | "Switch on" and "Send directly again": the look first, the plan on the server only when the relay is ready, the secrets in the script text and nowhere else, one call and no repeat |
//! | [`mail_settings`] | the settings file of the mail server in the team drive, for AzMail: `server.json` |
//! | [`mail_back`] | a mailbox out of the storage and back onto the mail server |
//! | [`server_key`] | the upload key of the drive on the mail server: sealed, tested, changed, taken away |
//! | [`server_files`] | the programs and files of the mail to the drive: the units, `drive.json`, `rules.json` |
//! | [`stalwart_plan`] | the install of Stalwart as a list of small, repeatable steps |
//! | [`stalwart_flow`] | the whole set-up as eleven steps: the Stalwart install, then Deliver, Names, Drive, SyncRule |
//! | [`test_mail`] | the test mail of the set-up: one mail sent to the new mailbox and read back, as a check line |
//! | [`stalwart_ssh`] | the install engine, the health of the server, the mailboxes |
//! | [`access`] | who can still get in where: the look at every system, the plan, the jobs that take access away and what is still open, the log |
//! | [`account`] | the account of the login: one signing key pair of the default suite, the private half in the key store, the public half in `account.json` |
//! | [`account_passkey`] | the account's key sealed to a passkey's PRF output: the key store of the web build |
//! | [`admin_model`] | the saved data: servers, domains, mail, pages, runners, teams, users, permissions |
//! | [`providers`] | other providers' DNS with a pasted key (Porkbun, Gandi, Hetzner, GoDaddy, ...): the one frame, the key in the key store, the writer |
//! | [`move_dns`] | "Let Cloudflare look after your DNS": make the zone, find and copy the old lines, the DNSSEC block, the wait for the name servers, the check |
//! | [`zone_file`] | a pasted BIND zone file, read and never run, and written again for Cloudflare's import |
//! | [`timing`] | the clock and the waiting behind a seam, and one reading of an ISO date |
//! | [`port25_probe`] | "Can this server send mail?": a look from the server at port 25 of a few public mail hosts (a greeting is read, no mail is sent), the verdict, and the state of "I filed it" with the re-probe every four hours |
//! | [`port25_ticket`] | The port 25 request as a ticket through the API of Linode, Vultr or OVHcloud: a preview of exactly what is sent, the key of the user from the key store, ONE call that is never repeated; no real call in the tests |
//! | [`registrar`] | the Cloudflare Registrar: check a name, buy it with the user's own account, the intent journal, the receipt |
//! | [`registrar_epik`] | Epik as a registrar: the same rules (one confirmation, one call, the journal, the caps, the receipt); Epik charges the balance the user put there, and the app asks it first |
//! | [`groups`] | groups and subgroups, who is in them, roles per group, the permission table of groups |
//! | [`groups_ops`] | the commands that change groups: make, move, archive, add and remove people, offboard |
//! | [`groups_settings`] | the groups as a signed file in the folder of the drive: written by one computer, read and checked by another, imported by an admin after a look at the key |
//! | [`group_policy`] | the rules a group may make stricter, and what holds for a group in the end |
//! | [`groups_directory`] | the people and groups as the company directory the other apps read |
//! | [`runners`] | the servers that are runners, and the names of the secrets of the company |
//! | [`runner_rules`] | what each runner of the network may do, as azci keeps it signed, and what each one says that it follows |
//! | [`secret_stores`] | the seam to the shared library of secrets: stores, scopes, the secrets in a store, the library's refusals as words, and the question to the person before a value is shown |
//! | [`secret_stores_library`] | the one adapter from that seam to the library `azlin-secrets`: the keyring of the app as bytes, one lock around the library, a late start, and the library's refusals as the seam's kinds; it holds no rule |
//! | [`secret_stores_fake`] | the stores in memory for the tests and the sample run, with the same kinds of refusal as the library, and the stand-ins of a build without it |
//! | [`secrets_flow`] | what the window does with them: connect with the checks of what was typed, the user check before a value, Edit with its conflict, Rotate, and the delete that takes a name out of the list and puts it back when the library does not delete |
//! | [`runners_sample`] | a workspace with runners, for the pictures and the tests of the screens |
//! | [`rep_dmarc`] | the DMARC aggregate reports: one report read from its XML, the sum by sending address, the findings |
//! | [`rep_dmarc_server`] | the DMARC reports that the mail server has read itself: the script that asks for them and the reader of what the tool prints |
//! | [`rep_dnsbl`] | the block lists (Spamhaus ZEN and DBL, SpamCop, Barracuda) asked by DNS with each list's test entry first, and what the return codes mean |
//! | [`rep_look`] | one look at the reputation of a mail server: the reverse name from here, the block lists, the delivery counts and the DMARC reports from the server in one call |
//! | [`reputation`] | the reputation panel: the reverse name confirmed forwards, SPF, DKIM, DMARC, TLS, the lists, the reports, the delivery rates and the warm-up advice, as rows of the one check list |
//! | [`signed_doc`] | a document signed by the key of the workspace, as a file: the shape, the signature, and the key that lives in the key store only |
//! | [`vm`] | "Add server": the vendors, their pages, prices and networks; ending a server that an earlier version ordered |
//! | [`pages`] | the pages: Link or Proxy, address, Pages VMs, versions, rolling back, pausing, the DNS lines of a Proxy page |
//! | [`page_link`] | a pasted share link read into what the workspace keeps and the part that opens the page, which it does not |
//! | [`pages_sample`] | a workspace with pages and Pages VMs, for the pictures and the tests of the screens |
//! | [`networks_sample`] | a workspace with networks, programs on its servers, a staged version and a rollout, and the stand-in machines that match it |
//! | [`networks`] | networks of machines (Pages VMs, runners) administered like teams: members, the name each program goes by, the pages a network hosts, what a network should be for the machines |
//! | [`pages_net`] | what a Proxy page does on its networks: staged versions, rollout shares and their history, previews, what each machine reports and whether they agree, and the plans that go to the machines |
//! | [`pages_backend`] | the seam to the machines that serve pages (azproxy): sync a network, read the sites, deploy, set the mode, roll out, preview; and what the machines said, put into the pages |
//! | [`pages_backend_fake`] | the stand-in machines for the tests and the sample run, with a machine that lags or is down |
//! | [`installs`] | putting azproxy or azci on a server over ssh: the plan, the four counted steps, the seam, and the command line the same thing is in a terminal |
//! | [`installs_fake`] | the stand-in install for the tests and the sample run |
//! | [`mesh`] | the machines of the azci mesh, requests to join, the update state, and when a request is worth a desktop notification |
//! | [`mesh_fake`] | the stand-in mesh for the tests and the sample run |
//! | [`runs`] | the runs of AzCI this computer started: a run, its jobs, the steps and the log of a job, the seam to them, and what to show when nothing was picked |
//! | [`runs_fake`] | the stand-in runs for the tests and the sample run |
//! | [`cli_line`] | one command line, quoted for a shell: what a button of the window equals |
//! | [`databases`] | the databases of a workspace: names, addresses without passwords, secret names, site bindings |
//! | [`databases_backend`] | the seam to the SQL relay of azproxy: bind, set secret via stdin, check, statements, hash-chained audit |
//! | [`databases_backend_fake`] | the in-memory SQL relay stand-in for tests and the sample run |
//! | [`metrics`] | monitoring: the sources, the dashboards, the alerts, what the workspace file keeps of them |
//!
//! No global state: every owner is a struct. No network and no server in the unit tests: each
//! seam ([`dns::DnsLookup`], [`ssh::SshTransport`], the HTTP transport of `azlin-storage`) has a
//! stand-in there. Secrets (private keys, passwords) are never in a log line, a problem or the
//! saved data.

pub mod access;
pub mod account;
/// What an account leaves on this computer when it is removed.
pub mod account_remove;
/// The accounts this computer knows and what the person calls them.
pub mod accounts_here;
pub mod account_passkey;
pub mod admin_model;
pub mod advanced;
pub mod cf_access;
pub mod cf_records;
pub mod checks;
pub mod cloudflare;
pub mod cloudflare_edge;
pub mod cloudflare_signin;
pub mod connect;
pub mod connect_fake;
pub mod dns;
pub mod dns_path;
pub mod dns_records;
pub mod dns_writer;
pub mod domain_connect;
pub mod domain_facts;
pub mod drift;
pub mod drive_setup;
pub mod group_policy;
pub mod fleet;
pub mod fleet_fake;
pub mod groups;
pub mod groups_directory;
pub mod groups_ops;
pub mod groups_settings;
pub mod half;
pub mod key_store;
pub mod databases;
pub mod databases_backend;
pub mod databases_backend_fake;
pub mod limits;
pub mod mail_check;
pub mod mail_check_fake;
pub mod mail_proofs;
pub mod mail_update;
mod mail_update_scripts;
pub mod mail_update_words;
#[cfg(feature = "mail-names")]
pub mod mail_names;
pub mod local_account;
pub mod local_account_terminal;
pub mod move_dns;
pub mod page_link;
pub mod cli_line;
pub mod installs;
pub mod invitation;
pub mod installs_fake;
pub mod mesh;
pub mod mesh_fake;
pub mod networks;
pub mod networks_sample;
pub mod new_site;
pub mod page_file;
pub mod pages;
pub mod pages_approve;
pub mod pages_standing;
pub mod pages_backend;
pub mod pages_backend_fake;
pub mod pages_net;
pub mod pages_sample;
pub mod provider_epik;
pub mod metrics;
pub mod provider_godaddy;
pub mod provider_gandi;
pub mod provider_hetzner;
pub mod provider_hostinger;
pub mod provider_ionos;
pub mod provider_ovh;
pub mod provider_porkbun;
pub mod providers;
pub mod policy;
pub mod mail_back;
pub mod mail_relay;
pub mod mail_relay_apply;
pub mod mail_relay_probe;
pub mod mail_settings;
pub mod port25_probe;
pub mod port25_ticket;
pub mod presets;
pub mod rdap;
pub mod record;
pub mod recovery;
pub mod recovery_copy;
pub mod registrar;
pub mod registrar_epik;
pub mod rep_dmarc;
pub mod rep_dmarc_server;
pub mod rep_dnsbl;
pub mod rep_look;
pub mod reputation;
pub mod runner_rules;
pub mod runners;
pub mod runners_sample;
pub mod runs;
pub mod runs_fake;
pub mod secret_stores;
pub mod secret_stores_fake;
pub mod secret_stores_library;
pub mod secrets_flow;
pub mod signed_doc;
pub mod server_files;
pub mod server_key;
pub mod signer_client;
pub mod site_day;
pub mod site_numbers;
pub mod ssh;
pub mod ssh_agent;
pub mod ssh_keys;
pub mod ssh_agent_policy;
pub mod ssh_agent_proto;
#[cfg(unix)]
pub mod ssh_agent_peer;
#[cfg(all(unix, feature = "russh"))]
pub mod ssh_agent_server;
pub mod ssh_audit;
pub mod key_files;
pub mod key_list;
pub mod ssh_move;
pub mod ssh_password;
pub mod ssh_rotate;
pub mod ssh_vault;
pub mod ssh_upgrade;
#[cfg(feature = "russh")]
pub mod ssh_russh;
pub mod stalwart_approved;
pub mod stalwart_files;
pub mod stalwart_flow;
pub mod stalwart_holes;
pub mod stalwart_plan;
mod stalwart_postmaster;
mod stalwart_doors;
pub mod stalwart_ssh;
pub mod team;
pub mod team_file;
pub mod this_machine;
pub mod timing;
pub mod test_mail;
pub mod upgrade;
pub mod upgrade_run;
pub mod vm;
pub mod wants;
pub mod words;
pub mod zone_file;
pub mod zone_net;

#[cfg(test)]
mod admin_tests;
#[cfg(test)]
mod advanced_tests;
#[cfg(test)]
mod cloudflare_tests;
#[cfg(test)]
mod dns_path_tests;
#[cfg(test)]
mod dns_path_apply_tests;
#[cfg(test)]
mod dns_records_tests;
#[cfg(test)]
mod dns_tests;
#[cfg(test)]
mod domain_connect_tests;
#[cfg(test)]
mod domain_facts_tests;
#[cfg(test)]
mod drift_tests;
#[cfg(test)]
mod groups_tests;
#[cfg(test)]
mod groups_guest_tests;
#[cfg(test)]
mod key_store_tests;
#[cfg(test)]
mod limits_tests;
#[cfg(test)]
mod mailbox_secret_tests;
#[cfg(test)]
mod mail_settings_tests;
#[cfg(test)]
mod policy_tests;
#[cfg(test)]
mod presets_tests;
#[cfg(test)]
mod rdap_tests;
#[cfg(test)]
mod record_tests;
#[cfg(test)]
mod server_files_tests;
#[cfg(test)]
mod deliver_local_tests;
#[cfg(test)]
mod ssh_keys_memory_tests;
#[cfg(all(test, feature = "russh"))]
mod ssh_russh_tests;
#[cfg(test)]
mod ssh_keys_tests;
#[cfg(test)]
mod ssh_keys_pq_test;
#[cfg(test)]
mod ssh_tests;
#[cfg(test)]
mod stalwart_apply_tests;
#[cfg(test)]
mod stalwart_check_tests;
#[cfg(test)]
mod signer_client_tests;
#[cfg(test)]
mod stalwart_flow_tests;
#[cfg(test)]
mod stalwart_flow_storage_tests;
#[cfg(test)]
mod stalwart_plan_tests;
#[cfg(test)]
mod stalwart_ssh_tests;
#[cfg(test)]
mod stalwart_unit_tests;
#[cfg(test)]
mod test_mail_tests;
#[cfg(test)]
mod upgrade_tests;
#[cfg(test)]
mod words_tests;
#[cfg(test)]
mod zone_net_tests;

// the update with the real programs
#[cfg(all(test, feature = "mail-names", unix))]
#[path = "mail_update_live_test.rs"]
mod mail_update_live_test;
