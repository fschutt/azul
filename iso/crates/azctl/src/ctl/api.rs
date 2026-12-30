//! Typed calls: azctl's commands as functions that answer the CLI's own structs, for a program
//! that links azctl (the AzCtl GUI) instead of reading the JSON the CLI prints. Each call is a
//! run of its own, like [`crate::run`]: the [`Io`] it is handed (its writers for what the
//! command says on its way, its variables, its cancel flag), a runtime of its own, the same
//! configuration and environment rules. The structs are the CLI's `--json` documents without
//! their envelope (iso/docs/AZCTL-JSON.md), so a document the CLI printed reads into them too.

use serde::{Deserialize, Serialize};

pub use super::alerts::RuleRow;
pub use super::alerts::{SilenceRow, SilencesDoc};
/// The go-live screens' calls: boot media, certificates, cloud services, DNS, payments, backups,
/// the restore drill, vouchers.
pub use super::api_golive::*;
/// The cold archive's documents: the review list of unpaid and locked drives, an index row, a
/// verified export.
pub use super::archive::{ArchiveRow, ReviewDoc, ReviewRow, VerifiedExport, CONTACT};
/// `audit`'s document as the CLI writes it (the GUI reads it with its own model; its tests read
/// this one, so a renamed field shows there).
pub use super::audit::{AuditDoc, AuditEntry};
pub use super::devsim::{
    DiskAdded, Fit, NodeAdded, Preset, PresetFit, PresetPlan, StoreKind, UpRequest,
};
/// The kind of environment a run acts on (dev, trial, live): what every decision asks.
pub use super::env::Env;
/// `block placement`: every block's (or one block's) placement and its warnings.
pub use super::fleet::{BlockPlacement, PlacementDoc};
/// What names a GitHub repository, and where this computer keeps the GitHub token (ctl/github.rs).
pub use super::github::{repo_name_ok, repo_of_remote, TOKEN_SECRET as CI_TOKEN};
pub use super::image::{ImageRow, ImagesDoc, PreparedImage};
/// The key store a run reads its secrets from, with the gate that unlocks the signing keys only
/// for an operation that signs ([`Io::with_keyring`]).
pub use super::keychain::{KeyStore, Keyring, UNLOCK_FOR};
pub use super::kit::Sheet as KitSheet;
pub use super::map::UnreadMap;
/// The cluster-map editor: its view, steps, rules, space and preview (`map_editor`, `map_edit`,
/// `map_preview`), and what a layout survives, computed here without Turso.
pub use super::mapedit::{
    capacity, confirmed, next_states, rule_needs, rule_options, survival, Capacity, Change, DcTile,
    DiskTile, Edit, EditError, EditorDoc, KeyState, KeyUse, MapField, MapPart, Mark, Preview,
    Problem, RuleChoice, RuleOption, ServerTile, Shape, StepLine, Survives, TestGap, TrustedFor,
};
pub use super::ops::{
    thresholds, BlockStatus, LiveStatus, NodeRow, OpenPage, StatusDoc, Thresholds,
};
pub use super::out::Action;
pub use super::profiles::ProfileView;
/// The providers: their types' schemas (what AzCtl renders a provider's form from), the
/// environment's providers, their servers, and the failover domain's DNS check.
pub use super::providers::adapter::{Answer, ApiCheck, DnsCheckDoc, RentedServer, ServerKind};
pub use super::providers::configured::{ListDoc as ProvidersListDoc, ProviderView};
pub use super::providers::schema::{Capability, FieldKind, FieldSpec, ProviderType, TypesDoc};
pub use super::providers::{
    ProviderServers, ServerRow, StatusDoc as ProvidersStatusDoc, ZONE_FIELD,
};
pub use super::rebalance::{DiskFill, MoveState, NodeFill, RebalanceDoc, RebalanceView, Tracker};
pub use super::secrets::{ListDoc as SecretsListDoc, RecoveryKey, RepoFile, SecretsInit};
pub use super::setup::{
    control_url_ok, secret_key_ok, ApproverList, ApproverRow, CiState, ControlState,
    EncryptionCheck, EncryptionDoc, EncryptionRow, KeysState, ReleaseKeysDoc, Seal, SecretsState,
    SetupDoc, DEFAULT_WORKFLOW, KNOWN_SECRETS, SECRET_VAR,
};
pub use azlin_proto::control::SlotPlace;
pub use azlin_proto::placement::map::{ClusterMap, DiskId, DiskState, ServerId};
/// The shape of every chunk the cluster map places: its pieces in all, the data pieces any of
/// which read it back, and the spare pieces it may lose.
pub use azlin_proto::placement::{DATA_SHARDS, PARITY_SHARDS, SHARDS};
/// A value that never prints (ARCH27 RF10): the GUI holds the secrets it shows in it.
pub use azlin_proto::Secret;
// the unit types the documents hold (ARCH27 RF8): AzCtl reads and builds them as azctl does
pub use azlin_proto::units::{ByteSize, Days, Secs};

use super::command_spec::Admitted;
use crate::ctx::{self, Effect, Halt, Io};

/// The kind of a call's failure when its cancel flag stopped it (no error kind of the contract: a
/// command line that was stopped while it only read prints no document, and the error document of
/// one that ended itself at a checkpoint has the kind `failed`, what it had changed, and the exit
/// code [`crate::CANCELLED`]).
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
    /// Who did not answer or refused, and where ([`super::out::classify`]); boxed, so a
    /// `Result` with a failure stays small.
    pub peer: Option<Peer>,
    pub address: Option<Box<str>>,
}

pub use super::out::Peer;

/// The kinds of a [`Failure`] (AZCTL-JSON.md "Error kinds", and [`CANCELLED_KIND`]): AzCtl names
/// a kind through these, never by a string of its own, so a misspelt one does not compile.
pub mod kinds {
    pub use super::super::out::{
        DENIED, FAILED, KINDS, NEEDS_CONFIRMATION, NOT_CONFIGURED, NOT_FOUND, NO_ENVIRONMENT,
        REFUSED, UNREACHABLE, USAGE,
    };
    pub use super::CANCELLED_KIND;
}

