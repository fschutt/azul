//! `node.toml`: the node's identity and network configuration, provisioned once, never in the image (§4.8).
//!
//! **A key this release does not know is refused, with its name.** A misspelt `admin_form` once meant
//! "no `admin_from`", and the node started with a setting nobody had chosen. Each release therefore
//! has its settings file beside its kernel (`slot-a/node.toml`, `slot-b/node.toml`): an update writes
//! the file of the new release and adds no key to the file of the old one, so a rollback starts with
//! settings the old release can read.

/// The metadata SSD's XFS label (REVIEW27 R01): `node provision --meta-disk` formats it, init
/// mounts it at [`META_MOUNT`] (`iso/image/provision-rescue.sh` formats it by this name too).
pub const META_LABEL: &str = "azlin-meta";
/// Where init mounts the metadata SSD: node.toml's `[meta] dir` (`/data` and [`META_LABEL`]).
/// One definition for init and azctl (ARCH27 K1 PATTERN: the path was written three times).
pub const META_MOUNT: &str = "/data/azlin-meta";

/// The label rule of a node's disks, in one place (REVIEW28 X-AR4-4 and X-AR4-5, ARCH28 RF28 step
/// 4). It had five owners that agreed by spelling: init's `valid_data_label` and its format
/// refusals, s3d's `next_data_label`, the literal `"AZLINESP"` in two Rust files and three scripts,
/// the rescue script's position counter, and `DATA_START` against the image's size; and "blank"
/// had two definitions (init read the first 64 KiB of a disk, the rescue script the first and last
/// MiB). Init, s3d, azctl and `iso/image/provision-rescue.sh` read these; the script's copy is held
/// to them by `labels_pair` (azinit `contract`).
pub mod labels {
    use crate::units::ByteSize;

    /// The FAT label of the ESP (the image's `mkdisk.sh`, init's lookup, the rescue script).
    pub const ESP: &str = "AZLINESP";
    /// The prefix of a data disk's XFS label: `azlin-data<N>`.
    pub const DATA_PREFIX: &str = "azlin-data";
    /// The metadata SSD's XFS label.
    pub const META: &str = super::META_LABEL;
    /// The GPT partition label of the boot disk's data partition (`BOOT_DATA=1`); its XFS label is
    /// `azlin-data0` too.
    pub const BOOT_DATA_PARTLABEL: &str = "azlin-data0";
    /// The first sector (512 bytes each) of the boot disk's data partition, partition 3: 1 GiB. The
    /// image (an ESP of 256 MiB behind two small partitions, 300 MiB in all) ends before it.
    pub const DATA_START_SECTOR: u64 = 2_097_152;
    /// A whole disk is blank when this many bytes at its start AND at its end read all zero. One
    /// definition for init (which formats only a blank disk) and the rescue script (which formats
    /// only a blank disk under `--keep-data`): init read the first 64 KiB, the script the first
    /// and the last MiB, and a disk with ZFS or md metadata at its end passed init's check.
    pub const BLANK_HEAD: ByteSize = ByteSize::mib(1);
    /// The data labels are `azlin-data0` to `azlin-data99`.
    pub const MAX_DATA_LABELS: u8 = 100;

    /// Whether `end` (the first or the last [`BLANK_HEAD`] bytes of a whole disk) reads blank: all
    /// zero. A shorter read is not enough to tell.
    #[must_use]
    pub fn end_is_blank(end: &[u8]) -> bool {
        let n = BLANK_HEAD.to_usize();
        end.len() >= n && end.iter().take(n).all(|b| *b == 0)
    }

    /// Whether a whole disk is blank: its first AND its last [`BLANK_HEAD`] bytes are zero. A new
    /// disk reads that way; a disk with a partition table, a file system, a backup GPT, ZFS or md
    /// metadata at its end or anybody's leftover data does not. init formats only such a disk, and
    /// the rescue script's `all_zero` is this rule over the same number of bytes.
    #[must_use]
    pub fn disk_is_blank(head: &[u8], tail: &[u8]) -> bool {
        end_is_blank(head) && end_is_blank(tail)
    }

    /// A data disk's XFS label: [`DATA_PREFIX`] and at most two more characters of
    /// `A-Z a-z 0-9 _ -`. It becomes `/data/<label>`, and it comes from a superblock or from s3d's
    /// `umount-<label>` request, so it is made only by [`DataLabel::parse`] and [`DataLabel::data`].
    #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct DataLabel(String);

    impl DataLabel {
        /// The label `label` spells, when it is a data disk's.
        pub fn parse(label: &str) -> Option<DataLabel> {
            label
                .strip_prefix(DATA_PREFIX)
                .filter(|rest| {
                    rest.len() <= 2
                        && rest
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                })
                .map(|_| DataLabel(label.to_string()))
        }

        /// `azlin-data<n>`; none from [`MAX_DATA_LABELS`] on.
        pub fn data(n: u8) -> Option<DataLabel> {
            (n < MAX_DATA_LABELS).then(|| DataLabel(format!("{DATA_PREFIX}{n}")))
        }

        pub fn as_str(&self) -> &str {
            &self.0
        }
    }

    impl std::fmt::Display for DataLabel {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }

    /// The label a new data disk gets: the lowest `azlin-data<N>` (N below [`MAX_DATA_LABELS`])
    /// that no label in `taken` is; none when all are taken. The rescue script numbers its disks
    /// the same way (`plan_data_disks`).
    pub fn lowest_free(taken: &[DataLabel]) -> Option<DataLabel> {
        (0..MAX_DATA_LABELS)
            .filter_map(DataLabel::data)
            .find(|l| !taken.contains(l))
    }

    /// [`lowest_free`] over labels as they were read (`used`: any strings; one that is no data
    /// label takes none).
    pub fn lowest_free_of<S: AsRef<str>>(used: &[S]) -> Option<DataLabel> {
        let taken: Vec<DataLabel> = used
            .iter()
            .filter_map(|u| DataLabel::parse(u.as_ref()))
            .collect();
        lowest_free(&taken)
    }

    /// Whether `name` is a whole disk's kernel name: `sd<letters>`, `vd<letters>` or `nvme<n>n<n>`;
    /// never a partition (`sda1`, `nvme0n1p1`) or a path.
    pub fn is_whole_disk_name(name: &str) -> bool {
        let letters = |rest: &str| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_lowercase());
        if let Some(rest) = name.strip_prefix("sd").or_else(|| name.strip_prefix("vd")) {
            return letters(rest);
        }
        let Some(rest) = name.strip_prefix("nvme") else {
            return false;
        };
        let Some((ctrl, ns)) = rest.split_once('n') else {
            return false;
        };
        let digits = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
        digits(ctrl) && digits(ns)
    }

    /// A whole disk's kernel name ([`is_whole_disk_name`]).
    #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct DiskName(String);

    impl DiskName {
        pub fn parse(name: &str) -> Option<DiskName> {
            is_whole_disk_name(name).then(|| DiskName(name.to_string()))
        }

        pub fn as_str(&self) -> &str {
            &self.0
        }
    }

    impl std::fmt::Display for DiskName {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// The rule init applied to a label on a disk, kept as it was: the prefix and at most two
        /// of `A-Z a-z 0-9 _ -` (`azlin-data` alone is one, `azlin-data123` and a path are not).
        #[test]
        fn a_data_label_is_the_prefix_and_at_most_two_plain_characters() {
            for ok in ["azlin-data0", "azlin-data12", "azlin-data", "azlin-dataA_"] {
                assert!(DataLabel::parse(ok).is_some(), "{ok}");
            }
            for bad in [
                "azlin-data123",
                "azlin-data/",
                "azlin-data.0",
                "azlin-meta",
                "AZLIN-DATA0",
                "../azlin-data0",
                "",
            ] {
                assert!(DataLabel::parse(bad).is_none(), "{bad}");
            }
            assert_eq!(
                DataLabel::data(7).map(|l| l.to_string()),
                Some("azlin-data7".into())
            );
            assert_eq!(
                DataLabel::data(99).map(|l| l.to_string()),
                Some("azlin-data99".into())
            );
            assert!(DataLabel::data(MAX_DATA_LABELS).is_none());
            assert_eq!(BOOT_DATA_PARTLABEL, "azlin-data0");
            assert_eq!(META, META_LABEL_TEST);
        }

        const META_LABEL_TEST: &str = "azlin-meta";

        /// s3d's rule (`next_data_label`, now this) and the rescue script's: the lowest label no
        /// disk carries, not the position in a list (B7-4).
        #[test]
        fn the_lowest_free_label_is_the_lowest_no_disk_carries() {
            let used = |v: &[&str]| lowest_free_of(v).map(|l| l.to_string());
            assert_eq!(used(&[]).as_deref(), Some("azlin-data0"));
            assert_eq!(
                used(&["azlin-data0", "azlin-data1", "azlin-data11"]).as_deref(),
                Some("azlin-data2")
            );
            assert_eq!(
                used(&["azlin-data0", "azlin-data2"]).as_deref(),
                Some("azlin-data1"),
                "a gap is filled"
            );
            // a string that is no data label takes none, and a label with letters is not a number
            assert_eq!(
                used(&["azlin-meta", "azlin-dataab", "sda"]).as_deref(),
                Some("azlin-data0")
            );
            let all: Vec<String> = (0..100).map(|n| format!("azlin-data{n}")).collect();
            assert_eq!(used_all(&all), None, "all 100 taken");
        }

        fn used_all(all: &[String]) -> Option<String> {
            lowest_free_of(all).map(|l| l.to_string())
        }

        #[test]
        fn a_whole_disk_is_named_sd_vd_or_nvme_never_a_partition() {
            for ok in ["sda", "sdab", "vdb", "nvme0n1", "nvme12n3"] {
                assert!(DiskName::parse(ok).is_some(), "{ok}");
            }
            for bad in [
                "sda1",
                "sd",
                "vda2",
                "nvme0n1p1",
                "nvme0",
                "nvmen1",
                "loop0",
                "/dev/sda",
                "../sda",
                "SDA",
                "",
            ] {
                assert!(DiskName::parse(bad).is_none(), "{bad}");
            }
        }

        /// The image ends before the data partition begins, and a blank disk is one megabyte at
        /// each end, whatever the old numbers were.
        #[test]
        fn the_data_partition_starts_after_the_image_and_blank_is_a_megabyte_at_each_end() {
            let image = 300 * 1024 * 1024u64;
            assert!(image <= DATA_START_SECTOR * 512);
            assert_eq!(DATA_START_SECTOR * 512, 1 << 30, "1 GiB");
            assert_eq!(BLANK_HEAD.get(), 1 << 20);
        }
    }
}

