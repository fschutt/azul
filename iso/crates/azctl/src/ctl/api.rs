//! Typed calls: azctl's commands as functions that answer the CLI's own structs, for a program
//! that links azctl (the AzCtl GUI) instead of reading the JSON the CLI prints. Each call is a
//! run of its own, like [`crate::run`]: the [`Io`] it is handed (its writers for what the
//! command says on its way, its variables, its cancel flag), a runtime of its own, the same
//! configuration and environment rules. The structs are the CLI's `--json` documents without
//! their envelope (iso/docs/AZCTL-JSON.md), so a document the CLI printed reads into them too.

use serde::{Deserialize, Serialize};

pub use super::alerts::{SilenceRow, SilencesDoc};
pub use super::devsim::{
    DiskAdded, Fit, NodeAdded, Preset, PresetFit, PresetPlan, StoreKind, UpRequest,
};
pub use super::image::{ImageRow, ImagesDoc, PreparedImage};
/// The key store a run reads its secrets from, with the gate that unlocks the signing keys only
/// for an operation that signs ([`Io::with_keyring`]).
pub use super::keychain::{KeyStore, Keyring, UNLOCK_FOR};
pub use super::ops::{
    thresholds, BlockStatus, LiveStatus, NodeRow, OpenPage, StatusDoc, Thresholds,
};
pub use super::out::Action;
pub use super::rebalance::{DiskFill, MoveState, NodeFill, RebalanceDoc, RebalanceView, Tracker};
pub use super::secrets::{RecoveryKey, SecretsInit};
/// The shape of every chunk the cluster map places: its pieces in all, the data pieces any of
/// which read it back, and the spare pieces it may lose.
pub use azlin_proto::placement::{DATA_SHARDS, PARITY_SHARDS, SHARDS};

use crate::ctx::{self, Halt, Io};

/// The kind of a call's failure when its cancel flag stopped it (no error kind of the contract:
/// a cancelled CLI run prints no document at all).
pub const CANCELLED_KIND: &str = "cancelled";

/// Why a typed call has no answer: the fields of the error document the CLI would print
/// (`kind` from the contract's error kinds, or [`CANCELLED_KIND`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Failure {
    pub kind: String,
    pub message: String,
    /// What a run that stopped halfway had changed.
    pub completed: Vec<String>,
    /// What finishes it.
    pub next: Option<String>,
}

impl Failure {
    fn of(e: &anyhow::Error) -> Failure {
        let body = super::out::error_body(e).error;
        Failure {
            kind: body.kind.to_string(),
            message: body.message,
            completed: body.completed,
            next: body.next,
        }
    }
}

/// `f` as one run with `io`: what [`crate::run`] does before a ctl command (the HTTP client, the
/// dev port base, the configuration), then `f` with the configuration and the environment it
/// works on (`env`, else the configured default).
fn call<T, F>(
    io: Io,
    env: Option<&str>,
    f: impl FnOnce(super::config::CtlConfig, String) -> F,
) -> Result<T, Failure>
where
    F: std::future::Future<Output = anyhow::Result<T>>,
{
    let (_run, _entered) = ctx::begin(io);
    azinit::util::install_crypto_provider();
    let env = env.map(str::to_string);
    let answer = ctx::block_on_value(async move {
        super::http::init()?;
        super::dev::check_port_base()?;
        let cfg = super::config::CtlConfig::load()?;
        let env = super::env_of(&cfg, &env);
        f(cfg, env).await
    });
    answer.map_err(|h| match h {
        Halt::Cancelled => Failure {
            kind: CANCELLED_KIND.to_string(),
            message: "cancelled".to_string(),
            ..Failure::default()
        },
        Halt::Failed(e) => Failure::of(&e),
    })
}

/// `status` (every block), or `status <block>` with the nodes' own live figures.
pub fn status(io: Io, env: Option<&str>, block: Option<&str>) -> Result<StatusDoc, Failure> {
    let block = block.map(str::to_string);
    call(io, env, |cfg, env| async move {
        let ops = super::ops::Ops::new(cfg, env)?;
        ops.status_report(block.as_deref()).await
    })
}

