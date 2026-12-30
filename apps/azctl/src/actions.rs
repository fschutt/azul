//! What AzCtl asks azctl to do, as arguments - plain Rust, no azul types.
//!
//! Every command runs as `azctl --json --env <env> <args...>` ([`full_args`]). A paid or
//! destructive one is an [`ActionRequest`]: its PLAN is the arguments plus `--dry-run`, and
//! after the operator's confirm its RUN is the plan's arguments with `--dry-run` replaced by
//! `--yes` (iso/docs/AZCTL-JSON.md, "Plan, confirm, run"). The builders here check a form's
//! fields before anything runs.

use crate::l10n::{t, t_args, Arg};

/// The actions AzCtl drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionKind {
    BlockOrder,
    NodeProvision,
    OverflowUp,
    RolloutStart,
    RolloutHalt,
    RolloutResume,
    Rollback,
    DiskEvacuate,
    DiskRebalance,
    SecretsRotate,
    IssuerKeys,
    Revoke,
    LinkUnblock,
    ReportsDecide,
    PaymentsAccept,
    PaymentsStopMandate,
    AuthorityRespond,
    NodeAdminRotate,
    SecretsAnchor,
    /// `block rekey <block>` (M11): a new key for the block's sealed secrets, sealed to each of
    /// its servers; everything sealed to the old key sealed again.
    BlockRekey,
    /// `node token give <node>`: a fresh database token handed to one server over its admin API
    /// (after the control database was made again).
    NodeTokenGive,
    /// `dev down --wipe`: the local environment stopped and its data deleted.
    DevDownWipe,
    /// `dev drive delete <id>`: a test drive, its key and its bucket.
    DevDriveDelete,
    /// `dev use-local`: every Azlin app on this computer on the local environment.
    DevUseLocal,
    /// `dev use-default`: the apps back where they were.
    DevUseDefault,
    /// `finance filed <kind> <period> <reference>`: a return recorded as filed.
    FinanceFiled,
    /// `finance post`: the paid checkouts booked into the tax journal.
    FinancePost,
    /// `finance yearend --post --year Y`: the year's closing bookings, its figures frozen.
    FinanceYearend,
    /// `payments cash activate <code> --received <cents>`: cash by post arrived (CONTRACT cash v1).
    CashActivate,
    /// `payments cash reject <code> --reason ..`: the customer's app shows the reason.
    CashReject,
    /// `drives ban <drive> --reason .. --grace <hours>` (CONTRACT ban v1).
    DrivesBan,
    /// `drives unban <drive>`.
    DrivesUnban,
    /// `drives delete-objects <drive> (--share <link> | --key <k> ...) --reason ..`.
    DrivesDeleteObjects,
    /// `dns failover enable` (D36): the records, the certificate, the signed switch.
    FailoverEnable,
    /// `dns failover disable`: the signed switch off; records and certificates stay.
    FailoverDisable,
    /// `cert schedule`: the daily renewal job of this computer.
    CertSchedule,
    /// `vswitch set`: the nodes onto the vSwitch, or off it.
    VswitchSet,
    /// `dns forget <name> --node <n>`: a stale name forgotten.
    DnsForget,
    /// `prices apply <draft> [--from ..]`: the draft signed as the next price ladder version.
    PricesApply,
    /// `prices schedule ...`: a version's customers moved to another version's prices.
    PricesSchedule,
    /// `prices draft seed`: the seed drafts.
    PricesDraftSeed,
    /// `prices draft compute <name> ...`: the ladder function's tiers as a draft.
    PricesDraftCompute,
    /// `server add ...`: a new server registered, its details and costs sealed, the map draft.
    ServerAdd,
    /// `server drain <id>`: the server's disks start draining in the map draft.
    ServerDrain,
    /// `server remove <id>`: the server's disks go out in the map draft.
    ServerRemove,
    /// `disk replace <serial>`: the disk drains, its successor starts burn-in.
    DiskReplace,
    /// `map apply`: the draft signed with the map key and published.
    MapApply,
    /// `disk burnin <node> <disk> --confirm <serial>`: 3 to 4 days of writes, reads and
    /// self-tests; the disk's free space is overwritten.
    DiskBurnin,
    /// `disk burnin-abort <node> <disk>`: the run stops, the disk stays untested.
    DiskBurninAbort,
    /// `disk compact <id>`: the disk out of service while its volumes are rewritten, then back.
    DiskCompact,
    /// `secrets init --local`: a secrets repo on this computer.
    SecretsInit,
    /// `image activate <slug> <version> --approval <file> --confirm <version>`: a verified image
    /// becomes the one the servers of its profiles install.
    ImageActivate,
    /// `image retire <slug> <version>`: an image no desired release names any more.
    ImageRetire,
    /// `image gc`: the chunks retired images left.
    ImageGc,
    /// `offsite repair --node <n> --bucket <b> --key <k>`: an object's lost chunks back from
    /// the off-site copy.
    OffsiteRepair,
    /// `disk weight <disk> <weight_milli>`: a suspect disk gets less to hold, in the map draft.
    DiskWeight,
    /// `disk state <disk> <state>`: a disk drains or goes out, in the map draft.
    DiskState,
    /// `dev disk evacuate --node <n> --disk <label>`: everything off a disk of the local
    /// environment (the block store's evacuation, or the v1 store's next map epoch draining it).
    DevDiskEvacuate,
    /// `bucket sweep <bucket>`: a bucket move whose sweep is pending finished (the Buckets
    /// card's Finish move): the old block's late writes and deletes brought over.
    BucketSweep,
    /// A change of the Go-live page's screens (crate::golive): certificates, cloud services, DNS,
    /// the backups' schedule, the restore drill, vouchers.
    GoLive(crate::golive::Plan),
    /// A change of the Setup page, by its label (`setup <what>`): the screen that runs it names
    /// it in words and says which secret its run gets ([`crate::setup::SetupAction`]).
    Setup(&'static str),
}

