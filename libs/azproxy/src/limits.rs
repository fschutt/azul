//! The caps of azproxy, in one place. A number over its cap is refused with a sentence that names the
//! setting which raises it; nothing here crashes the program. `azproxy help` prints [`Limits::describe`],
//! so the numbers are written once. The caps of the `.sdt` container (its size, its entries, its paths) are
//! `azlin-sdt`'s and are set the same way.

use azdrive_cli::tools::exit::Failure;
use azlin_sdt::Limits as SdtLimits;

/// The caps of one program run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The bytes of a request head (the request line and the headers).
    pub header_bytes: usize,
    /// The connections that are open at the same moment. One more is answered with 503 and closed.
    pub connections: usize,
    /// The requests at the same moment that need a thread of their own: for the app, a file from the disk, a body. One more is answered with 503.
    pub requests: usize,
    /// The requests answered at the same moment for one address (an IPv4 address, or an IPv6 /64). One more is answered with 503 and closed.
    pub per_address: usize,
    /// The bodies of requests that one address may be sending at the same moment; 0: an eighth of `requests`. One more is answered with 503.
    pub bodies_per_address: usize,
    /// The seconds a client has to send the head of a request, and the longest pause in its body.
    pub read_seconds: u64,
    /// The seconds a connection stays open for the next request.
    pub keep_alive_seconds: u64,
    /// The seconds a client has to take the next piece of a response.
    pub write_seconds: u64,
    /// The seconds between two looks at the place.
    pub poll_seconds: u64,
    /// The most seconds between two looks while the place cannot be reached: the wait doubles with each failure
    /// up to this.
    pub backoff_seconds: u64,
    /// Refuse a file whose version is older than the live one (and one with the live version and other content).
    pub refuse_older: bool,
    /// The decoded versions kept on disk, the live one included.
    pub versions_kept: usize,
    /// The bytes of a certificate chain file (PEM text).
    pub chain_bytes: usize,
    /// The certificates of a chain.
    pub chain_certs: usize,
    /// The bytes of a private key file (PEM text).
    pub key_bytes: usize,
    /// The days before a certificate runs out at which a new one is looked for.
    pub renew_days: u64,
    /// The most sites one proxy serves. Each has its own follower, versions and certificate.
    pub sites: usize,
    /// Follow a link whose host is on this computer or on a private network (a test bed). Off: such a link is refused when its name
    /// resolves, whatever the name says.
    pub link_private: bool,
    /// The days a signed record is valid after the owner issued it, when the record names no end of its own. An older record is
    /// refused with `record-expired`, so a record that was kept for a long time cannot be played later.
    pub record_days: u64,
    /// The memory in MiB that the proxy may use to hold what it serves from memory (the table of the files and the bodies
    /// that are kept ready), for all sites together. Each site has the same share of it (see [`Limits::site_memory_bytes`]), so
    /// the shares never add up to more than this.
    pub memory_mb: u64,
    /// The memory in MiB kept free for traffic surges and unpinned sites; pinned sites share the rest of `memory_mb`
    /// (see [`Limits::pin_budget_bytes`]).
    pub surge_headroom_mb: u64,
    /// The MiB of the disk that stay free when something comes with a deploy key ([`crate::deploykey::room`]); 0 does not look.
    pub free_disk_mb: u64,
    /// The caps of the container.
    pub sdt: SdtLimits,
}

/// What stays free on the disk by default: room for the largest version there is (2 GiB unpacked), and as much again for everything else.
pub const DEFAULT_FREE_DISK_MB: u64 = 4096;

/// The default surge headroom in MiB (applied when `memory_mb >= 512`, or when set explicitly to a value below `memory_mb`).
pub const DEFAULT_SURGE_HEADROOM_MB: u64 = 256;
/// The memory threshold in MiB above which [`DEFAULT_SURGE_HEADROOM_MB`] is reserved automatically.
pub const SURGE_HEADROOM_MIN_MEMORY_MB: u64 = 512;

/// The connections that are open at the same moment by default. One that waits costs a file and its buffers, and no thread.
pub const DEFAULT_CONNECTIONS: usize = 10_000;
/// The most that the settings allow: they fit into the files of the unit ([`UNIT_OPEN_FILES`]) with two more for each request that waits for an
/// app or a disk.
pub const MOST_CONNECTIONS: usize = 50_000;
/// The requests at the same moment that need a thread, by default. The value is a number to start from: a thread and a file for each, so a
/// small server holds some thousands, and an operator who sees 503s raises it.
pub const DEFAULT_REQUESTS: usize = 1024;
/// The connections of one address by default: the most `per-address` can be, so no address is held below the cap of all connections. An
/// office or a mobile carrier shares one address among thousands of visitors, so a cap per address stays an operator's choice.
pub const DEFAULT_PER_ADDRESS: usize = MOST_CONNECTIONS;

