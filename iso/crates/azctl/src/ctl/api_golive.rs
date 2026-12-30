//! The typed calls of AzCtl's go-live screens ([`super::api`] re-exports them): each one run of
//! its own with the configuration and environment rules of the CLI. Reads change nothing; a
//! change that a window confirms first has a plan (`dry_run`). A secret a form hands over goes
//! through [`super::api::setup_secret_set`], never through these.

use std::path::Path;

pub use super::backup::{
    BackupFile, BackupsDoc, DrillRecord, DrillReport, DrillTable, ExportDoc, OldMaster,
    ScheduleState,
};
pub use super::cert_setup::{
    Check as CertCheckRow, Record as CertRecord, RecordKind as CertRecordKind,
    SetupDoc as CertSetupDoc,
};
pub use super::drill::{
    DrillDoc, DrillObject, DrillState, Mark as DrillMark, Step as DrillStep,
    StepResult as DrillStepResult,
};
pub use super::golive::{
    zone_ok as cert_zone_ok, BootDoc, CertState, ConfigSource, SavedMedia, VoucherRequest,
    VoucherSheet, MAX_VOUCHERS,
};
pub use super::paysetup::{
    key_mode as payment_key_mode, EndpointEvents as PayEndpointEvents, PaymentsDoc,
    Provider as PayProvider, ProviderSetup, SecretState as PaymentSecret,
    Verdict as WebhookVerdict, WebhookTest, PROVIDERS as PAY_PROVIDERS,
};
pub use super::workers::{
    SecretRow as WorkerSecret, Worker, WorkerState, WorkersDoc, DOMAIN_KEY as WORKER_DOMAIN_KEY,
};
/// A payment provider's mode (`test`, `live`): its own switch, not the environment's.
pub use azlin_token::providers::Mode as PayMode;

use super::api::{call, secrets_env, Action, Failure};
use super::signed::SignedBy;
use super::target::{Target, TargetKind, Targets};
use crate::ctx::Io;

fn now() -> i64 {
    azinit::util::now()
}

// ---- boot media ---------------------------------------------------------------------------------------

/// The servers of `env` with a node.toml on this computer, and those that wait for their first
/// start. Reads files only.
pub fn golive_boot(io: Io, env: Option<&str>) -> Result<BootDoc, Failure> {
    call(io, env, "golive boot", false, |_, env, _| async move {
        Ok(super::golive::boot_doc(&env))
    })
}

/// The image's `artifact` (`iso`, `disk`) of `image_slug` `version`, checked against its signed
/// manifest, saved to `dest`.
pub fn golive_save_media(
    io: Io,
    env: Option<&str>,
    image_slug: &str,
    version: &str,
    artifact: &str,
    dest: &Path,
) -> Result<SavedMedia, Failure> {
    let (slug, version, artifact, dest) = (
        image_slug.to_string(),
        version.to_string(),
        artifact.to_string(),
        dest.to_path_buf(),
    );
    call(
        io,
        env,
        "golive save-media",
        false,
        move |cfg, env, _| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::golive::save_image_media(&ctl, &slug, &version, &artifact, &dest).await
        },
    )
}

/// The config disk of `server` saved to `dest`.
pub fn golive_save_config_disk(
    io: Io,
    env: Option<&str>,
    server: &str,
    dest: &Path,
) -> Result<SavedMedia, Failure> {
    let (server, dest) = (server.to_string(), dest.to_path_buf());
    call(
        io,
        env,
        "golive save-config-disk",
        false,
        move |_, env, _| async move { super::golive::save_config_disk(&env, &server, &dest, now()) },
    )
}

// ---- certificates -----------------------------------------------------------------------------------------

/// The servers' own certificates as `env` has them set up.
pub fn golive_cert_state(io: Io, env: Option<&str>) -> Result<CertState, Failure> {
    call(io, env, "cert status", false, |cfg, env, _| async move {
        secrets_env(&env);
        let ctl = super::ctl_for(&cfg, &env).await?;
        super::golive::cert_state(&cfg, &env, &ctl).await
    })
}