use serde::{Deserialize, Serialize};

use crate::keys::Seed;
use crate::secret::Secret;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeToml {
    pub node_id: u64,
    pub seed: Seed,
    /// Turso JWT for this node. Never printed (`Debug` shows `<redacted>`); written to node.toml
    /// only (ARCH27 RF10).
    #[serde(serialize_with = "crate::secret::exposed")]
    pub control_token: Secret<String>,
    /// Dev builds only (cargo feature `dev`): overrides the compiled-in control URL (§10).
    #[serde(default)]
    pub control_url: Option<String>,
    /// SHA-256 (hex) of the admin bearer token (§7.2). Changed only through `POST /admin/admin-token`
    /// with the current token, never through Turso.
    #[serde(default)]
    pub admin_token_sha256: Option<String>,
    /// When the node took that hash (unix seconds): the token lives
    /// [`crate::admin_token::LIFETIME_SECS`] from then. Written with every rotation; a node.toml
    /// without it gets the node's first start with this release.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_token_set_at: Option<i64>,
    /// The token-master generations this node trusts from the start (§4.9 "Generations"):
    /// `g<N>:<base64 Ed25519 public key>`. Empty: the node pins what it first sees.
    #[serde(default)]
    pub master_keys: Vec<String>,
    #[serde(default)]
    pub net: Vec<Net>,
    /// The resolvers: `init` writes them (with Quad9 and Cloudflare, three operators) into
    /// `/etc/resolv.conf`, and they are s3d's primary tier (D36). An address, or
    /// `ip:port` (s3d only). Empty: the DHCP lease's, else the public resolvers of `init`.
    #[serde(default)]
    pub dns: Vec<String>,
    /// s3d's fallback resolvers when `dns` fails (`azinit::util::dns`): `udp://`, `tcp://`,
    /// `tls://ip#name`, `https://ip#name` entries. Empty: Quad9 and Cloudflare over DoT and DoH,
    /// then over UDP; `["off"]`: none.
    #[serde(default)]
    pub dns_fallback: Vec<String>,
    /// The NTP servers `init` sets the clock from ([`ntp_servers`]: none named = [`DEFAULT_NTP`],
    /// `["off"]` = none).
    #[serde(default)]
    pub ntp: Vec<String>,
    #[serde(default)]
    pub ports: Ports,
    /// Process mode only: directories that stand in for the data disks (one per "disk").
    #[serde(default)]
    pub data_dirs: Vec<String>,
    /// Process mode only: bind address for the listeners (default `0.0.0.0` in the image, `127.0.0.1` locally).
    #[serde(default)]
    pub bind: Option<String>,
    /// How much the node's programs write into the log.
    #[serde(default)]
    pub log_level: LogLevel,
    #[serde(default)]
    pub dev: Dev,
    /// "S3 over iroh": which relays the node's endpoint uses and whether it publishes its addresses.
    #[serde(default)]
    pub iroh: Iroh,
    /// S3 over TLS with the block's certificate (D13, §7.1); off: plain HTTP on `ports.s3`.
    #[serde(default)]
    pub tls: Tls,
    /// The node's own netfilter ruleset: on unless the local stack turns it off; a release build
    /// keeps it on ([`Firewall::policy`]).
    #[serde(default)]
    pub firewall: Firewall,
    /// The vSwitch (opt-in): a VLAN on the uplink that carries the cluster port.
    #[serde(default)]
    pub vswitch: Option<Vswitch>,
    /// The cluster map: which cluster's maps this node reads and the operator map keys it trusts.
    #[serde(default)]
    pub map: MapToml,
    /// Where the metadata group keeps its files: the SSD, and the mirror of its Raft log.
    #[serde(default)]
    pub meta: MetaToml,
    /// The off-site copy of the one-server stage: a WebDAV target at another provider.
    #[serde(default)]
    pub offsite: OffsiteToml,
    /// How s3d shares the machine's memory: the object cache, the index caches, the reserve.
    #[serde(default)]
    pub memory: MemoryToml,
    /// The door for `azlin/1`, the node's own protocol. Without the section the node opens no such
    /// door.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native: Option<NativeToml>,
    /// Where the log shipper writes, with a token of its own. Without the section it writes with the
    /// node's `control_token`, and the node's status says `logs-share-the-token`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logs: Option<LogsToml>,
}

/// How much a program of the node writes into the log: node.toml's `log_level = "debug"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Error,
    Warn,
    #[default]
    Info,
    Debug,
    Trace,
}

/// The UDP port of the door for `azlin/1` on a server.
pub const NATIVE_PORT: u16 = 12611;

/// node.toml's `[native]`: the door for `azlin/1` and the keys whose credentials it takes.
///
/// ```toml
/// [native]
/// address = "every"
/// port = 12611
///
/// [[native.anchors.identity]]
/// group = 0
/// key = "base64 of the public key"
/// from = 1790000000
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativeToml {
    /// The address the door listens on: `"every"`, or one IP address.
    pub address: ListenAddress,
    /// The UDP port: [`NATIVE_PORT`] on a server. 0: the system picks one, so that several nodes of a
    /// test run on one machine.
    pub port: u16,
    /// The keys the door trusts at its first start, before it has the anchors of the metadata group.
    /// Without any it refuses every credential.
    #[serde(default)]
    pub anchors: AnchorsToml,
}

/// The address a door listens on: `"every"` or one IP address. `0.0.0.0` and `::` are refused, so
/// that "every address" has one spelling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum ListenAddress {
    /// Every address of the machine, IPv4 and IPv6.
    Every,
    /// This one only.
    Only(std::net::IpAddr),
}

impl TryFrom<String> for ListenAddress {
    type Error = String;

    /// The error does not repeat the value: a secret may stand under the wrong key.
    fn try_from(text: String) -> Result<ListenAddress, String> {
        if text == "every" {
            return Ok(ListenAddress::Every);
        }
        match text.parse::<std::net::IpAddr>() {
            Ok(ip) if ip.is_unspecified() => {
                Err("an address that stands for every address: write `every`".to_string())
            }
            Ok(ip) => Ok(ListenAddress::Only(ip)),
            Err(_) => Err("neither `every` nor an IP address".to_string()),
        }
    }
}