impl Failure {
    pub(super) fn of(e: &anyhow::Error) -> Failure {
        let body = super::out::error_body(e).error;
        // a change that was asked to stop and ended itself at a checkpoint (`ctx::checkpoint`) is
        // a stop, with the record of what it did in `completed` and `next` (OPS-CMD-2)
        Failure {
            kind: if ctx::was_cancelled(e) {
                CANCELLED_KIND.to_string()
            } else {
                body.kind.to_string()
            },
            message: body.message,
            completed: body.completed,
            next: body.next,
            peer: body.peer,
            address: body.address.map(String::into_boxed_str),
        }
    }
}

/// `f` as one run with `io`: what [`crate::run`] does before a ctl command (the HTTP client, the
/// dev port base, the configuration), then `f` with the configuration and the environment it
/// works on (`env`, else the configured default). `effect` is what the call does: only a read is
/// dropped at an await when the run is stopped, every other call ends itself at its next
/// checkpoint (OPS-CMD-2).
///
/// Reached only through [`call`]: a typed function names the row of the command table it is the
/// typed twin of, and `every_typed_function_names_a_row_of_the_table` reads the sources to see
/// that none calls this one (REVIEW28 C2-1: the typed calls skipped the question and the audit
/// row the command line writes before a live change).
fn call_unaudited<T, F>(
    io: Io,
    env: Option<&str>,
    effect: Effect,
    f: impl FnOnce(super::config::CtlConfig, String) -> F,
) -> Result<T, Failure>
where
    F: std::future::Future<Output = anyhow::Result<T>>,
{
    let (_run, _entered) = ctx::begin(io);
    azinit::util::install_crypto_provider();
    let env = env.map(str::to_string);
    let answer = ctx::block_on_value(effect, async move {
        super::http::init()?;
        super::dev::check_port_base()?;
        let cfg = super::config::CtlConfig::load()?;
        if let Some(m) = super::keychain::backend_refusal() {
            return Err(super::out::err(super::out::USAGE, m));
        }
        let env = super::env_of(&cfg, &env)?;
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

/// A typed call, for the command `action` of the command table ([`super::command_spec`]): the one
/// call every typed function makes (OPS-CMD-21; it replaced `call_read`, `call_local` and
/// `call_mut`, whose class each function declared for itself). The ROW says what the call does
/// ([`Effect`]), and what that means for a Stop (the driver drops only a read at an await), for
/// live (a change is asked, and its audit row is written first and no row means no change, M13, as
/// the command line does) and for the lease; `dry_run` is a plan, which reads and writes nothing.
/// The window showed the plan and the person confirmed, so no question is asked. `f` gets the
/// proof that the gate was passed and the lease the row names is held ([`Admitted`]), and the call
/// gives the lease back when `f` is done, whatever it came to. An action with no row does not run.
pub(super) fn call<T, F>(
    io: Io,
    env: Option<&str>,
    action: &'static str,
    dry_run: bool,
    f: impl FnOnce(super::config::CtlConfig, String, Admitted) -> F,
) -> Result<T, Failure>
where
    F: std::future::Future<Output = anyhow::Result<T>>,
{
    call_unaudited(
        io,
        env,
        super::command_spec::effect_of(action, dry_run),
        move |cfg, env| async move {
            let admitted = super::command_spec::admit_typed(&cfg, &env, action, dry_run).await?;
            let done = f(cfg, env, admitted.clone()).await;
            // the lease the row names is given back whatever the call came to
            admitted.end().await;
            done
        },
    )
}

/// The command of the table an approver edit is.
fn approver_edit_action(edit: &ApproverEdit) -> &'static str {
    match edit {
        ApproverEdit::Add(_) => "approvers add",
        ApproverEdit::Remove(_) => "approvers remove",
        ApproverEdit::Replace { .. } => "approvers replace",
    }
}

/// The command of the table the Setup page's approver operation is.
fn approver_op_action(op: &ApproverOp) -> &'static str {
    match op {
        ApproverOp::Add { .. } => "approvers add",
        ApproverOp::Remove { .. } => "approvers remove",
        ApproverOp::Replace { .. } => "approvers replace",
    }
}

/// What the last connect of this process did to the control database's schema (M51): the local
/// stack's database rebuilt for this version (where the old one is kept), or a trial or live one
/// migrated. Once: the next call answers `None` until it happens again.
pub fn schema_notice() -> Option<SchemaChange> {
    super::schema::take_notice()
}

/// What a connect did to the control database's schema ([`schema_notice`]); the version this
/// build writes is [`SCHEMA_VERSION`].
pub use super::schema::{Gated as SchemaChange, VERSION as SCHEMA_VERSION};

/// `status` (every block), or `status <block>` with the nodes' own live figures.
pub fn status(io: Io, env: Option<&str>, block: Option<&str>) -> Result<StatusDoc, Failure> {
    let block = block.map(str::to_string);
    call(io, env, "status", false, |cfg, env, _| async move {
        let ops = super::ops_for(&cfg, &env).await?;
        ops.status_report(block.as_deref()).await
    })
}

/// `image list`: every image in Turso and the one being prepared on this computer.
pub fn images(io: Io, env: Option<&str>) -> Result<ImagesDoc, Failure> {
    call(io, env, "image list", false, |cfg, env, _| async move {
        let ctl = super::ctl_for(&cfg, &env).await?;
        super::image::list_doc(&ctl).await
    })
}

/// `alert silence list`: the silences in force.
pub fn silences(io: Io, env: Option<&str>) -> Result<SilencesDoc, Failure> {
    call(
        io,
        env,
        "alerts silence list",
        false,
        |cfg, env, _| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::alerts::silence_list(&ctl).await
        },
    )
}

// ---- secrets ------------------------------------------------------------------------------------