impl ActionKind {
    /// The command path, as the action document names it (`"block order"`).
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            ActionKind::BlockOrder => "block order",
            ActionKind::NodeProvision => "node provision",
            ActionKind::OverflowUp => "overflow up",
            ActionKind::RolloutStart => "rollout start",
            ActionKind::RolloutHalt => "rollout halt",
            ActionKind::RolloutResume => "rollout resume",
            ActionKind::Rollback => "rollback",
            ActionKind::DiskEvacuate => "disk evacuate",
            ActionKind::DiskRebalance => "disk rebalance",
            ActionKind::SecretsRotate => "secrets rotate",
            ActionKind::IssuerKeys => "secrets issuer-keys",
            ActionKind::Revoke => "revoke",
            ActionKind::LinkUnblock => "link unblock",
            ActionKind::ReportsDecide => "reports decide",
            ActionKind::PaymentsAccept => "payments accept",
            ActionKind::PaymentsStopMandate => "payments stop-mandate",
            ActionKind::AuthorityRespond => "authority respond",
            ActionKind::NodeAdminRotate => "secrets rotate",
            ActionKind::SecretsAnchor => "secrets anchor",
            ActionKind::BlockRekey => "block rekey",
            ActionKind::NodeTokenGive => "node token give",
            ActionKind::DevDownWipe => "dev down",
            ActionKind::DevDriveDelete => "dev drive delete",
            ActionKind::DevUseLocal => "dev use-local",
            ActionKind::DevUseDefault => "dev use-default",
            ActionKind::FinanceFiled => "finance filed",
            ActionKind::FinancePost => "finance post",
            ActionKind::FinanceYearend => "finance yearend",
            ActionKind::CashActivate => "payments cash activate",
            ActionKind::CashReject => "payments cash reject",
            ActionKind::DrivesBan => "drives ban",
            ActionKind::DrivesUnban => "drives unban",
            ActionKind::DrivesDeleteObjects => "drives delete-objects",
            ActionKind::FailoverEnable => "dns failover enable",
            ActionKind::FailoverDisable => "dns failover disable",
            ActionKind::CertSchedule => "cert schedule",
            ActionKind::VswitchSet => "vswitch set",
            ActionKind::DnsForget => "dns forget",
            ActionKind::PricesApply => "prices apply",
            ActionKind::PricesSchedule => "prices schedule",
            ActionKind::PricesDraftSeed => "prices draft seed",
            ActionKind::PricesDraftCompute => "prices draft compute",
            ActionKind::ServerAdd => "server add",
            ActionKind::ServerDrain => "server drain",
            ActionKind::ServerRemove => "server remove",
            ActionKind::DiskReplace => "disk replace",
            ActionKind::MapApply => "map apply",
            ActionKind::DiskBurnin => "disk burnin",
            ActionKind::DiskBurninAbort => "disk burnin-abort",
            ActionKind::DiskCompact => "disk compact",
            ActionKind::SecretsInit => "secrets init",
            ActionKind::ImageActivate => "image activate",
            ActionKind::ImageRetire => "image retire",
            ActionKind::ImageGc => "image gc",
            ActionKind::OffsiteRepair => "offsite repair",
            ActionKind::DiskWeight => "disk weight",
            ActionKind::DiskState => "disk state",
            ActionKind::DevDiskEvacuate => "dev disk evacuate",
            ActionKind::BucketSweep => "bucket sweep",
            ActionKind::GoLive(p) => p.label(),
            ActionKind::Setup(label) => label,
        }
    }

    /// Whether the run takes long (it waits on servers or nodes): its progress shows, and it can
    /// be cancelled.
    #[must_use]
    pub fn long_running(self) -> bool {
        matches!(
            self,
            ActionKind::BlockOrder
                | ActionKind::NodeProvision
                | ActionKind::OverflowUp
                | ActionKind::RolloutStart
                | ActionKind::NodeAdminRotate
                | ActionKind::SecretsAnchor
                | ActionKind::DevDownWipe
                | ActionKind::BucketSweep
        ) || matches!(self, ActionKind::GoLive(p) if p.long_running())
            || matches!(self, ActionKind::Setup(label) if crate::setup::long_running(label))
    }
}

/// An action and its arguments (without `--dry-run` / `--yes`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionRequest {
    pub kind: ActionKind,
    pub args: Vec<String>,
}

impl ActionRequest {
    fn new(kind: ActionKind, args: Vec<String>) -> Self {
        Self { kind, args }
    }

    /// The plan: the arguments and `--dry-run`.
    #[must_use]
    pub fn plan_args(&self) -> Vec<String> {
        let mut args = self.args.clone();
        args.push(DRY_RUN.to_string());
        args
    }

    /// The run after the confirm: the arguments and `--yes`.
    #[must_use]
    pub fn run_args(&self) -> Vec<String> {
        run_args_from_plan(&self.plan_args())
    }

