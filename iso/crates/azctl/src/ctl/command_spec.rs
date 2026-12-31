//! The operator command table (ARCH28 RF26, AR4-3 step 1): one row per command of the clap tree,
//! saying what the command changes and what the live environment demands of it. "Ask once more in
//! live and write the audit row first" (M13) was a call placed by hand in about ninety arms of
//! `run()` (and in none of the typed calls AzCtl makes, REVIEW28 C2-1, C1-10); it is decided here
//! now, once, before the arm runs ([`admit_cli`]) and before a typed call runs ([`admit_typed`]),
//! and a command that is not in the table does not run.
//!
//! - [`Effect`]: what the command does: reads, changes this computer only, changes the
//!   environment, destroys something, or spends or books money.
//! - [`Live`]: what live demands: nothing, the question, or the question and the audit row first.
//!   [`Live::Arm`] is the few commands that decide by their arguments (`cert setup` only with
//!   `--enable`, `image gc` only with `--apply`) or write a richer row of their own (`creds`,
//!   `key create`): their arms ask through [`admit`] or `audited_grant` themselves.
//! - [`DocKind`]: whether the command answers with an action document, a plan under `--dry-run`.
//! - [`Flight`]: what a second run of the same thing at once is (the GUI's job book serialises
//!   changes of one flight).
//! - the lease a command holds while it runs (`operation::OpKind` names it).
//!
//! The tests walk the clap tree both ways (`every_leaf_command_has_a_spec`), so a command added
//! without a row, or a row left behind, fails.

use std::sync::Arc;

use super::config::{self, CtlConfig};
use super::control::Ctl;
use super::env::Env;
use super::operation::{OpKind, Operation};
use super::out;

/// What a command does: reads, changes this computer only, changes the environment, destroys
/// something, or spends or books money. It lives with the run context, which the driver
/// ([`crate::ctx::block_on_value`]) reads it from: only a read is dropped when its run is stopped.
pub use crate::ctx::Effect;

/// What the live environment demands of a command that changes something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Live {
    /// Nothing: a read, or a change of this computer.
    Never,
    /// The question, "this is the LIVE environment; continue?": for the commands that bootstrap
    /// the environment (`schema apply`, `secrets set`), where the audit trail may not exist yet.
    Ask,
    /// The question, then the audit row (`live <command>`); no row, no change (M13).
    AskAndAudit,
    /// The arm decides (by an argument) or writes its own row: [`admit_cli`] leaves it alone.
    Arm,
}

/// Whether the command answers with an action document (`--dry-run` is its plan).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocKind {
    Plain,
    Action,
}

/// What two runs of a command share when they must not run at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flight {
    /// Reads and the commands of this computer: any number at once.
    None,
    /// The command itself.
    Command,
    /// The thing it works on (`"node"`, `"bucket"`, `"secrets"`): one change of a kind at a time.
    Target(&'static str),
}

/// When and how a run takes the lease its row names ([`CommandSpec::lease`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaseMode {
    /// By the admission, before the arm runs; refused while another run holds it, naming the holder
    /// and when it ends.
    Admission,
    /// By the arm, after the arm confirmed, taking the lease over from the run that holds it
    /// ([`Operation::begin_preempting`]): a `rollback` is the way out of a rollout that goes wrong
    /// and does not wait for it, and the rollout it takes the lease from stops at its next proof, so
    /// the take-over must not come before the question the rollback asks ("roll N nodes back at
    /// once?"): a rollback that was declined would have stopped the rollout for nothing. The arm
    /// takes it through its row ([`admit_inside`]), never through a kind written at the call.
    TakesOverAfterConfirm,
    /// By the admission, in a database that has a schema, and not at all in one that has none: the
    /// target of a disaster restore is new and empty, with no `leases` table, and nothing else runs
    /// against it ([`Operation::begin_if_set_up`]). The admission opens that database as the run
    /// itself does, with the gate that accepts a database no `schema apply` touched.
    AdmissionIfSetUp,
}

/// One command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandSpec {
    /// The subcommand path as `out::command()` reports it (`node move`).
    pub path: &'static str,
    pub effect: Effect,
    pub live: Live,
    pub doc: DocKind,
    pub flight: Flight,
    /// The lease the command takes while it runs (the name `OpKind::lease_name` gives, without
    /// the target): two runs of it cannot both hold it. It is taken by the command's ADMISSION
    /// ([`admit`]), before its arm runs, and handed to the arm in [`Admitted::op`]; a plan holds
    /// none. What the lease is keyed by (the node, the bucket, the block) is [`lease_target`].
    pub lease: Option<&'static str>,
    /// When and how the lease is taken; [`LeaseMode::Admission`] unless the row says otherwise.
    pub lease_mode: LeaseMode,
}

impl CommandSpec {
    const fn new(path: &'static str, effect: Effect, live: Live, flight: Flight) -> CommandSpec {
        CommandSpec {
            path,
            effect,
            live,
            doc: DocKind::Plain,
            flight,
            lease: None,
            lease_mode: LeaseMode::Admission,
        }
    }

    /// It answers with an action document: its plan is `--dry-run`.
    const fn plan(self) -> CommandSpec {
        CommandSpec {
            doc: DocKind::Action,
            ..self
        }
    }

    /// Its flight.
    const fn on(self, flight: Flight) -> CommandSpec {
        CommandSpec { flight, ..self }
    }

    /// It holds the lease `name` while it runs.
    const fn lease(self, name: &'static str) -> CommandSpec {
        CommandSpec {
            lease: Some(name),
            ..self
        }
    }

    /// Its lease is taken over by the arm after its confirmation ([`LeaseMode::TakesOverAfterConfirm`]).
    const fn takes_over(self) -> CommandSpec {
        CommandSpec {
            lease_mode: LeaseMode::TakesOverAfterConfirm,
            ..self
        }
    }

    /// Its lease is taken in a database that has a schema ([`LeaseMode::AdmissionIfSetUp`]).
    const fn if_set_up(self) -> CommandSpec {
        CommandSpec {
            lease_mode: LeaseMode::AdmissionIfSetUp,
            ..self
        }
    }