impl Default for Limits {
    fn default() -> Limits {
        Limits { header_bytes: 8 * 1024, connections: DEFAULT_CONNECTIONS, requests: DEFAULT_REQUESTS, per_address: DEFAULT_PER_ADDRESS, bodies_per_address: 0, read_seconds: 10, keep_alive_seconds: 60, write_seconds: 30, poll_seconds: 60, backoff_seconds: 900, refuse_older: true, versions_kept: 3, chain_bytes: 64 * 1024, chain_certs: 8, key_bytes: 8 * 1024, renew_days: 0, sites: 16, memory_mb: 2048, surge_headroom_mb: DEFAULT_SURGE_HEADROOM_MB, link_private: false, record_days: 30, free_disk_mb: DEFAULT_FREE_DISK_MB, sdt: SdtLimits::default() }
    }
}

/// One setting of azproxy: its name, what it caps, and the least and the most it can be set to.
pub struct Setting {
    pub name: &'static str,
    pub what: &'static str,
    pub least: u64,
    pub most: u64,
}

/// The settings of azproxy itself, in the order the help prints them.
pub static SETTINGS: [Setting; 22] = [
    Setting { name: "header-bytes", what: "the size of a request head", least: 1024, most: 65_536 },
    Setting { name: "connections", what: "visitors who are connected at the same moment, most of them waiting between two pages; one more gets a 503 that names this setting", least: 1, most: MOST_CONNECTIONS as u64 },
    Setting { name: "busy-requests", what: "requests at the same moment that an app, a disk or a body keeps waiting; one more gets a 503 that names this setting", least: 1, most: 4096 },
    Setting { name: "per-address", what: "the same for one address (an IPv6 address counts by its /64); the default, the highest value, lets one address use every place, because offices and mobile carriers share one address", least: 1, most: MOST_CONNECTIONS as u64 },
    Setting { name: "bodies-each", what: "forms and uploads that one address may be sending at the same moment, however many it may have open; one more gets a 503 that names this setting; 0, the default, is an eighth of what keeps the server busy; the app of a site takes fewer, and the 503 of the app runner names the settings for that", least: 0, most: 4096 },
    Setting { name: "read-seconds", what: "time a client has to send the head of a request, and the longest pause in the body behind it, for an app on another server too; a body comes with 8 KiB a second at least", least: 1, most: 300 },
    Setting { name: "keep-alive-seconds", what: "time a visitor stays connected after an answer; less while most places are taken", least: 1, most: 3600 },
    Setting { name: "write-seconds", what: "time a client has to take the next piece of a response", least: 1, most: 3600 },
    Setting { name: "poll-seconds", what: "time between two looks at the place", least: 5, most: 86_400 },
    Setting { name: "backoff-seconds", what: "longest wait between two looks while the place is out of reach", least: 5, most: 86_400 },
    Setting { name: "refuse-older", what: "1 refuses a file older than the live version, 0 serves what the place gives", least: 0, most: 1 },
    Setting { name: "versions-kept", what: "decoded versions kept on disk", least: 1, most: 100 },
    Setting { name: "chain-bytes", what: "the size of a certificate chain file", least: 1024, most: 1_048_576 },
    Setting { name: "chain-certs", what: "certificates in a chain", least: 1, most: 32 },
    Setting { name: "key-bytes", what: "the size of a private key file", least: 256, most: 65_536 },
    Setting { name: "renew-days", what: "days before expiry at which a new certificate is looked for (by ACME two thirds of its lifetime at most); 0, the default, is the time the authority suggests or, when it names none, a third of the lifetime of the certificate", least: 0, most: 90 },
    Setting { name: "sites", what: "hosts one proxy serves, each its own site with its own follower, versions and certificate", least: 1, most: 256 },
    Setting { name: "memory-mb", what: "MiB held in memory for the pages of all hosts together (the table of the files and the bodies kept ready); each host has the same share", least: 16, most: 65_536 },
    Setting { name: "surge-headroom-mb", what: "MiB kept free for traffic surges; pinned hosts share the rest of the memory pool (applied by default from 512 MiB up)", least: 0, most: 65_536 },
    Setting { name: "link-private", what: "1 follows a link whose host is on this computer or on a private network (a test bed), 0 refuses it when the name resolves", least: 0, most: 1 },
    Setting { name: "record-days", what: "days a signed record is valid after the owner issued it; an older one is refused and signed again", least: 1, most: 366 },
    Setting { name: "free-disk-mb", what: "MiB of the disk that uploads with a deploy key leave free; the owner's own uploads may use them; 0 turns the look off", least: 0, most: 1_048_576 },
];

