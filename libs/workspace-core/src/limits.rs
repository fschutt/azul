//! The realistic caps of every input of the workspace: a typed text, a pasted key, a server's
//! answer, a list. An input over its cap is cut or refused with a diagnostic ([`Words`]), never
//! a crash and never a stall.
//!
//! The defaults are one table, here. A library job that really needs more builds a [`Limits`] of
//! its own (the app reads its settings into one) and passes it where a function takes it.

use crate::words::Words;

/// The caps. Every field says what it caps and its default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// A domain name, in characters (RFC 1035): 253.
    pub domain_chars: usize,
    /// One label of a domain name: 63.
    pub label_chars: usize,
    /// A server address (a name or an IP address): 253.
    pub host_chars: usize,
    /// A user name on a server: 32.
    pub user_chars: usize,
    /// A display name (a server, a person, a page): 80.
    pub name_chars: usize,
    /// A mail address: 254.
    pub address_chars: usize,
    /// The local part of a mail address: 64.
    pub local_part_chars: usize,
    /// A pasted or read private key, in bytes (a 16384-bit RSA key is 13 KB): 16 KiB.
    pub key_bytes: usize,
    /// The answer of one command on a server (output and error each), in bytes: 1 MiB.
    pub command_output_bytes: usize,
    /// How long one command on a server may run, in seconds: 900.
    pub command_seconds: u64,
    /// The records one DNS answer is read for: 64.
    pub dns_records_per_answer: usize,
    /// One TXT record, in bytes: 8 KiB.
    pub dns_txt_bytes: usize,
    /// The answer of a provider's web service, in bytes: 1 MiB.
    pub web_answer_bytes: usize,
    /// Servers in one workspace: 100.
    pub servers: usize,
    /// Domains: 100.
    pub domains: usize,
    /// Pages: 1000.
    pub pages: usize,
    /// Runners: 500.
    pub runners: usize,
    /// People: 5000.
    pub users: usize,
    /// Teams: 500.
    pub teams: usize,
    /// Permission grants: 20000.
    pub grants: usize,
    /// Groups, "everyone" included: 2000.
    pub groups: usize,
    /// The deepest group tree, in groups above a group: 8.
    pub group_depth: usize,
    /// Groups one person may be put into directly: 32.
    pub groups_per_person: usize,
    /// Direct memberships in the whole workspace: 50000.
    pub memberships: usize,
    /// Admins and owners of one group: 16.
    pub group_admins: usize,
    /// Secret names in the list of the runners (names only, never values): 200.
    pub secrets: usize,
    /// Secrets one runner may see: 50.
    pub secrets_per_runner: usize,
    /// Agents in the list of the runners: 100.
    pub agents: usize,
    /// The address of a store of secrets (a URL or the path of a file), in characters: 2048.
    pub store_address_chars: usize,
    /// A token pasted for a store of secrets, in characters (a Turso token is about 500): 8192.
    pub store_token_chars: usize,
    /// Pages VMs that serve one page: 8.
    pub page_vms: usize,
    /// Versions of one page the list keeps: 50.
    pub page_versions: usize,
    /// Networks of machines in one workspace (Pages VMs or runners): 32.
    pub networks: usize,
    /// Machines in one network: 15 (the most a network of azproxy takes).
    pub network_vms: usize,
    /// Networks that serve one page: 4.
    pub page_networks: usize,
    /// Preview links in force on one page: 8 (the most a site of azproxy takes).
    pub page_previews: usize,
    /// Steps of the rollout history of one page the list keeps: 50.
    pub rollout_history: usize,
    /// Machines of the mesh the window lists: 200.
    pub machines: usize,
    /// Requests to join the mesh the window lists: 32.
    pub join_requests: usize,
    /// Databases of one workspace: 32.
    pub databases: usize,
    /// The address of a database, in characters: 2048.
    pub database_address_chars: usize,
    /// The name of a page's file, in characters (the longest name most file systems take): 255.
    pub file_chars: usize,
    /// A share link, in characters: 4096.
    pub link_chars: usize,
    /// The saved file of the workspace, in bytes: 16 MiB.
    pub saved_file_bytes: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            domain_chars: 253,
            label_chars: 63,
            host_chars: 253,
            user_chars: 32,
            name_chars: 80,
            address_chars: 254,
            local_part_chars: 64,
            key_bytes: 16 * 1024,
            command_output_bytes: 1024 * 1024,
            command_seconds: 900,
            dns_records_per_answer: 64,
            dns_txt_bytes: 8 * 1024,
            web_answer_bytes: 1024 * 1024,
            servers: 100,
            domains: 100,
            pages: 1000,
            runners: 500,
            users: 5000,
            teams: 500,
            grants: 20_000,
            groups: 2000,
            group_depth: 8,
            groups_per_person: 32,
            memberships: 50_000,
            group_admins: 16,
            secrets: 200,
            secrets_per_runner: 50,
            agents: 100,
            store_address_chars: 2048,
            store_token_chars: 8192,
            page_vms: 8,
            page_versions: 50,
            networks: 32,
            network_vms: 15,
            page_networks: 4,
            page_previews: 8,
            rollout_history: 50,
            machines: 200,
            join_requests: 32,
            databases: 32,
            database_address_chars: 2048,
            file_chars: 255,
            link_chars: 4096,
            saved_file_bytes: 16 * 1024 * 1024,
        }
    }
}

/// `text` cut to `max` characters, with the words that say it was cut (`what` names the input:
/// a key of the resources, e.g. `azworkspace-limit-name`). Cuts on a character, never in one.
#[must_use]
pub fn cap_text(text: &str, max: usize, what: &str) -> (String, Option<Words>) {
    if text.chars().count() <= max {
        return (text.to_string(), None);
    }
    let cut: String = text.chars().take(max).collect();
    (cut, Some(Words::new(what).arg("max", max)))
}

/// `bytes` cut to `max` bytes and whether it was cut.
#[must_use]
pub fn cap_bytes(bytes: &[u8], max: usize) -> (&[u8], bool) {
    if bytes.len() <= max {
        (bytes, false)
    } else {
        (&bytes[..max], true)
    }
}
