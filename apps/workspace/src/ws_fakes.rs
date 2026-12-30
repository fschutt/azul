//! The stand-ins of the outside world for a run that may not touch it: the `--sample` run, the
//! scenarios that make the pictures, the tests. Nothing here is used by a run for users.
//!
//! The DNS provider cases the discovery has to tell apart are domains of this file:
//!
//! | domain | what the discovery finds |
//! |---|---|
//! | `example.org` | Cloudflare, Domain Connect on, our template known |
//! | `shop.example` | GoDaddy, Domain Connect on, our template NOT known (404) |
//! | `plain.example` | a provider nobody knows |
//! | `ownns.example` | the company's own name servers |
//!
//! "The signing service cannot be reached" is not a domain but a [`SampleSigner`] that fails.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};

use azul_storage::{
    footprint::Protection,
    keyring::{KeyringError, KeyringStore},
    transport::{HttpCall, HttpReply, Transport},
};
use azworkspace_core::{
    admin_model::{KeyOpens, Lock, TakesOrders},
    dns::{DnsLookup, Kind, StaticDns},
    dns_records::Expected,
    domain_connect::{Signed, UrlSigner},
    mail_relay::RelayEntry,
    mail_setup_fake::{SampleMail, OLD},
    secret_stores::Zeroizing,
    server_files::ServerBinary,
    server_orders::{
        accounts::Opens,
        drive::{Back, Base64, Brought, Copies, Copying, Drive, GoOn, Key, Looked, Order, Rules, Runs, Service, Services},
        mail::Got,
        program::{self, Certificate, Program},
        relays::{Active, OldRelays},
        signers::{Digest, Signers},
        watch,
        Around, Firewall, Known, Listener, Number, Opened, Port, ProgramThere, Protocol, Restart, Seen, ServerId, SignIn, Tried, Updates,
    },
    ssh::{Command, Door as SshDoor, HostKey, Reached, SshTransport, Target},
    stalwart_plan::Secret,
    stalwart_ssh::Reach,
    test_mail::TestMail,
    timing::iso_from_unix,
    words::{Outcome, Words},
    zone_net::{ServerEntry, ZoneNet},
};

use crate::{
    ws_mail_fakes::{knocked, reputation, Port25Sample},
    ws_orders::{with_opens, Came, Deleting, Door, Down, Has, Met, Place, Says, Stands},
    ws_password::Asked,
    ws_password_fakes::SampleMailboxes,
};

/// The domain whose provider takes our template.
pub(crate) const CASE_CONNECT: &str = "example.org";
/// The domain whose provider does not know our template.
pub(crate) const CASE_NO_TEMPLATE: &str = "shop.example";
/// The domain at a provider nobody knows.
pub(crate) const CASE_UNKNOWN: &str = "plain.example";
/// The domain on the company's own name servers.
pub(crate) const CASE_OWN_NS: &str = "ownns.example";

/// The host key of the sample server: what the scenarios show on the "Is this your server" page.
pub(crate) const SAMPLE_FINGERPRINT: &str = "SHA256:k3Fq9vL2mN8xP1rT5wZ7cB4hJ6dY0sA9Xc2uE1vW5nM";

/// The DNS the discovery asks in a sample run: the four cases of the table above.
pub(crate) fn discovery_dns() -> StaticDns {
    StaticDns::new()
        .with(CASE_CONNECT, Kind::Ns, &["anna.ns.cloudflare.com", "bob.ns.cloudflare.com"])
        .with(CASE_NO_TEMPLATE, Kind::Ns, &["ns01.domaincontrol.com", "ns02.domaincontrol.com"])
        .with(CASE_UNKNOWN, Kind::Ns, &["ns1.smalldns.example", "ns2.smalldns.example"])
        .with(CASE_OWN_NS, Kind::Ns, &["ns1.ownns.example", "ns2.ownns.example"])
        .with("ns1.ownns.example", Kind::A, &["203.0.113.53"])
        .with("ns2.ownns.example", Kind::A, &["203.0.113.54"])
}

/// The zone of the shop that "Connect" of a page points at a network: at Cloudflare, with a token for this zone only.
pub(crate) const CASE_SHOP_ZONE: &str = "example.com";
/// The host name of the shop.
pub(crate) const CASE_SHOP_HOST: &str = "shop.example.com";
/// The zone-scoped token of the sample run: Zone Read and DNS Edit on `example.com`, nothing else.
pub(crate) const SAMPLE_ZONE_TOKEN: &str = "sample-zone-token-example-com-0000000000";
/// The addresses of the two servers of the network `main` of the sample (documentation addresses).
pub(crate) const SHOP_ADDRESSES: [&str; 2] = ["198.51.100.31", "198.51.100.32"];

/// The DNS of "Connect" in a sample run: the cases of the discovery, the shop's zone at Cloudflare, and the shop's host
/// answering with the two servers of the network.
pub(crate) fn connect_dns() -> StaticDns {
    discovery_dns()
        .with(CASE_SHOP_ZONE, Kind::Ns, &["anna.ns.cloudflare.com", "bob.ns.cloudflare.com"])
        .with(CASE_SHOP_HOST, Kind::A, &SHOP_ADDRESSES)
}

/// A DNS that holds the first `found` of `records` with the value wanted, and nothing else: what
/// the check reads back in a sample run. `found` larger than the list holds them all.
pub(crate) fn dns_answering(records: &[Expected], found: usize) -> StaticDns {
    let mut dns = discovery_dns();
    for record in records.iter().take(found) {
        // two records at one name (the two servers of a page) are two answers: the stand-in keeps one
        dns.set(&record.fqdn, record.kind, &[record.value.as_str()]);
    }
    dns
}