/// The least memory a site has: the share of one site may not be less than this many bytes. A site whose index is
/// bigger than its share is refused with the setting that raises it. (An estimate: the index of a page of about 4,000
/// files is some hundreds of KiB.)
pub const MIN_SITE_MEMORY_BYTES: u64 = 1024 * 1024;

/// The files the unit lets the proxy open (`LimitNOFILE`): the most connections the settings allow, and the files of the sites, the
/// listeners and the logs, with room to spare.
pub const UNIT_OPEN_FILES: u64 = 65_536;
/// The files a proxy needs besides one for each connection: the listeners, the folders and files that are read for a request, the
/// state files and the log. An estimate that was reasoned, not measured.
pub const FILE_HEADROOM: u64 = 256;

/// The soft limit of open files in the text of `/proc/self/limits`, `None` for a text that has no such line or "unlimited".
#[must_use]
pub fn open_files_in(limits_text: &str) -> Option<u64> {
    let line = limits_text.lines().find(|line| line.starts_with("Max open files"))?;
    line.strip_prefix("Max open files")?.split_whitespace().next()?.parse().ok()
}

/// The soft limit of open files of this process, where the system tells (Linux: `/proc/self/limits`).
#[must_use]
pub fn open_files_limit() -> Option<u64> {
    open_files_in(&std::fs::read_to_string("/proc/self/limits").ok()?)
}

/// `seconds` made 80 to 120 percent of itself, by `seed`, and at least 1 second.
#[must_use]
pub fn spread(seconds: u64, seed: u64) -> u64 {
    let mut mixed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    mixed ^= mixed >> 31;
    (seconds.saturating_mul(80 + mixed % 41) / 100).max(1)
}