    /// Live asks the question and writes no audit row ([`Live::Ask`]).
    const fn asks(self) -> CommandSpec {
        CommandSpec {
            live: Live::Ask,
            ..self
        }
    }

    /// The arm asks itself ([`Live::Arm`]).
    const fn arm(self) -> CommandSpec {
        CommandSpec {
            live: Live::Arm,
            ..self
        }
    }
}

const fn read(path: &'static str) -> CommandSpec {
    CommandSpec::new(path, Effect::Read, Live::Never, Flight::None)
}

const fn local(path: &'static str) -> CommandSpec {
    CommandSpec::new(path, Effect::Local, Live::Never, Flight::None)
}

const fn change(path: &'static str) -> CommandSpec {
    CommandSpec::new(path, Effect::Change, Live::AskAndAudit, Flight::Command)
}

const fn destructive(path: &'static str) -> CommandSpec {
    CommandSpec::new(
        path,
        Effect::Destructive,
        Live::AskAndAudit,
        Flight::Command,
    )
}

const fn money(path: &'static str) -> CommandSpec {
    CommandSpec::new(path, Effect::Money, Live::AskAndAudit, Flight::Command)
}

const CMD: Flight = Flight::Command;
const ACCOUNT: Flight = Flight::Target("account");
const ALERTS: Flight = Flight::Target("alerts");
const APPROVERS: Flight = Flight::Target("approvers");
const AUTHORITY: Flight = Flight::Target("authority");
const BACKUP: Flight = Flight::Target("backup");
const BLOCK: Flight = Flight::Target("block");
const BOOKS: Flight = Flight::Target("books");
const BUCKET: Flight = Flight::Target("bucket");
const CERT: Flight = Flight::Target("cert");
const CLOUD: Flight = Flight::Target("cloud");
const CONFIG: Flight = Flight::Target("config");
const DISK: Flight = Flight::Target("disk");
const DRIVE: Flight = Flight::Target("drive");
const ENV: Flight = Flight::Target("env");
const IMAGE: Flight = Flight::Target("image");
const KEY: Flight = Flight::Target("key");
const LINK: Flight = Flight::Target("link");
const MAP: Flight = Flight::Target("map");
const NODE: Flight = Flight::Target("node");
const OFFSITE: Flight = Flight::Target("offsite");
const PAYMENT: Flight = Flight::Target("payment");
const PRICES: Flight = Flight::Target("prices");
const PROVIDER: Flight = Flight::Target("provider");
const REPORT: Flight = Flight::Target("report");
const ROLLOUT: Flight = Flight::Target("rollout");
const SECRETS: Flight = Flight::Target("secrets");
const SERVER: Flight = Flight::Target("server");
const SITE: Flight = Flight::Target("site");
const VOUCHER: Flight = Flight::Target("voucher");