/// The old SPF line a sample zone holds while our own is not there: the line of a parked domain,
/// which lets nobody send. The check calls a line that names a sender (`mx`, `a`, `ip4:`, `include:`)
/// good, so this one is what the page shows as a line with another value.
pub(crate) const OLD_SPF: &str = "v=spf1 -all";

/// The address of the sample zone's second name server, the one that does not answer.
const SILENT_SERVER: [u8; 4] = [192, 0, 2, 54];

/// The zone check of a sample run: the zone has two name servers. The first answers with what the
/// sample DNS holds (the first `found` of the lines, and an old SPF line while ours is not there);
/// the second does not answer. A public resolver answers the same.
#[derive(Clone, Debug)]
pub(crate) struct SampleZone {
    records: Vec<Expected>,
    found: usize,
}

impl SampleZone {
    pub(crate) fn new(records: &[Expected], found: usize) -> SampleZone {
        SampleZone { records: records.to_vec(), found }
    }

    /// What the answering server holds.
    fn dns(&self) -> StaticDns {
        let mut dns = dns_answering(&self.records, self.found);
        if let Some(spf) = self.records.iter().find(|r| r.kind == Kind::Txt && r.value.starts_with("v=spf1")) {
            if dns.lookup(&spf.fqdn, Kind::Txt).map_or(true, |found| found.is_empty()) {
                dns.set(&spf.fqdn, Kind::Txt, &[OLD_SPF]);
            }
        }
        dns
    }
}

impl ZoneNet for SampleZone {
    fn name_servers(&self, zone: &str) -> Outcome<Vec<ServerEntry>> {
        Ok(vec![
            ServerEntry { host: format!("ns1.{zone}"), addresses: vec![SocketAddr::from(([192, 0, 2, 53], 53))] },
            ServerEntry { host: format!("ns2.{zone}"), addresses: vec![SocketAddr::from((SILENT_SERVER, 53))] },
        ])
    }

    fn ask(&self, addresses: &[SocketAddr], _recursion: bool) -> Box<dyn DnsLookup> {
        if addresses.iter().any(|a| a.ip() == IpAddr::from(SILENT_SERVER)) {
            let mut down = StaticDns::new();
            down.down = true;
            return Box::new(down);
        }
        Box::new(self.dns())
    }

    fn public_servers(&self) -> Vec<ServerEntry> {
        vec![ServerEntry { host: "203.0.113.250".to_string(), addresses: vec![SocketAddr::from(([203, 0, 113, 250], 53))] }]
    }
}

/// The key of the sample Cloudflare account: what a scenario types into the field of the key.
pub(crate) const SAMPLE_CF_TOKEN: &str = "sample-cloudflare-key-0000000000000000";

/// The web of a sample run: the Domain Connect settings of the two providers and the probe of
/// our template at each (Cloudflare knows it, GoDaddy does not), the registry, and a Cloudflare
/// account with one zone (`example.org`, with an old mail line of the user's in the way). The
/// account is one value that every clone shares: what was written is there at the next call.
#[derive(Clone)]
pub(crate) struct SampleHttp {
    cloudflare: azworkspace_testbeds::net::VirtualNet,
    /// The companies with servers of an earlier version: four accounts.
    vm: crate::ws_vm_fakes::VmWorld,
    /// The registrars of "Get a domain": a Cloudflare account and an Epik account, and the registry's date for the names a scene taught it.
    buy: crate::ws_buy_fakes::BuyWorld,
}

impl Default for SampleHttp {
    fn default() -> SampleHttp {
        SampleHttp::with_world(crate::ws_vm_fakes::VmWorld::new())
    }
}

impl SampleHttp {
    /// The web of a sample run with the companies of `world`.
    pub(crate) fn with_world(vm: crate::ws_vm_fakes::VmWorld) -> SampleHttp {
        SampleHttp::with_worlds(vm, crate::ws_buy_fakes::BuyWorld::new())
    }

    /// The same, with the registrars of `buy`: what the window buys is what the scene looks at.
    pub(crate) fn with_worlds(vm: crate::ws_vm_fakes::VmWorld, buy: crate::ws_buy_fakes::BuyWorld) -> SampleHttp {
        let account = azworkspace_testbeds::cloudflare_sim::CloudflareSim::new();
        account.add_token(SAMPLE_CF_TOKEN);
        let zone = account.add_zone(CASE_CONNECT, "active");
        // a line of the user's own, not Azlin's: it stays unless the user says to replace it
        account.put_record(&zone, "TXT", CASE_CONNECT, OLD_SPF, None, None);
        // the shop's zone, with a token that sees it alone ("Connect" of a page)
        let _shop = account.add_zone(CASE_SHOP_ZONE, "active");
        account.add_zone_token(SAMPLE_ZONE_TOKEN, &[CASE_SHOP_ZONE], true);
        let net = azworkspace_testbeds::net::VirtualNet::new();
        net.add("api.cloudflare.com", Arc::new(account));
        SampleHttp { cloudflare: net, vm, buy }
    }
}

