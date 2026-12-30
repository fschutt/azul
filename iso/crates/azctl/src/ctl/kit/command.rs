//! `azctl kit make`, `azctl kit check` and `azctl kit restore`: the sheet for the safe, and what it is good for.
//!
//! ```text
//! azctl kit make --root-file FILE --copy-user reader > /dev/usb/lp0     a new sheet, straight to the printer and not into the window
//! azctl kit check                 would this sheet still bring the cluster back?
//! azctl kit restore --dry-run     on a new computer: what the sheet finds, and what would be written
//! azctl kit restore               the databases of the last day, and the next map key
//! ```
//!
//! At a terminal the lines are typed one after the other and are not shown, and each is checked at once. A program gives the sheet on its
//! standard input. The sheet is never an argument, where every other program of the computer could read it.

use std::io::{IsTerminal, Read};

use azlin_clusterkeys::kit::{KitError, RecoveryKit, Typed, Typing, SHEET_MAX};
use azlin_clusterkeys::root::Gone;
use azlin_proto::placement::names::ClusterName;
use azlin_proto::time::rfc3339;
use azlin_proto::units::UnixSecs;
use serde::Serialize;
use serde_json::json;
use zeroize::Zeroizing;

use azinit::util::now;

use super::super::backup::{self, OldMaster};
use super::super::config::{confirm, CtlConfig};
use super::super::control::Ctl;
use super::super::map::{
    own_card_checked, own_issuer, own_trust, restored, root, RootArgs, DEFAULT_CLUSTER,
};
use super::super::operation::Operation;
use super::super::out::{self, Action};
use super::super::relkey::{read_passphrase, EchoOff, Passphrase};
use super::super::secrets::{self, Identity, IDENTITY_SECRET};
use super::super::signed::SignedBy;
use super::super::target::{Target, TargetKind, Targets};
use super::super::{keychain, offsite};
use super::{refused, regain, Asked, Login, Regained};

/// `azctl kit`.
#[derive(clap::Subcommand, Debug)]
pub enum KitCmd {
    /// Make a new sheet for the safe and write its text to the standard output. Whoever has the sheet has the cluster: print it, and keep no copy on a computer.
    Make {
        #[command(flatten)]
        args: NewSheet,
    },
    /// Hold the sheet from the safe against the cluster of today: whether its keys, its login and its address still fit. It changes no key and no file. Once a year is enough, and after every change of the off-site copy.
    Check,
    /// Every computer and every server is gone, and the sheet is there: write the newest export of the off-site copy into an empty database, and take the next map key. The old map key ends.
    Restore {
        #[command(flatten)]
        args: FromKit,
    },
}

/// What a new sheet is made from.
#[derive(clap::Args, Debug)]
pub struct NewSheet {
    /// The login at the provider of the off-site copy that can only read. azctl asks for its password, and tries that it cannot write.
    #[arg(
        long,
        value_name = "NAME",
        conflicts_with = "no_copy",
        required_unless_present = "no_copy"
    )]
    copy_user: Option<String>,
    /// The cluster keeps no off-site copy: the sheet brings back its keys and no file.
    #[arg(long)]
    no_copy: bool,
    #[arg(long, default_value = DEFAULT_CLUSTER)]
    cluster: String,
    /// Without it the root key comes from the sheet from before, which the person types in.
    #[command(flatten)]
    root: RootArgs,
}

/// What the person says besides the sheet.
#[derive(clap::Args, Debug, Clone, Default)]
pub struct FromKit {
    /// The environment that the export is of, when the off-site copy has those of several: live.
    #[arg(long, value_name = "ENV")]
    pub export_of: Option<String>,
    /// The short name of the key that signed the export. The refusal without it names the key.
    #[arg(long, value_name = "KEY")]
    pub maker: Option<String>,
    /// The token master that signed the servers in the export is lost with the old computer. azctl leaves these servers and clusters out afterwards.
    #[arg(long)]
    pub token_master_lost: bool,
    /// A run before this one was cut off: write the rows once more over those that are there.
    #[arg(long)]
    pub go_on: bool,
    #[arg(long)]
    pub dry_run: bool,
}