/// The records the certificates need, each checked over DNS, for the challenge zone `zone` (kept
/// as the token server's setting; none: the one kept).
pub fn golive_cert_check(
    io: Io,
    env: Option<&str>,
    zone: Option<&str>,
) -> Result<CertSetupDoc, Failure> {
    let zone = zone.map(str::to_string);
    call(
        io,
        env,
        "golive cert-check",
        false,
        move |mut cfg, env, _| async move {
            secrets_env(&env);
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::golive::cert_check(&mut cfg, &env, &ctl, zone.as_deref()).await
        },
    )
}

/// Switches the servers' own certificates on; its plan (`dry_run`) checks the records first.
pub fn golive_cert_enable(io: Io, env: Option<&str>, dry_run: bool) -> Result<Action, Failure> {
    call(
        io,
        env,
        "cert setup",
        dry_run,
        move |cfg, env, _admitted| async move {
            secrets_env(&env);
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::golive::cert_enable(&cfg, &env, &ctl, dry_run).await
        },
    )
}

// ---- cloud services ---------------------------------------------------------------------------------------

/// The token server's and the watcher's state at Cloudflare and in the secrets store.
pub fn golive_workers(io: Io, env: Option<&str>) -> Result<WorkersDoc, Failure> {
    call(io, env, "golive workers", false, |cfg, env, _| async move {
        secrets_env(&env);
        Ok(super::workers::status(&cfg, &env).await)
    })
}

/// Sends `worker` its secrets from the secrets store; its plan names them, never a value.
pub fn golive_worker_push(
    io: Io,
    env: Option<&str>,
    worker: Worker,
    dry_run: bool,
) -> Result<Action, Failure> {
    call(
        io,
        env,
        "secrets push",
        dry_run,
        move |cfg, env, admitted| async move {
            secrets_env(&env);
            super::workers::push_secrets(&admitted, &cfg, &env, worker, dry_run).await
        },
    )
}

/// Uploads `worker`'s build (from `bundle`, else this checkout's) with its settings, schedule and
/// addresses; its plan names them.
pub fn golive_worker_deploy(
    io: Io,
    env: Option<&str>,
    worker: Worker,
    bundle: Option<&Path>,
    dry_run: bool,
) -> Result<Action, Failure> {
    let bundle = bundle.map(Path::to_path_buf);
    call(
        io,
        env,
        "golive worker deploy",
        dry_run,
        move |cfg, env, admitted| async move {
            secrets_env(&env);
            super::workers::deploy(&admitted, &cfg, &env, worker, bundle, dry_run).await
        },
    )
}

/// Keeps one of `worker`'s settings for `env` (an upper-case name, or `domain`); a blank value
/// removes it. Never a secret.
pub fn golive_worker_setting(
    io: Io,
    env: Option<&str>,
    worker: Worker,
    name: &str,
    value: &str,
) -> Result<Action, Failure> {
    let (name, value) = (name.to_string(), value.to_string());
    call(
        io,
        env,
        "golive worker-setting",
        false,
        move |mut cfg, env, _| async move {
            cfg.set(
                &format!("envs.{env}.worker_vars.{}.{name}", worker.name()),
                &value,
            )?;
            cfg.save()?;
            let mut a = Action::new(
                "golive worker setting",
                false,
                format!(
                    "{name} of the {} is kept; it takes effect at its next deploy",
                    worker.name()
                ),
            );
            a.finish(serde_json::json!({ "worker": worker.name(), "name": name }));
            Ok(a)
        },
    )
}

// ---- DNS --------------------------------------------------------------------------------------------------

/// The DNS records made to match the control database; the plan lists every change.
pub fn golive_dns_sync(io: Io, env: Option<&str>, dry_run: bool) -> Result<Action, Failure> {
    call(
        io,
        env,
        "lb sync",
        dry_run,
        move |cfg, env, _admitted| async move {
            secrets_env(&env);
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::golive::dns_sync(&cfg, &env, &ctl, dry_run, true).await
        },
    )
}

/// The servers' reverse DNS; the plan lists every address and its name.
pub fn golive_dns_rdns(io: Io, env: Option<&str>, dry_run: bool) -> Result<Action, Failure> {
    call(
        io,
        env,
        "dns rdns",
        dry_run,
        move |cfg, env, _admitted| async move {
            secrets_env(&env);
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::golive::dns_rdns(&cfg, &env, &ctl, dry_run).await
        },
    )
}

// ---- payments ---------------------------------------------------------------------------------------------