impl From<ListenAddress> for String {
    fn from(address: ListenAddress) -> String {
        match address {
            ListenAddress::Every => "every".to_string(),
            ListenAddress::Only(ip) => ip.to_string(),
        }
    }
}

/// node.toml's `[native.anchors]`: the public keys a credential, an entitlement and an operator's
/// order are checked with. Three lists, because a key that may sign the one may not sign the other.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnchorsToml {
    /// The identity keys of the metadata groups: they certify the keys that sign credentials.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub identity: Vec<IdentityAnchor>,
    /// The payments keys: they sign entitlements.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub payments: Vec<KeyAnchor>,
    /// The operator's keys: they sign orders to the node.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub operator: Vec<KeyAnchor>,
}

/// One identity key of one metadata group, and when it is trusted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdentityAnchor {
    /// The number of the metadata group; the first one is 0.
    pub group: u16,
    /// The public key.
    pub key: AnchorKey,
    /// The first second the key is trusted.
    pub from: crate::units::UnixSecs,
    /// The first second it is no longer trusted. Without the key: until it is replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<crate::units::UnixSecs>,
}

/// One key for payments or for the operator, and when it is trusted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyAnchor {
    /// The public key.
    pub key: AnchorKey,
    /// The first second the key is trusted.
    pub from: crate::units::UnixSecs,
    /// The first second it is no longer trusted. Without the key: until it is replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<crate::units::UnixSecs>,
}

/// The bytes of a public key, base64 in the file. How many bytes a key has is checked where the bytes
/// become a key of `azlin-creds`, once, at the start of the node; here they are only bounded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct AnchorKey(Vec<u8>);

/// The most bytes of an [`AnchorKey`]: an Ed25519 key with an ML-DSA-87 key (2,592 bytes) and room.
pub const ANCHOR_KEY_MAX: usize = 4096;

impl AnchorKey {
    /// The key with these bytes; none for no bytes and for more than [`ANCHOR_KEY_MAX`].
    #[must_use]
    pub fn new(key: Vec<u8>) -> Option<AnchorKey> {
        (!key.is_empty() && key.len() <= ANCHOR_KEY_MAX).then_some(AnchorKey(key))
    }

    /// The bytes of the key, as they stand in the file.
    #[must_use]
    pub fn raw(&self) -> &[u8] {
        &self.0
    }
}

impl TryFrom<String> for AnchorKey {
    type Error = String;

    fn try_from(text: String) -> Result<AnchorKey, String> {
        // four characters stand for three bytes: a longer text is over the limit before it is read
        if text.len() > ANCHOR_KEY_MAX.div_ceil(3) * 4 {
            return Err(format!("a public key of more than {ANCHOR_KEY_MAX} bytes"));
        }
        crate::b64_decode(&text)
            .and_then(AnchorKey::new)
            .ok_or_else(|| "no public key in base64".to_string())
    }
}

impl From<AnchorKey> for String {
    fn from(key: AnchorKey) -> String {
        crate::b64(&key.0)
    }
}

/// node.toml's `[logs]`: the database the log shipper writes to, with a token that reaches the log's
/// tables and nothing else of the node's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogsToml {
    /// The database's URL (`libsql://...`).
    pub address: String,
    /// The token for it.
    #[serde(serialize_with = "crate::secret::exposed")]
    pub token: Secret<String>,
}

/// node.toml's `[memory]`: overrides of the memory budget s3d computes from `MemTotal` at start
/// (`azinit::s3d::memory::budget`). Every field is optional; none set is the computed budget.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct MemoryToml {
    /// The object cache's size in bytes; 0 turns it off. None: its share of the free budget.
    #[serde(default)]
    pub object_cache_bytes: Option<crate::units::ByteSize>,
    /// The object cache's share of the free budget in percent (at most 90). None: 50.
    #[serde(default)]
    pub object_cache_percent: Option<u8>,
    /// SQLite's page cache per index connection of a data disk, in MiB. None: from the budget,
    /// between 16 and 256.
    #[serde(default)]
    pub index_cache_mib: Option<u32>,
    /// The memory kept for the kernel, the connections, the requests and the disks' queues, in
    /// bytes. None: computed from the machine.
    #[serde(default)]
    pub reserve_bytes: Option<crate::units::ByteSize>,
    /// Below this much `MemAvailable` the object cache sheds half its bytes and admits nothing.
    /// None: 1/32 of the RAM, at least 256 MiB.
    #[serde(default)]
    pub available_floor_bytes: Option<crate::units::ByteSize>,
}

/// node.toml's `[offsite]`: where the one-server stage copies its committed objects and its
/// metadata snapshots, any WebDAV server (RFC 4918 class 1) at another provider. node.toml is the
/// node's private, provisioned file, so the target's password lives here and never in Turso. The
/// password and the key are [`Secret`]s: a logged node.toml never carries them.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct OffsiteToml {
    /// The target's base URL, ending in `/` (`https://dav.example.net/azlin/`), without the user
    /// and the password (they have fields of their own); https unless the target is this
    /// machine. None: no off-site copy (from stage 1' on, or in tests).
    #[serde(default)]
    pub url: Option<String>,
    /// The WebDAV user.
    #[serde(default)]
    pub user: Option<String>,
    /// The WebDAV password.
    #[serde(default, serialize_with = "crate::secret::exposed")]
    pub password: Option<Secret<String>>,
    /// The roots (PEM) the target's certificate must chain to, replacing the compiled-in DigiCert
    /// roots: a WebDAV target under another CA. Empty: DigiCert's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roots: Vec<String>,
    /// The group directory a restore starts at (`groups/000001-<id>/`, or "" for the copy's root):
    /// that group and every newer one. None: every group of the copy, oldest first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore_from: Option<String>,
    /// The key that seals the copy's metadata (the objects' sidecars, the cursor, the metadata
    /// snapshots) before they leave for the provider: standard base64 of 32 bytes, the secrets
    /// repo's `<env>/offsite.key`. None: they go as they are (a node.toml from before the key).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "crate::secret::exposed"
    )]
    pub key: Option<Secret<String>>,
    /// With a key: read the copy's metadata files that are not sealed too, for a copy started
    /// before the key (its sidecars from then are plain). Off (the default): with a key, a plain
    /// file where a sealed one belongs is refused as damaged, since the provider could have put
    /// it there in place of the sealed one (a cursor that skips versions, a sidecar that names
    /// another key).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_plain: bool,
    /// The environment this server's daily export of the control database is named for
    /// (`backups/turso-<env>-<date>.azlb` in the copy). None: the server makes no export, and
    /// `backup-stale` says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    /// The age recipients (`age1...`, the secrets repo's) the daily export is encrypted to: the
    /// operator's identity opens it, the server that made it cannot.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recipients: Vec<String>,
}

/// node.toml's `[meta]`: the metadata group's devices. Every commit waits for the Raft log's sync,
/// so the log belongs on an SSD with power-loss protection, and a second copy on another device
/// means losing the SSD loses nothing.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct MetaToml {
    /// The SSD's mount point (`/data/azlin-meta`): the Raft log, meta.db and its snapshots go in
    /// `meta/` under it, the data disks' indexes in `index/`. None: everything stays on the first
    /// data disk, without a mirror (process mode, servers without an SSD).
    #[serde(default)]
    pub dir: Option<String>,
    /// Where the Raft log's mirror goes (`meta-mirror/` under it): a data disk's mount point. None
    /// with `dir` set: the first data disk.
    #[serde(default)]
    pub mirror: Option<String>,
}

/// node.toml's `[map]`: where the node's trust in the cluster map starts.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MapToml {
    /// The name of the root key of this cluster: 96 lowercase hex digits (`azctl map show`). It vouches for every map key, so a new
    /// map key needs no new node.toml. Without it a release build takes no map; a dev build keeps the first root that it sees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<crate::placement::names::RootId>,
    /// The cluster whose maps this node reads (`eu1`).
    #[serde(default = "default_map_cluster")]
    pub cluster: String,
}

fn default_map_cluster() -> String {
    "eu1".to_string()
}

impl Default for MapToml {
    fn default() -> Self {
        MapToml {
            root: None,
            cluster: default_map_cluster(),
        }
    }
}