// ---- the sheet --------------------------------------------------------------------------------------------------------------------

/// The sheet that the person types in, or that comes on the standard input.
fn typed_in() -> anyhow::Result<RecoveryKit> {
    if !crate::ctx::terminal() {
        let most = u64::try_from(SHEET_MAX)?.saturating_add(1);
        let mut text = Zeroizing::new(String::with_capacity(SHEET_MAX + 1));
        crate::ctx::with_stdin(|stdin| stdin.take(most).read_to_string(&mut text))?;
        if text.trim().is_empty() {
            return Err(out::err(
                out::USAGE,
                "no recovery kit came in: type it in at a terminal, or give the text of the sheet on the standard input",
            ));
        }
        return super::read(&text);
    }
    // over all lines: a sheet that is pasted comes in faster than one line is read, and the rest of it would be shown
    let _quiet = EchoOff::on_stdin().map_err(|e| {
        out::err(
            out::USAGE,
            format!("this terminal would show what is typed ({e}): give the text of the sheet on the standard input"),
        )
    })?;
    errln!("Type in the sheet, line by line as it is printed. What you type is not shown.");
    let mut typing = Typing::default();
    loop {
        let Some(line) = hidden_line()? else {
            return Err(out::err(
                out::USAGE,
                "the input ended before the last line of the sheet, which begins with `all:`",
            ));
        };
        match typing.line(&line) {
            Ok(Typed::GoesOn) => errln!("  good"),
            Ok(Typed::Whole(kit)) => {
                errln!("  this was the last line, and the sheet is whole");
                return Ok(*kit);
            }
            Err(why @ KitError::NotWhole) => errln!(
                "  {why}. Type the line that is missing or wrong, and then this one. To begin anew, type the first line of the sheet"
            ),
            Err(why) => errln!("  {why}. Type this line once more"),
        }
    }
}

/// One line that is typed, while the terminal shows no input ([`typed_in`]). None: the input has ended.
fn hidden_line() -> anyhow::Result<Option<Zeroizing<String>>> {
    err_text!("> ");
    // a line that grows would leave its shorter self behind in memory
    let mut line = Zeroizing::new(String::with_capacity(SHEET_MAX));
    let read = crate::ctx::read_line(&mut line);
    // the end of the line that he typed is not shown either
    errln!();
    Ok((read? > 0).then_some(line))
}

// ---- azctl kit make ---------------------------------------------------------------------------------------------------------------

/// Makes the sheet of the cluster `env` and writes its text to the standard output, and to no other place.
///
/// # Errors
/// The standard output is a window, where the sheet would stay to be read. Or a program would have to give the old sheet and a password in
/// one input. The root key is of another cluster, or the login can write; then as [`super::make`].
pub async fn make_sheet(cfg: &CtlConfig, env: &str, args: NewSheet) -> anyhow::Result<()> {
    if out::json() {
        return Err(out::err(
            out::USAGE,
            "the sheet is a text for paper: run this without --json",
        ));
    }
    if crate::ctx::owns_process() && std::io::stdout().is_terminal() {
        return Err(out::err(
            out::USAGE,
            "the sheet would stay in this window, where the next person can scroll back to it. Send it to the printer: `azctl kit make ... > /dev/usb/lp0`",
        ));
    }
    let root_file = args.root.file();
    if !crate::ctx::terminal() && root_file.is_none() && args.copy_user.is_some() {
        return Err(out::err(
            out::USAGE,
            "the standard input has the password of the off-site copy, so it cannot have the sheet from before as well: name the root key with `--root-file`",
        ));
    }
    let cluster =
        ClusterName::parse(&args.cluster).map_err(|why| out::err(out::USAGE, why.to_string()))?;
    let root = match root_file {
        Some(file) => root::open(&file)?,
        None => {
            errln!("No --root-file, so the root key comes from the sheet that is in the safe now.");
            typed_in()?.root_key().clone()
        }
    };
    let asked = match args.copy_user {
        Some(user) => {
            let from = if crate::ctx::terminal() {
                Passphrase::Terminal
            } else {
                Passphrase::Stdin
            };
            let question = format!("password of {user} at the off-site copy");
            let password = read_passphrase(from, &question, false)?;
            Asked::Copy(Login { user, password })
        }
        None => Asked::NoCopy,
    };
    let kit = super::make(cfg, env, cluster, root, asked).await?;
    super::of_this_cluster(&kit, own_card_checked(env)?.map(|card| card.issuer))?;
    out_text!("{}", kit.to_text().as_str());
    errln!(
        "This is the recovery kit of the cluster {}. Keep it in a safe, and burn the sheet from before.",
        kit.cluster()
    );
    Ok(())
}