/// Every command of the clap tree that runs something, in `--help`'s order. A command that decides
/// by its arguments is the row of the form that changes (`node-config` reads without arguments).
/// `dev` and `test` commands work on the local environment, which is never live.
pub const COMMANDS: &[CommandSpec] = &[
    local("init").on(CMD),
    read("config show"),
    local("config set").on(CONFIG),
    change("schema apply").on(ENV).asks(),
    read("db check-scope"),
    change("db setup").on(ENV),
    change("db token rotate").on(ENV).plan().asks(),
    destructive("db move").on(ENV).plan().asks(),
    change("block create").on(BLOCK),
    read("block list"),
    read("block placement"),
    change("block secret-rotate").on(BLOCK),
    change("block rekey").on(BLOCK).plan().lease("block-rekey"),
    change("block remote-set").on(BLOCK),
    money("block order").on(CMD).plan(),
    read("node logs"),
    change("node token renew").on(NODE).plan(),
    change("node token give").on(NODE).plan(),
    destructive("node provision")
        .on(NODE)
        .plan()
        .lease("node-provision"),
    destructive("node move")
        .on(NODE)
        .plan()
        .lease("node-provision"),
    change("node set-site").on(NODE),
    change("node sync-datacenters").on(ENV).plan(),
    change("node strangers").on(ENV).plan(),
    destructive("node reset").on(NODE).plan(),
    destructive("node rescue").on(NODE).plan(),
    destructive("node replace")
        .on(NODE)
        .plan()
        .lease("node-replace"),
    change("node add").on(NODE),
    read("node list"),
    change("bucket move").on(BUCKET).lease("bucket-move").plan(),
    destructive("bucket sweep").on(BUCKET).lease("bucket-move"),
    change("bucket create").on(BUCKET),
    read("bucket list"),
    change("bucket set").on(BUCKET),
    destructive("bucket delete").on(BUCKET),
    change("key create").on(BUCKET).arm(),
    change("key revoke").on(KEY),
    change("creds").on(BUCKET).arm(),
    read("dev settings"),
    local("dev up").plan(),
    local("dev down").plan(),
    read("dev status"),
    read("dev logs"),
    local("dev node"),
    local("dev disk add").plan(),
    local("dev disk evacuate").plan(),
    read("dev rebalance"),
    local("dev replace-node"),
    local("dev add-server"),
    local("dev add-block"),
    read("dev keys"),
    local("dev drive create").plan(),
    local("dev drive delete").plan(),
    local("dev use-local").plan(),
    local("dev use-default").plan(),
    local("dev restart"),
    local("dev stack up").plan(),
    local("dev stack down").plan(),
    local("dev stack wipe").plan(),
    read("dev stack status"),
    local("dev stack restart"),
    local("dev stack check"),
    local("dev stack open-azdrive").plan(),
    local("dev open-azdrive").plan(),
    local("test purchase"),
    local("test money"),
    local("test contract"),
    local("test e2e"),
    local("test chaos"),
    local("test soak"),
    local("test gui"),
    local("test differential"),
    local("test s3tests"),
    local("test warp"),
    local("test overflow"),
    local("test providers"),
    local("test cli"),
    local("test kernel"),
    #[cfg(feature = "dev")] // as the command itself: AzCtl for a customer has no simulation in it
    local("test sim"),
    #[cfg(all(feature = "dev", feature = "native-test"))]
    local("test native"),
    #[cfg(all(feature = "dev", feature = "native-test"))]
    local("test native-device"),
    local("build"),
    local("build fetch"),
    read("build check-inputs"),
    local("build bump-kernel"),
    change("revoke").on(DRIVE).plan(),
    change("node-config").on(ENV).arm(),
    read("status"),
    read("logs"),
    read("report"),
    read("disks"),
    change("site create").on(SITE),
    read("site list"),
    read("site status"),
    change("site set").on(SITE),
    change("site prefer").on(SITE),
    change("site drain").on(SITE).lease("site-drain").plan(),
    change("site undrain").on(SITE),
    read("disk status"),
    read("disk life"),
    destructive("disk burnin").on(DISK).plan(),
    change("disk burnin-abort").on(DISK).plan(),
    change("disk evacuate").on(DISK).plan(),
    change("disk rebalance").on(NODE).plan(),
    change("disk rescan").on(NODE),
    local("disk add").on(MAP).plan(),
    local("disk state").on(MAP).plan(),
    local("disk weight").on(MAP).plan(),
    local("disk replace").on(MAP).plan(),
    // `--abort` stops a running compaction and asks nothing: the arm asks for the others
    change("disk compact").on(DISK).plan().arm(),
    read("map show"),
    read("map address"),
    local("map init").on(MAP),
    local("map rule").on(MAP),
    local("map operator").on(MAP),
    local("map sign-up").on(MAP),
    local("map pay-at").on(MAP),
    local("map time-servers").on(MAP),
    local("map group-key set").on(MAP),
    change("map group-key revoke").on(MAP).plan(),
    local("map payments-key set").on(MAP),
    change("map payments-key revoke").on(MAP).plan(),
    local("map voters").on(MAP),
    local("map dc-add").on(MAP),
    read("map plan"),
    change("map apply").on(MAP).plan(),
    change("map settle").on(MAP).plan(),
    change("map drop-rows").on(MAP).plan(),
    read("map progress"),
    local("map draft").on(MAP),
    change("map key init").on(MAP),
    read("map key show"),
    change("map key rotate").on(MAP).plan(),
    destructive("meta skip").on(MAP).plan().lease("restore"),
    change("meta retry").on(MAP).plan().lease("restore"),
    change("server add").on(SERVER).plan(),
    read("server status"),
    change("server confirm").on(MAP).plan(),
    change("server drain").on(MAP).plan(),
    change("server remove").on(MAP).plan(),
    read("server list"),
    local("server adopt").on(MAP),
    change("server papers").on(SERVER),
    read("profile list"),
    change("profile register").on(ENV).plan(),
    local("profile capture"),
    read("repair"),
    change("repair now").on(ENV),
    change("repair pause").on(ENV),
    change("repair resume").on(ENV),
    read("repair status"),
    read("check"),
    change("scrub start").on(DISK),
    read("capacity"),
    read("connections"),
    read("net"),
    // both make a test bucket (a control-database row) and issue a read-write credential: changes,
    // asked in live (X-DELTA-OPS-CMD-21; they were `read` rows)
    change("speed").on(BUCKET).asks(),
    change("selftest").on(BUCKET).asks(),
    read("reports"),
    read("reports all"),
    read("reports show"),
    change("reports add").on(REPORT),
    change("reports decide").on(REPORT).plan(),
    change("account invite"),
    change("account set"),
    destructive("account lock").on(ACCOUNT).plan(),
    change("account unlock").on(ACCOUNT).plan(),
    destructive("account ban").on(ACCOUNT).plan(),
    change("account unban").on(ACCOUNT).plan(),
    destructive("account close").on(ACCOUNT).plan(),
    change("account reopen").on(ACCOUNT).plan(),
    destructive("account links-off").on(ACCOUNT).plan(),
    change("account links-on").on(ACCOUNT).plan(),
    destructive("account archive").on(ACCOUNT).plan(),
    change("account unarchive").on(ACCOUNT).plan(),
    destructive("account erase-again").on(ACCOUNT).plan(),
    change("pay deliver").arm(),
    change("pay sign-again").arm(),
    read("payments list"),
    read("payments show"),
    read("payments case"),
    money("payments accept").on(PAYMENT).plan(),
    money("payments keep").on(PAYMENT).plan(),
    money("payments stop-mandate").on(PAYMENT).plan(),
    money("payments restore").on(PAYMENT).plan(),
    read("payments cash list"),
    read("payments cash show"),
    money("payments cash activate").on(PAYMENT).plan(),
    change("payments cash reject").on(PAYMENT).plan(),
    money("payments cash refund").on(PAYMENT).plan(),
    read("payments unsettled"),
    money("payments refund").on(PAYMENT).plan(),
    money("payments import-settlement").on(PAYMENT).plan(),
    read("payments reconcile"),
    money("payments settle").on(PAYMENT).plan(),
    read("prices show"),
    read("prices draft list"),
    read("prices draft show"),
    change("prices draft seed").on(PRICES).plan(),
    change("prices draft compute").on(PRICES).plan(),
    change("prices draft set").on(PRICES).plan(),
    destructive("prices draft delete").on(PRICES).plan(),
    read("prices compute"),
    read("prices plan"),
    money("prices apply").on(PRICES).plan(),
    // without `--ecb`, `--set` or `--reset` it shows the rates and asks nothing: the arm asks for an update
    money("prices rates").on(PRICES).plan().arm(),
    money("prices schedule").on(PRICES).plan(),
    read("prices competitors show"),
    change("prices competitors seed").on(PRICES).plan(),
    change("prices competitors apply").on(PRICES).plan(),
    read("drives bans"),
    destructive("drives ban").on(DRIVE).plan(),
    change("drives unban").on(DRIVE).plan(),
    destructive("drives delete-objects").on(DRIVE).plan(),
    read("archive list"),
    change("archive export").on(DRIVE).plan(),
    change("archive verify").on(DRIVE),
    destructive("archive release-live").on(DRIVE).plan(),
    destructive("archive erased").on(DRIVE).plan(),
    change("archive import").on(DRIVE).plan(),
    read("finance summary"),
    read("finance ustva"),
    read("finance oss"),
    read("finance datev"),
    read("finance journal"),
    read("finance evidence"),
    read("finance rates"),
    read("finance deadlines"),
    read("finance costs"),
    read("finance assets"),
    money("finance invoice add").on(BOOKS).plan(),
    money("finance invoice storno").on(BOOKS).plan(),
    money("finance invoice paid").on(BOOKS).plan(),
    money("finance book").on(BOOKS).plan(),
    read("finance ledger"),
    money("finance yearend").on(BOOKS).plan().arm(),
    read("finance ebilanz"),
    read("finance annual"),
    read("finance deposit"),
    local("finance export"),
    read("finance zm"),
    read("finance jurisdictions"),
    money("finance submit ustva").on(BOOKS).plan(),
    money("finance submit ebilanz").on(BOOKS).plan(),
    read("finance project"),
    money("finance post").on(BOOKS).plan(),
    money("finance filed").on(BOOKS).plan(),
    change("finance settings").on(BOOKS).plan(),
    read("authority list"),
    read("authority show"),
    change("authority add").on(AUTHORITY).plan(),
    change("authority respond").on(AUTHORITY).plan(),
    read("audit"),
    read("trace"),
    read("locate object"),
    read("locate chunk"),
    read("locate disk"),
    read("watch").plan(),
    read("alerts list"),
    change("alerts test").on(ALERTS),
    change("alerts mute").on(ALERTS),
    change("alerts unmute").on(ALERTS),
    change("alerts resolve").on(ALERTS).plan(),
    read("alerts rules"),
    change("alerts silence add").on(ALERTS),
    read("alerts silence list"),
    change("alerts silence expire").on(ALERTS),
    // lays out the shared store: the age identity, the recipient file, committed and pushed (not
    // with `--local`: the local stack's own throwaway repo). A change of the environment, asked in
    // live; no audit row first, a first run has no trail yet, as `schema apply` and `secrets set`
    // (X-DELTA-STRUCT-KIT-6, X-DELTA-OPS-CMD-21: it was a `local` row, and live asked nothing)
    change("secrets init").on(SECRETS).plan().asks(),
    // re-encrypts a file of the shared store and pushes it: a change of the environment the
    // file's folder names, asked in live (X-DELTA-OPS-CMD-21; it was a `local` row)
    change("secrets edit").on(SECRETS).asks(),
    read("secrets get"),
    change("secrets set").on(SECRETS).asks(),
    read("secrets list"),
    change("secrets push").on(SECRETS).plan(),
    change("secrets rotate")
        .on(SECRETS)
        .plan()
        .lease("token-master"),
    change("secrets anchor").on(SECRETS).plan(),
    change("secrets add-recipient").on(SECRETS),
    change("secrets remove-recipient").on(SECRETS),
    read("secrets recipients"),
    // changes what this computer keeps, not the environment; the fingerprint is the confirmation
    local("secrets accept-recipients").on(SECRETS),
    read("secrets status"),
    change("secrets issuer-keys").on(SECRETS).plan(),
    read("providers types"),
    read("providers list"),
    // add and set encrypt the provider's secret fields into the shared store (`secrets::set`:
    // commit, push) and write its settings to ctl.toml: changes of the environment, asked in live
    // with their audit row first (X-DELTA-STRUCT-KIT-6, X-DELTA-OPS-CMD-21: they were `local` rows)
    change("providers add").on(PROVIDER).plan(),
    change("providers set").on(PROVIDER).plan(),
    // out of ctl.toml only: its secrets stay in the store (`configured::remove`), so this one is
    // a change of this computer
    local("providers remove").on(PROVIDER).plan(),
    read("providers status").plan(),
    change("lb sync").on(ENV).plan(),
    change("dns rdns").on(ENV).plan(),
    change("dns failover enable").on(ENV).plan(),
    change("dns failover disable").on(ENV).plan(),
    read("dns failover status"),
    read("dns check"),
    read("dns stale"),
    change("dns forget").on(ENV).plan(),
    change("vswitch set").on(BLOCK).plan(),
    read("vswitch status"),
    change("firewall sync").on(ENV).plan(),
    read("firewall status"),
    change("firewall set").on(BLOCK).plan(),
    change("cert issue").on(CERT).plan(),
    change("cert renew").on(CERT).plan(),
    read("cert status"),
    local("cert schedule").plan(),
    change("cert import").on(CERT).plan(),
    change("cert setup").on(CERT).plan().arm(),
    destructive("cert retire-shared").on(CERT).plan(),
    local("release prepare"),
    local("release allow-downgrade"),
    local("release offline-sign"),
    local("release key new").plan(),
    local("release key import").plan(),
    read("release key status"),
    local("release key forget").plan(),
    read("image list"),
    local("image import-ci"),
    read("image reproduce"),
    local("image sign").plan(),
    change("image upload").on(IMAGE).plan(),
    change("image verify").on(IMAGE).plan(),
    change("image activate").on(IMAGE).plan(),
    change("image push").on(IMAGE).plan(),
    read("image media"),
    change("image retire").on(IMAGE).plan(),
    destructive("image gc").on(IMAGE).arm(),
    local("pair"),
    read("pair list"),
    local("pair forget"),
    read("approvers"),
    read("approvers list"),
    change("approvers add").on(APPROVERS),
    change("approvers remove").on(APPROVERS),
    change("approvers replace").on(APPROVERS),
    local("approvers sign-next"),
    read("golive payments"),
    read("operator-card"),
    read("operator-card show"),
    change("operator-card publish").on(Flight::Command),
    change("rollout start").on(ROLLOUT).plan().lease("rollout"),
    change("rollout halt").on(ROLLOUT).plan(),
    change("rollout resume").on(ROLLOUT).plan(),
    read("rollout status"),
    change("rollback")
        .on(ROLLOUT)
        .plan()
        .lease("rollout")
        .takes_over(),
    read("incident drive"),
    read("incident list"),
    change("link block").on(LINK).plan(),
    change("link unblock").on(LINK).plan(),
    read("link list"),
    money("overflow up").on(BLOCK).plan(),
    change("overflow drill").on(BLOCK),
    read("canary"),
    read("offsite status"),
    change("offsite repair").on(OFFSITE).plan(),
    change("offsite restore").on(OFFSITE).lease("restore"),
    change("offsite announce").on(OFFSITE).plan(),
    change("backup export").on(BACKUP),
    local("backup schedule").on(BACKUP).plan(),
    read("backup drill"),
    // live asks, and writes no audit row first: the restore writes its own AFTER the restore
    // (`backup::restore_recorded`), on the trail it brought back - a new database has no tables
    // to take a row before, and a restored trail would write over one (X-DELTA-OPS-CMD-7)
    destructive("backup restore")
        .on(BACKUP)
        .lease("restore")
        .if_set_up()
        .asks(),
    change("kit make").on(SECRETS),
    read("kit check"),
    // as `backup restore`: the database is empty when it begins, and has the trail of the old one when it ends
    destructive("kit restore")
        .on(BACKUP)
        .plan()
        .lease("restore")
        .if_set_up()
        .asks(),
    read("verify"),
    read("trial report"),
    read("voucher list"),
    money("voucher issue").on(VOUCHER),
    local("jwt"),
];