/// The node firewall: nf_tables rules init applies at boot. It is on unless node.toml turns it
/// off: the servers this runs on have no provider firewall in front (a 10G uplink rules it out),
/// so it is the only filter before the admin and cluster ports. Open to everyone: the S3 port(s),
/// the iroh UDP port; the cluster port only from the block's peers (a set s3d keeps current from
/// Turso); the admin port from `admin_from`; replies to the node's own connections, DHCP and
/// ICMP. A failure to apply is an event, never a stop: the node keeps serving behind mutual TLS
/// and the admin port's TLS and token. The local stack turns it off (`enabled = false`); a
/// release build refuses that and an empty `admin_from` ([`Firewall::policy`], OD6).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Firewall {
    /// init applies the ruleset at boot (off: no table, nothing filtered). On when unset.
    #[serde(default = "default_firewall_enabled")]
    pub enabled: bool,
    /// Where the admin port is open from (IPv4 CIDRs); empty: from anywhere in a dev build, from
    /// nowhere in a release build ([`Firewall::policy`]).
    #[serde(default)]
    pub admin_from: Vec<String>,
    /// The block's other nodes at provisioning (IPv4): the cluster port's set until s3d's first
    /// poll names them.
    #[serde(default)]
    pub peers: Vec<String>,
}

fn default_firewall_enabled() -> bool {
    true
}

/// What init applies of `[firewall]` in a build ([`Firewall::policy`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirewallPolicy {
    /// The ruleset is applied.
    pub enabled: bool,
    /// The admin port is open to anyone (an empty `admin_from` in a dev build); otherwise only
    /// to `admin_from`, and to nobody when that is empty.
    pub admin_anyone: bool,
    /// What node.toml asked that the build overrode, for init's log and the status.
    pub warnings: Vec<String>,
}

impl Firewall {
    /// The section as this build takes it. A dev build (`release` false: the local stack, the VM
    /// suites) takes it as written. A release build keeps the firewall on whatever `enabled`
    /// says, and an empty `admin_from` opens the admin port to nobody instead of everyone: the
    /// firewall is the only filter in front of the node (OD6, ENTERPRISE27 n10).
    pub fn policy(&self, release: bool) -> FirewallPolicy {
        let mut warnings = Vec::new();
        if release && !self.enabled {
            warnings.push(
                "node.toml [firewall] enabled = false is for the local stack only: a release build keeps the firewall on"
                    .to_string(),
            );
        }
        let empty = self.admin_from.is_empty();
        if release && empty {
            warnings.push(
                "node.toml [firewall] admin_from is empty: a release build opens the admin port to nobody (`azctl firewall` names the operator's ranges; RUNBOOKS.md \"Hard reset of a node\" when none can reach it)"
                    .to_string(),
            );
        }
        FirewallPolicy {
            enabled: self.enabled || release,
            admin_anyone: empty && !release,
            warnings,
        }
    }
}

impl Default for Firewall {
    fn default() -> Self {
        Firewall {
            enabled: default_firewall_enabled(),
            admin_from: Vec::new(),
            peers: Vec::new(),
        }
    }
}

/// The MTU of the private network unless set: what the smallest of the providers' private VLANs
/// carry (1400), so a frame never outgrows the network it crosses.
pub const DEFAULT_VSWITCH_MTU: u16 = 1400;

fn default_vswitch_mtu() -> u16 {
    DEFAULT_VSWITCH_MTU
}

/// The vSwitch (opt-in): a provider's private VLAN between the block's
/// dedicated servers. init brings up `vlan<id>` on the uplink with `address`; the cluster port
/// is dialed at a peer's private address when both nodes have one (Turso `node_config`
/// `vswitch_addr:<node id>`), else at its public one.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Vswitch {
    /// The VLAN id the provider shows for the private network.
    pub vlan_id: u16,
    /// This node's address on it with its prefix (`10.42.0.11/24`).
    pub address: String,
    /// The VLAN link's MTU ([`DEFAULT_VSWITCH_MTU`] unless set).
    #[serde(default = "default_vswitch_mtu")]
    pub mtu: u16,
    /// The uplink (none: the first `[[net]]` interface, else the first interface).
    #[serde(default)]
    pub iface: Option<String>,
}

/// S3 over TLS (D13, §7.1): the block's certificate comes from `tls_certs` (issued by `azctl cert
/// issue`, its key sealed to the block key) and is swapped on every control poll, without a
/// restart.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Tls {
    /// TLS on `ports.s3`. Off (the default): plain HTTP on `ports.s3`, as process mode and the
    /// local VMs run.
    #[serde(default)]
    pub enabled: bool,
    /// The plain-HTTP fallback: S3 over plain HTTP on this port as well (none: no plain port). For
    /// the first boot before `azctl cert issue`, or a trial without a certificate.
    #[serde(default)]
    pub plain_port: Option<u16>,
    /// Whether the plain port keeps serving once a certificate is loaded. No (the default): it
    /// serves only until the first certificate, then closes every connection it accepts.
    #[serde(default)]
    pub plain_after_cert: bool,
    /// Extra trusted roots (PEM) the certificate from Turso may chain to, besides the public ones
    /// (Let's Encrypt's staging root; a test CA).
    #[serde(default)]
    pub extra_roots: Vec<String>,
    /// The roots (PEM) the control plane's certificate must chain to, replacing the compiled-in
    /// Amazon roots: a self-hosted libSQL under the operator's own CA. Empty: Amazon's.
    #[serde(default)]
    pub control_roots: Vec<String>,
}

/// The node's iroh endpoint. Nothing set: n0's defaults (their public relays, and the node's address
/// published to and resolved from n0's DNS, iroh.link). A block that runs its own relay names it; a
/// local stack names its relay and keeps its nodes out of n0's DNS.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Iroh {
    /// Relay URLs (`https://relay.example`); empty means n0's public relays when `address_lookup` is
    /// n0's, none otherwise.
    #[serde(default)]
    pub relays: Vec<String>,
    /// The roots (PEM) the relays' and the DNS servers' TLS certificates must chain to, replacing
    /// the compiled-in Let's Encrypt roots (a block's own relay under its own CA). Empty: those.
    #[serde(default)]
    pub relay_roots: Vec<String>,
    /// `n0` (the default) or `none`: no publishing to or resolving from n0's DNS.
    #[serde(default)]
    pub address_lookup: Option<String>,
    /// The endpoint's UDP port on IPv4 ([`Iroh::udp_port`]: none = [`DEFAULT_IROH_PORT`], `0` = a
    /// random one): fixed, so the firewall opens it and the refresh names `<ipv4>:<port>`.
    #[serde(default)]
    pub port: Option<u16>,
}

/// The iroh UDP port of every node (`firewall sync` opens it, the token server names it in
/// `iroh_addrs`): fleet-wide, a fleet that moves it sets node.toml and both of those.
pub const DEFAULT_IROH_PORT: u16 = 7001;

impl Iroh {
    /// The UDP port to bind on IPv4: node.toml's, else [`DEFAULT_IROH_PORT`]; 0 = random.
    pub fn udp_port(&self) -> u16 {
        self.port.unwrap_or(DEFAULT_IROH_PORT)
    }

