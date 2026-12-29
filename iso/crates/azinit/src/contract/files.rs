//! The names under `/run/azlin` that init and its children share (REVIEW28 X-AR4-3; ARCH28 RF28
//! step 2). `ready`, `failed`, `kernel` and the rest were literals on both sides of the hand-over
//! of an upgrade; the directories each had a constant in the module of whoever defined it first.
//! Each name is defined here once; the modules that used to define them re-export these.

/// init's runtime directory on tmpfs; it stays root's.
pub const RUN_DIR: &str = "/run/azlin";
/// init's copy of node.toml, which only root reads. A program gets its part of it over standard input
/// ([`super::started`]).
pub const NODE_TOML: &str = "/run/azlin/node.toml";
/// The most bytes that are read of a node.toml, by init at the start and for a change.
pub const NODE_TOML_MAX: u64 = 1 << 20;
/// logship's directory: what it shipped and the block's addresses.
pub const LOGSHIP_DIR: &str = "/run/azlin/logship";
/// What logship's scrubber is told to keep readable (the block's node addresses).
pub const LOGSHIP_ALLOW: &str = "/run/azlin/logship/allow";
/// What logship says it shipped (`<boot> <seq>`).
pub const SHIPPED: &str = "/run/azlin/logship/shipped";
/// The log ring on tmpfs, before a data disk is there (and when none is).
pub const LOG_RING: &str = "/run/azlin/log";
/// The rings on the data disks for logship, which sees no data disk: init binds the `.azlin-log` of the
/// disk `azlin-data1` at `/run/azlin/ring/azlin-data1`, to be read only.
pub const DISK_RINGS: &str = "/run/azlin/ring";

/// s3d's requests to init: a file named after the request ([`super::requests`]).
pub const DISK_REQUESTS: &str = "/run/azlin/disks";
/// init's readings and answers for s3d, root's so s3d cannot forge them: the disks' health, the
/// blank list, the answers to formats, the labels.
pub const HEALTH_DIR: &str = "/run/azlin/health";
/// The list of the whole disks that read blank, in [`HEALTH_DIR`].
pub const BLANK_DISKS: &str = "blank-disks.json";
/// The data labels init finds on the node's disks, mounted or not, in [`HEALTH_DIR`]: s3d gives a
/// new disk none of them (REVIEW28 B7-15).
pub const LABELS: &str = "labels.json";
/// s3d's requests to change node.toml; init answers each with `<id>.done` or `<id>.failed`.
pub const CONFIG_DIR: &str = "/run/azlin/config";
/// The block's peers s3d leaves for the node firewall, and the file in it.
pub const FIREWALL_DIR: &str = "/run/azlin/firewall";
/// The peers file in [`FIREWALL_DIR`].
pub const PEERS_FILE: &str = "/run/azlin/firewall/peers.json";
/// What init's network extras did, for s3d's `/admin/status`, in [`HEALTH_DIR`]: init replaces the
/// file at each change, and a lock that names the folder holds for the new one too.
pub const NET_STATUS: &str = "/run/azlin/health/netx.json";

/// The hand-over of an upgrade: s3d stages the release here and writes `ready`; init checks it
/// again, stages it in the other ESP slot and loads it for kexec.
pub mod next {
    /// The directory (s3d's).
    pub const DIR: &str = "/run/azlin/next";
    /// s3d is done staging: one line, the version.
    pub const READY: &str = "ready";
    /// init refused the hand-over: why.
    pub const FAILED: &str = "failed";
    /// The kernel.
    pub const KERNEL: &str = "kernel";
    /// The operator's permission to go below the release floor.
    pub const DOWNGRADE: &str = "downgrade.sig";
    /// The signed manifest and its signature.
    pub const MANIFEST: &str = "manifest.json";
    pub const MANIFEST_SIG: &str = "manifest.sig";
    /// The phone approvals of the activation and the approver lists to check them against.
    pub const APPROVALS: &str = "approvals";
    pub const APPROVERS: &str = "approvers.json";
}