/// The secrets the commands on `env` use: the local environment's are its own throwaway repo and
/// test identity, as the CLI's `secrets` commands take them.
pub(super) fn secrets_env(env: &str) {
    if super::env::Env::of(env).is_dev() {
        super::dev::dev_secret_env_public();
    }
}

/// `secrets init [--local] --dry-run`: the plan, nothing made.
pub fn secrets_init_plan(io: Io, env: Option<&str>, local: bool) -> Result<Action, Failure> {
    call(
        io,
        env,
        "secrets init",
        true,
        move |cfg, env, _| async move {
            secrets_env(&env);
            super::secrets::init_plan(&cfg, local)
        },
    )
}

/// `secrets init [--local]`: the identity in the keychain and the repo laid out. A new
/// identity's private key comes back in the answer ([`SecretsInit::recovery`]) and nowhere
/// else: the run's output never carries it, so a GUI shows it once, in a step of its own. The
/// answer is the hand-over: the key is handed out again by every run until one of them returns it
/// (a run that stopped after it stored the identity, X-DELTA-OPS-CMD-3), and this one has.
pub fn secrets_init(io: Io, env: Option<&str>, local: bool) -> Result<SecretsInit, Failure> {
    call(
        io,
        env,
        "secrets init",
        false,
        move |mut cfg, env, _| async move {
            secrets_env(&env);
            let done = super::secrets::init(&mut cfg, local)?;
            if done.recovery.is_some() {
                if let Err(e) = super::secrets::recovery_handed_over() {
                    errln!("warning: {e:#}");
                }
            }
            Ok(done)
        },
    )
}

// ---- setting an environment up ----------------------------------------------------------------------

/// What `env` has set up, for a Setup page: the control database (asked once), the secrets
/// store (each file opened once), the keys, what is encrypted. Changes nothing.
pub fn setup_status(io: Io, env: Option<&str>) -> Result<SetupDoc, Failure> {
    call(io, env, "setup status", false, |cfg, env, _| async move {
        secrets_env(&env);
        Ok(super::setup::status(&cfg, &env).await)
    })
}

/// Connects the environment to the control database at `url`; its token comes in the run's
/// [`SECRET_VAR`] (none: a stored one stays). Its plan (`dry_run`) changes nothing.
pub fn setup_connect(
    io: Io,
    env: Option<&str>,
    url: &str,
    dry_run: bool,
) -> Result<Action, Failure> {
    let url = url.to_string();
    call(
        io,
        env,
        "setup connect",
        dry_run,
        move |mut cfg, env, _| async move {
            let token = crate::ctx::var(SECRET_VAR).ok();
            super::setup::connect(&mut cfg, &env, &url, token.as_deref(), dry_run)
        },
    )
}

/// Creates the control database's missing tables and columns (`schema apply`); its plan
/// (`dry_run`) lists them and changes nothing.
pub fn setup_schema_apply(io: Io, env: Option<&str>, dry_run: bool) -> Result<Action, Failure> {
    call(
        io,
        env,
        "schema apply",
        dry_run,
        move |cfg, env, _admitted| async move {
            let ctl = super::ctl_for_apply(&cfg, &env).await?;
            super::setup::schema_apply(&ctl, dry_run).await
        },
    )
}

/// The check of every stored token on every database of the set (`db check-scope`, ARCH29 9.12.3): the pair lines and ONE verdict line.
pub fn databases_check(io: Io, env: Option<&str>) -> Result<super::dbsetup::DatabasesDoc, Failure> {
    call(
        io,
        env,
        "db check-scope",
        false,
        move |cfg, env, _admitted| async move {
            let mut extra = super::dbsetup::role_subjects(&cfg, &env);
            extra.extend(super::dbsetup::minted_subjects(&cfg, &env).await);
            let report = super::dbcheck::check(&cfg, &env, extra).await?;
            Ok(super::dbsetup::DatabasesDoc::of_check(&report))
        },
    )
}

/// "Make and check the databases" (`db setup`, ARCH29 9.12.6): makes the databases the environment lacks, applies each its schema, checks every token and probes
/// whether revoking one database's tokens reaches its group. The owner's one check is this call's verdict line and group line.
pub fn databases_setup(io: Io, env: Option<&str>) -> Result<super::dbsetup::DatabasesDoc, Failure> {
    call(
        io,
        env,
        "db setup",
        false,
        move |mut cfg, env, _admitted| async move {
            let outcome = super::dbsetup::run(&mut cfg, &env).await?;
            Ok(outcome.doc())
        },
    )
}

/// Makes the environment's first cluster-map key (`map key init`); its plan (`dry_run`) unlocks
/// nothing and changes nothing.
pub fn setup_map_key_init(io: Io, env: Option<&str>, dry_run: bool) -> Result<Action, Failure> {
    call(
        io,
        env,
        "map key init",
        dry_run,
        move |cfg, env, _admitted| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::setup::map_key_init(&ctl, &env, dry_run).await
        },
    )
}

/// Makes a recovery kit: for a cluster that is about to be founded, with a new root key, or once more for one whose sheet the person typed
/// in. `copy_user` is the login of the off-site copy that can only read, empty for a cluster without a copy. Its password and the old
/// sheet come in the run's [`SECRET_VAR`]. The answer is the only place where a new root key is.
pub fn setup_kit_make(
    io: Io,
    env: Option<&str>,
    cluster: &str,
    copy_user: &str,
) -> Result<KitSheet, Failure> {
    let (cluster, copy_user) = (cluster.to_string(), copy_user.to_string());
    call(
        io,
        env,
        "setup kit-make",
        false,
        move |cfg, env, _admitted| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::kit::make_sheet(&cfg, &ctl, &env, &cluster, &copy_user).await
        },
    )
}

/// What is encrypted in the environment, each thing checked ([`EncryptionDoc`]). Changes
/// nothing, unlocks nothing.
pub fn setup_encryption(io: Io, env: Option<&str>) -> Result<EncryptionDoc, Failure> {
    call(
        io,
        env,
        "setup encryption",
        false,
        |cfg, env, _| async move {
            secrets_env(&env);
            Ok(super::setup::encryption_status(&cfg, &env).await)
        },
    )
}