    /// The command path (`"block order"`).
    #[must_use]
    pub fn label(&self) -> &'static str {
        self.kind.label()
    }

    /// The request its plan `plan` named, for the confirmed run: what the operator confirmed is
    /// what runs (TESTREVIEW27 53-55). A map or price draft's fingerprint (`--draft-hash`: azctl
    /// refuses a draft changed since), the export file a restore's plan opened (not the newest
    /// one again), who made it, and that its token master is lost when the plan's warning said so.
    /// Anything else runs as it was planned.
    #[must_use]
    pub fn planned(&self, plan: &crate::model::ActionDoc) -> ActionRequest {
        let mut r = self.clone();
        match self.kind {
            ActionKind::MapApply | ActionKind::PricesApply => {
                if let Some(h) = plan.details["draft_hash"].as_str().filter(|h| !h.is_empty()) {
                    if let Some(at) = r.args.iter().position(|a| a == "--draft-hash") {
                        let end = (at + 2).min(r.args.len());
                        r.args.drain(at..end);
                    }
                    r.args.extend(["--draft-hash".to_string(), h.to_string()]);
                }
            }
            ActionKind::GoLive(crate::golive::Plan::BackupRestore) => {
                use azctl::api::OldMaster;
                if let Some(f) = plan.details["file"].as_str().filter(|f| !f.is_empty()) {
                    let old_master = match plan.details["old_master"].as_str() {
                        Some("lost") => OldMaster::Lost,
                        // azctl refuses the run when it is another token master after all
                        Some(_) | None => OldMaster::Needed,
                    };
                    let call = crate::golive::Call::BackupRestore {
                        file: Some(f.to_string()),
                        sha256: plan.details["sha256"].as_str().map(str::to_string),
                        maker: plan.details["maker"].as_str().map(str::to_string),
                        old_master,
                        dry_run: true,
                    };
                    r = crate::golive::request(crate::golive::Plan::BackupRestore, &call);
                }
            }
            _ => {}
        }
        r
    }

    /// See [`ActionKind::long_running`].
    #[must_use]
    pub fn long_running(&self) -> bool {
        self.kind.long_running()
    }
}

const DRY_RUN: &str = "--dry-run";
const YES: &str = "--yes";

/// The run's arguments from a plan's: `--dry-run` replaced by `--yes`.
#[must_use]
pub fn run_args_from_plan(plan: &[String]) -> Vec<String> {
    let mut args: Vec<String> = plan.iter().filter(|a| *a != DRY_RUN).cloned().collect();
    if !args.iter().any(|a| a == YES) {
        args.push(YES.to_string());
    }
    args
}

/// The whole argument list of a run: `--json`, `--env <env>` when the environment is known,
/// then `args`.
#[must_use]
pub fn full_args(env: Option<&str>, args: &[String]) -> Vec<String> {
    let mut out = vec!["--json".to_string()];
    if let Some(env) = env {
        out.push("--env".to_string());
        out.push(env.to_string());
    }
    out.extend(args.iter().cloned());
    out
}

/// `items` as owned strings.
fn words(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

/// The most servers one order takes.
const MAX_ORDER: u32 = 20;

/// `text` typed for `what` (a key of the resources) that is not a number.
fn not_number(what: &str, text: &str) -> String {
    t_args("azctl-form-not-number", &[("what", Arg::from(t(what))), ("text", Arg::from(text.trim()))])
}

/// `text` typed for `what` (a key of the resources) that is not a whole number.
fn not_whole(what: &str, text: &str) -> String {
    t_args("azctl-form-not-whole", &[("what", Arg::from(t(what))), ("text", Arg::from(text.trim()))])
}

/// A required field, trimmed (`what`: a key of the resources naming it).
fn required<'a>(value: &'a str, what: &str) -> Result<&'a str, String> {
    let v = value.trim();
    if v.is_empty() {
        Err(t_args("azctl-form-missing", &[("what", Arg::from(t(what)))]))
    } else if v.starts_with('-') {
        // The names of servers, disks and drives come out of answers of the servers, and most stand alone in the command: `--yes` would be a switch there.
        Err(t_args("azctl-form-is-a-switch", &[("what", Arg::from(t(what))), ("value", Arg::from(v))]))
    } else {
        Ok(v)
    }
}

/// A record's id: a whole number above zero.
fn record_id(id: &str, what: &str) -> Result<i64, String> {
    match id.trim().parse::<i64>() {
        Ok(n) if n > 0 => Ok(n),
        _ => Err(t_args(
            "azctl-form-not-positive",
            &[("what", Arg::from(t(what))), ("id", Arg::from(id.trim()))],
        )),
    }
}

/// `flag value` when `value` is not blank.
fn optional(args: &mut Vec<String>, flag: &str, value: &str) {
    let v = value.trim();
    if !v.is_empty() {
        args.push(flag.to_string());
        args.push(v.to_string());
    }
}

/// `block order --type T --count N [--locations L] [--uplink-10g]`.
///
/// # Errors
/// A missing type, a count that is not a whole number from 1 to 20.
pub fn block_order(
    server_type: &str,
    count: &str,
    locations: &str,
    uplink_10g: bool,
) -> Result<ActionRequest, String> {
    // the provider's product; empty leaves the choice to azctl
    let server_type = server_type.trim();
    let n: u32 = count
        .trim()
        .parse()
        .map_err(|_| not_whole("azctl-what-count", count))?;
    if !(1..=MAX_ORDER).contains(&n) {
        return Err(t_args(
            "azctl-form-order-count",
            &[("max", Arg::from(MAX_ORDER)), ("n", Arg::from(n))],
        ));
    }
    let mut args = words(&["block", "order"]);
    if !server_type.is_empty() {
        args.push("--type".to_string());
        args.push(server_type.to_string());
    }
    args.push("--count".to_string());
    args.push(n.to_string());
    let locations: Vec<&str> = locations
        .split(',')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if !locations.is_empty() {
        args.push("--locations".to_string());
        args.push(locations.join(","));
    }
    if uplink_10g {
        args.push("--uplink-10g".to_string());
    }
    Ok(ActionRequest::new(ActionKind::BlockOrder, args))
}