/// A seed for [`spread`]: the bytes of a path (the folder of a proxy or of a site, which differs from one proxy to the next) and a count
/// of the looks made so far.
#[must_use]
pub fn seed_of(path: &std::path::Path, round: u64) -> u64 {
    let mut seed = 0xCBF2_9CE4_8422_2325u64;
    for byte in path.as_os_str().as_encoded_bytes() {
        seed = (seed ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01B3);
    }
    seed ^ round.wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

impl Limits {
    /// Sets one cap by its name from text. The names of azproxy are [`SETTINGS`]; every other name is the
    /// file's (`container-bytes`, `entries`, `path-bytes`, `entry-bytes`, `unpacked-bytes`, `ratio`, `meta-bytes`), which
    /// take digits or digits with `k`, `m`, `g`.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for an unknown name, a value that is no number, or one outside the range
    /// that is written in the help.
    pub fn set(&mut self, name: &str, value: &str) -> Result<(), Failure> {
        let Some(setting) = SETTINGS.iter().find(|setting| setting.name == name) else {
            return self.sdt.set(name, value).map_err(|error| Failure::usage(format!("--limit {name}={value}: {error}")));
        };
        let number: u64 = value.parse().map_err(|_| Failure::usage(format!("--limit {name}={value}: the value is a number of digits")))?;
        if number < setting.least || number > setting.most {
            return Err(Failure::usage(format!("--limit {name}={value}: {name} is from {} to {}", setting.least, setting.most)));
        }
        let wide = usize::try_from(number).unwrap_or(usize::MAX);
        match name {
            "header-bytes" => self.header_bytes = wide,
            "connections" => self.connections = wide,
            "busy-requests" => self.requests = wide,
            "per-address" => self.per_address = wide,
            "bodies-each" => self.bodies_per_address = wide,
            "read-seconds" => self.read_seconds = number,
            "keep-alive-seconds" => self.keep_alive_seconds = number,
            "write-seconds" => self.write_seconds = number,
            "poll-seconds" => self.poll_seconds = number,
            "backoff-seconds" => self.backoff_seconds = number,
            "refuse-older" => self.refuse_older = number == 1,
            "versions-kept" => self.versions_kept = wide,
            "chain-bytes" => self.chain_bytes = wide,
            "chain-certs" => self.chain_certs = wide,
            "key-bytes" => self.key_bytes = wide,
            "sites" => self.sites = wide,
            "memory-mb" => self.memory_mb = number,
            "surge-headroom-mb" => self.surge_headroom_mb = number,
            "link-private" => self.link_private = number == 1,
            "record-days" => self.record_days = number,
            "free-disk-mb" => self.free_disk_mb = number,
            _ => self.renew_days = number,
        }
        Ok(())
    }

    /// Sets every `NAME=VALUE` of the `--limit` flags.
    ///
    /// # Errors
    ///
    /// As [`Limits::set`], and a usage failure for a word with no `=`.
    pub fn set_all(&mut self, words: &[&str]) -> Result<(), Failure> {
        for word in words {
            let (name, value) = word.split_once('=').ok_or_else(|| Failure::usage(format!("--limit {word}: write NAME=VALUE")))?;
            self.set(name, value)?;
        }
        self.check()
    }

    /// The seconds to wait after `failures` looks in a row that could not reach the place: `poll-seconds`, then twice that,
    /// doubling up to `backoff-seconds`; `poll-seconds` again after the first look that works.
    #[must_use]
    pub fn wait_seconds(&self, failures: u32) -> u64 {
        if failures == 0 {
            return self.poll_seconds;
        }
        let longest = self.backoff_seconds.max(self.poll_seconds);
        self.poll_seconds.saturating_mul(1u64 << (failures - 1).min(20)).min(longest)
    }

    /// [`Limits::wait_seconds`], spread by up to 20 percent either way by `seed` (see [`spread`]): proxies of one network that started
    /// together do not look at their place on the same second, and do not all reach a new version at the same moment.
    #[must_use]
    pub fn wait_spread(&self, failures: u32, seed: u64) -> u64 {
        spread(self.wait_seconds(failures), seed)
    }

    /// Whether one address may take every slot: `per_address` is not below the cap of all requests, which is how the default is.
    #[must_use]
    pub fn per_address_is_off(&self) -> bool {
        self.per_address >= self.connections
    }

    /// The bodies that one address may be sending at the same moment.
    #[must_use]
    pub fn bodies_of_one(&self) -> usize {
        if self.bodies_per_address == 0 { (self.requests / 8).max(1) } else { self.bodies_per_address }
    }

    /// The sentence of the 503 for one body more than that.
    #[must_use]
    pub fn bodies_sentence(&self) -> String {
        format!("too many uploads from your address: the server takes at most {} at the same moment from one address (its setting bodies-each); try again when one has ended", self.bodies_of_one())
    }

    /// The sentence of the 503 for one connection more than `connections`.
    #[must_use]
    pub fn connections_sentence(&self) -> String {
        format!("too many connections: the server holds at most {} at the same moment (its setting connections); try again", self.connections)
    }

    /// The sentence of the 503 for one request more than `requests`.
    #[must_use]
    pub fn requests_sentence(&self) -> String {
        format!("too many requests: the server works on at most {} at the same moment (its setting busy-requests); try again", self.requests)
    }

    /// The sentence of the 503 for one connection more than `per_address` from one address.
    #[must_use]
    pub fn per_address_sentence(&self) -> String {
        format!("too many connections from your address: the server holds at most {} for one address (its setting per-address); finish the ones that are open, then try again", self.per_address)
    }

    /// Lowers `connections` to what `open_files` (the soft limit of open files) can carry, and says so: each connection holds a file,
    /// and a count that the service cannot reach would be refused with `EMFILE` with no word of why. Gives the sentence when it lowered.
    pub fn cap_by_open_files(&mut self, open_files: u64) -> Option<String> {
        let room = usize::try_from(open_files.saturating_sub(FILE_HEADROOM)).unwrap_or(usize::MAX).max(1);
        (self.connections > room).then(|| {
            let was = self.connections;
            self.connections = room;
            format!("the setting connections={was} needs more open files than this service may have ({open_files}): the proxy takes {room} connections at the same moment; raise LimitNOFILE in the unit of the service to use the setting")
        })
    }

    /// The total proxy memory pool in bytes (`memory-mb`).
    #[must_use]
    pub fn total_memory_bytes(&self) -> u64 {
        self.memory_mb.saturating_mul(1024 * 1024)
    }

    /// The configured surge headroom in bytes (`surge-headroom-mb`).
    #[must_use]
    pub fn surge_headroom_bytes(&self) -> u64 {
        self.surge_headroom_mb.saturating_mul(1024 * 1024)
    }

    /// The surge headroom actually reserved in bytes: the full `surge-headroom-mb` when `memory-mb >= 512`
    /// or when set below `memory-mb`; `0` when `memory-mb < 512` and `surge-headroom-mb` is still the
    /// built-in default so small proxies (e.g. `memory-mb=16`) keep working out of the box.
    #[must_use]
    pub fn effective_headroom_bytes(&self) -> u64 {
        if self.memory_mb >= SURGE_HEADROOM_MIN_MEMORY_MB {
            self.surge_headroom_bytes().min(self.total_memory_bytes())
        } else if self.surge_headroom_mb < self.memory_mb {
            self.surge_headroom_bytes()
        } else {
            0
        }
    }

    /// The bytes available to pinned sites across the whole proxy (`total_memory_bytes - effective_headroom_bytes`).
    #[must_use]
    pub fn pin_budget_bytes(&self) -> u64 {
        self.total_memory_bytes().saturating_sub(self.effective_headroom_bytes())
    }

    /// The memory one site may hold, in bytes: the total divided by the most sites there can be, so that the shares
    /// of all sites together are never more than the total, whatever number of sites there are.
    #[must_use]
    pub fn site_memory_bytes(&self) -> u64 {
        self.total_memory_bytes() / (self.sites.max(1) as u64)
    }

    /// The bytes of bodies that one version of a site keeps ready in memory: half of the share of the site after its table, so
    /// that the two versions of a rollout fit together. A body that does not fit is read from the disk when it is asked for.
    #[must_use]
    pub fn pin_bytes(&self, table_bytes: u64) -> u64 {
        self.site_memory_bytes().saturating_sub(table_bytes.saturating_mul(2)) / 2
    }

    /// Whether the settings agree with each other: a site must get at least [`MIN_SITE_MEMORY_BYTES`] of the memory,
    /// and `surge-headroom-mb` must leave room below `memory-mb`.
    ///
    /// # Errors
    ///
    /// A usage failure (64) that names `sites` and `memory-mb`, or `surge-headroom-mb` and `memory-mb`.
    pub fn check(&self) -> Result<(), Failure> {
        if self.site_memory_bytes() < MIN_SITE_MEMORY_BYTES {
            return Err(Failure::usage(format!(
                "sites={} and memory-mb={} leave {} bytes for a site, and a site needs at least {MIN_SITE_MEMORY_BYTES}: lower sites or raise memory-mb",
                self.sites,
                self.memory_mb,
                self.site_memory_bytes()
            )));
        }
        if self.surge_headroom_mb >= self.memory_mb && (self.memory_mb >= SURGE_HEADROOM_MIN_MEMORY_MB || self.surge_headroom_mb != DEFAULT_SURGE_HEADROOM_MB) {
            return Err(Failure::usage(format!(
                "surge-headroom-mb={} leaves no room in memory-mb={}: lower surge-headroom-mb or raise memory-mb",
                self.surge_headroom_mb, self.memory_mb
            )));
        }
        Ok(())
    }

    /// The value of every setting, in the order of [`SETTINGS`].
    #[must_use]
    pub fn values(&self) -> [u64; 22] {
        [
            self.header_bytes as u64,
            self.connections as u64,
            self.requests as u64,
            self.per_address as u64,
            self.bodies_per_address as u64,
            self.read_seconds,
            self.keep_alive_seconds,
            self.write_seconds,
            self.poll_seconds,
            self.backoff_seconds,
            u64::from(self.refuse_older),
            self.versions_kept as u64,
            self.chain_bytes as u64,
            self.chain_certs as u64,
            self.key_bytes as u64,
            self.renew_days,
            self.sites as u64,
            self.memory_mb,
            self.surge_headroom_mb,
            u64::from(self.link_private),
            self.record_days,
            self.free_disk_mb,
        ]
    }

    /// The value of a setting by its name: a setting of azproxy, or a cap of the container (in bytes or entries). `None` for a name
    /// that is none.
    #[must_use]
    pub fn value_of(&self, name: &str) -> Option<u64> {
        if let Some(at) = SETTINGS.iter().position(|setting| setting.name == name) {
            return Some(self.values()[at]);
        }
        match name {
            "container-bytes" => Some(self.sdt.container_bytes),
            "entries" => Some(self.sdt.entries as u64),
            "path-bytes" => Some(self.sdt.path_bytes as u64),
            "entry-bytes" => Some(self.sdt.entry_bytes),
            "unpacked-bytes" => Some(self.sdt.unpacked_bytes),
            "ratio" => Some(self.sdt.ratio),
            "meta-bytes" => Some(self.sdt.meta_bytes as u64),
            _ => None,
        }
    }

    /// The caps as lines for the help text: the name, the value now, the range, what it caps.
    #[must_use]
    pub fn describe(&self) -> String {
        let now = self.values();
        let mut out = String::new();
        for (setting, now) in SETTINGS.iter().zip(now) {
            out.push_str(&format!("  {:<17}{now:>14}   from {:>4} to {:>6}   {}\n", setting.name, setting.least, setting.most, setting.what));
        }
        out.push_str(&self.sdt.describe());
        out
    }
}

#[cfg(test)]
#[path = "limits_test.rs"]
mod tests;