impl Transport for SampleHttp {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        let url = call.url.as_str();
        if let Some(reply) = crate::ws_mail_fakes::ticket_answer(call) {
            return Ok(reply);
        }
        if let Some(reply) = self.buy.answer(call) {
            return reply;
        }
        if crate::ws_vm_fakes::VmWorld::serves(url) {
            return self.vm.send(call);
        }
        if url.contains("api.cloudflare.com/client/v4/") && !url.contains("/domainconnect") {
            return self.cloudflare.send(call);
        }
        let json = |status: u16, body: &str| HttpReply {
            status,
            headers: vec![("Content-Type".to_string(), "application/json".to_string())],
            body: body.as_bytes().to_vec(),
        };
        if url.contains("api.cloudflare.com") {
            if url.contains("/settings") {
                return Ok(json(
                    200,
                    r#"{"providerId":"cloudflare.com","providerName":"Cloudflare","providerDisplayName":"Cloudflare","urlSyncUX":"https://dash.cloudflare.com/domainconnect","urlAPI":"https://api.cloudflare.com/client/v4/dns/domainconnect"}"#,
                ));
            }
            if url.contains("/domainTemplates/providers/") {
                return Ok(json(200, r#"{"version":1}"#));
            }
        }
        if url.contains("domainconnect.api.godaddy.com") {
            if url.contains("/settings") {
                return Ok(json(
                    200,
                    r#"{"providerId":"godaddy.com","providerName":"GoDaddy","providerDisplayName":"GoDaddy","urlSyncUX":"https://dcc.godaddy.com/manage","urlAPI":"https://domainconnect.api.godaddy.com"}"#,
                ));
            }
            if url.contains("/domainTemplates/providers/") {
                return Ok(json(404, "{}"));
            }
        }
        if url == azworkspace_core::upgrade::RELEASES_API {
            return Ok(releases_answer(call));
        }
        if let Some((_, name)) = url.rsplit_once("/domain/") {
            return Ok(rdap_answer(name));
        }
        Err("no such host in a sample run".to_string())
    }
}

/// The tag of the newest release of a sample run (the sample server has an older one).
pub(crate) const SAMPLE_NEWEST: &str = "v1.4.0";

/// The `ETag` of the sample release list.
const SAMPLE_ETAG: &str = "\"sample-release-list-1\"";

/// The public release list of a sample run: one release that asks to be read first. A repeat with
/// the `ETag` gets "not modified", as the real list answers.
fn releases_answer(call: &HttpCall) -> HttpReply {
    if call.headers.iter().any(|(name, value)| name.eq_ignore_ascii_case("if-none-match") && value == SAMPLE_ETAG) {
        return HttpReply { status: 304, headers: vec![("ETag".to_string(), SAMPLE_ETAG.to_string())], body: Vec::new() };
    }
    let body = format!(
        r###"{{"tag_name":"{SAMPLE_NEWEST}","draft":false,"prerelease":false,"published_at":"2026-12-14T10:00:00Z","html_url":"https://github.com/stalwartlabs/stalwart/releases/tag/{SAMPLE_NEWEST}","body":"## What is new\nSample notes.\n\n## Upgrade instructions\nThis release has a migration of the data."}}"###
    );
    HttpReply {
        status: 200,
        headers: vec![("Content-Type".to_string(), "application/json".to_string()), ("ETag".to_string(), SAMPLE_ETAG.to_string())],
        body: body.into_bytes(),
    }
}

/// A web that cannot be reached: no call gets an answer.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Offline;

impl Transport for Offline {
    fn send(&self, _call: &HttpCall) -> Result<HttpReply, String> {
        Err("offline".to_string())
    }
}

/// The registry of a sample run: `example.org` was sold by Namecheap and its DNS is at Cloudflare
/// (the case the page tells in one sentence), `my-mail.com` is taken, the registry of `my-mail.de`
/// is down, every other name is not registered.
fn rdap_answer(name: &str) -> HttpReply {
    let json = |status: u16, body: &str| HttpReply {
        status,
        headers: vec![("Content-Type".to_string(), "application/rdap+json".to_string())],
        body: body.as_bytes().to_vec(),
    };
    match name {
        "example.org" => json(
            200,
            r#"{"ldhName":"example.org","status":["client transfer prohibited"],"events":[{"eventAction":"registration","eventDate":"2019-05-02T10:00:00Z"},{"eventAction":"expiration","eventDate":"2027-05-02T10:00:00Z"}],"entities":[{"roles":["registrar"],"publicIds":[{"type":"IANA Registrar ID","identifier":"1068"}],"vcardArray":["vcard",[["fn",{},"text","NameCheap, Inc."]]]}],"nameservers":[{"ldhName":"anna.ns.cloudflare.com"},{"ldhName":"bob.ns.cloudflare.com"}]}"#,
        ),
        "my-mail.com" => json(
            200,
            r#"{"ldhName":"my-mail.com","status":["active"],"events":[{"eventAction":"registration","eventDate":"2016-03-11T08:30:00Z"}],"entities":[{"roles":["registrar"],"publicIds":[{"type":"IANA Registrar ID","identifier":"146"}],"vcardArray":["vcard",[["fn",{},"text","GoDaddy.com, LLC"]]]}],"nameservers":[]}"#,
        ),
        // a registry that is down: the page says it cannot tell
        "my-mail.de" => json(503, "{}"),
        _ => json(404, r#"{"errorCode":404}"#),
    }
}

/// The password the sample server makes for a mailbox.
pub(crate) const SAMPLE_PASSWORD: &str = "valve-ocean-31-quiet";

/// What the sample server says about the copy of mail to the storage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SyncSample {
    /// The copy program runs: some mail is copied, some is waiting to be deleted, and the first
    /// mailbox had 4,812 old messages before the copy began.
    #[default]
    Running,
    /// The copy program is not on the server.
    Missing,
}

/// The two services of the copy on the sample server: the status of the one that reads (two mailboxes), the status of the one that sends, and the last
/// lines of the record, oldest first. `held` are the addresses whose deleting was stopped.
fn sample_sync(now: u64, held: &[String]) -> Services {
    use azlin_deliver::{
        journal::{Counts, Event, Step},
        rules::{mailbox_id, Backlog},
        status::{MailboxStatus, Status},
    };
    let mut status = Status::new(now, now.saturating_sub(7_200), 4242);
    status.drop_suite = Some(1);
    status.spool_cap_bytes = 1 << 30;
    status.spool_files = 2;
    status.spool_bytes = 180_000;
    let people = azworkspace_core::admin_model::sample().people;
    for (i, address) in people.iter().filter_map(azworkspace_core::admin_model::Person::address).enumerate() {
        let first = i == 0;
        status.mailboxes.push(MailboxStatus {
            id: mailbox_id(&address),
            held: held.contains(&address),
            address,
            delete_after_sync: true,
            delay_seconds: 86_400,
            backlog: Backlog::Copy,
            counts: if first {
                Counts { seen: 0, sealed: 2, verified: 12, deleted: 140, kept: 0, skipped: 1, failed: 0 }
            } else {
                Counts { seen: 0, sealed: 0, verified: 3, deleted: 41, kept: 0, skipped: 0, failed: 0 }
            },
            jmap: "ok".to_string(),
            next_delete_at: Some(now + 3_600),
            oldest_unverified_age: None,
            backlog_done: true,
            backlog_total: if first { 4_812 } else { 0 },
            last_verified_at: Some(now.saturating_sub(if first { 120 } else { 5_400 })),
            last_error: None,
        });
    }
    let anna = people.first().and_then(azworkspace_core::admin_model::Person::address).map(|address| mailbox_id(&address)).unwrap_or_default();
    let events = [
        Event::new(now.saturating_sub(90_000), &anna, Step::Deleted).email("e0").hash("5c0d9e71"),
        Event::new(now.saturating_sub(200), &anna, Step::Seen).email("e1").hash("b07e55d2"),
        Event::new(now.saturating_sub(199), &anna, Step::Sealed).email("e1").hash("b07e55d2").object("n1"),
        Event::new(now.saturating_sub(190), &anna, Step::Verified).email("e2").hash("9f3a1c04"),
        Event::new(now.saturating_sub(120), &anna, Step::Verified).email("e1").hash("b07e55d2"),
    ];
    let upload = serde_json::json!({
        "version": 1, "updated": now, "started": now.saturating_sub(7_200), "pid": 4243, "state": "running", "waiting": null,
        "drive": "team-drive", "pending_files": 2, "pending_bytes": 180_000, "oldest_pending_age": 40, "acked": 308,
        "failed_files": 0, "unreachable_since": null, "last_error": null
    });
    let runs = |status: String| Service { runs: Seen::Known(Runs::Yes), status: Seen::Known(status) };
    Services {
        reads: runs(serde_json::to_string(&status).unwrap_or_default()),
        sends: runs(upload.to_string()),
        record: Seen::Known(events.iter().map(|event| serde_json::to_string(event).unwrap_or_default() + "\n").collect()),
        now: Seen::Known(now),
        version: Seen::Known("azdrive 0.2.0".into()),
    }
}

/// A server that shows one host key and answers the few scripts that a sample run still sends. Its orders go through [`SampleDoor`].
#[derive(Clone, Debug, Default)]
pub(crate) struct SampleSsh {
    /// What the server says about the look at a relay.
    relay: crate::ws_mail_fakes::RelaySample,
}

impl SampleSsh {
    /// A sample server that says `relay` about the look at a relay.
    pub(crate) fn with_relay(relay: crate::ws_mail_fakes::RelaySample) -> SampleSsh {
        SampleSsh { relay }
    }
}

/// What the look at the host prints on the sample server: a Debian machine with an x86-64 CPU, reached as root.
const SAMPLE_PROBE: &str = "KERNEL=Linux\nARCH=x86_64\nOS=Debian GNU/Linux 12\nRAM_KB=2035000\nDISK_KB=31457280\nIPV4=203.0.113.7\nPRIVILEGE=root\nSYSTEMD=1\nPACKAGES=apt-get\nLISTEN=0.0.0.0:22 users:((\"sshd\",pid=1,fd=3))\nINSTALLED=\nSERVICE=inactive\nOPENSSH=OpenSSH_9.2p1\n";

impl SshTransport for SampleSsh {
    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey> {
        Ok(HostKey {
            line: format!("[{host}]:{port} ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIK3Fq9vL2mN8xP1rT5wZ7cB4hJ6dY0sA9Xc2uE1vW5nM"),
            algorithm: "ssh-ed25519".to_string(),
            fingerprint: SAMPLE_FINGERPRINT.to_string(),
        })
    }