/// `image list`: every image in Turso and the one being prepared on this computer.
pub fn images(io: Io, env: Option<&str>) -> Result<ImagesDoc, Failure> {
    call(io, env, |cfg, env| async move {
        let ctl = super::ctl_for(&cfg, &env)?;
        super::image::list_doc(&ctl).await
    })
}

/// `alert silence list`: the silences in force.
pub fn silences(io: Io, env: Option<&str>) -> Result<SilencesDoc, Failure> {
    call(io, env, |cfg, env| async move {
        let ctl = super::ctl_for(&cfg, &env)?;
        super::alerts::silence_list(&ctl).await
    })
}

// ---- secrets ------------------------------------------------------------------------------------

/// The secrets the commands on `env` use: the local environment's are its own throwaway repo and
/// test identity, as the CLI's `secrets` commands take them.
fn secrets_env(env: &str) {
    if super::dev::is_dev(env) {
        super::dev::dev_secret_env_public();
    }
}

/// `secrets init [--local] --dry-run`: the plan, nothing made.
pub fn secrets_init_plan(io: Io, env: Option<&str>, local: bool) -> Result<Action, Failure> {
    call(io, env, move |cfg, env| async move {
        secrets_env(&env);
        super::secrets::init_plan(&cfg, local)
    })
}

/// `secrets init [--local]`: the identity in the keychain and the repo laid out. A new
/// identity's private key comes back in the answer ([`SecretsInit::recovery`]) and nowhere
/// else: the run's output never carries it, so a GUI shows it once, in a step of its own.
pub fn secrets_init(io: Io, env: Option<&str>, local: bool) -> Result<SecretsInit, Failure> {
    call(io, env, move |mut cfg, env| async move {
        secrets_env(&env);
        super::secrets::init(&mut cfg, local)
    })
}

// ---- the local environment ------------------------------------------------------------------------

/// The local settings the run was handed (else the CLI's) as a settings page shows them: every
/// program and folder with what is used, where else it was looked for and its version, and what
/// the checks refuse. Runs each used program's `--version`, so a GUI calls it off its UI thread.
pub fn local_report(io: Io) -> crate::localcfg::LocalReport {
    let (_run, _entered) = ctx::begin(io);
    super::localrun::report()
}

/// This machine's memory, MB (none where it cannot be read).
pub fn host_memory_mb() -> Option<u64> {
    super::devsim::host_memory_mb()
}

/// Every preset as the local settings `cfg` shape it, with whether it fits a machine of
/// `total_mb` as VMs (`vms`) or processes: what the GUI offers, a preset that does not fit
/// greyed out with its reason. Nothing starts.
pub fn preset_fits(
    cfg: &crate::localcfg::LocalConfig,
    vms: bool,
    total_mb: Option<u64>,
) -> Vec<PresetFit> {
    super::devsim::preset_fits_in(cfg, vms, total_mb)
}

/// Whether one more server fits beside an environment of `nodes` (VMs of `vm_memory_mb` each,
/// or processes) on a machine of `total_mb`, as `dev node add` checks it.
pub fn server_fit(nodes: u32, vms: bool, vm_memory_mb: u32, total_mb: Option<u64>) -> Fit {
    super::devsim::server_fit(nodes, vms, vm_memory_mb, total_mb)
}

/// Memory in GB with one decimal at most (`2.5`), as the library's reasons write it.
pub fn gb(mb: u64) -> String {
    super::devsim::gb(mb)
}

/// `dev up` as `req` asks: a preset, or a custom layout. Its progress goes to the run's stderr
/// line by line; the answer is the action document the CLI prints (`result.environment` the
/// `dev status --quick` body). A start this machine cannot hold is refused before anything starts.
pub fn dev_up(io: Io, req: &UpRequest) -> Result<Action, Failure> {
    let req = req.clone();
    call(io, None, |_, _| async move {
        let choice = req.choice()?;
        let opts = super::devsim::up_opts(&choice, !req.vms, None);
        super::devenv::up_sized(opts, &choice.sizing, false).await
    })
}