/// The provisioning form's fields.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProvisionForm<'a> {
    /// The provider's id of a server it has, or with `create` the name of the virtual server to
    /// create.
    pub server: &'a str,
    pub block: &'a str,
    pub slot: &'a str,
    /// A server type the provider creates a virtual server of (empty: a server it has).
    pub create: &'a str,
    /// Where the created server goes (only with `create`; empty: the provider's own).
    pub location: &'a str,
    /// The server's IPv4 when the provider does not tell (optional).
    pub ip: &'a str,
    /// The disk the image goes to (a dedicated server's; a virtual server's is its first disk).
    pub boot_disk: &'a str,
    /// The data disks, comma- or space-separated (a dedicated server needs at least one).
    pub data_disks: &'a str,
    /// The SSD for the metadata (optional; empty: the metadata stays on the data disks, twice).
    pub meta_disk: &'a str,
    /// The rescue system's SSH host key fingerprint as the provider's console shows it (optional;
    /// node.toml then goes only to a rescue system that shows it, ARCH27 C43).
    pub host_key: &'a str,
}

/// `node provision <server> --block B --slot S [--create T --location L] [--ip IP]
/// [--boot-disk D] [--data-disk D]... [--meta-disk D] [--host-key SHA256:...]`.
///
/// # Errors
/// A missing server or block, a slot that is not a number, a dedicated server (no type to
/// create) without its boot disk or a data disk (azctl refuses one without).
pub fn node_provision(form: &ProvisionForm<'_>) -> Result<ActionRequest, String> {
    let server = required(form.server, "azctl-what-server")?;
    let block = required(form.block, "azctl-what-block")?;
    let slot: u32 = form
        .slot
        .trim()
        .parse()
        .map_err(|_| not_number("azctl-what-slot", form.slot))?;
    let mut args = words(&["node", "provision", server, "--block", block, "--slot"]);
    args.push(slot.to_string());
    if !form.create.trim().is_empty() {
        optional(&mut args, "--create", form.create);
        optional(&mut args, "--location", form.location);
    }
    optional(&mut args, "--ip", form.ip);
    let data: Vec<&str> = form
        .data_disks
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|d| !d.is_empty())
        .collect();
    if form.create.trim().is_empty() {
        required(form.boot_disk, "azctl-what-boot-disk")?;
        if data.is_empty() {
            return Err(t_args("azctl-form-missing", &[("what", Arg::from(t("azctl-what-data-disks")))]));
        }
    }
    optional(&mut args, "--boot-disk", form.boot_disk);
    for d in data {
        args.push("--data-disk".to_string());
        args.push(d.to_string());
    }
    optional(&mut args, "--meta-disk", form.meta_disk);
    optional(&mut args, "--host-key", form.host_key);
    Ok(ActionRequest::new(ActionKind::NodeProvision, args))
}

/// The overflow form's fields.
#[derive(Debug, Clone, Copy, Default)]
pub struct OverflowForm<'a> {
    pub endpoint: &'a str,
    pub bucket: &'a str,
    /// The block's name (empty: azctl's `b-overflow`).
    pub name: &'a str,
    /// `k+m` (empty: azctl's `2+1`).
    pub layout: &'a str,
    /// The type of its nodes' virtual servers (empty: the provider's own `server_type`).
    pub server_type: &'a str,
    /// Their location (empty: the provider's own `location`).
    pub location: &'a str,
}

/// `overflow up [--endpoint E] [--bucket B] [--name N] [--layout k+m] [--server-type T]
/// [--location L]` - the bucket's secret key comes from the object-storage provider's secrets,
/// never from the form.
///
/// # Errors
/// A layout that is not `k+m`.
pub fn overflow_up(form: &OverflowForm<'_>) -> Result<ActionRequest, String> {
    let layout = form.layout.trim();
    if !layout.is_empty() {
        let ok = layout
            .split_once('+')
            .is_some_and(|(k, m)| k.parse::<u32>().is_ok() && m.parse::<u32>().is_ok());
        if !ok {
            return Err(t_args("azctl-form-not-layout", &[("layout", Arg::from(layout))]));
        }
    }
    let mut args = words(&["overflow", "up"]);
    optional(&mut args, "--endpoint", form.endpoint);
    optional(&mut args, "--bucket", form.bucket);
    optional(&mut args, "--name", form.name);
    optional(&mut args, "--layout", layout);
    optional(&mut args, "--server-type", form.server_type);
    optional(&mut args, "--location", form.location);
    Ok(ActionRequest::new(ActionKind::OverflowUp, args))
}

/// `dns failover enable` (`on`) or `dns failover disable` (D36).
#[must_use]
pub fn failover(on: bool) -> ActionRequest {
    if on {
        ActionRequest::new(
            ActionKind::FailoverEnable,
            words(&["dns", "failover", "enable"]),
        )
    } else {
        ActionRequest::new(
            ActionKind::FailoverDisable,
            words(&["dns", "failover", "disable"]),
        )
    }
}

/// `cert schedule`: the daily renewal job (`cert renew`, `cert renew --failover`).
#[must_use]
pub fn cert_schedule() -> ActionRequest {
    ActionRequest::new(ActionKind::CertSchedule, words(&["cert", "schedule"]))
}

/// `rollout start <version> [--block B]`.
///
/// # Errors
/// A missing version.
pub fn rollout_start(version: &str, block: &str) -> Result<ActionRequest, String> {
    let version = required(version, "azctl-what-version")?;
    let mut args = words(&["rollout", "start", version]);
    optional(&mut args, "--block", block);
    Ok(ActionRequest::new(ActionKind::RolloutStart, args))
}

/// `rollout halt [--reason R]`.
///
/// # Errors
/// None today (the reason is optional); a `Result` like every builder.
pub fn rollout_halt(reason: &str) -> Result<ActionRequest, String> {
    let mut args = words(&["rollout", "halt"]);
    optional(&mut args, "--reason", reason);
    Ok(ActionRequest::new(ActionKind::RolloutHalt, args))
}