/// The actions of the GUI's typed calls that have no command of their own (their other actions are
/// rows of [`COMMANDS`]): named in `api`'s `call` and nowhere in the clap tree. Every typed call
/// names a row (OPS-CMD-21), a read as well as a change: the row says what the call does, and the
/// driver, live's question and the lease follow from it. A typed-only row is used by some `call`
/// (`every_typed_function_names_a_row_of_the_table`).
pub const TYPED: &[CommandSpec] = &[
    // reads the windows make: a Stop drops them at their await, live asks nothing
    read("setup status"),
    read("setup encryption"),
    read("approval request"),
    read("map editor"),
    read("golive boot"),
    read("golive workers"),
    read("golive backups"),
    read("golive drill show"),
    // changes of this computer only (its files, its configuration, its keychain)
    local("setup connect").on(CONFIG).plan(),
    local("setup ci-token").on(CONFIG),
    local("map edit").on(MAP),
    local("golive save-media"),
    local("golive save-config-disk"),
    local("golive worker-setting").on(CONFIG),
    local("golive payments-mode").on(CONFIG),
    local("golive payments-public").on(CONFIG),
    // changes of the environment: a database made at a provider (before the environment has an
    // audit trail, so live asks and writes no row), a secret made in the shared store
    change("setup turso-create").on(ENV).plan().asks(),
    change("golive cash-key").on(SECRETS),
    change("setup kit-make").on(SECRETS),
    // "check" and a setting: `cert_setup::setup` makes the ACME account's key and stores it in the
    // shared store (`secrets::set`: commit, push) when the store has none yet, and the zone it is
    // given is kept as the token server's setting; found by the walk of X-DELTA-STRUCT-KIT-6 (it
    // was a `local` row)
    change("golive cert-check").on(CERT),
    change("golive worker deploy").on(CLOUD).plan(),
    change("golive webhook-test").on(CLOUD),
    change("golive drill").on(ENV).plan(),
    change("setup ci-build").on(ENV).plan(),
];