/// Changes the setting `key` of azctl's configuration to `value`, checked as `config set` checks
/// it, and keeps it.
pub fn setup_config_set(io: Io, key: &str, value: &str) -> Result<Action, Failure> {
    let (key, value) = (key.to_string(), value.to_string());
    call(
        io,
        None,
        "config set",
        false,
        move |mut cfg, _env, _| async move { super::setup::config_set(&mut cfg, &key, &value) },
    )
}

/// Keeps this computer's GitHub token for the image build ([`CI_TOKEN`], the one importing a CI
/// run reads too); it comes in the run's
/// [`SECRET_VAR`].
pub fn setup_ci_token(io: Io) -> Result<Action, Failure> {
    call(
        io,
        None,
        "setup ci-token",
        false,
        |_cfg, _env, _| async move {
            let token = crate::ctx::var(SECRET_VAR).unwrap_or_default();
            super::setup::ci_token_set(&token)
        },
    )
}

/// Starts the image build of the release `tag` in CI (`profile`: one hardware type, none for
/// every type that is not a draft); its plan (`dry_run`) changes nothing.
pub fn setup_ci_build(
    io: Io,
    tag: &str,
    profile: Option<&str>,
    dry_run: bool,
) -> Result<Action, Failure> {
    let (tag, profile) = (tag.to_string(), profile.map(str::to_string));
    call(
        io,
        None,
        "setup ci-build",
        dry_run,
        move |cfg, _env, _admitted| async move {
            super::setup::ci_build(&cfg, &tag, profile.as_deref(), dry_run).await
        },
    )
}

/// Prepares the release `tag` in the system's source folder (`release prepare`): servers never go
/// back below `floor`, a server on `min_from` or newer updates to it directly, servers accept
/// approver lists from number `approvers_min` on. Its plan (`dry_run`) changes nothing.
pub fn setup_release_prepare(
    io: Io,
    tag: &str,
    floor: &str,
    min_from: &str,
    approvers_min: u64,
    dry_run: bool,
) -> Result<Action, Failure> {
    let (tag, floor, min_from) = (tag.to_string(), floor.to_string(), min_from.to_string());
    call(
        io,
        None,
        "release prepare",
        dry_run,
        move |_cfg, _env, _| async move {
            super::release::prepare_action(&tag, &floor, &min_from, approvers_min, dry_run)
        },
    )
}

/// `profile list`: every hardware type of this version with its registration and its servers.
pub fn profiles(io: Io, env: Option<&str>) -> Result<Vec<ProfileView>, Failure> {
    call(io, env, "profile list", false, |cfg, env, _| async move {
        let ctl = super::ctl_for(&cfg, &env).await?;
        super::profiles::list(&ctl).await
    })
}

/// `profile register <slug>...`: the hardware types into the control database; its plan
/// (`dry_run`) changes nothing.
pub fn profile_register(
    io: Io,
    env: Option<&str>,
    slugs: &[String],
    dry_run: bool,
) -> Result<Action, Failure> {
    let slugs = slugs.to_vec();
    call(
        io,
        env,
        "profile register",
        dry_run,
        move |cfg, env, _admitted| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::profiles::register(&ctl, &slugs, dry_run).await
        },
    )
}

/// The hardware type file a server's capture describes, under `slug`; why not when it does not
/// (no CPU flags, no storage or network device, a slug the CPU contradicts). Reads nothing else.
///
/// # Errors
/// What the capture lacks or contradicts, in words.
pub fn profile_from_capture(capture: &str, slug: &str) -> Result<String, String> {
    super::profiles::capture_to_profile(capture, slug.trim())
}

/// The alert types the watcher knows, in order (what a silence can name).
#[must_use]
pub fn alert_rules() -> Vec<RuleRow> {
    super::alerts::rules()
}

/// Silences the alerts that match every one of `matchers` (`alert=<type>`, `node=<id>`,
/// `block=<id>`) for `duration` (`2h`, `14d`, at most 90 days), with `reason`.
pub fn silence_add(
    io: Io,
    env: Option<&str>,
    matchers: &[String],
    duration: &str,
    reason: &str,
) -> Result<Action, Failure> {
    let (matchers, duration, reason) =
        (matchers.to_vec(), duration.to_string(), reason.to_string());
    call(
        io,
        env,
        "alerts silence add",
        false,
        move |cfg, env, _admitted| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::alerts::silence_add(&ctl, &matchers, &duration, &reason, None).await
        },
    )
}

/// A test alert: the watcher sends it through every channel it has on its next run.
pub fn alert_test(io: Io, env: Option<&str>) -> Result<Action, Failure> {
    call(
        io,
        env,
        "alerts test",
        false,
        |cfg, env, _admitted| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            let http = super::http::shared();
            super::alerts::test(&ctl, &cfg, &env, &http, false).await
        },
    )
}

/// Makes the environment's control database `database` in the `group` of the organisation `org`
/// at Turso and connects it; the Platform API token comes in the run's [`SECRET_VAR`]. Its plan
/// (`dry_run`) changes nothing.
pub fn setup_turso_create(
    io: Io,
    env: Option<&str>,
    org: &str,
    database: &str,
    group: &str,
    dry_run: bool,
) -> Result<Action, Failure> {
    let (org, database, group) = (org.to_string(), database.to_string(), group.to_string());
    call(
        io,
        env,
        "setup turso-create",
        dry_run,
        move |mut cfg, env, _| async move {
            let api_token = crate::ctx::var(SECRET_VAR).unwrap_or_default();
            if api_token.trim().is_empty() && !dry_run {
                return Err(super::out::err(
                    super::out::USAGE,
                    "the Platform API token is missing",
                ));
            }
            let p = azlin_token::upkeep::TursoPlatform {
                api_token: api_token.trim().into(),
                org: org.trim().to_string(),
                database: database.trim().to_string(),
                // a stand-in for Turso's Platform API (the tests', a local one)
                base: super::env::var(super::env::Env::of(&env), "AZLIN_TURSO_PLATFORM_API"),
            };
            super::setup::turso_create(&mut cfg, &env, &p, group.trim(), dry_run).await
        },
    )
}