/// The payment providers' setup of `env`, with the events enabled on Stripe's webhook endpoint: one
/// request with the stored restricted key, where there is one in an environment that is not the local
/// one (MONEY3-10).
pub fn golive_payments(io: Io, env: Option<&str>) -> Result<PaymentsDoc, Failure> {
    call(
        io,
        env,
        "golive payments",
        false,
        |cfg, env, _| async move {
            secrets_env(&env);
            Ok(super::paysetup::doc_live(&cfg, &env).await)
        },
    )
}

/// Switches provider `id` on in `mode` (`test`, `live`) or off (`None`). Stripe goes live only while
/// its webhook endpoint lists `refund.updated`, `refund.failed` and `charge.dispute.closed` (one
/// request with the stored restricted key; a refusal otherwise, MONEY3-10).
pub fn golive_payments_mode(
    io: Io,
    env: Option<&str>,
    id: &str,
    mode: Option<&str>,
) -> Result<Action, Failure> {
    let (id, mode) = (id.to_string(), mode.map(str::to_string));
    call(
        io,
        env,
        "golive payments-mode",
        false,
        move |mut cfg, env, _| async move {
            secrets_env(&env);
            super::paysetup::switch_mode_live(&mut cfg, &env, &id, mode.as_deref()).await
        },
    )
}

/// Keeps Stripe's publishable key.
pub fn golive_payments_public(io: Io, env: Option<&str>, key: &str) -> Result<Action, Failure> {
    let key = key.to_string();
    call(
        io,
        env,
        "golive payments-public",
        false,
        move |mut cfg, env, _| async move { super::paysetup::set_public(&mut cfg, &env, &key) },
    )
}

/// Makes and stores the cash-by-post codes' key (refused when one is stored).
pub fn golive_cash_key(io: Io, env: Option<&str>) -> Result<Action, Failure> {
    call(
        io,
        env,
        "golive cash-key",
        false,
        |cfg, env, _| async move {
            secrets_env(&env);
            super::paysetup::cash_key(&cfg, &env)
        },
    )
}

/// Sends the token server a test webhook of provider `id`.
pub fn golive_webhook_test(io: Io, env: Option<&str>, id: &str) -> Result<WebhookTest, Failure> {
    let id = id.to_string();
    call(
        io,
        env,
        "golive webhook-test",
        false,
        move |cfg, env, _admitted| async move {
            secrets_env(&env);
            super::paysetup::webhook_test(&cfg, &env, &id, now()).await
        },
    )
}

// ---- backups ----------------------------------------------------------------------------------------------

/// The backups of the control database: here, off site, the schedule, the last drill.
pub fn golive_backups(io: Io, env: Option<&str>) -> Result<BackupsDoc, Failure> {
    call(io, env, "golive backups", false, |cfg, env, _| async move {
        secrets_env(&env);
        Ok(super::backup::backups_doc(&cfg, &env).await)
    })
}

/// An export now, into the scheduled exports' folder and, when a target is set, off site.
pub fn golive_backup_now(io: Io, env: Option<&str>) -> Result<ExportDoc, Failure> {
    call(
        io,
        env,
        "backup export",
        false,
        |cfg, env, _admitted| async move {
            secrets_env(&env);
            let ctl = super::ctl_for(&cfg, &env).await?;
            let o = super::backup::ExportTo {
                dir: Some(super::backup::schedule_dir(&env)),
                offsite: super::offsite::target(&cfg, &env, None).is_ok(),
                ..Default::default()
            };
            super::backup::export_to(&cfg, &env, &ctl, o, now()).await
        },
    )
}

/// The newest export here, opened and checked table by table (kept as the last drill).
pub fn golive_backup_drill(io: Io, env: Option<&str>) -> Result<DrillReport, Failure> {
    call(io, env, "backup drill", false, |_, env, _| async move {
        secrets_env(&env);
        let file = super::backup::newest_here(&env).ok_or_else(|| {
            super::out::err(
                super::out::NOT_FOUND,
                "no export on this computer yet: back up first",
            )
        })?;
        super::backup::drill_file(&env, &file, now())
    })
}