/// The row of the command or typed action `path`.
#[must_use]
pub fn spec_of(path: &str) -> Option<&'static CommandSpec> {
    COMMANDS.iter().chain(TYPED.iter()).find(|c| c.path == path)
}

/// What a typed call of `action` does, as the driver must know it ([`crate::ctx::block_on_value`]):
/// the row's effect, a read for a plan (it changes nothing), and a change for an action that has
/// no row (it is refused inside, and is not dropped on the way).
#[must_use]
pub(super) fn effect_of(action: &str, plan: bool) -> Effect {
    match spec_of(action) {
        Some(_) if plan => Effect::Read,
        Some(row) => row.effect,
        None => Effect::Change,
    }
}

// ---- the gate ------------------------------------------------------------------------------------

/// Proof that the live gate of a command was passed (RF26) and that the lease its row names is
/// HELD (ARCH29 C5b): only [`admit`], [`admit_cli`] and [`admit_typed`] make one, so a function
/// that takes `&Admitted` cannot be called by code that skipped the question, the audit row or the
/// lease. The row's lease is taken here, before the arm runs, and not by the arm: `bucket sweep`
/// named a lease for a year and its arm took none (X-DELTA-OPS-CMD-1), because nothing but the
/// arm's own memory tied the two.
///
/// The arm is handed the run ([`Admitted::op`], [`Admitted::held`]) and uses it for its checkpoints
/// and its proofs; whoever admitted the command gives the lease back with [`Admitted::end`] when
/// the run is over, whatever it came to (done, failed, stopped at a checkpoint). The lease's drop
/// stops its renewal as a safety net for a run that is cut short, and its time ends it.
///
/// No lease is held for a command whose row names none, for a plan (`--dry-run` changes nothing and
/// holds nothing), and for a read or a change of this computer.
#[derive(Debug, Clone)]
#[must_use]
pub struct Admitted {
    op: Option<Arc<Operation>>,
}

impl Admitted {
    /// Admitted and holding no lease.
    const fn unleased() -> Admitted {
        Admitted { op: None }
    }

    /// The run's lease, when it holds one.
    #[must_use]
    pub fn op(&self) -> Option<&Operation> {
        self.op.as_deref()
    }

    /// The run's lease, for an arm that always holds one: an admission that took none for it (it
    /// is a plan, or its row names no lease) is refused, never run without.
    ///
    /// # Errors
    /// The admission holds no lease.
    pub fn held(&self) -> anyhow::Result<&Operation> {
        super::operation::require(self.op())
    }

    /// Gives the lease back (only this run's: one another run took over stays) and stops its
    /// renewal. Called once, by whoever admitted the command, on every path of the run.
    pub async fn end(self) {
        if let Some(op) = self.op {
            op.release().await;
        }
    }
}

/// A proof for a test that calls a function which takes one; the gate itself is tested in
/// `command_spec_tests`.
#[cfg(test)]
pub(crate) fn admitted_for_test() -> Admitted {
    Admitted::unleased()
}