    fn run(&self, target: &Target, script: &str, _timeout: Duration) -> Outcome<azworkspace_core::ssh::Output> {
        let said = |stdout: String| Ok(azworkspace_core::ssh::Output { stdout, ..azworkspace_core::ssh::Output::default() });
        if script.contains("AZPROBE") {
            return crate::ws_mail_fakes::relay_look_answer(self.relay, script).map_or_else(|| Err(Words::new("azworkspace-ssh-unreachable").arg("host", &target.host)), said);
        }
        if script.contains("echo 'PRIVILEGE=root'") {
            // the look at a server that takes no orders yet
            return said(SAMPLE_PROBE.to_string());
        }
        if script.contains("AZ-SIGNED-IN=1") {
            // the sign-in test of a new key
            return Ok(azworkspace_core::ssh::Output { stdout: "AZ-SIGNED-IN=1\n".to_string(), let_in: azworkspace_core::ssh::LetIn::OnlyKey, ..azworkspace_core::ssh::Output::default() });
        }
        Err(Words::new("azworkspace-ssh-unreachable").arg("host", &target.host))
    }

    fn start(&self, target: &Target, command: Command, _input: Zeroizing<Vec<u8>>, _timeout: Duration) -> Reached<Words> {
        let printed = match command.door() {
            SshDoor::LetKeyIn(_) => "added\n",
            SshDoor::TakeKeyOut => "removed\n",
            // the orders of a sample run go through `SampleDoor`
            SshDoor::Machine | SshDoor::Place | SshDoor::Claim | SshDoor::Order | SshDoor::IsThere | SshDoor::Fixed(_) => {
                return Reached::NotStarted(Words::new("azworkspace-ssh-unreachable").arg("host", &target.host));
            }
        };
        Reached::Ran { code: 0, printed: printed.as_bytes().to_vec() }
    }
}

/// A server that cannot be reached: it shows no key and runs nothing.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct UnreachableSsh;

#[cfg(test)]
impl SshTransport for UnreachableSsh {
    fn scan_host_key(&self, host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable").arg("host", host))
    }

