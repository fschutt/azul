//! What AzCtl asks azctl to do, as arguments - plain Rust, no azul types.
//!
//! Every command runs as `azctl --json --env <env> <args...>` ([`full_args`]). A paid or
//! destructive one is an [`ActionRequest`]: its PLAN is the arguments plus `--dry-run`, and
//! after the operator's confirm its RUN is the plan's arguments with `--dry-run` replaced by
//! `--yes` (iso/docs/AZCTL-JSON.md, "Plan, confirm, run"). The builders here check a form's
//! fields before anything runs.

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
}

impl ActionKind {
    /// The command path, as the action document names it (`"block order"`).
    #[must_use]
    pub fn label(self) -> &'static str {
        todo!()
    }

    /// Whether the run takes long (it waits on servers or nodes): its progress shows, and it can
    /// be cancelled.
    #[must_use]
    pub fn long_running(self) -> bool {
        todo!()
    }
}

/// An action and its arguments (without `--dry-run` / `--yes`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionRequest {
    pub kind: ActionKind,
    pub args: Vec<String>,
}

impl ActionRequest {
    /// The plan: the arguments and `--dry-run`.
    #[must_use]
    pub fn plan_args(&self) -> Vec<String> {
        todo!()
    }

    /// The run after the confirm: the arguments and `--yes`.
    #[must_use]
    pub fn run_args(&self) -> Vec<String> {
        todo!()
    }

    /// The command path (`"block order"`).
    #[must_use]
    pub fn label(&self) -> &'static str {
        self.kind.label()
    }

    /// See [`ActionKind::long_running`].
    #[must_use]
    pub fn long_running(&self) -> bool {
        self.kind.long_running()
    }
}

/// The run's arguments from a plan's: `--dry-run` replaced by `--yes`.
#[must_use]
pub fn run_args_from_plan(plan: &[String]) -> Vec<String> {
    let _ = plan;
    todo!()
}

/// The whole argument list of a run: `--json`, `--env <env>` when the environment is known,
/// then `args`.
#[must_use]
pub fn full_args(env: Option<&str>, args: &[String]) -> Vec<String> {
    let _ = (env, args);
    todo!()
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
    let _ = (server_type, count, locations, uplink_10g);
    todo!()
}

/// The provisioning form's fields.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProvisionForm<'a> {
    /// A Robot server number, or with `cloud` the name of the Cloud server to create.
    pub server: &'a str,
    pub block: &'a str,
    pub slot: &'a str,
    /// A Hetzner Cloud server type (empty: a Robot server).
    pub cloud: &'a str,
    /// The Cloud location (only with `cloud`).
    pub location: &'a str,
    /// The server's IPv4 when the provider does not tell (optional).
    pub ip: &'a str,
}

/// `node provision <server> --block B --slot S [--cloud T --location L] [--ip IP]`.
///
/// # Errors
/// A missing server or block, a slot that is not a number.
pub fn node_provision(form: &ProvisionForm<'_>) -> Result<ActionRequest, String> {
    let _ = form;
    todo!()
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
    /// The Cloud server type of its nodes (empty: azctl's `cx32`).
    pub server_type: &'a str,
    /// Their location (empty: azctl's `fsn1`).
    pub location: &'a str,
}

/// `overflow up [--endpoint E] [--bucket B] [--name N] [--layout k+m] [--server-type T]
/// [--location L]` - the B2 key comes from azctl's secrets, never from the form.
///
/// # Errors
/// A layout that is not `k+m`.
pub fn overflow_up(form: &OverflowForm<'_>) -> Result<ActionRequest, String> {
    let _ = form;
    todo!()
}

/// `rollout start <version> [--block B]`.
///
/// # Errors
/// A missing version.
pub fn rollout_start(version: &str, block: &str) -> Result<ActionRequest, String> {
    let _ = (version, block);
    todo!()
}

/// `rollout halt [--reason R]`.
///
/// # Errors
/// None today (the reason is optional); a `Result` like every builder.
pub fn rollout_halt(reason: &str) -> Result<ActionRequest, String> {
    let _ = reason;
    todo!()
}

/// `rollout resume`.
#[must_use]
pub fn rollout_resume() -> ActionRequest {
    todo!()
}

/// `rollback <version> [--block B]`.
///
/// # Errors
/// A missing version.
pub fn rollback(version: &str, block: &str) -> Result<ActionRequest, String> {
    let _ = (version, block);
    todo!()
}

/// `disk evacuate <node> <disk>`.
///
/// # Errors
/// A missing node or disk.
pub fn disk_evacuate(node: &str, disk: &str) -> Result<ActionRequest, String> {
    let _ = (node, disk);
    todo!()
}

/// `disk rebalance <node>`.
///
/// # Errors
/// A missing node.
pub fn disk_rebalance(node: &str) -> Result<ActionRequest, String> {
    let _ = node;
    todo!()
}

/// `secrets rotate <name>` (`token-master`).
///
/// # Errors
/// A missing name.
pub fn secrets_rotate(name: &str) -> Result<ActionRequest, String> {
    let _ = name;
    todo!()
}

/// `secrets issuer-keys [--year YYYY]`.
///
/// # Errors
/// A year that is not a number from 2000 to 2999.
pub fn issuer_keys(year: &str) -> Result<ActionRequest, String> {
    let _ = year;
    todo!()
}

/// `revoke <drive> [--member M]`.
///
/// # Errors
/// A missing drive.
pub fn revoke(drive: &str, member: &str) -> Result<ActionRequest, String> {
    let _ = (drive, member);
    todo!()
}

/// `link unblock <link-id>`.
///
/// # Errors
/// A missing link id.
pub fn link_unblock(link: &str) -> Result<ActionRequest, String> {
    let _ = link;
    todo!()
}

/// `reports decide <id> <decision> [--block]`.
///
/// # Errors
/// An id that is not a number, a missing decision.
pub fn reports_decide(id: &str, decision: &str, block_link: bool) -> Result<ActionRequest, String> {
    let _ = (id, decision, block_link);
    todo!()
}

/// The action a capacity suggestion names (`["block", "order", ...]`, `["overflow", "up"]`);
/// `None` for anything else, and for a suggestion that carries `--yes` or `--dry-run` itself.
#[must_use]
pub fn from_suggestion(command: &[String]) -> Option<ActionRequest> {
    let _ = command;
    todo!()
}

#[cfg(test)]
#[path = "tests/actions_tests.rs"]
mod tests;