/// Asks "this is the LIVE environment; continue?" unless `yes` answers it (under `--json` nobody
/// answers: `needs_confirmation`).
fn ask_live(yes: bool) -> anyhow::Result<()> {
    if !yes {
        anyhow::ensure!(
            config::confirm("this is the LIVE environment; continue?", false)?,
            "cancelled"
        );
    }
    Ok(())
}

/// The audit row of a live action, before it runs: `live <action>`; a trail that does not take it
/// stops the action (M13).
async fn audit_live(cfg: &CtlConfig, env: &str, action: &str) -> anyhow::Result<()> {
    super::ctl_for(cfg, env)
        .await?
        .audit_first(&format!("live {action}"), None)
        .await
}

/// This run passed the gate for `env`.
fn note_admitted(env: &str) {
    if let Ok(mut a) = crate::ctx::current().admitted.lock() {
        *a = Some(env.to_string());
    }
}

/// Whether this run passed the gate for `env` already. A flag that cannot be read says no: the
/// question is asked again, never skipped.
fn was_admitted(env: &str) -> bool {
    crate::ctx::current()
        .admitted
        .lock()
        .is_ok_and(|a| a.as_deref() == Some(env))
}

/// Where a run takes its lease: the environment whose control database holds it, and what the run
/// works on (the node, the bucket, the block; empty for a lease of the whole environment).
#[derive(Debug, Clone, Copy)]
pub struct Leasing<'a> {
    pub env: &'a str,
    pub target: &'a str,
}

/// The gate of the command `spec` on `env`. A read, a change of this computer, a plan (`plan`:
/// `--dry-run`, nothing is changed) and an environment that is not live pass the question at once;
/// a change in live is asked (unless `yes` answers) and, for [`Live::AskAndAudit`] and
/// [`Live::Arm`], its audit row is written first. Then the lease the row names is taken
/// (`leasing`: where and on what; none for a plan or a run the row says holds none), in every
/// environment: it is the last thing the gate does, so nothing is held while the person is asked
/// and a refused question holds nothing.
///
/// # Errors
/// The person said no (`cancelled`), nobody can be asked (`needs_confirmation`), the audit trail
/// did not take the row (`refused`: nothing was changed), or another run holds the lease
/// (`refused`, naming the holder and when it ends).
pub async fn admit(
    cfg: &CtlConfig,
    env: &str,
    spec: &CommandSpec,
    yes: bool,
    plan: bool,
    leasing: Option<Leasing<'_>>,
) -> anyhow::Result<Admitted> {
    if spec.effect.changes() && !plan && Env::of(env).is_live() {
        match spec.live {
            Live::Never => {}
            Live::Ask => ask_live(yes)?,
            Live::AskAndAudit | Live::Arm => {
                ask_live(yes)?;
                audit_live(cfg, env, spec.path).await?;
            }
        }
        note_admitted(env);
    }
    let op = match (leasing, spec.lease) {
        (Some(at), Some(lease)) if spec.effect.changes() && !plan => {
            let kind = kind_of(spec, lease)?;
            let ctl = match spec.lease_mode {
                // a database that may have no tables yet is the command's to set up
                LeaseMode::AdmissionIfSetUp => super::ctl_for_apply(cfg, at.env).await?,
                LeaseMode::Admission | LeaseMode::TakesOverAfterConfirm => {
                    super::ctl_for(cfg, at.env).await?
                }
            };
            begin(&ctl, spec, kind, at.target).await?
        }
        _ => None,
    };
    Ok(Admitted {
        op: op.map(Arc::new),
    })
}

/// The kind of run the row's lease name stands for.
fn kind_of(spec: &CommandSpec, lease: &str) -> anyhow::Result<OpKind> {
    OpKind::of_lease(lease).ok_or_else(|| {
        out::err(
            out::FAILED,
            format!(
                "`{}` names the lease `{lease}`, which is no kind of run (ctl/operation.rs): it does not run",
                spec.path
            ),
        )
    })
}

/// A command that another command runs inside itself (`site drain` moves buckets, `overflow up`
/// provisions nodes, a replace re-keys blocks), or that a harness runs as a function: the lease of
/// THAT command's row, taken now on `target`. No question and no audit row: the command that runs it
/// asked, and wrote its own. The caller gives the lease back with [`Admitted::end`], and takes the
/// run from [`Admitted::held`].
///
/// This is the only way a function takes a lease for a command that no arm admitted: through the
/// row's name, never through a kind written at the call.
///
/// # Errors
/// `command` has no row, or its row names no lease; or another run holds the lease (`refused`,
/// naming the holder and when it ends).
pub(super) async fn admit_inside(
    ctl: &Ctl,
    command: &str,
    target: &str,
) -> anyhow::Result<Admitted> {
    let spec = spec_of(command).ok_or_else(|| no_row(command))?;
    let Some(lease) = spec.lease else {
        return Err(out::err(
            out::FAILED,
            format!("`{command}` names no lease in the command table (ctl/command_spec.rs): it cannot be run inside another command"),
        ));
    };
    let kind = kind_of(spec, lease)?;
    Ok(Admitted {
        op: begin(ctl, spec, kind, target).await?.map(Arc::new),
    })
}

/// The one place a run's lease is taken, as its row says ([`LeaseMode`]); `None` is the row's own
/// statement that a database with no schema has nothing to hold it in.
async fn begin(
    ctl: &Ctl,
    spec: &CommandSpec,
    kind: OpKind,
    target: &str,
) -> anyhow::Result<Option<Operation>> {
    match spec.lease_mode {
        LeaseMode::Admission => Operation::begin(ctl, kind, target).await.map(Some),
        LeaseMode::TakesOverAfterConfirm => Operation::begin_preempting(ctl, kind, target)
            .await
            .map(Some),
        LeaseMode::AdmissionIfSetUp => Operation::begin_if_set_up(ctl, kind, target).await,
    }
}