    fn run(&self, target: &Target, _script: &str, _timeout: Duration) -> Outcome<azworkspace_core::ssh::Output> {
        Err(Words::new("azworkspace-ssh-unreachable").arg("host", &target.host))
    }
}

/// Every port answers (or none does).
#[derive(Clone, Copy, Debug)]
pub(crate) struct SampleReach(pub(crate) bool);

impl Reach for SampleReach {
    fn can_connect(&self, _host: &str, _port: u16) -> bool {
        self.0
    }
}

/// A keyring in the memory of this process: what a sample run and the scenarios keep a token in.
/// Nothing is written anywhere and the next run starts empty. `Debug` shows the names, never a text.
#[derive(Default)]
pub(crate) struct SampleKeyring {
    entries: Mutex<std::collections::BTreeMap<String, String>>,
}

impl SampleKeyring {
    /// The names of the entries, in order (never a text).
    pub(crate) fn names(&self) -> Vec<String> {
        self.entries.lock().map(|e| e.keys().cloned().collect()).unwrap_or_default()
    }
}

impl std::fmt::Debug for SampleKeyring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SampleKeyring").field("entries", &self.names()).finish()
    }
}

impl KeyringStore for SampleKeyring {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        Ok(self.entries.lock().map_err(|_| KeyringError::Failed("poisoned".to_string()))?.get(key).cloned())
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        self.entries.lock().map_err(|_| KeyringError::Failed("poisoned".to_string()))?.insert(key.to_string(), secret.to_string());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.entries.lock().map_err(|_| KeyringError::Failed("poisoned".to_string()))?.remove(key);
        Ok(())
    }

    fn protection(&self) -> Protection {
        Protection::Memory
    }
}

/// A signer with a fixed answer, or one that cannot be reached.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SampleSigner {
    pub(crate) works: bool,
}

impl UrlSigner for SampleSigner {
    fn sign(&self, query: &str) -> Outcome<Vec<Signed>> {
        if self.works {
            // not a real signature: the length of the query stands in for one
            Ok(vec![Signed { algorithm: "rsa-sha256".to_string(), signature: format!("c2FtcGxlLXNpZ25hdHVyZS17{}fQ==", query.len()), key: "_dcpubkeyv1".to_string() }])
        } else {
            Err(Words::new("azworkspace-dc-signer-unreachable"))
        }
    }
}