/// `rollout resume`.
#[must_use]
pub fn rollout_resume() -> ActionRequest {
    ActionRequest::new(ActionKind::RolloutResume, words(&["rollout", "resume"]))
}

/// `rollback <version> [--block B]`.
///
/// # Errors
/// A missing version.
pub fn rollback(version: &str, block: &str) -> Result<ActionRequest, String> {
    let version = required(version, "azctl-what-version")?;
    let mut args = words(&["rollback", version]);
    optional(&mut args, "--block", block);
    Ok(ActionRequest::new(ActionKind::Rollback, args))
}

/// `disk evacuate <node> <disk>`.
///
/// # Errors
/// A missing node or disk.
pub fn disk_evacuate(node: &str, disk: &str) -> Result<ActionRequest, String> {
    let node = required(node, "azctl-what-node")?;
    let disk = required(disk, "azctl-what-disk")?;
    Ok(ActionRequest::new(
        ActionKind::DiskEvacuate,
        words(&["disk", "evacuate", node, disk]),
    ))
}

/// `disk rebalance <node>`.
///
/// # Errors
/// A missing node.
pub fn disk_rebalance(node: &str) -> Result<ActionRequest, String> {
    let node = required(node, "azctl-what-node")?;
    Ok(ActionRequest::new(
        ActionKind::DiskRebalance,
        words(&["disk", "rebalance", node]),
    ))
}

/// `secrets rotate <name>` (`token-master`).
///
/// # Errors
/// A missing name.
pub fn secrets_rotate(name: &str) -> Result<ActionRequest, String> {
    let name = required(name, "azctl-what-secret")?;
    Ok(ActionRequest::new(
        ActionKind::SecretsRotate,
        words(&["secrets", "rotate", name]),
    ))
}

/// `secrets issuer-keys [--year YYYY]`.
///
/// # Errors
/// A year that is not a number from 2000 to 2999.
pub fn issuer_keys(year: &str) -> Result<ActionRequest, String> {
    let mut args = words(&["secrets", "issuer-keys"]);
    let y = year.trim();
    if !y.is_empty() {
        let n: u32 = y
            .parse()
            .map_err(|_| not_number("azctl-what-year", y))?;
        if !(2000..=2999).contains(&n) {
            return Err(t_args("azctl-form-year-range", &[("n", Arg::from(n))]));
        }
        args.push("--year".to_string());
        args.push(n.to_string());
    }
    Ok(ActionRequest::new(ActionKind::IssuerKeys, args))
}

/// `revoke <drive> [--member M]`.
///
/// # Errors
/// A missing drive.
pub fn revoke(drive: &str, member: &str) -> Result<ActionRequest, String> {
    let drive = required(drive, "azctl-what-drive")?;
    let mut args = words(&["revoke", drive]);
    optional(&mut args, "--member", member);
    Ok(ActionRequest::new(ActionKind::Revoke, args))
}

/// `bucket sweep <bucket>`: the Buckets card's Finish move for a bucket whose move's sweep is
/// pending (`bucket list` names it). It runs at once: it only finishes what the move began.
#[must_use]
pub fn bucket_sweep(bucket: &str) -> ActionRequest {
    ActionRequest::new(
        ActionKind::BucketSweep,
        words(&["bucket", "sweep", bucket.trim()]),
    )
}

/// `link unblock <link-id>`.
///
/// # Errors
/// A missing link id.
pub fn link_unblock(link: &str) -> Result<ActionRequest, String> {
    let link = required(link, "azctl-what-link")?;
    Ok(ActionRequest::new(
        ActionKind::LinkUnblock,
        words(&["link", "unblock", link]),
    ))
}

/// `reports decide <id> <decision> [--block]`.
///
/// # Errors
/// An id that is not a number, a missing decision.
pub fn reports_decide(id: &str, decision: &str, block_link: bool) -> Result<ActionRequest, String> {
    let n: i64 = id
        .trim()
        .parse()
        .map_err(|_| not_number("azctl-what-report", id))?;
    let decision = required(decision, "azctl-what-decision")?;
    let mut args = vec![
        "reports".to_string(),
        "decide".to_string(),
        n.to_string(),
        decision.to_string(),
    ];
    if block_link {
        args.push("--block".to_string());
    }
    Ok(ActionRequest::new(ActionKind::ReportsDecide, args))
}

/// `payments accept <id> [--note N]`: the loss of one period is accepted (D50).
///
/// # Errors
/// An id that is not a whole number above zero.
pub fn payments_accept(id: &str, note: &str) -> Result<ActionRequest, String> {
    let n = record_id(id, "azctl-what-payment-event")?;
    let mut args = words(&["payments", "accept"]);
    args.push(n.to_string());
    optional(&mut args, "--note", note);
    Ok(ActionRequest::new(ActionKind::PaymentsAccept, args))
}

/// `finance filed <kind> <period> [--reference R]`: a return as filed, with its figures.
///
/// # Errors
/// An unknown kind, a missing period.
pub fn finance_filed(kind: &str, period: &str, reference: &str) -> Result<ActionRequest, String> {
    let kind = kind.trim();
    if !["ustva", "oss", "zm", "ust_annual"].contains(&kind) {
        return Err(format!("{kind:?} is no return: ustva, oss, zm or ust_annual"));
    }
    let period = required(period, "azctl-what-period")?;
    let mut args = words(&["finance", "filed", kind, period]);
    optional(&mut args, "--reference", reference);
    Ok(ActionRequest::new(ActionKind::FinanceFiled, args))
}