/// `run` under the lease of the command `command` on `target` ([`admit_inside`]), given back when
/// `run` is done, whatever it came to: the shape of a nested run. `plan`: a plan changes nothing
/// and holds nothing, and `run` is handed an admission without a lease.
///
/// # Errors
/// As [`admit_inside`], or what `run` answers.
pub(super) async fn within<T, Fut>(
    ctl: &Ctl,
    command: &str,
    target: &str,
    plan: bool,
    run: impl FnOnce(Admitted) -> Fut,
) -> anyhow::Result<T>
where
    Fut: std::future::Future<Output = anyhow::Result<T>>,
{
    let inner = if plan {
        Admitted::unleased()
    } else {
        admit_inside(ctl, command, target).await?
    };
    let done = run(inner.clone()).await;
    inner.end().await;
    done
}

/// The refusal of a command (or typed action) the table has no row for.
fn no_row(command: &str) -> anyhow::Error {
    out::err(
        out::REFUSED,
        format!(
            "`{command}` has no row in the command table (ctl/command_spec.rs): it does not run until it says what it changes"
        ),
    )
}

/// The gate of a typed call (`api`): the window showed the plan and the person confirmed, so
/// nothing is asked; the audit row is written first, in live, as the command line writes it
/// (REVIEW28 C2-1: a Deploy, a map Apply, a Restore from the window left no row), and the lease
/// the row names is taken, on what the row keys it by ([`lease_target`]: a typed call has no
/// arguments, so only a row keyed by the environment or by a name of its own can be called).
///
/// # Errors
/// `action` has no row in the table, the audit trail did not take the row, or another run holds
/// the lease.
pub(super) async fn admit_typed(
    cfg: &CtlConfig,
    env: &str,
    action: &str,
    plan: bool,
) -> anyhow::Result<Admitted> {
    let spec = spec_of(action).ok_or_else(|| no_row(action))?;
    let target = if plan {
        None
    } else {
        lease_target(spec, None)?
    };
    let leasing = target.as_deref().map(|target| Leasing { env, target });
    admit(cfg, env, spec, true, plan, leasing).await
}

/// Whether the leaf command `matches` names was asked for its plan (`--dry-run`).
fn plan_asked(matches: &clap::ArgMatches) -> bool {
    let mut cur = matches;
    while let Some((_, sub)) = cur.subcommand() {
        cur = sub;
    }
    matches!(cur.try_get_one::<bool>("dry_run"), Ok(Some(true)))
}

/// The environment a secret's path names: the shared store keeps one folder per environment
/// (`live/token-server.control_token`, `trial/cloudflare`). `None` for a path with no folder.
fn path_env(path: &str) -> Option<&str> {
    path.split_once('/')
        .map(|(env, _)| env)
        .filter(|env| !env.is_empty())
}

/// The environment the ARGUMENT of `command` names, for the two commands whose argument is a path of
/// the shared secrets store: `secrets set <path>` and `secrets edit <file>`. They took the
/// environment from `--env` (the default: trial) and the path from the argument, so
/// `secrets set live/token-server.control_token X` asked nothing and wrote no row, and
/// `secrets edit live/..` re-encrypted and pushed with no gate (X-DELTA-OPS-CMD-21).
fn named_env(command: &str, matches: &clap::ArgMatches) -> Option<String> {
    let arg = match command {
        "secrets set" => "path",
        "secrets edit" => "file",
        _ => return None,
    };
    let mut cur = matches;
    while let Some((_, sub)) = cur.subcommand() {
        cur = sub;
    }
    let value = cur.try_get_one::<String>(arg).ok().flatten()?;
    path_env(value).map(str::to_string)
}

/// The leaf command's own arguments of a parse (`bucket sweep`'s, not `bucket`'s).
fn leaf_of(matches: &clap::ArgMatches) -> &clap::ArgMatches {
    let mut cur = matches;
    while let Some((_, sub)) = cur.subcommand() {
        cur = sub;
    }
    cur
}

/// The environment whose control database holds the lease of `command`: the run's own, except for
/// the restore, which goes into the database `--into-env` names (checked as `--env` is: a spelling
/// that is no environment is refused).
fn lease_env_of(
    command: &str,
    matches: &clap::ArgMatches,
    run_env: &str,
) -> anyhow::Result<String> {
    if command != "backup restore" {
        return Ok(run_env.to_string());
    }
    let into = leaf_of(matches)
        .try_get_one::<String>("into_env")
        .ok()
        .flatten()
        .cloned()
        .ok_or_else(|| {
            out::err(
                out::FAILED,
                "`backup restore` is keyed by the environment `--into-env` names, which this run does not have (ctl/command_spec.rs): it does not run",
            )
        })?;
    super::checked_env(into)
}