/// The servers of a sample run, as the program for orders sees them: a website, mail and a database that everybody can reach, until somebody locks the
/// server down.
pub(crate) struct SampleDoor {
    mail: SampleMail,
    /// What is open on the servers that are locked down, by their hosts.
    open: Mutex<BTreeMap<String, BTreeSet<Port>>>,
    mailboxes: SampleMailboxes,
    /// Every list of relays that a mail server got, and the keys in it.
    relays: Mutex<Vec<Vec<(RelayEntry, Secret)>>>,
    /// What the servers say about the copy of the mail to the drive.
    sync: SyncSample,
    /// The addresses whose deleting was stopped.
    stopped: Mutex<BTreeSet<String>>,
    /// Every order about the drive, its rules and its key.
    drive_orders: Mutex<Vec<Order>>,
    /// What the servers answer when they are told where the drive is.
    no_drive: Mutex<Option<Words>>,
    timer: Mutex<SampleTimer>,
    /// What the servers say about outgoing port 25.
    port25: Port25Sample,
    /// Every order for the graphs, the reputation and port 25.
    watched: Mutex<Vec<watch::Order>>,
    /// The changes of the SSH keys, for example `let in` and the public line, and the key file or the name in the key store that signed in for it.
    ssh_keys: Mutex<Vec<(&'static str, String, String)>>,
    /// What every server answers instead.
    refuses: Option<Words>,
}

impl Default for SampleDoor {
    fn default() -> SampleDoor {
        SampleDoor {
            mail: mail_with(sample_certificate()),
            open: Mutex::default(),
            mailboxes: SampleMailboxes::default(),
            relays: Mutex::default(),
            ssh_keys: Mutex::default(),
            sync: SyncSample::default(),
            stopped: Mutex::default(),
            drive_orders: Mutex::default(),
            no_drive: Mutex::default(),
            timer: Mutex::default(),
            port25: Port25Sample::default(),
            watched: Mutex::default(),
            refuses: None,
        }
    }
}

/// What a server says that takes orders only of this computer.
fn sample_met() -> Met {
    use azworkspace_core::server_orders::{
        signers::{Entry, Keys, LastOrder, PublicKey, Role, Signers},
        Disk,
    };
    let Ok((public, _)) = azul_crypto::sig::sig_keygen(azul_crypto::sig::default_suite(false), &mut azul_crypto::rng::OsRng) else { return Met::Not };
    let entry = Entry { name: "Anna, laptop".into(), role: Role::Owner, key: PublicKey::of(&public) };
    let own = entry.key.print();
    Keys::try_from(vec![entry]).map_or(Met::Not, |keys| Met::Said(Says { signers: Signers::new(keys, own, LastOrder::None), program: Has::Newest, disk: Disk::AsBefore }))
}

/// A certificate that is valid for 61 days, also half a day from now.
fn sample_certificate() -> Certificate {
    let now = i64::try_from(azul_appkit::update::unix_now()).unwrap_or(i64::MAX);
    Certificate::Authority { ends: iso_from_unix(now.saturating_add(61 * 86_400 + 43_200)).as_str().into() }
}

/// A mail server of the version before, with this certificate.
pub(crate) fn mail_with(certificate: Certificate) -> SampleMail {
    let mail = SampleMail::running(OLD, CASE_CONNECT);
    mail.change(|stand| stand.certificate = Seen::Known(certificate));
    mail
}

/// The timer that writes the numbers of a sample server down.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum SampleTimer {
    #[default]
    Off,
    /// `page` is what it wrote so far, as `azdrive monitor dump` prints it.
    On { page: String },
}

impl SampleDoor {
    /// Servers with this mail server.
    pub(crate) fn with_mail(mail: SampleMail) -> SampleDoor {
        SampleDoor { mail, ..SampleDoor::default() }
    }

    /// Their mail server.
    pub(crate) fn mail_server(&self) -> &SampleMail {
        &self.mail
    }

    /// Servers whose timer wrote this down.
    #[cfg(test)]
    pub(crate) fn with_timer(page: String) -> SampleDoor {
        SampleDoor { timer: Mutex::new(SampleTimer::On { page }), ..SampleDoor::default() }
    }

    #[cfg(test)]
    pub(crate) fn timer(&self) -> SampleTimer {
        self.timer.lock().expect("the timer").clone()
    }

    /// Servers that say `port25` about outgoing port 25.
    pub(crate) fn with_port25(port25: Port25Sample) -> SampleDoor {
        SampleDoor { port25, ..SampleDoor::default() }
    }

    #[cfg(test)]
    pub(crate) fn watched(&self) -> Vec<watch::Order> {
        self.watched.lock().expect("the orders").clone()
    }

    /// Servers that say `sync` about the copy of the mail to the drive.
    pub(crate) fn with_sync(sync: SyncSample) -> SampleDoor {
        SampleDoor { sync, ..SampleDoor::default() }
    }

    /// What the servers were told about the drive, its rules and its key.
    #[cfg(test)]
    pub(crate) fn drive_orders(&self) -> Vec<Order> {
        self.drive_orders.lock().expect("the orders").clone()
    }

    /// The servers do not take the drive any more, or take it again.
    #[cfg(test)]
    pub(crate) fn refuse_drive(&self, words: Option<Words>) {
        *self.no_drive.lock().expect("the refusal") = words;
    }

    fn note(&self, order: Order) {
        self.drive_orders.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(order);
    }

    fn note_ssh(&self, at: &Place, what: &'static str, line: &str) -> Came<()> {
        self.ssh_keys.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push((what, line.to_string(), at.target.key_path.display().to_string()));
        self.said(at, ())
    }

    #[cfg(test)]
    pub(crate) fn ssh_keys(&self) -> Vec<(&'static str, String, String)> {
        self.ssh_keys.lock().expect("the orders").clone()
    }

    /// An order that leaves the lock as it was.
    fn said<T>(&self, at: &Place, answer: T) -> Came<T> {
        let lock = match at.orders {
            TakesOrders::Yes { lock, .. } => lock,
            TakesOrders::NotYet => Lock::Open,
        };
        self.came(at, lock, answer)
    }

    #[cfg(test)]
    pub(crate) fn refusing(words: Words) -> SampleDoor {
        SampleDoor { refuses: Some(words), ..SampleDoor::default() }
    }

    #[cfg(test)]
    pub(crate) fn relays_given(&self) -> Vec<Vec<(RelayEntry, Secret)>> {
        self.relays.lock().expect("the lists of relays").clone()
    }