/// Stores the secret `key` (`file.key`) of the environment in the secrets store; its value comes
/// in the run's [`SECRET_VAR`].
pub fn setup_secret_set(io: Io, env: Option<&str>, key: &str) -> Result<Action, Failure> {
    let key = key.to_string();
    call(
        io,
        env,
        "secrets set",
        false,
        move |cfg, env, _admitted| async move {
            secrets_env(&env);
            let value = crate::ctx::var(SECRET_VAR).unwrap_or_default();
            super::setup::secret_set(&cfg, &env, &key, &value)
        },
    )
}

/// Every provider type with its fields: what a provider's form shows (no run: the schemas are
/// azctl's own).
pub fn provider_types() -> Vec<&'static ProviderType> {
    super::providers::schema::types()
}

/// `providers list`: the environment's providers (ctl.toml only, never the keychain).
pub fn providers_list(io: Io, env: Option<&str>) -> Result<ProvidersListDoc, Failure> {
    call(io, env, "providers list", false, |cfg, env, _| async move {
        Ok(super::providers::configured::list_doc(&cfg, &env))
    })
}

/// The secret fields of a provider form, from the run's [`SECRET_VAR`]: a JSON object of field
/// to value (none: no secret).
fn secret_fields() -> anyhow::Result<std::collections::BTreeMap<String, String>> {
    let raw = crate::ctx::var(SECRET_VAR).unwrap_or_default();
    if raw.trim().is_empty() {
        return Ok(Default::default());
    }
    let map: std::collections::BTreeMap<String, String> =
        serde_json::from_str(&raw).map_err(|_| {
            super::out::err(
                super::out::USAGE,
                "the secret fields come as an object of field names and values",
            )
        })?;
    Ok(map
        .into_iter()
        .filter(|(_, v)| !v.trim().is_empty())
        .collect())
}

/// `providers add <name> --type <kind>`: `fields` are the fields that are no secrets; the secret
/// ones come in the run's [`SECRET_VAR`] as a JSON object of field to value. `dry_run`: the plan.
pub fn provider_add(
    io: Io,
    env: Option<&str>,
    name: &str,
    kind: &str,
    fields: std::collections::BTreeMap<String, String>,
    dry_run: bool,
) -> Result<Action, Failure> {
    let (name, kind) = (name.to_string(), kind.to_string());
    call(
        io,
        env,
        "providers add",
        dry_run,
        move |mut cfg, env, _| async move {
            secrets_env(&env);
            let mut values = fields;
            values.extend(secret_fields()?);
            super::providers::configured::add(&mut cfg, &env, &name, &kind, &values, dry_run)
        },
    )
}

/// `providers set <name>`: fields changed (an empty one cleared), the secret ones (in
/// [`SECRET_VAR`]) stored anew.
pub fn provider_set(
    io: Io,
    env: Option<&str>,
    name: &str,
    fields: std::collections::BTreeMap<String, String>,
    dry_run: bool,
) -> Result<Action, Failure> {
    let name = name.to_string();
    call(
        io,
        env,
        "providers set",
        dry_run,
        move |mut cfg, env, _| async move {
            secrets_env(&env);
            let mut values = fields;
            values.extend(secret_fields()?);
            super::providers::configured::set(&mut cfg, &env, &name, &values, dry_run)
        },
    )
}

/// `providers remove <name>`: out of this computer's configuration; its secrets stay.
pub fn provider_remove(
    io: Io,
    env: Option<&str>,
    name: &str,
    dry_run: bool,
) -> Result<Action, Failure> {
    let name = name.to_string();
    call(
        io,
        env,
        "providers remove",
        dry_run,
        move |mut cfg, env, _| async move {
            super::providers::configured::remove(&mut cfg, &env, &name, dry_run)
        },
    )
}

/// `providers status`: every server provider's servers next to ours.
pub fn providers_status(io: Io, env: Option<&str>) -> Result<ProvidersStatusDoc, Failure> {
    call(
        io,
        env,
        "providers status",
        false,
        |cfg, env, _| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            let api = super::providers::Api::new(cfg.clone(), env.clone(), false);
            super::providers::status_doc(&api, &ctl).await
        },
    )
}

/// `secrets list`: the secrets store's files with when each last changed, and why the history
/// could not be read when it could not.
pub fn secrets_list(io: Io, env: Option<&str>) -> Result<SecretsListDoc, Failure> {
    call(io, env, "secrets list", false, |cfg, env, _| async move {
        secrets_env(&env);
        super::secrets::list_doc(&cfg)
    })
}

/// Stores several secrets of the environment in one run; they come in the run's [`SECRET_VAR`]
/// as a JSON object of `file.key` to value.
pub fn setup_secrets_set(io: Io, env: Option<&str>) -> Result<Action, Failure> {
    call(
        io,
        env,
        "secrets set",
        false,
        move |cfg, env, _admitted| async move {
            secrets_env(&env);
            let values = crate::ctx::var(SECRET_VAR).unwrap_or_default();
            super::setup::secrets_set(&cfg, &env, &values)
        },
    )
}

/// The release keys of this computer and this version, and the environment's approvers.
/// Unlocks nothing.
pub fn release_keys(io: Io, env: Option<&str>) -> Result<ReleaseKeysDoc, Failure> {
    call(
        io,
        env,
        "release key status",
        false,
        |cfg, env, _| async move { Ok(super::setup::release_keys(&cfg, &env).await) },
    )
}