// ---- azctl kit check --------------------------------------------------------------------------------------------------------------

/// What `azctl kit check` found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Checked {
    pub cluster: String,
    /// What does not fit any more, and what could not be tried, a sentence for each.
    pub misfits: Vec<String>,
}

impl Checked {
    #[must_use]
    pub fn fits(&self) -> bool {
        self.misfits.is_empty()
    }
}

/// Holds the sheet that the person types in against the cluster of `ctl`.
///
/// # Errors
/// It is no sheet, or this computer cannot say what the cluster is like today.
pub async fn check_sheet(cfg: &CtlConfig, ctl: &Ctl) -> anyhow::Result<Checked> {
    let kit = typed_in()?;
    let env = ctl.env.as_str();
    let issuer = own_issuer(env)?;
    let trust = own_trust(ctl, env).await?;
    let target = offsite::repo_target(cfg, env)?;
    let misfits = super::check(&kit, issuer, &trust, target.as_ref()).await?;
    Ok(Checked {
        cluster: kit.cluster().to_string(),
        misfits: misfits.iter().map(ToString::to_string).collect(),
    })
}

#[must_use]
pub fn checked_text(found: &Checked) -> String {
    if found.fits() {
        return format!(
            "this sheet would bring the cluster {} back today\n",
            found.cluster
        );
    }
    let lines: Vec<String> = found.misfits.iter().map(|m| format!("  {m}\n")).collect();
    format!(
        "the sheet of the cluster {} and the cluster of today:\n{}",
        found.cluster,
        lines.concat()
    )
}

// ---- azctl kit restore ------------------------------------------------------------------------------------------------------------

/// Brings the databases and the map key back from the sheet that the person types in. `op` is the lease of the run, none for a database
/// that has no tables yet.
///
/// # Errors
/// As [`bring_back`], or it is no sheet.
pub async fn restore(
    ctl: &Ctl,
    args: &FromKit,
    op: Option<&Operation>,
    yes: bool,
) -> anyhow::Result<Action> {
    let kit = typed_in()?;
    bring_back(ctl, &kit, args, op, yes, UnixSecs::new(now())).await
}