    fn held(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, BTreeSet<Port>>> {
        self.open.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn came<T>(&self, at: &Place, lock: Lock, answer: T) -> Came<T> {
        let last = match at.orders {
            TakesOrders::NotYet => Number::new(1),
            TakesOrders::Yes { known, .. } => known.last.next().unwrap_or(known.last),
        };
        let opens = match at.orders {
            TakesOrders::NotYet => KeyOpens::Shell,
            TakesOrders::Yes { opens, .. } => opens,
        };
        let orders = TakesOrders::Yes { known: Known { server: ServerId([7; 32]), last, changed: Number::NONE }, lock, opens };
        match &self.refuses {
            Some(words) => Came { orders: at.orders, met: Met::Not, result: Err(words.clone()) },
            None => Came { orders, met: Met::Not, result: Ok(answer) },
        }
    }
}

impl Door for SampleDoor {
    fn look(&self, at: &Place) -> Came<Stands> {
        let Came { orders, met, result } = self.around(at);
        Came { orders, met, result: result.map(|around| Stands { around, program: ProgramThere::Newest }) }
    }

    fn mail(&self, at: &Place, order: program::Order, _file: &[u8]) -> Came<program::Done> {
        self.said(at, self.mail.give(&order)).flat()
    }

    fn around(&self, at: &Place) -> Came<Around> {
        let tcp = |number: u16, program: &str| Listener { port: Port { protocol: Protocol::Tcp, number }, program: Seen::Known(program.to_string()) };
        let open = self.held().get(&at.target.host).cloned();
        let (firewall, sign_in, updates, lock) = match open {
            Some(open) => (Firewall::On { open }, SignIn::KeyOnly, Updates::On, Lock::Down { at: 1_800_000_000 }),
            None => (Firewall::None, SignIn::Password, Updates::Off, Lock::Open),
        };
        let around = Around {
            listens: Seen::Known(match self.mail.program() {
                Program::None => vec![tcp(at.target.port, "sshd"), tcp(5432, "postgres")],
                Program::Is(_) | Program::Other | Program::NotKnown => {
                    vec![tcp(at.target.port, "sshd"), tcp(25, "stalwart"), tcp(443, "azproxy"), tcp(465, "stalwart"), tcp(993, "stalwart"), tcp(5432, "postgres")]
                }
            }),
            sign_in: Seen::Known(sign_in),
            firewall,
            others: Seen::Known(BTreeSet::new()),
            updates: Seen::Known(updates),
            restart: Seen::Known(Restart::Needed),
        };
        self.came(at, lock, around)
    }

    fn lock(&self, at: &Place, mut open: BTreeSet<Port>) -> Came<Down> {
        open.insert(Port { protocol: Protocol::Tcp, number: at.target.port });
        if self.refuses.is_none() {
            self.held().insert(at.target.host.clone(), open.clone());
        }
        self.came(at, Lock::Down { at: 1_800_000_000 }, Down { open, updates: Ok(()) })
    }

    fn open(&self, at: &Place, ports: &BTreeSet<Port>) -> Came<Opened> {
        let (lock, answer) = match self.held().get_mut(&at.target.host) {
            Some(open) => {
                open.extend(ports);
                (Lock::Down { at: 1_800_000_000 }, Opened::Tried(Tried { open: ports.clone(), silent: BTreeSet::new(), others: Seen::Known(BTreeSet::new()), rest: Ok(()) }))
            }
            None => (Lock::Open, Opened::NotLockedDown),
        };
        self.came(at, lock, answer)
    }

    fn password(&self, at: &Place, address: &str, asked: Asked) -> Came<Got> {
        let lock = match self.held().get(&at.target.host) {
            Some(_) => Lock::Down { at: 1_800_000_000 },
            None => Lock::Open,
        };
        match &self.refuses {
            Some(words) => Came { orders: at.orders, met: Met::Not, result: Err(words.clone()) },
            None => self.came(at, lock, self.mailboxes.give(address, asked)).flat(),
        }
    }

    fn try_mailbox(&self, at: &Place, address: &str, _password: &Secret) -> Came<TestMail> {
        self.said(at, TestMail { address: address.to_string(), tried: azworkspace_core::test_mail::Tried::Arrived { seconds: 2 } })
    }

    fn relays(&self, at: &Place, relays: &[Active<'_>]) -> Came<OldRelays> {
        let lock = match at.orders {
            TakesOrders::Yes { lock, .. } => lock,
            TakesOrders::NotYet => Lock::Open,
        };
        if self.refuses.is_none() {
            let list = relays.iter().map(|relay| (relay.entry.clone(), relay.secret.clone())).collect();
            self.relays.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(list);
        }
        self.came(at, lock, OldRelays::Gone)
    }

    fn take_out(&self, at: &Place, seen: &Signers, key: Digest) -> Came<Signers> {
        let lock = match at.orders {
            TakesOrders::Yes { lock, .. } => lock,
            TakesOrders::NotYet => Lock::Open,
        };
        let after = seen.without(&[key]).map_err(|_| Words::new("azworkspace-orders-refused").arg("host", at.target.host.as_str()).arg("reason", "no owner"));
        self.came(at, lock, after).flat()
    }

    fn let_key_in(&self, at: &Place, line: &str, _own: &str) -> Came<()> {
        self.note_ssh(at, "let in", line)
    }

    fn opened_by(&self, at: &Place, line: &str) -> Came<()> {
        self.note_ssh(at, "opened by", line)
    }

    fn take_key_out(&self, at: &Place, old: &str, _own: &str) -> Came<()> {
        self.note_ssh(at, "take out", old)
    }

    fn key_opens(&self, at: &Place, opens: Opens) -> Came<()> {
        let what = match opens {
            Opens::Shell => "opens a shell",
            Opens::OnlyOrders => "opens only orders",
        };
        let came = self.note_ssh(at, what, &at.own);
        match &came.result {
            Ok(()) => Came { orders: with_opens(came.orders, opens.into()), ..came },
            Err(_) => came,
        }
    }

    fn new_key(&self) -> Outcome<()> {
        self.refuses.clone().map_or(Ok(()), Err)
    }

    fn meet(&self, at: &Place) -> Came<()> {
        let came = self.said(at, ());
        let met = match &came.result {
            Ok(()) => sample_met(),
            Err(_) => Met::Not,
        };
        Came { met, ..came }
    }

    fn look_drive(&self, at: &Place) -> Came<Looked> {
        self.note(Order::Look);
        let stopped: Vec<String> = self.stopped.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().cloned().collect();
        self.said(
            at,
            match self.sync {
                SyncSample::Running => Looked::There(Box::new(sample_sync(azul_appkit::update::unix_now(), &stopped))),
                SyncSample::Missing => Looked::NoProgram,
            },
        )
    }

    fn bring_drive(&self, at: &Place, binary: &ServerBinary, _http: &dyn Transport) -> Came<Brought> {
        // nothing is fetched in a sample run, so the text of the hash stands for the program
        let bring = binary.number().map(|version| Order::Bring { version, sha384: Digest::of(binary.sha256.as_bytes()), bytes: binary.size });
        let brought = bring.map(|order| {
            self.note(order);
            Brought::New
        });
        self.said(at, brought).flat()
    }

    fn show_sender(&self, at: &Place) -> Came<Base64> {
        self.note(Order::ShowSender);
        self.said(at, Base64::try_from("AzlinSampleServerKey".to_string()).map_err(|_| Words::new("azworkspace-orders-refused"))).flat()
    }

    fn set_drive(&self, at: &Place, drive: &Drive) -> Came<Copying> {
        self.note(Order::SetDrive { drive: drive.clone() });
        let refused = self.no_drive.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        self.said(at, refused.map_or(Ok(Copying::WaitsForKey), Err)).flat()
    }

    fn set_rules(&self, at: &Place, rules: &Rules) -> Came<()> {
        self.note(Order::SetRules { rules: rules.clone() });
        self.said(at, ())
    }

    /// A server whose number ends with `dead` stands for one that the storage does not let in.
    fn give_key(&self, at: &Place, key: &Key) -> Came<()> {
        self.note(Order::GiveKey { key: key.clone() });
        let kept = if key.member.as_str().ends_with("dead") { Err(Words::new("azworkspace-drive-key-denied")) } else { Ok(()) };
        self.said(at, kept).flat()
    }

    fn take_key(&self, at: &Place) -> Came<()> {
        self.note(Order::TakeKey);
        self.said(at, ())
    }

    fn deleting(&self, at: &Place, address: &str, deleting: Deleting) -> Came<()> {
        let mut stopped = self.stopped.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // drop: whether the address was in the list before changes no answer
        let _ = match deleting {
            Deleting::Stops => stopped.insert(address.to_string()),
            Deleting::GoesOn => stopped.remove(address),
        };
        self.said(at, ())
    }

    fn bring_back(&self, at: &Place, _address: &str, copies: &mut dyn Copies, told: &mut dyn FnMut(Back, u64) -> GoOn) -> Came<Back> {
        let mut back = Back::default();
        let result = loop {
            match copies.next_batch() {
                Ok(Some(batch)) => back.restored += batch.messages,
                Ok(None) => break Ok(back),
                Err(words) => break Err(words),
            }
            match told(back, copies.total()) {
                GoOn::Yes => {}
                GoOn::Stop => break Ok(back),
            }
        };
        self.said(at, result).flat()
    }

    fn watch(&self, at: &Place, order: watch::Order) -> Came<watch::Done> {
        self.watched.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(order.clone());
        let away = || Words::new("azworkspace-ssh-unreachable").arg("host", at.target.host.as_str());
        let mut timer = self.timer.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let was = timer.clone();
        let done = match (order, was) {
            (watch::Order::Look { server: _ }, _) => {
                let up = watch::Measured { name: "server.uptime.seconds".to_string(), labels: BTreeMap::new(), kind: azworkspace_core::metrics::Kind::Gauge, value: 86_400.0 };
                watch::Done::Looked(vec![up])
            }
            (watch::Order::LookMail { host: _ }, _) => watch::Done::Mail(watch::Mail { waiting: Seen::Known(0), certificate_ends: Seen::NotKnown, now: Seen::NotKnown }),
            (watch::Order::LookReputation { names, domain: _ }, _) => match reputation(&at.target.host, &names) {
                Some(found) => watch::Done::Reputation(found),
                None => return self.said(at, Err(away())).flat(),
            },
            (watch::Order::Knock { hosts }, _) => match knocked(self.port25, hosts.len()) {
                Some(knocked) => watch::Done::Knocked(knocked),
                None => return self.said(at, Err(away())).flat(),
            },
            (watch::Order::History { since: _ }, SampleTimer::Off) => watch::Done::History(watch::History::NoTimer),
            (watch::Order::History { since: _ }, SampleTimer::On { page }) => watch::Done::History(watch::History::Page(page)),
            (watch::Order::Timer, SampleTimer::Off) => watch::Done::Timer(watch::Timer::NoTimer),
            (watch::Order::Timer, SampleTimer::On { .. }) => watch::Done::Timer(watch::Timer::Alive { newest: azul_appkit::update::unix_now() }),
            (watch::Order::SetTimer, SampleTimer::Off) => {
                *timer = SampleTimer::On { page: String::new() };
                watch::Done::TimerSet
            }
            (watch::Order::SetTimer, SampleTimer::On { .. }) => watch::Done::TimerSet,
        };
        self.said(at, done)
    }
}

#[cfg(test)]
#[path = "ws_fakes_test.rs"]
mod ws_fakes_test;