/// What a run of `spec` takes its lease on: the target of the lease the row names (a node, a
/// bucket, a block; empty for a lease of the whole environment), or `None` when this run holds
/// none - the row names no lease, or this invocation changes nothing that the lease guards. The
/// arguments come from the command line (`matches`); a typed call has none (`None`), and only a
/// row keyed by the environment or by a name of its own can be called that way.
///
/// This is where the table's `lease` column meets the clap tree: the argument a row is keyed by is
/// named once, here, and `every_leased_row_is_admitted_with_its_lease` parses a command line of
/// every leased row and sees that this finds its target.
///
/// # Errors
/// A leased row is keyed by an argument the command line does not have: the run is refused, not
/// run without its lease.
fn lease_target(
    spec: &CommandSpec,
    matches: Option<&clap::ArgMatches>,
) -> anyhow::Result<Option<String>> {
    if spec.lease.is_none() {
        return Ok(None);
    }
    let leaf = matches.map(leaf_of);
    let opt = |id: &str| leaf.and_then(|l| l.try_get_one::<String>(id).ok().flatten().cloned());
    let flag = |id: &str| leaf.is_some_and(|l| matches!(l.try_get_one::<bool>(id), Ok(Some(true))));
    let arg = |id: &str| -> anyhow::Result<String> {
        opt(id).ok_or_else(|| {
            out::err(
                out::FAILED,
                format!(
                    "the lease of `{}` is keyed by the argument `{id}`, which this run does not have (ctl/command_spec.rs): it does not run",
                    spec.path
                ),
            )
        })
    };
    Ok(match spec.path {
        // a bucket's move, its `--finish` and its sweep share the lease of the bucket: a sweep beside
        // a `--finish` that purges the old copy it reads deleted the live destination's objects
        // (X-DELTA-OPS-CMD-1)
        "bucket move" | "bucket sweep" => Some(arg("name")?),
        // one re-keying of a block at a time: two at once would each make a key, and the second's
        // transaction would be refused after the first's keychain write made its key the block's
        "block rekey" => Some(arg("block")?),
        // the node's name as the run derives it (`--name`, else the virtual server's, else
        // `n<server>`): `node provision` and `node move` of one node share one lease
        "node provision" => Some(super::fleet::provision_node(
            opt("name").as_deref(),
            opt("create").is_some(),
            &arg("server")?,
        )),
        "node move" => Some(arg("node")?),
        // one replace per old node: two operators never remove, re-key and provision into one slot
        "node replace" => Some(arg("old")?),
        // a drain that only plans (`--dry-run`, or neither `--move` nor `--finish`) changes nothing
        // and holds nothing: the run's own rule, so the arm and the lease cannot disagree about it
        "site drain" => {
            if super::sites::drain_is_plan(flag("do_move"), flag("finish"), flag("dry_run")) {
                None
            } else {
                Some(arg("name")?)
            }
        }
        // one rotation of the token master at a time, and none beside a rollout; `node-admin` (a
        // node's admin token) and every other name hold no such lease
        "secrets rotate" => (arg("name")? == "token-master").then(String::new),
        // one rollout at a time for the environment, and none beside a token-master rotation
        // (`Operation::refuse_beside_excluded`)
        "rollout start" => Some(String::new()),
        // one restore of a server at a time (X-AR1-7); the lease lasts as long as the command waits
        "offsite restore" => Some(super::offsite::restore_lease_target(&arg("node")?)),
        // one word for the log of a cluster at a time: a new try beside a skip could let one server
        // apply what the others pass over
        "meta skip" | "meta retry" => Some(super::meta::lease_target(&arg("cluster")?)),
        // one restore of the control database at a time (X-AR1-7): a database that has tables has a
        // `leases` table, and two restores over one `--force` would interleave their pages
        "backup restore" | "kit restore" => {
            Some(super::backup::RESTORE_LEASE_TARGET.to_string())
        }
        // `rollback` takes the lease over after its confirmation, through its row ([`LeaseMode`])
        _ if spec.lease_mode == LeaseMode::TakesOverAfterConfirm => None,
        // a leased row that no rule keys is refused, never run without its lease: a new row with
        // `.lease(..)` fails here (and in `every_leased_row_is_admitted_with_its_lease`) until its
        // rule is written
        other => {
            return Err(out::err(
                out::FAILED,
                format!(
                    "the row `{other}` names a lease and no rule says what it is keyed by (`lease_target`, ctl/command_spec.rs): it does not run"
                ),
            ))
        }
    })
}

/// The gate of the command line `matches` parsed, before its arm runs (RF26): the table decides
/// whether live asks and writes the audit row, for every command that changes something, not for
/// the ones whose arm remembered to, and whether the run holds the lease its row names
/// ([`lease_target`]; ARCH29 C5b). A command with no row does not run. A secret's path decides the
/// environment of its gate ([`named_env`]): a `--env` that names another one is refused.
///
/// The caller gives the lease back ([`Admitted::end`]) when the run is over.
///
/// # Errors
/// As [`admit`]; or the command has no row; or `--env` and the secret's path name two
/// environments.
pub(super) async fn admit_cli(
    matches: &clap::ArgMatches,
    env: &Option<String>,
    yes: bool,
) -> anyhow::Result<Admitted> {
    let path = super::command_path(matches);
    let Some(spec) = spec_of(&path) else {
        return Err(no_row(&path));
    };
    // the row also tells the driver what stopping this run may do to it: only a read is dropped
    // at an await (a plan is one), a change ends itself at its next checkpoint (OPS-CMD-2)
    let plan = plan_asked(matches);
    crate::ctx::declare_effect(if plan { Effect::Read } else { spec.effect });
    if !spec.effect.changes() || spec.live == Live::Arm {
        return Ok(Admitted::unleased());
    }
    let cfg = CtlConfig::load()?;
    let env = match named_env(&path, matches) {
        // the folder of the path is the environment: its gate, whatever `--env` defaults to; a
        // spelling that is no environment (`Live`, `prod`) is refused like `--env`'s
        Some(named) => {
            if let Some(given) = env.as_deref().filter(|given| *given != named) {
                return Err(out::err(
                    out::USAGE,
                    format!(
                        "`{path}` works on a secret of the {named} environment (its folder), but --env is {given}: pass --env {named}, or the secret of {given}"
                    ),
                ));
            }
            super::checked_env(named)?
        }
        None => super::env_of(&cfg, env)?,
    };
    let target = if plan {
        None
    } else {
        lease_target(spec, Some(matches))?
    };
    let lease_env = match &target {
        Some(_) => lease_env_of(&path, matches, &env)?,
        None => env.clone(),
    };
    let leasing = target.as_deref().map(|target| Leasing {
        env: &lease_env,
        target,
    });
    admit(&cfg, &env, spec, yes, plan, leasing).await
}

/// The question of a live change whose command writes its own audit row (after the change): asked
/// unless this run passed the gate for `env` already. Nothing in an environment that is not live.
pub(super) fn ask_live_for(env: &str, yes: bool) -> anyhow::Result<()> {
    if !Env::of(env).is_live() || was_admitted(env) {
        return Ok(());
    }
    ask_live(yes)
}

/// The old gate of an arm that still guards itself (`live_guard` in `ctl/mod.rs`): nothing when
/// this run passed the table's gate for `env` already, so the arm does not ask twice.
pub(super) async fn guard_live(cfg: &CtlConfig, env: &str, yes: bool) -> anyhow::Result<()> {
    if !Env::of(env).is_live() || was_admitted(env) {
        return Ok(());
    }
    ask_live(yes)?;
    let what = out::command().unwrap_or_else(|| "a live command".to_string());
    audit_live(cfg, env, &what).await
}

#[cfg(test)]
#[path = "command_spec_tests.rs"]
mod tests;