/// Makes the development release key with its shares: share B sealed into the file `share_b`,
/// share C's text into `share_c`; the two passphrases come in the run's [`SECRET_VAR`] as
/// `{"key": .., "share": ..}`. Its plan (`dry_run`) changes nothing.
pub fn release_key_new(
    io: Io,
    share_b: &str,
    share_c: &str,
    dry_run: bool,
) -> Result<Action, Failure> {
    let (share_b, share_c) = (share_b.to_string(), share_c.to_string());
    call(
        io,
        None,
        "release key new",
        dry_run,
        move |_cfg, _env, _| async move {
            let values = crate::ctx::var(SECRET_VAR).ok();
            super::setup::release_key_new(&share_b, &share_c, values.as_deref(), dry_run)
        },
    )
}

/// Ends the silence `id` now: what it held back pages on the watcher's next run.
pub fn silence_expire(io: Io, env: Option<&str>, id: i64) -> Result<Action, Failure> {
    call(
        io,
        env,
        "alerts silence expire",
        false,
        move |cfg, env, _admitted| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::alerts::silence_expire(&ctl, id).await
        },
    )
}

/// Replaces the environment's cluster-map key and signs the published maps and the price lists again
/// with it; its plan (`dry_run`) changes nothing.
pub fn setup_map_key_rotate(io: Io, env: Option<&str>, dry_run: bool) -> Result<Action, Failure> {
    call(
        io,
        env,
        "map key rotate",
        dry_run,
        move |cfg, env, _admitted| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::setup::map_key_rotate(&ctl, &env, dry_run).await
        },
    )
}

// ---- the local environment ------------------------------------------------------------------------

/// The local settings the run was handed (else the CLI's) as a settings page shows them: every
/// program and folder with what is used, where else it was looked for and its version, and what
/// the checks refuse. Runs each used program's `--version`, so a GUI calls it off its UI thread.
pub fn local_report(io: Io) -> crate::localcfg::LocalReport {
    let (_run, _entered) = ctx::begin(io);
    super::localrun::report()
}