/// The newest export here restored into the environment's control database (DOCS27 #3): the
/// plan opens it, proves it loads (as the drill does) and names what it holds and where it goes;
/// the run writes it. Only into a database that holds no rows: a database that lost its tables
/// (a new one under the old name, OFFSITE.md "Restore"), never over one in use. The plan names
/// the file and its SHA-256 (`details.sha256`); a confirm that passes the digest restores that
/// file only while it still holds those bytes. When another computer or a server made the export,
/// the plan warns and names the key that signed it (`details.maker`): the run restores such an
/// export only when `maker` is that key, so a person has read who made it. In the same way the plan
/// warns when the token master of this computer signed none of the export's servers
/// (`details.old_master` is `lost` then): the run writes such an export only with
/// [`OldMaster::Lost`].
pub fn golive_backup_restore(
    io: Io,
    env: Option<&str>,
    file: Option<&Path>,
    sha256: Option<&str>,
    maker: Option<&str>,
    old_master: OldMaster,
    dry_run: bool,
) -> Result<Action, Failure> {
    // the confirmed run restores the file its plan named, never the newest one again: an export
    // that arrived between the plan and the confirm is not what was confirmed (TESTREVIEW27
    // golive_tests.rs:56); nor the same name holding other bytes since (prices_tests.rs:457)
    let named = file.map(Path::to_path_buf);
    let expected = sha256.map(str::to_string);
    let maker = maker.map(str::to_string);
    // the file the plan opened is checked before anything is asked of the database: the lease of
    // the restore is taken after (the check below holds the bytes that are read)
    super::backup::refuse_changed(named.as_deref(), expected.as_deref())
        .map_err(|e| Failure::of(&e))?;
    call(
        io,
        env,
        "backup restore",
        dry_run,
        move |cfg, env, admitted| async move {
            secrets_env(&env);
            let file = match named {
            Some(f) => f,
            None => super::backup::newest_here(&env).ok_or_else(|| {
                super::out::err(
                    super::out::NOT_FOUND,
                    "no export on this computer yet: back up first, or put one into the backups folder",
                )
            })?,
        };
            let data =
                std::fs::read(&file).map_err(|e| anyhow::anyhow!("{}: {e}", file.display()))?;
            let digest = azlin_proto::sigv4::sha256_hex(&data);
            if let Some(want) = expected.as_deref().filter(|w| *w != digest) {
                return Err(super::backup::changed_since_plan(&file, want, &digest));
            }
            let ex = super::backup::open(&super::secrets::decrypt(&data)?)?;
            let other = ex.other_maker()?;
            let drill = super::backup::drill(&ex)?;
            let rows: usize = ex.tables.iter().map(|t| t.rows.len()).sum();
            let mut a = Action::destructive(
                "golive backup-restore",
                dry_run,
                format!(
                    "Restore the control database of {env} from the export of {}",
                    azlin_proto::time::ymd(ex.made_at)
                ),
                Targets::one(Target::own(
                    TargetKind::Database,
                    format!("the control database of {env}"),
                )),
            );
            a.steps.push(format!(
            "open {} (made {} in {}): {} tables, {rows} rows, every table loads and matches its digest",
            file.display(),
            azlin_proto::time::rfc3339(ex.made_at),
            ex.env,
            ex.tables.len()
        ));
            a.steps.push(format!(
            "write every table into {env}'s control database, the indexes and triggers after the rows"
        ));
            if super::env::Env::of(&env).is_live() {
                a.steps.push(
                    "then the audit row of this restore (`live backup restore`), appended to the restored trail"
                        .to_string(),
                );
            }
            a.steps.push("then new database tokens for the token server, the watcher and the nodes (OFFSITE.md, Restore)".to_string());
            // what the confirm names: the run restores this file and no other
            a.details = serde_json::json!({
                "file": file.display().to_string(),
                "sha256": digest,
                "maker": other.as_ref().map(|o| o.key.as_str()),
                "made_at": ex.made_at,
            });
            a.warnings.extend(other.map(|o| o.to_string()));
            anyhow::ensure!(
                drill.ok,
                "the export does not load as it was made: {} tables do not match their digest",
                drill.tables.iter().filter(|t| !t.matches).count()
            );
            // an export of a schema this build cannot use is refused with the plan, before the
            // database is opened (X-DELTA-OPS-CMD-7)
            if let Some(why) = super::schema::export_refusal(&ex) {
                return Err(super::out::err(super::out::REFUSED, why));
            }
            if ex.env != env {
                a.warnings
                    .push(format!("the export was made in {}, not {env}", ex.env));
            }
            // a new database has no tables yet, which the plain gate refuses; the one fresh-
            // database count of the command line (the setup tables are no rows) judges it, and a
            // count that failed is an error, not 0 (X-DELTA-OPS-CMD-7)
            let ctl = super::ctl_for_apply(&cfg, &env).await?;
            let existing = super::backup::existing_rows(&ctl.client, &ex, false).await?;
            if existing > 0 {
                return Err(super::out::err(
                super::out::REFUSED,
                format!(
                    "{env}'s control database holds {existing} rows: a restore goes into a new, empty database under the same name (OFFSITE.md, Restore), never over one in use"
                ),
            ));
            }
            let lost = match ctl.can_take(&ex)? {
                SignedBy::ThisMaster => OldMaster::Needed,
                SignedBy::AnotherMaster(none) => {
                    a.warnings.push(format!("{none}."));
                    OldMaster::Lost
                }
            };
            a.details["old_master"] = serde_json::json!(lost);
            if dry_run {
                return Ok(a);
            }
            let ex = ex.for_restore(maker.as_deref())?;
            let detail = super::backup::restore_detail(&file, &ex);
            // under the lease the row names, taken by the call's admission before this ran (none
            // while the database has no schema yet)
            let (written, warning) = super::backup::restore_recorded_held(
                &ctl,
                &ex,
                false,
                old_master,
                &detail,
                admitted.op(),
            )
            .await?;
            a.warnings.extend(warning);
            a.finish(serde_json::json!({
                "file": file.display().to_string(),
                "made_at": ex.made_at,
                "tables": ex.tables.len(),
                "rows": written,
            }));
            Ok(a)
        },
    )
}