/// `dev disk add --node <node> [--size <size>]`: one more disk for a running node (`size`: a VM
/// disk's, `4GiB`), picked up and taken in as its store takes a disk. Its steps go to the run's
/// stderr as they happen.
pub fn dev_disk_add(io: Io, node: &str, size: Option<&str>) -> Result<DiskAdded, Failure> {
    let (node, size) = (node.to_string(), size.map(str::to_string));
    call(io, None, |_, _| async move {
        let size = super::devsim::parse_disk_size(size.as_deref())?;
        super::devsim::disk_add(&node, size).await
    })
}

/// `dev rebalance`: one look at how the data of the running environment moves (the GUI polls
/// it and keeps a [`Tracker`] for the rate and the time to go).
pub fn rebalance(io: Io) -> Result<RebalanceDoc, Failure> {
    call(io, None, |_, _| async move {
        super::rebalance::rebalance().await
    })
}

/// `dev rebalance --watch` as a stream: `on` gets the tracker's view of a look every `every`
/// until it answers false or the run is cancelled.
pub fn rebalance_watch(
    io: Io,
    every: std::time::Duration,
    on: impl FnMut(&RebalanceView) -> bool,
) -> Result<(), Failure> {
    call(io, None, move |_, _| async move {
        super::rebalance::watch(every, on).await
    })
}

/// `dev node add [--dc <dc>]`: one more server joins the v1 store's cluster map.
pub fn dev_node_add(io: Io, dc: Option<&str>) -> Result<NodeAdded, Failure> {
    let dc = dc.map(str::to_string);
    call(io, None, |_, _| async move {
        super::devsim::node_add(dc.as_deref()).await
    })
}

/// `dev disk evacuate --node <node> --disk <label>`: its plan (`dry_run`), or the run the
/// operator confirmed (the GUI asks before it calls this without `dry_run`).
pub fn dev_disk_evacuate(io: Io, node: &str, disk: &str, dry_run: bool) -> Result<Action, Failure> {
    let (node, disk) = (node.to_string(), disk.to_string());
    call(io, None, |cfg, _| async move {
        let ops = super::ops::Ops::new(cfg, super::dev::DEV_ENV.to_string())?;
        super::devsim::disk_evacuate(&ops, &node, &disk, true, dry_run).await
    })
}

// ---- the approvers, pairing a phone, asking it --------------------------------------------------

pub use super::approvers::{
    ApprovalSession, ApproverChange, ApproverEdit, ApproverEntry, ApproverList, ApproverOutcome,
    ApproverPlan, ApproversDoc, AskFor, AskOutcome, Cosign, PairCode, PairOptions, PairSession,
    PairStart, PairedView,
};
/// The pending request and the waiting screen's status; a paired phone's record.
pub use azlin_pair::approve::{DeskStatus, PendingView};
pub use azlin_pair::DeviceRecord;

/// The current approver list (walked from the genesis), the phones paired with this computer,
/// this computer's id and name.
pub fn approvers(io: Io, env: Option<&str>) -> Result<ApproversDoc, Failure> {
    call(io, env, |cfg, env| async move {
        let ctl = super::ctl_for(&cfg, &env)?;
        super::approvers::approvers(&ctl).await
    })
}

/// A paired phone becomes an approver: the next list, signed per `cosign` (the release key, the
/// offline next key's line, a current approver on its phone), stored and read back; or kept for
/// the offline machine when one group signed.
pub fn approver_add(
    io: Io,
    env: Option<&str>,
    record: &DeviceRecord,
    cosign: Cosign,
) -> Result<ApproverOutcome, Failure> {
    let edit = ApproverEdit::Add(record.clone());
    call(io, env, move |cfg, env| async move {
        let ctl = super::ctl_for(&cfg, &env)?;
        super::approvers::change(&ctl, &env, &edit, cosign).await
    })
}