    /// Whether the node announces itself to n0's DNS (`address_lookup` unset or `n0`).
    pub fn n0_lookup(&self) -> bool {
        !matches!(self.address_lookup.as_deref(), Some("none"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Net {
    pub iface: String,
    #[serde(default)]
    pub dhcp: bool,
    #[serde(default)]
    pub addr: Vec<String>,
    #[serde(default)]
    pub gateway4: Option<String>,
    #[serde(default)]
    pub gateway6: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ports {
    pub s3: u16,
    pub cluster: u16,
    pub admin: u16,
}

impl Default for Ports {
    fn default() -> Self {
        Ports {
            s3: 9000,
            cluster: 7000,
            admin: 9100,
        }
    }
}

/// Knobs that exist only in `dev` builds and in tests (§16.4: clocks, faults).
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Dev {
    /// Report this release instead of the binary's version (canary routing tests, D53).
    #[serde(default)]
    pub release_override: Option<String>,
    /// Seconds added to the node's clock (chaos: clock skew).
    #[serde(default)]
    pub clock_offset_secs: i64,
    /// Poll interval for Turso in seconds (default 30; `dev up` sets 2).
    #[serde(default)]
    pub poll_interval_secs: Option<crate::units::Secs>,
    /// How old the control cache may be before writes are refused (default 24 h).
    #[serde(default)]
    pub cache_max_age_secs: Option<crate::units::Secs>,
    /// Repair rate cap in bytes per second (default 50 MB/s).
    #[serde(default)]
    pub repair_rate_bytes: Option<crate::units::ByteSize>,
    /// Shortened retention for tests (seconds): flagged -> cold, cold -> purge.
    #[serde(default)]
    pub delete_flag_secs: Option<crate::units::Secs>,
    #[serde(default)]
    pub delete_purge_secs: Option<crate::units::Secs>,
    /// Extra release signing keys this node trusts (base64 Ed25519): the dev environment's key.
    #[serde(default)]
    pub release_pubkeys: Vec<String>,
    /// How often the node looks at `desired_release` (60 s in production, 3 s in dev).
    #[serde(default)]
    pub upgrade_poll_secs: Option<crate::units::Secs>,
    /// How long a node drains before it hands over to the new release (60 s in production: health
    /// interval + DNS TTL; 2 s in dev).
    #[serde(default)]
    pub drain_secs: Option<crate::units::Secs>,
    /// How long a superseded token-master generation keeps working after the next one's activation
    /// (default 13 h, §4.9); the tests shorten it. Release builds never go below 13 h.
    #[serde(default)]
    pub generation_overlap_secs: Option<crate::units::Secs>,
    /// How long s3d keeps a DNS answer before asking again (default 300 s, `util::dns`); the
    /// dns-outage chaos scenario shortens it so its outage reaches the resolvers.
    #[serde(default)]
    pub dns_min_ttl_secs: Option<crate::units::Secs>,
    /// The data disks are a hypervisor's virtual disks (`dev up --vms`): no SMART, no vendor
    /// model, sparse files on a developer's machine. s3d judges them as process mode's
    /// directories: admitted as they are, burned in with a sample and no self-tests.
    #[serde(default)]
    pub virtual_disks: bool,
    /// How long an admin token lives (default [`crate::admin_token::LIFETIME_SECS`]); the chaos
    /// scenario of an expired token shortens it. Dev builds only, at least
    /// [`crate::admin_token::MIN_LIFETIME_SECS`].
    #[serde(default)]
    pub admin_token_lifetime_secs: Option<crate::units::Secs>,
    /// The node's GET bodies streaming at once (default: its write slots, 8 to 256): the R24
    /// chaos scenario lowers it to fill the bound with a few stalled readers.
    #[serde(default)]
    pub read_slots: Option<usize>,
    /// How long one step of s3d's start may last before the process ends itself with exit 70
    /// (default 20 minutes, `s3d::START_STEP_BUDGET`): the `slowstart` drill shortens it to see a
    /// step that hangs ended, and counted toward the rollback as the release's fault.
    #[serde(default)]
    pub start_step_budget_secs: Option<crate::units::Secs>,
    /// A pause in s3d's start, after the snapshots are checked (none by default): the `slowstart`
    /// drill sets it longer than init's old liveness grace (60 s and 90 s), and the node must reach
    /// serving with no `liveness:` line, because its admin port answers for the whole start.
    #[serde(default)]
    pub start_delay_secs: Option<crate::units::Secs>,
    /// The size every data directory of a plain process has: a directory has none of its own. The
    /// tests that fill a disk set a small one. A node on real disks measures them.
    #[serde(default)]
    pub disk_total_bytes: Option<crate::units::ByteSize>,
    /// The cluster ports of the other nodes, where they are not this node's own: a local VM reaches
    /// each of them at a port of its host (`10.0.2.2:17002`). s3d connects only to ports that its
    /// settings name.
    #[serde(default)]
    pub peer_ports: Vec<u16>,
}

/// The NTP servers `init` asks when `node.toml` names none: the public pool. A provider's own
/// servers go in `node.toml`'s `ntp` (`envs.<env>.ntp` at provisioning).
pub const DEFAULT_NTP: [&str; 4] = [
    "0.pool.ntp.org",
    "1.pool.ntp.org",
    "2.pool.ntp.org",
    "3.pool.ntp.org",
];

/// The NTP servers asked by address after the named ones, for when DNS fails at boot (TLS needs the
/// clock, the clock needs NTP): Cloudflare's and Google's anycast addresses.
pub const FALLBACK_NTP: [&str; 4] = [
    "162.159.200.1",
    "162.159.200.123",
    "216.239.35.0",
    "216.239.35.4",
];

/// [`ntp_servers`] as a build takes it: `["off"]` is for a local VM (it keeps its host's clock),
/// so a `release` build never turns time off: it asks the rest of the list or the defaults, and
/// says it ignored the switch (the second value).
pub fn ntp_servers_for(configured: &[String], release: bool) -> (Vec<String>, bool) {
    fn off(s: &str) -> bool {
        s.trim().eq_ignore_ascii_case("off")
    }
    if release && configured.iter().any(|s| off(s)) {
        let rest: Vec<String> = configured.iter().filter(|s| !off(s)).cloned().collect();
        return (ntp_servers(&rest), true);
    }
    (ntp_servers(configured), false)
}

/// The NTP servers to ask for `node.toml`'s `ntp`: the list (blank entries dropped), else
/// [`DEFAULT_NTP`], then [`FALLBACK_NTP`]; `["off"]` asks none - a VM keeps its host's clock, and
/// a node without a way out would otherwise wait for an answer at every boot.
pub fn ntp_servers(configured: &[String]) -> Vec<String> {
    if configured
        .iter()
        .any(|s| s.trim().eq_ignore_ascii_case("off"))
    {
        return Vec::new();
    }
    let given: Vec<String> = configured
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let mut servers = if given.is_empty() {
        DEFAULT_NTP.iter().map(|s| s.to_string()).collect()
    } else {
        given
    };
    for ip in FALLBACK_NTP {
        if !servers.iter().any(|s| s == ip) {
            servers.push(ip.to_string());
        }
    }
    servers
}

/// Why a node.toml does not parse: where, and what is wrong, never the text. A line of node.toml
/// may hold the node's seed or its Turso token, and init and s3d log this error to places that
/// leave the machine; toml's own error prints the line (and its Debug the whole file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// 1-based; 0 when toml named no place (a value of the wrong type).
    pub line: usize,
    pub column: usize,
    /// toml's description of the fault (no line of the file).
    pub message: String,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.line == 0 {
            write!(f, "line unknown: {}", self.message)
        } else {
            write!(
                f,
                "line {}, column {}: {}",
                self.line, self.column, self.message
            )
        }
    }
}

impl std::error::Error for ParseError {}

/// The 1-based line and column of byte `at` of `text`.
fn line_column(text: &str, at: usize) -> (usize, usize) {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let before = text.get(..at).unwrap_or_default();
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (line, column)
}

impl NodeToml {
    pub fn parse(s: &str) -> Result<Self, ParseError> {
        toml::from_str(s).map_err(|e: toml::de::Error| de_error(s, &e))
    }

    // NodeToml derives Serialize with plain fields (no maps with non-string keys): it serializes
    #[allow(clippy::expect_used)]
    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).expect("node.toml serializes")
    }
}

/// Whose node.toml it is. It reads from the file of any release: the names this one does not know do not
/// count.
#[derive(Debug, Deserialize)]
pub struct Named {
    pub node_id: u64,
    pub seed: Seed,
}

impl Named {
    /// # Errors
    /// `s` is no TOML, or the number or the seed is missing or does not read.
    pub fn parse(s: &str) -> Result<Named, ParseError> {
        toml::from_str(s).map_err(|e: toml::de::Error| de_error(s, &e))
    }
}

/// A TOML error in `s` as [`ParseError`]: where it is and what is wrong, never the text around
/// it nor a value it quotes (node.toml holds the seed and the control token, ARCH27 K11-1, RF10:
/// a value of the wrong type is named by serde with the value).
fn de_error(s: &str, e: &toml::de::Error) -> ParseError {
    let (line, column) = e.span().map_or((0, 0), |at| line_column(s, at.start));
    ParseError {
        line,
        column,
        message: without_a_pasted_name(&crate::scrub::serde_message(e.message().trim())),
    }
}

/// No key of node.toml is longer than this.
const KEY_NAME_MAX: usize = 40;

/// `message` with the name of an unknown key only where it looks like one of ours: small letters,
/// digits and `_`, at most [`KEY_NAME_MAX`]. A token pasted on a line of its own is such an unknown
/// "key" to the parser, and this error goes into the log.
#[must_use]
pub fn without_a_pasted_name(message: &str) -> String {
    const UNKNOWN: &str = "unknown field `";
    let Some((name, rest)) = message
        .strip_prefix(UNKNOWN)
        .and_then(|after| after.split_once('`'))
    else {
        return message.to_string();
    };
    if looks_like_ours(name) {
        message.to_string()
    } else {
        format!("unknown field <value>{rest}")
    }
}

/// Whether `name` is written like the names of node.toml.
fn looks_like_ours(name: &str) -> bool {
    name.len() <= KEY_NAME_MAX
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// `text` as a TOML table, its error as [`de_error`] says it.
fn table_of(text: &str) -> Result<toml::Table, String> {
    toml::from_str(text).map_err(|e: toml::de::Error| de_error(text, &e).to_string())
}

/// `text` (a node.toml) with its top-level `key` set to `value`. Every other key is kept, and the
/// result must still parse as a [`NodeToml`], so a key this release does not know is refused here
/// too: the keys that change at runtime (`admin_token_sha256`, `master_keys`, §4.8) are written
/// through this.
pub fn set_key(text: &str, key: &str, value: toml::Value) -> Result<String, String> {
    let mut table = table_of(text)?;
    table.insert(key.to_string(), value);
    let out = toml::to_string_pretty(&table).map_err(|e| e.to_string())?;
    NodeToml::parse(&out).map_err(|e| format!("not a node.toml any more: {e}"))?;
    Ok(out)
}

/// `text` (a node.toml) without its top-level `key`; every other key kept, and the result must
/// still parse as a [`NodeToml`] (`[vswitch]` removed at runtime).
pub fn remove_key(text: &str, key: &str) -> Result<String, String> {
    let mut table = table_of(text)?;
    table.remove(key);
    let out = toml::to_string_pretty(&table).map_err(|e| e.to_string())?;
    NodeToml::parse(&out).map_err(|e| format!("not a node.toml any more: {e}"))?;
    Ok(out)
}

/// What [`carry_over`] made of a node.toml.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CarriedOver {
    pub text: String,
    /// The names that changed and are not in it, such as `vswitch` or `firewall.admin_from`.
    pub left_out: Vec<String>,
}

/// `text`, the node.toml of another release, with what changed between `before` and `after`, two states
/// of the node.toml of the running release. Example: a new `control_token` goes into the file of the
/// release that a rollback would start.
///
/// Only names that `text` has are set or taken away. A release refuses a name that it does not know, and
/// this one cannot tell which names those are.
///
/// # Errors
/// One of the three is no TOML.
pub fn carry_over(text: &str, before: &str, after: &str) -> Result<CarriedOver, String> {
    let mut into = table_of(text)?;
    let mut left_out = Vec::new();
    carry(
        &mut into,
        &table_of(before)?,
        &table_of(after)?,
        "",
        &mut left_out,
    );
    Ok(CarriedOver {
        text: toml::to_string_pretty(&into).map_err(|e| e.to_string())?,
        left_out,
    })
}

/// [`carry_over`] for one section, whose names begin with `path`.
fn carry(
    into: &mut toml::Table,
    before: &toml::Table,
    after: &toml::Table,
    path: &str,
    left_out: &mut Vec<String>,
) {
    use toml::Value;
    for (name, new) in after {
        let old = before.get(name);
        if old == Some(new) {
            continue;
        }
        let at = format!("{path}{name}");
        match (into.get_mut(name), new) {
            (None, _) => left_out.push(at),
            (Some(Value::Table(into)), Value::Table(new)) => {
                let none = toml::Table::new();
                let old = old.and_then(Value::as_table).unwrap_or(&none);
                carry(into, old, new, &format!("{at}."), left_out);
            }
            (Some(place), new) => *place = new.clone(),
        }
    }
    for name in before.keys().filter(|name| !after.contains_key(*name)) {
        into.remove(name);
    }
}

/// The names in the node.toml `text` that `other` lacks or has with another value, such as `control_token`
/// or `firewall.admin_from`. What only `other` has is not in the list. The values are not said, and a name
/// that is not written like one of ours is `<value>`: it can be a token on a line of its own.
///
/// # Errors
/// One of the two is no TOML.
pub fn names_that_differ(text: &str, other: &str) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    differ(&table_of(text)?, &table_of(other)?, "", &mut names);
    Ok(names)
}