/// The daily export at `at` (`HH:MM`) keeping `keep_days` days, written and started on this
/// computer; the plan changes nothing.
pub fn golive_backup_schedule(
    io: Io,
    env: Option<&str>,
    at: &str,
    keep_days: u32,
    dry_run: bool,
) -> Result<Action, Failure> {
    let at = at.to_string();
    call(
        io,
        env,
        "backup schedule",
        dry_run,
        move |mut cfg, env, _| async move {
            let keep = azlin_proto::units::Days::new(keep_days);
            super::backup::schedule_set(&mut cfg, &env, &at, keep, dry_run)
        },
    )
}

// ---- the restore drill ------------------------------------------------------------------------------------

/// The drill under way, the last one, and the servers it can run on.
pub fn golive_drill(io: Io, env: Option<&str>) -> Result<DrillDoc, Failure> {
    call(
        io,
        env,
        "golive drill show",
        false,
        |cfg, env, _| async move {
            let ctl = super::ctl_for(&cfg, &env).await?;
            super::drill::doc(&env, &ctl).await
        },
    )
}

/// What a step of the drill does, in the plan's words.
fn drill_plan(step: DrillStep, node: Option<&str>) -> Action {
    let (summary, steps): (String, Vec<String>) = match step {
        DrillStep::Seed => (
            format!("test data on {}", node.unwrap_or("the server")),
            vec![
                "a test bucket on the server's block".to_string(),
                "two objects of random bytes (64 MiB and 1 MiB) and a third one deleted again"
                    .to_string(),
            ],
        ),
        DrillStep::Copy => ("is the off-site copy up to date".to_string(), Vec::new()),
        DrillStep::Turso => (
            "export the control database off site and open the export".to_string(),
            Vec::new(),
        ),
        DrillStep::Replace | DrillStep::Back => {
            ("has the server been replaced".to_string(), Vec::new())
        }
        DrillStep::Restore => (
            "restore the server from the off-site copy".to_string(),
            vec![
                "the server writes every object of the copy back through its normal write path"
                    .to_string(),
                "every bucket it wrote is announced to its devices, so they take it as a restore"
                    .to_string(),
            ],
        ),
        DrillStep::ReadBack => ("read the test data back".to_string(), Vec::new()),
        DrillStep::Cleanup => (
            "delete the test bucket".to_string(),
            vec!["the drill's objects and its bucket are deleted".to_string()],
        ),
    };
    let acts_on = match step {
        DrillStep::Restore => Some(Targets::one(Target::new(
            TargetKind::Server,
            match node {
                Some(n) => format!("the server {n}: the off-site copy is written back onto it"),
                None => {
                    "the server the drill started on: the off-site copy is written back onto it"
                        .to_string()
                }
            },
        ))),
        DrillStep::Cleanup => Some(Targets::one(Target::new(
            TargetKind::Bucket,
            "the drill's test bucket and its objects",
        ))),
        _ => None,
    };
    let mut a = Action::destroying("golive drill", true, summary, acts_on);
    a.steps = steps;
    a
}