/// `payments cash activate <code> --received <cents> [--accept-short]` (CONTRACT cash v1): what
/// arrived typed in euros (`11.88`, `11,88`, `12`).
///
/// # Errors
/// A missing code, an amount that is not euros with at most two decimals, or nothing.
pub fn cash_activate(
    code: &str,
    received_eur: &str,
    accept_short: bool,
) -> Result<ActionRequest, String> {
    let code = required(code, "azctl-what-activation-code")?;
    let cents = euro_cents(received_eur)?;
    let mut args = words(&["payments", "cash", "activate", code, "--received"]);
    args.push(cents.to_string());
    if accept_short {
        args.push("--accept-short".to_string());
    }
    Ok(ActionRequest::new(ActionKind::CashActivate, args))
}

/// Euros as typed (`11.88`, `11,88`, `12`) in cents: above zero, at most two decimals.
fn euro_cents(text: &str) -> Result<i64, String> {
    let t = text.trim().replace(',', ".");
    if t.is_empty() {
        return Err(crate::l10n::t("azctl-form-cash-missing"));
    }
    let not_euros = || t_args("azctl-form-cash-not-euros", &[("text", Arg::from(text.trim()))]);
    let (whole, frac) = t.split_once('.').unwrap_or((t.as_str(), ""));
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    if !digits(whole) || (!frac.is_empty() && !digits(frac)) || frac.len() > 2 {
        return Err(not_euros());
    }
    let euros: i64 = whole.parse().map_err(|_| not_euros())?;
    let cents: i64 = if frac.is_empty() { 0 } else { format!("{frac:0<2}").parse().map_err(|_| not_euros())? };
    let total = euros.checked_mul(100).and_then(|e| e.checked_add(cents)).ok_or_else(not_euros)?;
    if total <= 0 {
        return Err(crate::l10n::t("azctl-form-cash-zero"));
    }
    Ok(total)
}

/// `payments cash reject <code> --reason R`: one line, up to 300 characters, shown to the
/// customer.
///
/// # Errors
/// A missing code or reason, a reason too long or of more than one line.
pub fn cash_reject(code: &str, reason: &str) -> Result<ActionRequest, String> {
    let code = required(code, "azctl-what-activation-code")?;
    let reason = one_line(reason, "azctl-what-reason-customer-app")?;
    let args = words(&["payments", "cash", "reject", code, "--reason", reason]);
    Ok(ActionRequest::new(ActionKind::CashReject, args))
}

/// A text a customer's app shows: trimmed, 1 to 300 characters, one line.
fn one_line<'a>(value: &'a str, what: &str) -> Result<&'a str, String> {
    let v = required(value, what)?;
    if v.chars().count() > 300 {
        return Err(t_args("azctl-form-too-long", &[("what", Arg::from(t(what)))]));
    }
    if v.chars().any(char::is_control) {
        return Err(t_args("azctl-form-one-line", &[("what", Arg::from(t(what)))]));
    }
    Ok(v)
}

/// `drives ban <drive> --reason R --grace H` (CONTRACT ban v1): the reason the app shows (one
/// line, up to 300 characters), the hours it still reads (0 to 720).
///
/// # Errors
/// A missing drive or reason, a grace that is not whole hours from 0 to 720.
pub fn drives_ban(drive: &str, reason: &str, grace_hours: &str) -> Result<ActionRequest, String> {
    let drive = required(drive, "azctl-what-drive")?;
    let reason = one_line(reason, "azctl-what-reason-app")?;
    let hours: i64 = grace_hours
        .trim()
        .parse()
        .map_err(|_| not_whole("azctl-what-grace", grace_hours))?;
    if !(0..=720).contains(&hours) {
        return Err(t_args("azctl-form-grace", &[("hours", Arg::from(hours))]));
    }
    let mut args = words(&["drives", "ban", drive, "--reason", reason, "--grace"]);
    args.push(hours.to_string());
    Ok(ActionRequest::new(ActionKind::DrivesBan, args))
}

/// `drives unban <drive>`.
///
/// # Errors
/// A missing drive.
pub fn drives_unban(drive: &str) -> Result<ActionRequest, String> {
    let drive = required(drive, "azctl-what-drive")?;
    Ok(ActionRequest::new(ActionKind::DrivesUnban, words(&["drives", "unban", drive])))
}

/// `drives delete-objects <drive> (--share <link> | --key <k> ...) --reason R`: the reported
/// share link, or object keys (spaces, commas or lines between them).
///
/// # Errors
/// A missing drive or reason, both a link and keys, or neither.
pub fn drives_delete_objects(
    drive: &str,
    share_link: &str,
    keys: &str,
    reason: &str,
) -> Result<ActionRequest, String> {
    let drive = required(drive, "azctl-what-drive")?;
    let reason = one_line(reason, "azctl-what-reason-log")?;
    let link = share_link.trim();
    let keys: Vec<&str> = keys
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|k| !k.is_empty())
        .collect();
    let mut args = words(&["drives", "delete-objects", drive]);
    match (link.is_empty(), keys.is_empty()) {
        (false, true) => {
            args.push("--share".to_string());
            args.push(link.to_string());
        }
        (true, false) => {
            for k in keys {
                args.push("--key".to_string());
                args.push(k.to_string());
            }
        }
        (false, false) => return Err(t("azctl-form-link-or-keys")),
        (true, true) => return Err(t("azctl-form-link-missing")),
    }
    args.push("--reason".to_string());
    args.push(reason.to_string());
    Ok(ActionRequest::new(ActionKind::DrivesDeleteObjects, args))
}

/// `finance post`: the payment events the token server has not posted yet.
#[must_use]
pub fn finance_post() -> ActionRequest {
    ActionRequest::new(ActionKind::FinancePost, words(&["finance", "post"]))
}