/// [`names_that_differ`] for one section, whose names begin with `path`.
fn differ(of: &toml::Table, other: &toml::Table, path: &str, names: &mut Vec<String>) {
    use toml::Value;
    for (name, value) in of {
        let name_said = if looks_like_ours(name) {
            name
        } else {
            "<value>"
        };
        match (value, other.get(name)) {
            (value, Some(same)) if value == same => {}
            (Value::Table(of), Some(Value::Table(other))) => {
                differ(of, other, &format!("{path}{name_said}."), names);
            }
            _ => names.push(format!("{path}{name_said}")),
        }
    }
}

#[cfg(test)]
#[path = "tests/node_toml_tests.rs"]
mod key_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// A release build keeps the firewall on and the admin port shut to everyone but
    /// `admin_from`; the local stack's switches work in a dev build only (OD6, n10).
    #[test]
    fn a_release_build_refuses_a_disabled_firewall_and_an_open_admin_port() {
        let off = Firewall {
            enabled: false,
            admin_from: vec![],
            peers: vec![],
        };
        let dev = off.policy(false);
        assert_eq!((dev.enabled, dev.admin_anyone), (false, true));
        assert!(dev.warnings.is_empty());
        let rel = off.policy(true);
        assert!(rel.enabled, "a release build keeps the firewall on");
        assert!(!rel.admin_anyone, "and the admin port open to nobody");
        assert_eq!(rel.warnings.len(), 2, "{:?}", rel.warnings);
        assert!(rel.warnings.iter().any(|w| w.contains("enabled = false")));
        assert!(rel.warnings.iter().any(|w| w.contains("admin_from")));
        let named = Firewall {
            enabled: true,
            admin_from: vec!["198.51.100.7/32".into()],
            peers: vec![],
        };
        let p = named.policy(true);
        assert_eq!((p.enabled, p.admin_anyone), (true, false));
        assert!(p.warnings.is_empty());
        assert_eq!(named.policy(false), p);
    }

    /// REVIEW28 B7-2 (the slowstart drill): the two start knobs are additive. A node.toml without
    /// them (every file written before) reads as none, one with them reads their seconds, and they
    /// survive a round trip through `to_toml`.
    #[test]
    fn b7_2_the_start_knobs_default_to_none_and_read_their_seconds() {
        const SEED: &str = "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
        let base = format!("node_id = 1\nseed = \"{SEED}\"\ncontrol_token = \"t\"\n");
        let old = NodeToml::parse(&format!("{base}[dev]\npoll_interval_secs = 2\n")).unwrap();
        assert_eq!(old.dev.start_step_budget_secs, None);
        assert_eq!(old.dev.start_delay_secs, None);
        let set = NodeToml::parse(&format!(
            "{base}[dev]\nstart_step_budget_secs = 20\nstart_delay_secs = 150\n"
        ))
        .unwrap();
        assert_eq!(
            set.dev.start_step_budget_secs,
            Some(crate::units::Secs::new(20))
        );
        assert_eq!(set.dev.start_delay_secs, Some(crate::units::Secs::new(150)));
        let back = NodeToml::parse(&set.to_toml()).unwrap();
        assert_eq!(back.dev, set.dev);
    }

    #[test]
    fn roundtrip() {
        let n = NodeToml {
            node_id: 1,
            seed: Seed::generate(),
            control_token: "eyJ".into(),
            control_url: Some("libsql://127.0.0.1:8080?tls=0".into()),
            admin_token_sha256: None,
            admin_token_set_at: None,
            master_keys: vec!["g0:AAAA".into()],
            net: vec![Net {
                iface: "eth0".into(),
                dhcp: true,
                ..Default::default()
            }],
            dns: vec!["185.12.64.1".into()],
            dns_fallback: vec![],
            ntp: vec![],
            ports: Ports::default(),
            data_dirs: vec!["/tmp/d0".into()],
            bind: None,
            dev: Dev::default(),
            iroh: Iroh {
                relays: vec!["http://10.0.2.2:3340".into()],
                address_lookup: Some("none".into()),
                port: Some(0),
                relay_roots: vec![],
            },
            tls: Tls::default(),
            firewall: Firewall::default(),
            vswitch: None,
            map: Default::default(),
            meta: Default::default(),
            offsite: Default::default(),
            memory: Default::default(),
            log_level: LogLevel::default(),
            native: None,
            logs: None,
        };
        let s = n.to_toml();
        let back = NodeToml::parse(&s).unwrap();
        assert_eq!(back.node_id, 1);
        assert_eq!(back.seed.0, n.seed.0);
        assert_eq!(back.ports.s3, 9000);
        assert_eq!(back.iroh, n.iroh);
        assert!(!back.iroh.n0_lookup());
        assert_eq!(back.master_keys, vec!["g0:AAAA".to_string()]);
        assert_eq!(back.dev.generation_overlap_secs, None);
        // a node.toml from before the section: n0's defaults
        let old = s.split("[iroh]").next().unwrap();
        assert_eq!(NodeToml::parse(old).unwrap().iroh, Iroh::default());
    }

    /// A node.toml cut short or edited by hand fails to parse, and init and s3d log why (CHAOS27
    /// bad-config). The broken line may be the node's seed or its Turso token: the error names
    /// the line and the column, never the text, in its Display and its Debug alike.
    #[test]
    fn a_node_toml_that_does_not_parse_is_reported_by_line_never_by_its_text() {
        let secret = "c2VjcmV0LXNlZWQtYnl0ZXMtdGhhdC1tdXN0LW5vdC1sZWFr";
        for text in [
            format!("node_id = 1\nseed = \"base64:{secret}\ncontrol_url = \"x\"\n"),
            format!("node_id = 1\ncontrol_token = {secret}\n"),
            format!("node_id = 1\nseed = \"base64:{secret}\"\n[[[\n"),
        ] {
            let e = NodeToml::parse(&text).expect_err("does not parse");
            let shown = format!("{e} {e:?}");
            assert!(
                !shown.contains(secret),
                "the error quotes node.toml: {shown}"
            );
            assert!(shown.contains("line "), "the error says where: {shown}");
        }
    }

    /// ARCH27 RF10 (K11-1's sibling): a value of the wrong type was named by toml's message with
    /// the value itself - a seed or a token pasted under the wrong key reached init's log. The
    /// error says where and what was expected, never the value.
    #[test]
    fn k11_a_node_toml_value_of_the_wrong_type_is_never_quoted() {
        let secret = "c2VjcmV0LXRva2VuLWluLXRoZS13cm9uZy1wbGFjZQ";
        for text in [
            format!("node_id = \"{secret}\"\nseed = \"base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\"\ncontrol_token = \"x\"\n"),
            "node_id = 1\nseed = \"base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\"\ncontrol_token = 424242424242\n".to_string(),
        ] {
            let e = NodeToml::parse(&text).expect_err("does not parse");
            let shown = format!("{e} {e:?}");
            assert!(!shown.contains(secret), "{shown}");
            assert!(!shown.contains("424242424242"), "{shown}");
            assert!(shown.contains("expected"), "it says what was expected: {shown}");
        }
    }

    /// TESTREVIEW27 (node_toml.rs:686, ARCH27 K11-1): `set_key` and `remove_key` on a broken
    /// node.toml said only `is_err()`, and their error was toml's own, which quotes the line: the
    /// seed or the control token. Now it says where and what, as `parse` does.
    #[test]
    fn set_key_on_a_broken_node_toml_never_quotes_it() {
        let secret = "c2VjcmV0LXNlZWQtbmV2ZXItaW4tYS1sb2c";
        for text in [
            format!("node_id = 1\nseed = \"base64:{secret}\ncontrol_url = \"x\"\n"),
            format!("node_id = 1\ncontrol_token = {secret}\n"),
            format!("node_id = 1\nseed = \"base64:{secret}\"\n[[[\n"),
        ] {
            for e in [
                set_key(
                    &text,
                    "admin_token_sha256",
                    toml::Value::String("aa".into()),
                )
                .unwrap_err(),
                remove_key(&text, "master_keys").unwrap_err(),
            ] {
                assert!(!e.contains(secret), "the error quotes node.toml: {e}");
                assert!(e.contains("line "), "the error says where: {e}");
            }
        }
    }

    /// ARCH27 RF10 (PATTERN "Debug derived over secrets", node_toml.rs:7-12): node.toml's
    /// derived `Debug` printed the control token; the off-site password and key were hidden only
    /// by a hand-written impl. Each is a `Secret` now: a logged `NodeToml` shows none of them, and
    /// node.toml itself still carries them (written, read back).
    #[test]
    fn k11_a_logged_node_toml_shows_none_of_its_secrets() {
        let token = "eyJrMTEtY29udHJvbC10b2tlbg.never-in-a-log";
        let password = "dav-password-never-in-a-log";
        let key = "b2Zmc2l0ZS1rZXktbmV2ZXItaW4tYS1sb2cxMjM0NTY=";
        // the seed: bytes 1..=32, so neither its base64 nor its bytes can be a coincidence
        let seed = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=";
        let text = format!(
            "node_id = 9\nseed = \"base64:{seed}\"\ncontrol_token = \"{token}\"\n\n[offsite]\nurl = \"https://dav.example.net/azlin/\"\nuser = \"u1\"\npassword = \"{password}\"\nkey = \"{key}\"\n"
        );
        let n = NodeToml::parse(&text).unwrap();
        assert_eq!(n.seed.0[..3], [1, 2, 3], "the seed was read");
        let shown = format!("{n:?} {n:#?} {:?} {:?}", n.offsite, n.seed);
        for s in [seed, token, password, key, "1, 2, 3, 4"] {
            assert!(!shown.contains(s), "{s} in {shown}");
        }
        assert!(shown.contains("dav.example.net"), "the rest shows: {shown}");
        // a node.toml that reaches a log goes through the scrubber: none of them is left (TESTREVIEW27
        // report 4, the seed)
        let tag = |b: &[u8]| format!("{:06x}", b.len());
        let logged = crate::scrub::scrub(&n.to_toml(), &|_| false, &tag);
        for s in [seed, token, password, key] {
            assert!(!logged.contains(s), "{s} in the log line: {logged}");
        }
        assert!(logged.contains("node_id = 9"), "{logged}");
        let back = NodeToml::parse(&n.to_toml()).unwrap();
        assert_eq!(back.control_token.expose(), token);
        assert_eq!(
            back.offsite.password.as_ref().map(|p| p.expose().as_str()),
            Some(password)
        );
        assert_eq!(
            back.offsite.key.as_ref().map(|k| k.expose().as_str()),
            Some(key)
        );
        assert_eq!(back.offsite, n.offsite);
    }

    #[test]
    fn set_key_changes_one_key_and_keeps_every_other_one() {
        let n = NodeToml {
            node_id: 7,
            seed: Seed::generate(),
            control_token: "eyJ".into(),
            control_url: None,
            admin_token_sha256: Some("aa".repeat(32)),
            admin_token_set_at: None,
            master_keys: vec![],
            net: vec![Net {
                iface: "eth0".into(),
                addr: vec!["203.0.113.10/32".into()],
                gateway4: Some("203.0.113.1".into()),
                ..Default::default()
            }],
            dns: vec!["185.12.64.1".into()],
            dns_fallback: vec![],
            ntp: vec![],
            ports: Ports::default(),
            data_dirs: vec![],
            bind: None,
            dev: Dev {
                generation_overlap_secs: Some(crate::units::Secs::new(20)),
                ..Default::default()
            },
            iroh: Iroh::default(),
            tls: Tls {
                enabled: true,
                plain_port: Some(9000),
                plain_after_cert: false,
                extra_roots: vec![],
                control_roots: vec![],
            },
            firewall: Firewall::default(),
            vswitch: None,
            map: Default::default(),
            meta: Default::default(),
            offsite: Default::default(),
            memory: Default::default(),
            log_level: LogLevel::default(),
            native: None,
            logs: None,
        };
        let text = n.to_toml();
        let out = set_key(
            &text,
            "admin_token_sha256",
            toml::Value::String("bb".repeat(32)),
        )
        .unwrap();
        let back = NodeToml::parse(&out).unwrap();
        assert_eq!(back.admin_token_sha256, Some("bb".repeat(32)));
        assert_eq!((back.node_id, back.seed.0), (7, n.seed.0));
        assert_eq!(back.control_token.expose(), "eyJ");
        assert_eq!(back.net[0].gateway4.as_deref(), Some("203.0.113.1"));
        assert_eq!(
            back.dev.generation_overlap_secs,
            Some(crate::units::Secs::new(20))
        );
        assert_eq!(back.tls, n.tls, "the [tls] section stays");
        let of_a_newer_release = format!("future_knob = 3\n{text}");
        let why = set_key(
            &of_a_newer_release,
            "admin_token_sha256",
            toml::Value::String("bb".repeat(32)),
        )
        .unwrap_err();
        assert!(why.contains("future_knob"), "it names the key: {why}");
        let anchors = toml::Value::Array(vec![toml::Value::String("g1:AAAA".into())]);
        let out = set_key(&out, "master_keys", anchors).unwrap();
        let keys = NodeToml::parse(&out).unwrap().master_keys;
        assert_eq!(keys, vec!["g1:AAAA".to_string()]);
        let one = toml::Value::Integer(1);
        assert!(set_key("not = [toml", "x", one).is_err());
        let word = toml::Value::String("one".into());
        let broken = set_key(&out, "node_id", word);
        assert!(broken.is_err(), "the result must still be a node.toml");
    }

    #[test]
    fn a_node_toml_without_a_firewall_section_has_it_on_and_both_sections_round_trip() {
        let mut n = NodeToml {
            node_id: 3,
            seed: Seed::generate(),
            control_token: "eyJ".into(),
            control_url: None,
            admin_token_sha256: None,
            admin_token_set_at: None,
            master_keys: vec![],
            net: vec![],
            dns: vec![],
            dns_fallback: vec![],
            ntp: vec![],
            ports: Ports::default(),
            data_dirs: vec![],
            bind: None,
            dev: Dev::default(),
            iroh: Iroh::default(),
            tls: Tls::default(),
            firewall: Firewall::default(),
            vswitch: None,
            map: Default::default(),
            meta: Default::default(),
            offsite: Default::default(),
            memory: Default::default(),
            log_level: LogLevel::default(),
            native: None,
            logs: None,
        };
        let text = n.to_toml();
        assert!(
            !text.contains("[vswitch]"),
            "no vSwitch, no section: {text}"
        );
        let old = text.split("[firewall]").next().unwrap();
        let back = NodeToml::parse(old).unwrap();
        assert!(
            back.firewall.enabled,
            "no [firewall] section: the firewall is on (the safe default; the local stack turns it off)"
        );
        assert!(Firewall::default().enabled);
        assert_eq!(back.vswitch, None, "and no vSwitch");
        n.firewall = Firewall {
            enabled: true,
            admin_from: vec!["198.51.100.7/32".into()],
            peers: vec!["203.0.113.11".into(), "203.0.113.12".into()],
        };
        n.vswitch = Some(Vswitch {
            vlan_id: 4000,
            address: "10.42.0.13/24".into(),
            mtu: DEFAULT_VSWITCH_MTU,
            iface: None,
        });
        let back = NodeToml::parse(&n.to_toml()).unwrap();
        assert_eq!(back.firewall, n.firewall);
        assert_eq!(back.vswitch, n.vswitch);
        let v: Vswitch = toml::from_str("vlan_id = 4001\naddress = \"10.42.0.1/24\"\n").unwrap();
        assert_eq!(v.mtu, 1400, "the private network's MTU unless set");
    }

    #[test]
    fn remove_key_drops_one_section_and_keeps_every_other_key() {
        let text = "node_id = 3\nseed = \"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\"\ncontrol_token = \"eyJ\"\n\n[vswitch]\nvlan_id = 4000\naddress = \"10.42.0.13/24\"\n";
        let out = remove_key(text, "vswitch").unwrap();
        assert!(
            !out.contains("vswitch") && !out.contains("vlan_id"),
            "{out}"
        );
        assert!(out.contains("control_token"), "the other keys stay: {out}");
        let of_a_newer_release = format!("future_knob = 3\n{text}");
        assert!(remove_key(&of_a_newer_release, "vswitch")
            .unwrap_err()
            .contains("future_knob"));
        assert!(remove_key("not = [toml", "x").is_err());
        assert!(
            remove_key(text, "node_id").is_err(),
            "the result must still be a node.toml"
        );
    }

    #[test]
    fn a_node_toml_without_a_tls_section_serves_plain_http_as_before() {
        let n = NodeToml {
            node_id: 2,
            seed: Seed::generate(),
            control_token: "eyJ".into(),
            control_url: None,
            admin_token_sha256: None,
            admin_token_set_at: None,
            master_keys: vec![],
            net: vec![],
            dns: vec![],
            dns_fallback: vec![],
            ntp: vec![],
            ports: Ports::default(),
            data_dirs: vec![],
            bind: None,
            dev: Dev::default(),
            iroh: Iroh::default(),
            tls: Tls::default(),
            firewall: Firewall::default(),
            vswitch: None,
            map: Default::default(),
            meta: Default::default(),
            offsite: Default::default(),
            memory: Default::default(),
            log_level: LogLevel::default(),
            native: None,
            logs: None,
        };
        let text = n.to_toml();
        let old = text.split("[tls]").next().unwrap();
        let back = NodeToml::parse(old).unwrap();
        assert_eq!(back.tls, Tls::default());
        assert!(!back.tls.enabled, "no section: plain HTTP on ports.s3");
        let on = format!("{old}\n[tls]\nenabled = true\nplain_port = 9000\n");
        let back = NodeToml::parse(&on).unwrap();
        assert!(back.tls.enabled);
        assert_eq!(back.tls.plain_port, Some(9000));
        assert!(
            !back.tls.plain_after_cert,
            "the plain port serves until the first certificate"
        );
    }

    /// K10: a release build keeps time whatever node.toml says; a dev build (a local VM) may
    /// switch it off.
    #[test]
    fn k10_a_release_build_ignores_ntp_off() {
        let off = ["off".to_string()];
        let mut defaults = DEFAULT_NTP.map(String::from).to_vec();
        defaults.extend(FALLBACK_NTP.map(String::from));
        assert_eq!(ntp_servers_for(&off, true), (defaults, true));
        assert_eq!(ntp_servers_for(&off, false), (Vec::new(), false));
        let named = ["off".to_string(), "10.0.2.2".to_string()];
        let (servers, ignored) = ntp_servers_for(&named, true);
        assert!(ignored && servers.first().map(String::as_str) == Some("10.0.2.2"));
        assert_eq!(ntp_servers_for(&[], true), (ntp_servers(&[]), false));
    }

    #[test]
    fn ntp_off_asks_no_server_so_an_offline_vm_boots_without_waiting_for_one() {
        assert!(ntp_servers(&["off".to_string()]).is_empty());
        assert!(ntp_servers(&[" OFF ".to_string()]).is_empty());
        let mut named = vec!["10.0.2.2".to_string()];
        named.extend(FALLBACK_NTP.map(String::from));
        assert_eq!(
            ntp_servers(&["10.0.2.2".to_string(), " ".to_string()]),
            named,
            "blank entries are dropped; the addresses come after the named ones"
        );
        let mut defaults = DEFAULT_NTP.map(String::from).to_vec();
        defaults.extend(FALLBACK_NTP.map(String::from));
        assert_eq!(ntp_servers(&[]), defaults);
    }

    #[test]
    fn the_iroh_port_is_fixed_by_default_so_the_firewall_and_the_refresh_can_name_it() {
        assert_eq!(Iroh::default().udp_port(), DEFAULT_IROH_PORT);
        assert_eq!(DEFAULT_IROH_PORT, 7001);
        let random = Iroh {
            port: Some(0),
            ..Default::default()
        };
        assert_eq!(
            random.udp_port(),
            0,
            "0: a random port (several nodes on one host)"
        );
        let other = Iroh {
            port: Some(7101),
            ..Default::default()
        };
        assert_eq!(other.udp_port(), 7101);
    }

    #[test]
    fn ntp_has_addresses_to_ask_when_dns_fails_at_boot() {
        let servers = ntp_servers(&[]);
        assert!(FALLBACK_NTP
            .iter()
            .all(|ip| ip.parse::<std::net::IpAddr>().is_ok()));
        assert!(
            servers.ends_with(&FALLBACK_NTP.map(String::from)),
            "{servers:?}"
        );
    }
}