/// One step of the restore drill (`node`: the server the drill starts on, for its first step);
/// the plan (`dry_run`) says what it does. The run's action is done when the step passed; its
/// summary is what the step found.
pub fn golive_drill_step(
    io: Io,
    env: Option<&str>,
    step: DrillStep,
    node: Option<&str>,
    dry_run: bool,
) -> Result<Action, Failure> {
    let node = node.map(str::to_string);
    call(
        io,
        env,
        "golive drill",
        dry_run,
        move |cfg, env, _admitted| async move {
            if dry_run {
                return Ok(drill_plan(step, node.as_deref()));
            }
            let ctl = super::ctl_for(&cfg, &env).await?;
            let t = now();
            let s = match step {
                DrillStep::Seed => {
                    let n = node.ok_or_else(|| {
                        super::out::err(super::out::USAGE, "the server the drill starts on")
                    })?;
                    super::drill::seed(&env, &ctl, &n, t).await?
                }
                DrillStep::Copy => {
                    let ops = super::ops::Ops::new(cfg.clone(), env.clone())?;
                    super::drill::copy(&ops, &env, t).await?
                }
                DrillStep::Turso => super::drill::turso(&cfg, &env, &ctl, t).await?,
                DrillStep::Replace | DrillStep::Back => super::drill::moved(&ctl, &env, t).await?,
                DrillStep::Restore => {
                    let ops = super::ops::Ops::new(cfg.clone(), env.clone())?;
                    super::drill::restore(&ops, &env, t).await?
                }
                DrillStep::ReadBack => super::drill::read_back(&ctl, &env, t).await?,
                DrillStep::Cleanup => super::drill::cleanup(&ctl, &env, t).await?,
            };
            let last = s.results.last().cloned();
            let mut a = Action::new(
                "golive drill",
                false,
                last.as_ref().map_or_else(String::new, |r| r.detail.clone()),
            );
            a.finish(
                serde_json::json!({ "step": step, "passed": last.as_ref().is_some_and(|r| r.ok) }),
            );
            // a step that ran but did not pass is not done: the window says what it found
            a.done = last.is_some_and(|r| r.ok);
            Ok(a)
        },
    )
}

// ---- vouchers ---------------------------------------------------------------------------------------------

/// Issues the vouchers of `r` and writes their sheet to `pdf`; the codes are in the PDF only.
/// Its plan (`dry_run`) checks the request and says what will be made.
pub fn golive_vouchers(
    io: Io,
    env: Option<&str>,
    r: &VoucherRequest,
    pdf: &Path,
    dry_run: bool,
) -> Result<Action, Failure> {
    let (r, pdf) = (r.clone(), pdf.to_path_buf());
    call(
        io,
        env,
        "voucher issue",
        dry_run,
        move |cfg, env, _admitted| async move {
            r.check()
                .map_err(|why| super::out::err(super::out::USAGE, why))?;
            let worth = if r.months > 0 {
                format!(
                    "{} months of {}",
                    r.months,
                    r.tier.as_deref().unwrap_or_default()
                )
            } else {
                format!("EUR {}.{:02}", r.value_cents / 100, r.value_cents % 100)
            };
            let mut a = Action::new(
                "golive vouchers",
                dry_run,
                format!("{} vouchers worth {worth} each", r.count),
            );
            a.steps.push(format!("their sheet: {}", pdf.display()));
            a.steps.push(
                "the codes are in the sheet only: print it and keep it locked away".to_string(),
            );
            if dry_run {
                return Ok(a);
            }
            let ctl = super::ctl_for(&cfg, &env).await?;
            let sheet = super::golive::voucher_sheet(&ctl, &r, &pdf).await?;
            a.warnings = sheet.warnings.clone();
            a.finish(serde_json::json!({ "count": sheet.count, "pdf": sheet.pdf }));
            Ok(a)
        },
    )
}