/// Writes the newest export that `kit` opens into the control database of `ctl`, and makes the map key that comes after the lost one the
/// key of this computer. Before the first row is written the person reads of which day the export is and who signed it.
///
/// The map key before it ends at once. The export is from some hour of the last day, so it cannot say which keys were made or ended after
/// it.
///
/// # Errors
/// No export opens with the kit. The database has rows and nobody said that they are from a run before. The export is not signed by this
/// computer, or its servers not by this token master, and the person has not said that he knows. Then no row was written.
async fn bring_back(
    ctl: &Ctl,
    kit: &RecoveryKit,
    args: &FromKit,
    op: Option<&Operation>,
    yes: bool,
    now: UnixSecs,
) -> anyhow::Result<Action> {
    let env = ctl.env.as_str();
    let back = regain(kit, args.export_of.as_deref(), Gone::Lost, now).await?;
    let Regained {
        identity,
        newest,
        map_key,
    } = back;
    let (name, export) = (newest.named.name, newest.export);
    let made = rfc3339(export.made_at);
    let rows: usize = export.tables.iter().map(|table| table.rows.len()).sum();
    let gen = map_key.key.gen;

    let there = backup::existing_rows(&ctl.client, &export, false).await?;
    if there > 0 && !args.go_on {
        return Err(refused(format!(
            "the control database of {env} has {there} rows already. When they are from a run of this command that was cut off, `--go-on` writes them once more. Otherwise give azctl an empty database: `azctl init`"
        )));
    }
    let mut a = Action::destructive(
        "kit restore",
        args.dry_run,
        format!("bring {env} back from the export of {made}"),
        Targets::one(Target::own(
            TargetKind::Database,
            format!("the control database of {env}: {rows} rows of {name}"),
        )),
    );
    a.steps = vec![
        "keep the key of the sheet that opens the secrets repository and the exports".to_string(),
        if export.env == env {
            format!("write {rows} rows into the control database of {env}")
        } else {
            format!(
                "write {rows} rows of the environment {} into the control database of {env}",
                export.env
            )
        },
        format!("take map key g{gen}, for which the root key of the sheet vouches. Every key before it ends"),
    ];
    a.warnings.push(format!(
        "what happened after {made} is not in the export: accounts, payments and files that are younger are not in the databases afterwards"
    ));
    let other_identity =
        secrets::stored_identity()?.is_some_and(|here| here.text() != identity.text());
    if other_identity {
        a.warnings.push(
            "this computer has another key for the secrets repository, and it stays. That repository opens with the one of the sheet only: before anything is sealed to the other one, delete it from the keychain and run this command again"
                .to_string(),
        );
    }
    let maker = export.other_maker()?;
    if let Some(maker) = &maker {
        a.warnings.push(maker.to_string());
    }
    let old_master = if args.token_master_lost {
        OldMaster::Lost
    } else {
        OldMaster::Needed
    };
    match (ctl.can_take(&export)?, old_master) {
        (SignedBy::ThisMaster, OldMaster::Needed | OldMaster::Lost) => {}
        (SignedBy::AnotherMaster(none), OldMaster::Lost) => a.warnings.push(none.to_string()),
        (SignedBy::AnotherMaster(none), OldMaster::Needed) if args.dry_run => {
            a.warnings
                .push(format!("{none}: then add `--token-master-lost`"));
        }
        (SignedBy::AnotherMaster(none), OldMaster::Needed) => {
            return Err(refused(format!(
                "no row was written: {none}: then add `--token-master-lost`"
            )));
        }
    }
    if args.dry_run {
        return Ok(a);
    }
    // with `--yes` nobody reads the question, so the maker has to be named
    match (&maker, yes) {
        (Some(maker), true) if args.maker.as_deref() != Some(maker.key.as_str()) => {
            return Err(refused(format!(
                "{maker} When this is the export that you mean, add `--maker {}`",
                maker.key
            )));
        }
        (Some(_) | None, _) => {}
    }
    if !yes {
        for line in &a.warnings {
            say!("{line}");
        }
    }
    if !confirm(&format!("bring {env} back from the export of {made}?"), yes)? {
        return Err(refused("cancelled"));
    }

    keep_identity(&identity)?;
    // he has read whose key it is, or has named it
    let export = export.for_restore(maker.map(|maker| maker.key).as_deref())?;
    let detail = format!("{name} (made {made})");
    let (written, warning) =
        backup::restore_recorded_held(ctl, &export, args.go_on, old_master, &detail, op).await?;
    a.warnings.extend(warning);
    restored::take(ctl, env, &map_key).await?;
    a.finish(json!({ "export": name, "rows": written, "map_key": gen }));
    Ok(a)
}

/// The keychain gets the key of the sheet, when it has none yet.
fn keep_identity(identity: &Identity) -> anyhow::Result<()> {
    if secrets::stored_identity()?.is_none() {
        keychain::put(IDENTITY_SECRET, "the age identity", &identity.text())?;
    }
    Ok(())
}

/// What the command prints when it is done.
#[must_use]
pub fn restored_text(a: &Action) -> String {
    format!(
        "{} rows from {}, and map key g{}. The newest map still has the signature of the lost key. These come next:\n  azctl map key rotate     shows that map, and signs it again\n  azctl config set secrets.repo <git-url>, azctl secrets init     the logins of the providers\n  azctl kit make     a new sheet for the safe\n",
        a.result["rows"], a.result["export"], a.result["map_key"]
    )
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