/// Why the servers cannot run as VMs on this computer under `cfg`, in plain words with how to get
/// QEMU; none: they can. Only looks for the program (no `--version`), so a GUI asks it while it
/// draws the Start.
pub fn vms_unavailable(cfg: &crate::localcfg::LocalConfig) -> Option<String> {
    if super::devsim::vms_ok(false).is_err() {
        return Some(super::devsim::VMS_NEED_DEV.to_string());
    }
    // a profile that is no VM profile is the settings page's problem, said there
    let target = super::vm::Target::chosen(None, cfg.vms.profile.as_deref()).ok()?;
    let places = crate::localcfg::Places::of_this_machine(|n| std::env::var(n).ok(), None, None);
    crate::localcfg::resolve(target.qemu_tool(), cfg, &places, &crate::localcfg::OnDisk)
        .err()
        .map(|_| super::tools::QEMU_MISSING.to_string())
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
    call(io, None, "dev up", false, |_, _, _| async move {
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
    call(io, None, "dev disk add", false, |_, _, _| async move {
        let size = super::devsim::parse_disk_size(size.as_deref())?;
        super::devsim::disk_add(&node, size).await
    })
}

/// `dev rebalance`: one look at how the data of the running environment moves (the GUI polls
/// it and keeps a [`Tracker`] for the rate and the time to go).
pub fn rebalance(io: Io) -> Result<RebalanceDoc, Failure> {
    call(io, None, "dev rebalance", false, |_, _, _| async move {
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
    call(
        io,
        None,
        "dev rebalance",
        false,
        move |_, _, _| async move { super::rebalance::watch(every, on).await },
    )
}

/// `dev node add [--dc <dc>]`: one more server joins the v1 store's cluster map.
pub fn dev_node_add(io: Io, dc: Option<&str>) -> Result<NodeAdded, Failure> {
    let dc = dc.map(str::to_string);
    call(io, None, "dev node", false, |_, _, _| async move {
        super::devsim::node_add(dc.as_deref()).await
    })
}

/// `dev disk evacuate --node <node> --disk <label>`: its plan (`dry_run`), or the run the
/// operator confirmed (the GUI asks before it calls this without `dry_run`).
pub fn dev_disk_evacuate(io: Io, node: &str, disk: &str, dry_run: bool) -> Result<Action, Failure> {
    let (node, disk) = (node.to_string(), disk.to_string());
    call(
        io,
        None,
        "dev disk evacuate",
        dry_run,
        |cfg, _, _| async move {
            let ops = super::ops_for(&cfg, super::dev::DEV_ENV).await?;
            super::devsim::disk_evacuate(&ops, &node, &disk, true, dry_run).await
        },
    )
}

// ---- the approvers, pairing a phone, asking it --------------------------------------------------

pub use super::approvers::{
    ApprovalSession, ApproverChange, ApproverEdit, ApproverEntry, ApproverOp, ApproverOutcome,
    ApproverPlan, ApproversDoc, AskFor, AskOutcome, Cosign, ListView, PairCode, PairOptions,
    PairSession, PairStart, PairedView,
};

/// The Setup page's change of the approver list: its plan (`dry_run`) or its run; the
/// development key's passphrase comes in the run's [`SECRET_VAR`].
pub fn setup_approver_change(
    io: Io,
    env: Option<&str>,
    op: &ApproverOp,
    ask_phone: bool,
    dry_run: bool,
) -> Result<Action, Failure> {
    let op = op.clone();
    call(
        io,
        env,
        approver_op_action(&op),
        dry_run,
        move |cfg, env, _admitted| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            let given = crate::ctx::var(SECRET_VAR).ok();
            super::approvers::change_action(&ctl, &env, &op, ask_phone, given.as_deref(), dry_run)
                .await
        },
    )
}
/// The contract version of the documents the library writes (AzCtl reads this one).
pub use super::out::CONTRACT;
/// The pending request and the waiting screen's status; a paired phone's record.
pub use azlin_pair::approve::{DeskStatus, PendingView};
pub use azlin_pair::DeviceRecord;
/// How long a phone is asked for an approval: the library's request lives this long.
pub const APPROVAL_TTL_SECS: azlin_proto::units::Secs =
    azlin_proto::units::Secs::new(azlin_pair::APPROVAL_TTL_SECS.unsigned_abs());

/// The current approver list (walked from the genesis), the phones paired with this computer,
/// this computer's id and name.
pub fn approvers(io: Io, env: Option<&str>) -> Result<ApproversDoc, Failure> {
    call(io, env, "approvers list", false, |cfg, env, _| async move {
        let ctl = super::ctl_for(&cfg, &env).await?;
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
    call(
        io,
        env,
        "approvers add",
        false,
        move |cfg, env, _admitted| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::approvers::change(&ctl, &env, &edit, cosign).await
        },
    )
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
    call(
        io,
        env,
        approver_edit_action(&edit),
        false,
        move |cfg, env, _admitted| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::approvers::change(&ctl, &env, &edit, cosign).await
        },
    )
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
pub fn approval_request(
    io: Io,
    env: Option<&str>,
    ask: AskFor,
) -> Result<ApprovalSession, Failure> {
    let prepared = call(
        io,
        env,
        "approval request",
        false,
        move |cfg, env, _| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::approvers::prepare(&ctl, &ask).await
        },
    )?;
    ApprovalSession::start(prepared).map_err(|e| Failure::of(&e))
}

/// Blocks until the phone answered or the request expired (two minutes). An approved activation
/// comes with the file `image activate --approval` takes, written beside the image.
pub fn approval_wait(io: Io, session: &ApprovalSession) -> Result<AskOutcome, Failure> {
    let (_run, _entered) = ctx::begin(io);
    session.wait().map_err(|e| Failure::of(&e))
}

// ---- the whole local stack ------------------------------------------------------------------------

/// A computer AzDrive runs as on the local stack.
pub use super::stack::TestProfile;
/// The local stack's plan, parts and states, as the GUI's Local stack card shows them.
pub use crate::localstack::{
    CheckOutcome, CheckStep, Component, CustomStart, LocalStack, PartState, PartStatus,
    StackProblem, StackRequest, StackState, StackStatus,
};

/// The plan of `req` under the run's local settings on this machine: each part on or off (with
/// why), in order, on its port. Nothing starts.
pub fn stack_plan(io: Io, req: &StackRequest) -> Result<LocalStack, Failure> {
    let req = req.clone();
    call(io, None, "dev stack up", true, |_, _, _| async move {
        super::stack::plan(&req)
    })
}

/// `dev stack up`: every part of `req`'s plan in order, the operator's first steps, the check
/// when asked. Its progress goes to the run's stderr line by line; the answer is the stack's
/// status (with the check's outcome).
pub fn stack_up(io: Io, req: &StackRequest) -> Result<StackStatus, Failure> {
    let req = req.clone();
    call(io, None, "dev stack up", false, |cfg, _, _| async move {
        super::stack::up(&cfg, &req).await
    })
}

/// `dev stack down`: every part stops; the data stays until the next start.
pub fn stack_down(io: Io) -> Result<Action, Failure> {
    call(io, None, "dev stack down", false, |_, _, _| async move {
        super::devenv::down(false, false, true).await
    })
}

/// `dev stack wipe`: its plan (`dry_run`), or the run the person confirmed (the GUI asks for the
/// typed word before it calls this without `dry_run`): every part stops and the state goes.
pub fn stack_wipe(io: Io, dry_run: bool) -> Result<Action, Failure> {
    call(
        io,
        None,
        "dev stack wipe",
        dry_run,
        move |_, _, _| async move { super::devenv::down(true, dry_run, true).await },
    )
}

/// `dev stack status`: each part's state from its processes; `ask`: each part that runs is asked
/// whether it answers.
pub fn stack_status(io: Io, ask: bool) -> Result<StackStatus, Failure> {
    call(
        io,
        None,
        "dev stack status",
        false,
        move |_, _, _| async move { Ok(super::stack::status(ask).await) },
    )
}

/// `dev stack restart <part>`: the part again, with what it started with; the status after.
pub fn stack_restart(io: Io, part: Component) -> Result<StackStatus, Failure> {
    call(
        io,
        None,
        "dev stack restart",
        false,
        move |_, _, _| async move {
            super::stack::restart(part).await?;
            Ok(super::stack::status(false).await)
        },
    )
}

/// `dev stack check`: "Check it works", step by step.
pub fn stack_check(io: Io) -> Result<CheckOutcome, Failure> {
    call(io, None, "dev stack check", false, |_, _, _| async move {
        super::stack::check().await
    })
}

/// `dev stack open-azdrive --profile a|b`: AzDrive as a test profile on the running stack, its
/// secrets in the profile's keyring file.
pub fn open_azdrive(io: Io, profile: TestProfile) -> Result<Action, Failure> {
    call(
        io,
        None,
        "dev stack open-azdrive",
        false,
        move |_, _, _| async move { super::stack::open_azdrive(profile, false) },
    )
}

// ---- the cluster-map editor -----------------------------------------------------------------------

/// The speed a preview estimates its time at when the caller names none, bytes a second.
pub const DEFAULT_LINK_BYTES_PER_SEC: u64 = super::map::DEFAULT_LINK_BYTES_PER_SEC;

/// What the cluster-map editor shows of `env`: the published map and the draft on this computer
/// as a picture, the rules with what each survives, the space, the changes, the steps, what
/// stands in the way. Reads Turso; changes nothing.
pub fn map_editor(io: Io, env: Option<&str>) -> Result<EditorDoc, Failure> {
    call(io, env, "map editor", false, |cfg, env, _| async move {
        let ctl = super::ctl_for(&cfg, &env).await?;
        super::mapedit::load(&ctl, &env, None).await
    })
}

/// One step on `env`'s draft (`Edit::Discard` drops it, `Edit::Undo` takes the newest step
/// back); the editor's view after it. A step the editor refuses changes nothing and comes back
/// as [`EditorDoc::refused`].
pub fn map_edit(io: Io, env: Option<&str>, edit: &Edit) -> Result<EditorDoc, Failure> {
    let edit = edit.clone();
    call(io, env, "map edit", false, move |cfg, env, _| async move {
        let ctl = super::ctl_for(&cfg, &env).await?;
        super::mapedit::edit(&ctl, &env, &edit).await
    })
}

/// The preview of publishing `env`'s draft (`map plan`): what moves, how long it takes at
/// `link_bytes_per_sec` (none: [`DEFAULT_LINK_BYTES_PER_SEC`]), the protection before, during
/// and after, what stops it. May wait up to a minute for a passed disk test's record.
pub fn map_preview(
    io: Io,
    env: Option<&str>,
    link_bytes_per_sec: Option<u64>,
) -> Result<Preview, Failure> {
    let link = link_bytes_per_sec.unwrap_or(DEFAULT_LINK_BYTES_PER_SEC);
    call(io, env, "map plan", false, move |cfg, env, _| async move {
        let ctl = super::ctl_for(&cfg, &env).await?;
        super::mapedit::preview_of(&ctl, &env, link).await
    })
}

/// Signs `env`'s draft with this computer's cluster-map key and publishes it (`map apply
/// --yes`): the caller showed its preview and the operator confirmed it. `planned`: the
/// preview's [`Preview::draft_hash`]; a draft changed since is refused, nothing published.
pub fn map_apply(
    io: Io,
    env: Option<&str>,
    link_bytes_per_sec: Option<u64>,
    planned: Option<&str>,
) -> Result<Action, Failure> {
    let link = link_bytes_per_sec.unwrap_or(DEFAULT_LINK_BYTES_PER_SEC);
    let planned = planned.map(String::from);
    call(
        io,
        env,
        "map apply",
        false,
        move |cfg, env, _admitted| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::mapedit::apply(&ctl, &env, link, planned.as_deref()).await
        },
    )
}

/// `env`'s cluster-map key on this computer; with `create`, made when there is none. Reading
/// the key store may ask the operator, so a window calls this only on a button.
pub fn map_key(io: Io, env: Option<&str>, create: bool) -> Result<KeyState, Failure> {
    call(
        io,
        env,
        "map key init",
        !create,
        move |cfg, env, _admitted| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::mapedit::key(&ctl, &env, create).await
        },
    )
}

/// One look at how `env`'s data moves after a change: the local environment's nodes, else the
/// servers' heartbeats. The caller keeps a [`Tracker`] for the rate and the time to go.
pub fn map_progress(io: Io, env: Option<&str>) -> Result<RebalanceDoc, Failure> {
    call(io, env, "map progress", false, |cfg, env, _| async move {
        if super::env::Env::of(&env).is_dev() {
            return super::rebalance::rebalance().await;
        }
        let ctl = super::ctl_for(&cfg, &env).await?;
        super::mapedit::progress(&ctl, &env).await
    })
}

// ---- the cold archive ---------------------------------------------------------------------------

/// `archive list`: every unpaid drive with its timeline (grace, read-only, the day it locks),
/// every locked one with its archive row, the operator's next step and whether it is a task; and
/// the one honest contact line (there is none).
pub fn archive_list(io: Io, env: Option<&str>) -> Result<ReviewDoc, Failure> {
    call(io, env, "archive list", false, |cfg, env, _| async move {
        let ctl = super::ctl_for(&cfg, &env).await?;
        super::archive::review(&ctl).await
    })
}

/// `archive export <drive> --to <dir> [--label]`: its plan (`dry_run`), or the copy the operator
/// confirmed (the GUI asks first): a locked drive's files as stored to a new folder on the
/// offline disk, with its manifest and signed summary.
pub fn archive_export(
    io: Io,
    env: Option<&str>,
    drive: &str,
    to: &std::path::Path,
    label: Option<&str>,
    dry_run: bool,
) -> Result<Action, Failure> {
    let (drive, to, label) = (
        drive.to_string(),
        to.to_path_buf(),
        label.map(str::to_string),
    );
    call(
        io,
        env,
        "archive export",
        dry_run,
        move |cfg, env, _admitted| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::archive::export(&ctl, &drive, &to, label.as_deref(), true, dry_run).await
        },
    )
}