/// An approver leaves the list (`device_id`), signed and stored as [`approver_add`] does. A lost
/// phone is replaced in one list with [`approver_change`] and [`ApproverEdit::Replace`].
pub fn approver_remove(
    io: Io,
    env: Option<&str>,
    device_id: &str,
    cosign: Cosign,
) -> Result<ApproverOutcome, Failure> {
    approver_change(io, env, ApproverEdit::Remove(device_id.to_string()), cosign)
}

/// Any change of the approver list.
pub fn approver_change(
    io: Io,
    env: Option<&str>,
    edit: ApproverEdit,
    cosign: Cosign,
) -> Result<ApproverOutcome, Failure> {
    call(io, env, move |cfg, env| async move {
        let ctl = super::ctl_for(&cfg, &env)?;
        super::approvers::change(&ctl, &env, &edit, cosign).await
    })
}

/// Starts pairing a phone: the QR code to show (and the name the phone will show for this
/// computer). The session waits for the phone in the background.
pub fn pair_start(io: Io, opts: &PairOptions) -> Result<PairSession, Failure> {
    let (_run, _entered) = ctx::begin(io);
    let r = (|| -> anyhow::Result<PairSession> {
        super::approvers::set_name(opts.name.trim())?;
        let key = super::approvers::endpoint_key()?;
        PairSession::start(&key, opts.name.trim())
    })();
    r.map_err(|e| Failure::of(&e))
}

/// Blocks until a phone proved it scanned the code: the six digits to compare ("check that your
/// phone shows the same 6 digits"). [`PairSession::cancel`] from another thread ends the wait.
pub fn pair_wait(session: &PairSession) -> Result<PairCode, Failure> {
    session.wait().map_err(|e| Failure::of(&e))
}

/// The owner compared the digits (`same`); on yes, and once the phone accepted too, the phone is
/// paired and kept in the keychain. It approves nothing until it is added to the list.
pub fn pair_confirm(io: Io, session: &PairSession, same: bool) -> Result<PairedView, Failure> {
    let paired = session.confirm(same).map_err(|e| Failure::of(&e))?;
    let (_run, _entered) = ctx::begin(io);
    let view = super::approvers::paired_view(&paired, None);
    super::approvers::keep_paired(paired).map_err(|e| Failure::of(&e))?;
    Ok(view)
}

/// Forgets a paired phone on this computer (it no longer gets in); false when it was not paired.
pub fn pair_forget(io: Io, device_id: &str) -> Result<bool, Failure> {
    let (_run, _entered) = ctx::begin(io);
    super::approvers::forget(device_id).map_err(|e| Failure::of(&e))
}

/// The record of a paired phone, for [`approver_add`].
pub fn paired_record(io: Io, device_id: &str) -> Option<DeviceRecord> {
    let (_run, _entered) = ctx::begin(io);
    super::approvers::paired()
        .into_iter()
        .find(|p| p.record.device_id == device_id)
        .map(|p| p.record)
}

/// Asks the paired approver phones (`ask`, an image to put live): the request waits on this
/// computer until the phone, opened, fetches it. [`ApprovalSession::status`] tells the waiting
/// screen whether the phone connected; [`approval_wait`] gives the answer.
pub fn approval_request(io: Io, env: Option<&str>, ask: AskFor) -> Result<ApprovalSession, Failure> {
    let prepared = call(io, env, move |cfg, env| async move {
        let ctl = super::ctl_for(&cfg, &env)?;
        super::approvers::prepare(&ctl, &ask).await
    })?;
    ApprovalSession::start(prepared).map_err(|e| Failure::of(&e))
}

/// Blocks until the phone answered or the request expired (two minutes). An approved activation
/// comes with the file `image activate --approval` takes, written beside the image.
pub fn approval_wait(io: Io, session: &ApprovalSession) -> Result<AskOutcome, Failure> {
    let (_run, _entered) = ctx::begin(io);
    session.wait().map_err(|e| Failure::of(&e))
}

#[cfg(test)]
#[path = "api_tests.rs"]
mod tests;