/// `finance yearend --post --year Y`: close the year `year` (four digits).
///
/// # Errors
/// A year that is not four digits from 2000 to 2100.
pub fn finance_yearend(year: &str) -> Result<ActionRequest, String> {
    let year = crate::finance::books_year(year)?;
    let args = words(&["finance", "yearend", "--post", "--year", &year]);
    Ok(ActionRequest::new(ActionKind::FinanceYearend, args))
}

/// `prices apply <draft> [--from <day>]`: the draft signed as the next version for new
/// customers (signed with the operator's key on this computer after the confirm).
///
/// # Errors
/// No draft named.
pub fn prices_apply(draft: &str, from: &str) -> Result<ActionRequest, String> {
    let draft = required(draft, "azctl-what-draft")?;
    let mut args = words(&["prices", "apply", draft]);
    optional(&mut args, "--from", from);
    Ok(ActionRequest::new(ActionKind::PricesApply, args))
}

/// `prices schedule --from-version F --to-version T --effective <day>`: the customers of
/// version F pay version T's prices from the day (azctl refuses less notice than the law needs).
///
/// # Errors
/// A version that is not a whole number above zero, or no day.
pub fn prices_schedule(
    from: &str,
    to: &str,
    effective: &str,
    announce: &str,
) -> Result<ActionRequest, String> {
    let from = record_id(from, "azctl-what-version")?;
    let to = record_id(to, "azctl-what-version")?;
    let effective = required(effective, "azctl-what-effective-day")?;
    let mut args = words(&["prices", "schedule", "--from-version"]);
    args.push(from.to_string());
    args.push("--to-version".to_string());
    args.push(to.to_string());
    args.push("--effective".to_string());
    args.push(effective.to_string());
    optional(&mut args, "--announce", announce);
    Ok(ActionRequest::new(ActionKind::PricesSchedule, args))
}

/// `prices draft seed`.
#[must_use]
pub fn prices_draft_seed() -> ActionRequest {
    ActionRequest::new(ActionKind::PricesDraftSeed, words(&["prices", "draft", "seed"]))
}

/// `prices draft compute <name> <the Compute tab's ladder flags>`.
///
/// # Errors
/// No name.
pub fn prices_draft_compute(name: &str, flags: &[String]) -> Result<ActionRequest, String> {
    let name = required(name, "azctl-what-draft-name")?;
    let mut args = words(&["prices", "draft", "compute", name]);
    // the ladder's parameters only: the what-if flags are no draft's
    let mut it = flags.iter();
    while let (Some(flag), Some(value)) = (it.next(), it.next()) {
        if ["--floor-fill", "--floor-margin", "--cost-per-tb", "--undercut", "--endings"]
            .contains(&flag.as_str())
        {
            args.push(flag.clone());
            args.push(value.clone());
        }
    }
    Ok(ActionRequest::new(ActionKind::PricesDraftCompute, args))
}

/// `payments stop-mandate <id>`: no more period tokens for the event's mandate.
///
/// # Errors
/// An id that is not a whole number above zero.
pub fn payments_stop_mandate(id: &str) -> Result<ActionRequest, String> {
    let n = record_id(id, "azctl-what-payment-event")?;
    let mut args = words(&["payments", "stop-mandate"]);
    args.push(n.to_string());
    Ok(ActionRequest::new(ActionKind::PaymentsStopMandate, args))
}

/// `authority respond <id> --decision D --provided P [--notes N]`.
///
/// # Errors
/// An id that is not a whole number above zero, a missing decision or a missing "provided".
pub fn authority_respond(
    id: &str,
    decision: &str,
    provided: &str,
    notes: &str,
) -> Result<ActionRequest, String> {
    let n = record_id(id, "azctl-what-request")?;
    let decision = required(decision, "azctl-what-decision")?;
    let provided = required(provided, "azctl-what-handed-over")?;
    let mut args = words(&["authority", "respond"]);
    args.push(n.to_string());
    args.extend(words(&["--decision", decision, "--provided", provided]));
    optional(&mut args, "--notes", notes);
    Ok(ActionRequest::new(ActionKind::AuthorityRespond, args))
}

/// `secrets rotate node-admin <node>`.
///
/// # Errors
/// A missing node.
pub fn node_admin_rotate(node: &str) -> Result<ActionRequest, String> {
    let node = required(node, "azctl-what-node")?;
    Ok(ActionRequest::new(
        ActionKind::NodeAdminRotate,
        words(&["secrets", "rotate", "node-admin", node]),
    ))
}

/// `block rekey <block>`: the block's new key, after its plan.
///
/// # Errors
/// A missing block.
pub fn block_rekey(block: &str) -> Result<ActionRequest, String> {
    let block = required(block, "azctl-what-block")?;
    Ok(ActionRequest::new(ActionKind::BlockRekey, words(&["block", "rekey", block])))
}

/// `node token give <node>`: one server's fresh database token, after its plan.
///
/// # Errors
/// A missing node.
pub fn node_token_give(node: &str) -> Result<ActionRequest, String> {
    let node = required(node, "azctl-what-node")?;
    Ok(ActionRequest::new(ActionKind::NodeTokenGive, words(&["node", "token", "give", node])))
}

/// `secrets rotate node-admin --all`.
#[must_use]
pub fn node_admin_rotate_all() -> ActionRequest {
    ActionRequest::new(
        ActionKind::NodeAdminRotate,
        words(&["secrets", "rotate", "node-admin", "--all"]),
    )
}

/// `secrets anchor <node>`.
///
/// # Errors
/// A missing node.
pub fn secrets_anchor(node: &str) -> Result<ActionRequest, String> {
    let node = required(node, "azctl-what-node")?;
    Ok(ActionRequest::new(
        ActionKind::SecretsAnchor,
        words(&["secrets", "anchor", node]),
    ))
}