/// `archive verify <drive> [--from <dir>]`: the export read back whole, then MAC'd in the index.
pub fn archive_verify(
    io: Io,
    env: Option<&str>,
    drive: &str,
    from: Option<&std::path::Path>,
) -> Result<Action, Failure> {
    let (drive, from) = (drive.to_string(), from.map(std::path::Path::to_path_buf));
    call(
        io,
        env,
        "archive verify",
        false,
        move |cfg, env, _admitted| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::archive::verify(&ctl, &drive, from.as_deref()).await
        },
    )
}

/// `archive release-live <drive>`: its plan (`dry_run`), or the release the operator confirmed:
/// the live copy of a locked drive dropped after a verified export - a move to the offline disk.
pub fn archive_release_live(
    io: Io,
    env: Option<&str>,
    drive: &str,
    dry_run: bool,
) -> Result<Action, Failure> {
    let drive = drive.to_string();
    call(
        io,
        env,
        "archive release-live",
        dry_run,
        move |cfg, env, _admitted| async move {
            let ops = super::ops_for(&cfg, &env).await?;
            super::archive::release_live(&ops, &drive, true, dry_run).await
        },
    )
}

/// `archive import <drive> --from <dir>`: its plan (`dry_run`), or the import the operator
/// confirmed: a locked drive's files back from its disk once its owner proved it and paid.
pub fn archive_import(
    io: Io,
    env: Option<&str>,
    drive: &str,
    from: &std::path::Path,
    dry_run: bool,
) -> Result<Action, Failure> {
    let (drive, from) = (drive.to_string(), from.to_path_buf());
    call(
        io,
        env,
        "archive import",
        dry_run,
        move |cfg, env, _admitted| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::archive::import(&ctl, &drive, &from, true, dry_run).await
        },
    )
}

#[cfg(test)]
#[path = "api_tests.rs"]
mod tests;