/// `secrets anchor --all`.
#[must_use]
pub fn secrets_anchor_all() -> ActionRequest {
    ActionRequest::new(ActionKind::SecretsAnchor, words(&["secrets", "anchor", "--all"]))
}

/// `secrets init --local`: a new, empty secrets repo on this computer (planned, then confirmed).
#[must_use]
pub fn secrets_init_local() -> ActionRequest {
    ActionRequest::new(ActionKind::SecretsInit, words(&["secrets", "init", "--local"]))
}

/// `image import-ci --run <id>` or `--dir <path>`: a CI build into the local staging (no
/// confirm: it writes nothing but local files).
///
/// # Errors
/// Neither a run id nor a folder, or both.
pub fn image_import(run: &str, dir: &str) -> Result<Vec<String>, String> {
    match (run.trim(), dir.trim()) {
        ("", "") => Err(t("azctl-form-run-or-folder")),
        (r, "") => Ok(words(&["image", "import-ci", "--run", r])),
        ("", d) => Ok(words(&["image", "import-ci", "--dir", d])),
        _ => Err(t("azctl-form-run-and-folder")),
    }
}

/// `offsite repair --node <n> --bucket <b> --key <k>`: an object whose chunks no longer read
/// gets them back from its range in the off-site copy, planned and then confirmed (on LIVE azctl
/// asks once more, and the confirm is that answer).
///
/// # Errors
/// A missing node, bucket or key.
pub fn offsite_repair(node: &str, bucket: &str, key: &str) -> Result<ActionRequest, String> {
    let node = required(node, "azctl-what-node")?;
    let bucket = required(bucket, "azctl-what-bucket")?;
    let key = required(key, "azctl-what-object-key")?;
    Ok(ActionRequest::new(
        ActionKind::OffsiteRepair,
        words(&["offsite", "repair", "--node", node, "--bucket", bucket, "--key", key]),
    ))
}

/// `image activate <slug> <version> --approval <file> --confirm <version>` (planned, then
/// confirmed; the approval comes from the paired phone).
///
/// # Errors
/// A missing image or approval file.
pub fn image_activate(slug: &str, version: &str, approval: &str) -> Result<ActionRequest, String> {
    let slug = required(slug, "azctl-what-image")?;
    let version = required(version, "azctl-what-version")?;
    let approval = required(approval, "azctl-what-approval-file")?;
    Ok(ActionRequest::new(
        ActionKind::ImageActivate,
        words(&["image", "activate", slug, version, "--approval", approval, "--confirm", version]),
    ))
}

/// `image retire <slug> <version>` (planned, then confirmed).
#[must_use]
pub fn image_retire(slug: &str, version: &str) -> ActionRequest {
    ActionRequest::new(ActionKind::ImageRetire, words(&["image", "retire", slug.trim(), version.trim()]))
}

/// `image gc` (planned, then confirmed).
#[must_use]
pub fn image_gc() -> ActionRequest {
    ActionRequest::new(ActionKind::ImageGc, words(&["image", "gc"]))
}

/// `config set <key> <value>`: a setting of azctl's own configuration. No confirm: it deletes
/// nothing, and the setting shows on Settings.
#[must_use]
pub fn config_set(key: &str, value: &str) -> Vec<String> {
    words(&["config", "set", key, value])
}

/// `dev down --wipe`: Teardown with "wipe data" (planned, then confirmed).
#[must_use]
pub fn dev_down_wipe() -> ActionRequest {
    ActionRequest::new(ActionKind::DevDownWipe, words(&["dev", "down", "--wipe"]))
}

/// `dev disk evacuate --node <node> --disk <disk>`: the local environment's disk emptied, after
/// its plan.
///
/// # Errors
/// A missing node or disk.
pub fn dev_disk_evacuate(node: &str, disk: &str) -> Result<ActionRequest, String> {
    let node = required(node, "azctl-what-node")?;
    let disk = required(disk, "azctl-what-disk")?;
    Ok(ActionRequest::new(
        ActionKind::DevDiskEvacuate,
        words(&["dev", "disk", "evacuate", "--node", node, "--disk", disk]),
    ))
}

/// `dev drive delete <id>`.
///
/// # Errors
/// A missing drive id.
pub fn dev_drive_delete(id: &str) -> Result<ActionRequest, String> {
    let id = required(id, "azctl-what-test-drive")?;
    Ok(ActionRequest::new(
        ActionKind::DevDriveDelete,
        words(&["dev", "drive", "delete", id]),
    ))
}

/// `dev use-local`: "Use local everywhere" (the shared Azlin config; AzCtl itself goes to dev
/// once it ran).
#[must_use]
pub fn dev_use_local() -> ActionRequest {
    ActionRequest::new(ActionKind::DevUseLocal, words(&["dev", "use-local"]))
}

/// `dev use-default`: "Back to default".
#[must_use]
pub fn dev_use_default() -> ActionRequest {
    ActionRequest::new(ActionKind::DevUseDefault, words(&["dev", "use-default"]))
}

/// The action a capacity suggestion names (`["block", "order", ...]`, `["overflow", "up"]`);
/// `None` for anything else, and for a suggestion that carries `--yes` or `--dry-run` itself.
#[must_use]
pub fn from_suggestion(command: &[String]) -> Option<ActionRequest> {
    if command.iter().any(|a| a == YES || a == DRY_RUN) {
        return None;
    }
    let kind = match (command.first()?.as_str(), command.get(1).map(String::as_str)) {
        ("block", Some("order")) => ActionKind::BlockOrder,
        ("overflow", Some("up")) => ActionKind::OverflowUp,
        ("node", Some("provision")) => ActionKind::NodeProvision,
        _ => return None,
    };
    Some(ActionRequest::new(kind, command.to_vec()))
}

#[cfg(test)]
#[path = "tests/actions_tests.rs"]
mod tests;
