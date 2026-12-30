//! The recovery kit on the operator's computer: what goes into it while the cluster runs, and what an empty computer gets out of it when
//! everything else is gone.
//!
//! An example of the second: the office burnt down, with the laptop, and the servers stood in the cellar. The operator buys a laptop,
//! installs AzCtl and types in the sheet from the safe. [`regain`] opens the off-site copy with the login of the sheet, takes the newest
//! export of the databases and opens it, and makes the next map key, which every app accepts. After that a restore goes on as it does
//! when one server is replaced.
//!
//! The rules of the sheet itself stand in [`azlin_clusterkeys::kit`]. Here is what talks to the provider of the copy and to the secrets
//! repository. No key and no password goes into a log or into an error.

pub mod command;

use std::collections::BTreeSet;

use azinit::s3d::offsite::{http_client, seal, shown_url, DavClient, DavError};
use azinit::util::now;
use azlin_clusterkeys::kit::{
    About, CopyNow, ExportKey, ExportNow, KitError, LoginNow, Misfit, Now, OffSite, OffsiteCopy,
    ReadOnlyLogin, RecoveryKit, WriteTried,
};
use azlin_clusterkeys::root::{Gone, KnownKeys, NewMapKey};
use azlin_proto::backup::{export_day, plain_env, Export, MAX_EXPORT_BYTES, OFFSITE_DIR};
use azlin_proto::hrana::{Row, Value};
use azlin_proto::node_toml::OffsiteToml;
use azlin_proto::placement::names::ClusterName;
use azlin_proto::placement::rows;
use azlin_proto::placement::sign::{Issuer, KeyRow, MapTrust, RootKey};
use azlin_proto::units::UnixSecs;
use azul_crypto::rng::OsRng;
use azul_crypto::Secret;
use serde::Deserialize;
use zeroize::Zeroizing;

use super::backup::Opened;
use super::config::CtlConfig;
use super::control::Ctl;
use super::map::{self, Root};
use super::out::{self, Action};
use super::secrets::{self, Identity};
use super::setup::SECRET_VAR;
use super::{backup, offsite};

/// A login at the provider of the off-site copy, as the person typed it.
pub struct Login {
    pub user: String,
    pub password: Zeroizing<String>,
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Login({}, ..)", self.user)
    }
}

/// What the person says about the off-site copy when he makes a kit.
#[derive(Debug)]
pub enum Asked {
    /// The kit opens the copy with this login, which can only read.
    Copy(Login),
    /// The cluster keeps no copy, and the person knows it.
    NoCopy,
}

fn refused(why: impl std::fmt::Display) -> anyhow::Error {
    out::err(out::REFUSED, why.to_string())
}

/// The kit of a cluster whose root key is at hand: made or opened a moment ago. The rest comes from the secrets repository of `env`:
/// where the copy is, the key that seals its metadata (made and stored there now if no server needed it yet), and this computer's
/// identity.
///
/// # Errors
/// The login can write, or cannot read; the repository does not read; a server would seal its export to other keys than this computer's.
pub async fn make(
    cfg: &CtlConfig,
    env: &str,
    cluster: ClusterName,
    root: RootKey,
    asked: Asked,
) -> anyhow::Result<RecoveryKit> {
    let target = offsite::repo_target(cfg, env)?
        .map(|target| offsite::complete_for_node(cfg, env, target))
        .transpose()?;
    let identity = secrets::identity()?;
    if let Some(target) = &target {
        opens_the_exports(&identity, &target.recipients)?;
    }
    let about = About {
        cluster,
        made: UnixSecs::new(now()),
        copy: off_site(target.as_ref(), asked).await?,
        export: ExportKey::parse(&identity.text())?,
    };
    Ok(RecoveryKit::make(about, root, &mut OsRng)?)
}

/// The kit that the setup window hands over in the run's secret variable ([`SECRET_VAR`]): the text of the sheet, or its scanned codes.
/// None when the person gave none.
///
/// # Errors
/// It does not read as a kit; the answer names the line.
pub fn given() -> anyhow::Result<Option<RecoveryKit>> {
    let typed = Zeroizing::new(crate::ctx::var(SECRET_VAR).unwrap_or_default());
    if typed.trim().is_empty() {
        return Ok(None);
    }
    read(&typed).map(Some)
}

fn read(typed: &str) -> anyhow::Result<RecoveryKit> {
    RecoveryKit::read(typed).map_err(|why| out::err(out::USAGE, why.to_string()))
}

/// A recovery kit as the window shows and prints it. `{:?}` shows the names of the cluster and the root key only.
#[derive(Clone, PartialEq, Eq)]
pub struct Sheet {
    pub cluster: String,
    /// The name of the root key, which stands in every connection text: it says to which cluster a sheet belongs.
    pub root: String,
    /// Whether the kit opens an off-site copy, and where that is.
    pub copy: Option<String>,
    text: Zeroizing<String>,
    codes: Vec<Zeroizing<String>>,
}

impl Sheet {
    #[must_use]
    pub fn of(kit: &RecoveryKit) -> Sheet {
        Sheet {
            cluster: kit.cluster().to_string(),
            root: kit.root().to_string(),
            copy: match kit.copy() {
                OffSite::At(copy) => Some(shown_url(&copy.url)),
                OffSite::None => None,
            },
            text: kit.to_text(),
            codes: kit.to_codes(),
        }
    }

    /// The sheet that a person typed, or whose codes a phone read. The window asks before it lets go of the field: whoever mistyped the
    /// ninth line does not begin again with the first.
    ///
    /// # Errors
    /// Which line is wrong or missing. No error repeats what was typed.
    pub fn read(typed: &str) -> Result<Sheet, KitError> {
        RecoveryKit::read(typed).map(|kit| Sheet::of(&kit))
    }

    /// The text that a person can type in again.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The same in pieces, one for each QR code.
    #[must_use]
    pub fn codes(&self) -> &[Zeroizing<String>] {
        &self.codes
    }
}

impl std::fmt::Debug for Sheet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Sheet({}, {})", self.cluster, self.root)
    }
}

/// What the window hands over in the run's secret variable when it asks for a sheet.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
struct Typed {
    /// The password of the login that can only read.
    password: Option<azlin_proto::Secret<String>>,
    /// The sheet from before, for a cluster that has a root key.
    sheet: Option<azlin_proto::Secret<String>>,
}

impl Typed {
    fn parse(text: &str) -> anyhow::Result<Typed> {
        if text.trim().is_empty() {
            return Ok(Typed::default());
        }
        // the error of the parser may repeat a part of the text
        serde_json::from_str(text).map_err(|_| {
            out::err(
                out::USAGE,
                "a password and a sheet come as an object with these two names",
            )
        })
    }
}

/// Makes a recovery kit for the setup window: of a cluster that is about to be founded, with a new root key, or once more of one that has
/// its root key on the sheet from before. `copy_user` is the login of the off-site copy that can only read; empty when the person says
/// that the cluster keeps no copy.
///
/// A new root key is nowhere but in the answer. It counts for nothing before [`found`] has made a map key with it, so a window that is
/// closed too early costs a click and no cluster.
///
/// # Errors
/// The cluster has a root key and no sheet was typed in, or the sheet of another cluster; then as [`make`].
pub async fn make_sheet(
    cfg: &CtlConfig,
    ctl: &Ctl,
    env: &str,
    cluster: &str,
    copy_user: &str,
) -> anyhow::Result<Sheet> {
    let typed = Zeroizing::new(crate::ctx::var(SECRET_VAR).unwrap_or_default());
    let typed = Typed::parse(&typed)?;
    let (cluster, root) = match &typed.sheet {
        Some(sheet) => {
            let old = read(sheet.expose())?;
            of_this_cluster(&old, map::own_card_checked(env)?.map(|card| card.issuer))?;
            (old.cluster(), old.root_key().clone())
        }
        None => {
            let cluster =
                ClusterName::parse(cluster).map_err(|why| out::err(out::USAGE, why.to_string()))?;
            let here = map::own_card_checked(env)?;
            if here.is_some() || !map::key_rows(ctl).await?.is_empty() {
                return Err(refused(format!(
                    "{env} has a map key, and so a root key that vouched for it. Type in the sheet that has it: with another root key every app would see another cluster"
                )));
            }
            (cluster, RootKey::generate()?)
        }
    };
    let asked = if copy_user.trim().is_empty() {
        Asked::NoCopy
    } else {
        Asked::Copy(Login {
            user: copy_user.trim().to_string(),
            password: Zeroizing::new(
                typed
                    .password
                    .as_ref()
                    .map(|password| password.expose().clone())
                    .unwrap_or_default(),
            ),
        })
    };
    let kit = make(cfg, env, cluster, root, asked).await?;
    Ok(Sheet::of(&kit))
}

/// Whether a sheet is one of the cluster whose map key this computer has. A new computer has none, and there the sheet decides.
fn of_this_cluster(kit: &RecoveryKit, own: Option<Issuer>) -> anyhow::Result<()> {
    match own {
        Some(own) if own != kit.issuer() => Err(refused(format!(
            "this is the sheet of the cluster {}, and this computer has the map key of {}",
            kit.cluster(),
            own.cluster
        ))),
        Some(_) | None => Ok(()),
    }
}

/// The first map key of the cluster of `kit`: the root key on the sheet vouches for it. The person keeps the sheet by now, and this
/// computer never writes the root key down.
///
/// # Errors
/// As [`super::setup::map_key_init_with`] and [`map::key_init_for`].
pub async fn found(
    ctl: &Ctl,
    env: &str,
    kit: &RecoveryKit,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let root = Root::Open(kit.root_key());
    if dry_run {
        return super::setup::map_key_init_with(ctl, env, root, dry_run).await;
    }
    let (key, made) = map::key_init_for(ctl, env, kit.cluster().as_str(), root).await?;
    let mut done = Action::new(
        "setup map-key-init",
        dry_run,
        format!("the cluster-map key of {env}"),
    );
    done.finish(serde_json::json!({ "gen": key.gen, "made": made }));
    Ok(done)
}

/// Whether the servers seal the export of the databases to this computer's identity. A line of the list is one person's: the strong key,
/// the age key, or both.
fn opens_the_exports(identity: &Identity, recipients: &[String]) -> anyhow::Result<()> {
    let ours = recipients
        .iter()
        .flat_map(|line| line.split_whitespace())
        .any(|key| identity.has_public(key));
    if ours {
        return Ok(());
    }
    Err(refused(
        "the servers do not seal the export of the databases to this computer's identity, so a kit made here would not open it: `azctl secrets add-recipient` on a computer that opens the secrets repository",
    ))
}

/// The part of the kit about the off-site copy: `target` is where the secrets repository says that it is.
///
/// # Errors
/// The person says that there is no copy and there is one, or the other way round; the login can write, or cannot read.
pub async fn off_site(target: Option<&OffsiteToml>, asked: Asked) -> anyhow::Result<OffSite> {
    let (target, login) = match (target, asked) {
        (Some(target), Asked::Copy(login)) => (target, login),
        (None, Asked::NoCopy) => return Ok(OffSite::None),
        (Some(target), Asked::NoCopy) => {
            return Err(refused(format!(
                "this cluster keeps an off-site copy at {}. A kit without a login for it brings back the keys and no file",
                shown_url(target.url.as_deref().unwrap_or_default())
            )))
        }
        (None, Asked::Copy(_)) => {
            return Err(out::err(
                out::NOT_CONFIGURED,
                "the secrets repository names no off-site copy (<env>/offsite.url), so there is none that this login could open",
            ))
        }
    };
    let key = seal::key_of(target)
        .map_err(anyhow::Error::msg)?
        .ok_or_else(|| {
            refused("the off-site copy has no key for its metadata yet (<env>/offsite.key)")
        })?;
    let reader = OffsiteToml {
        user: Some(login.user.clone()),
        password: Some(login.password.to_string().into()),
        ..target.clone()
    };
    let tried = try_login(&client(&reader)?).await?;
    let login = ReadOnlyLogin::proven(&login.user, &login.password, tried).map_err(refused)?;
    Ok(OffSite::At(Box::new(OffsiteCopy {
        url: target.url.clone().unwrap_or_default(),
        login,
        seal: Secret::new(key),
        roots: target.roots.clone(),
    })))
}

/// The client of a copy. The password travels on it, so it trusts the certificates of the target and no others.
fn client(target: &OffsiteToml) -> anyhow::Result<DavClient> {
    let http = http_client(target, None).map_err(anyhow::Error::msg)?;
    DavClient::new(target, http).map_err(anyhow::Error::msg)
}

/// Whether a login can write into the copy: it tries to. First it has to read the copy, because a provider refuses a mistyped password
/// too, and that would look like a login that cannot write.
async fn try_login(copy: &DavClient) -> anyhow::Result<WriteTried> {
    let shown = shown_url(copy.target());
    copy.list("")
        .await
        .map_err(|why| refused(format!("{shown}: this login does not read the copy: {why}")))?;
    let name = format!(
        "login-test-{}.txt",
        azlin_proto::hex(&azlin_proto::random_vec(8))
    );
    let text = b"AzCtl tried whether this login can write. This file may go.\n";
    match copy.put_bytes(&name, bytes::Bytes::from_static(text)).await {
        Ok(()) => {
            copy.delete(&name).await.map_err(|why| {
                refused(format!(
                    "{}. The file {name}, with which that was tried, is still there: {why}",
                    KitError::LoginWrites
                ))
            })?;
            Ok(WriteTried::Taken)
        }
        Err(DavError::Status {
            status: 401 | 403 | 405,
            ..
        }) => Ok(WriteTried::Refused),
        Err(DavError::Status {
            status: 404 | 409, ..
        }) => Err(refused(format!(
            "{shown} does not exist at the provider yet, so nobody can say what this login may do there: make this folder first"
        ))),
        // a full copy is one that this login may write into as soon as there is room
        Err(
            DavError::Status { .. }
            | DavError::Full { .. }
            | DavError::Http(_)
            | DavError::TooLarge(..)
            | DavError::Unusable(_)
            | DavError::Sealed(_)
            | DavError::Damaged(_)
            | DavError::Later(_),
        ) => Ok(WriteTried::NoAnswer),
    }
}

/// `[offsite]` in the node.toml of a server that restores from the copy of the kit. The server can only read with it: where it keeps its
/// own copy from then on is another entry.
#[must_use]
pub fn settings(copy: &OffsiteCopy) -> OffsiteToml {
    OffsiteToml {
        url: Some(copy.url.clone()),
        user: Some(copy.login.user().to_string()),
        password: Some(copy.login.password().to_string().into()),
        roots: copy.roots.clone(),
        key: Some(azlin_proto::b64(copy.seal.expose()).into()),
        ..OffsiteToml::default()
    }
}

/// An export of the databases in the copy, by its name: `turso-live-2026-12-30.azlb`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    /// The environment, as `live`: what the commands and the keychain of the old computer called this cluster.
    pub env: String,
    /// The first second of the day on which it was made.
    pub day: i64,
    pub name: String,
}

impl Named {
    /// The name of the environment may hold a `-`; the day at the end always has ten letters.
    fn parse(name: &str) -> Option<Named> {
        let stem = name.strip_prefix("turso-")?.strip_suffix(".azlb")?;
        let env = stem.get(..stem.len().checked_sub("-2026-12-30".len())?)?;
        let day = export_day(env, name)?;
        plain_env(env).then(|| Named {
            env: env.to_string(),
            day,
            name: name.to_string(),
        })
    }
}

/// The newest export among the `names` of the copy, of the environment `env` or of the only one there is.
///
/// # Errors
/// There is none, or `env` is not given and there are exports of several.
fn newest_of(names: &[String], env: Option<&str>) -> anyhow::Result<Named> {
    let found: Vec<Named> = names
        .iter()
        .filter_map(|name| Named::parse(name))
        .filter(|named| env.is_none_or(|env| env == named.env))
        .collect();
    let envs: BTreeSet<&str> = found.iter().map(|named| named.env.as_str()).collect();
    if envs.len() > 1 {
        let envs: Vec<&str> = envs.into_iter().collect();
        return Err(out::err(
            out::USAGE,
            format!(
                "the copy has exports of several environments ({}): say which one is wanted",
                envs.join(", ")
            ),
        ));
    }
    found
        .into_iter()
        .max_by_key(|named| named.day)
        .ok_or_else(|| {
            let of = env.map(|env| format!(" of {env}")).unwrap_or_default();
            refused(format!(
                "the copy holds no export of the databases{of} in {OFFSITE_DIR}"
            ))
        })
}

/// What the newest export of the databases says, when a kit opens it.
#[derive(Debug)]
pub struct NewestExport {
    pub named: Named,
    /// With the key that signed it: [`Opened::for_restore`] shows whose it is before anything is written.
    pub export: Opened,
}

/// The newest export, opened.
///
/// The provider of the copy could give an older file the name of a newer one, or put the file of another environment there. The day and the
/// environment inside are signed, so both have to agree with the name. That a newer file was left out cannot be seen here: the person is
/// shown the day.
async fn newest_export(
    copy: &DavClient,
    identity: &Identity,
    env: Option<&str>,
) -> anyhow::Result<NewestExport> {
    let shown = shown_url(copy.target());
    let names = copy
        .list(OFFSITE_DIR)
        .await
        .map_err(|why| anyhow::anyhow!("{shown}{OFFSITE_DIR}: {why}"))?;
    let named = newest_of(&names, env)?;
    let at = format!("{OFFSITE_DIR}{}", named.name);
    let file = copy
        .get(&at, None, MAX_EXPORT_BYTES)
        .await
        .map_err(|why| anyhow::anyhow!("{shown}{at}: {why}"))?
        .ok_or_else(|| anyhow::anyhow!("{shown}{at} was in the list and is gone now"))?;
    let plain = Zeroizing::new(secrets::decrypt_with(identity, &file)?);
    let export = backup::open(&plain)?;
    let day = azlin_proto::time::day_start(export.made_at);
    if export.env != named.env || day != named.day {
        return Err(refused(format!(
            "{at} holds an export of {:?} from {}: somebody gave it another name",
            azlin_proto::scrub::visible(&export.env),
            azlin_proto::time::ymd(export.made_at)
        )));
    }
    Ok(NewestExport { named, export })
}

/// The rows of the table `map_keys` in an export, unchecked: the root key of the kit says which of them count. A row that does not read is
/// left out: after a copy the next key gets a number far above every one that was given out, so a hidden row does no harm.
fn map_keys_of(export: &Export) -> Vec<KeyRow> {
    let tables = export
        .tables
        .iter()
        .filter(|table| table.name == "map_keys");
    tables
        .flat_map(|table| table.rows.iter().map(move |row| (&table.cols, row)))
        .filter_map(|(cols, row)| {
            let values: Vec<Value> = row
                .iter()
                .map(Value::try_from_json)
                .collect::<Option<_>>()?;
            rows::key_row(Row {
                cols,
                values: &values,
            })
        })
        .collect()
}

/// What an empty computer has after the kit was typed in.
pub struct Regained {
    /// For the keychain: it opens the secrets repository, and every older export.
    pub identity: Identity,
    pub newest: NewestExport,
    /// For the keychain, and its row for the table `map_keys` once the databases are there again.
    pub map_key: NewMapKey,
}

impl std::fmt::Debug for Regained {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Regained({}, map key {})",
            self.newest.named.name, self.map_key.key.gen
        )
    }
}

/// Brings back what the kit can bring back without a server: the databases as they were on the last day, and a map key that every app
/// accepts. Only the kit and the copy are asked, no keychain and no secrets repository. It writes neither into the copy nor on the disk.
///
/// `env` names the environment when the copy has the exports of several; `gone` says whether somebody else may have the old map key.
///
/// # Errors
/// The cluster kept no copy, the provider does not answer or refuses the login, or no export opens with the kit.
pub async fn regain(
    kit: &RecoveryKit,
    env: Option<&str>,
    gone: Gone,
    now: UnixSecs,
) -> anyhow::Result<Regained> {
    let copy = match kit.copy() {
        OffSite::At(copy) => client(&settings(copy))?,
        OffSite::None => {
            return Err(refused(
                "this kit was made for a cluster without an off-site copy: it has the keys, and there is no file to bring back",
            ))
        }
    };
    let identity = Identity::parse(&kit.export().entry())?;
    let newest = newest_export(&copy, &identity, env).await?;
    let known = map_keys_of(&newest.export);
    let map_key = kit
        .new_map_key(KnownKeys::FromACopy(&known), gone, now, &mut OsRng)
        .map_err(refused)?;
    Ok(Regained {
        identity,
        newest,
        map_key,
    })
}

/// Holds a kit against the cluster as it is today: what does not fit any more, and what could not be tried. An empty list is a kit that
/// would still bring the cluster back. A person does this once in a while with the sheet from the safe.
///
/// # Errors
/// The secrets repository names a copy without a key, or an address that is none.
pub async fn check(
    kit: &RecoveryKit,
    issuer: Issuer,
    map_keys: &MapTrust,
    target: Option<&OffsiteToml>,
) -> anyhow::Result<Vec<Misfit>> {
    let (login, export) = match kit.copy() {
        OffSite::At(copy) => {
            let copy = client(&settings(copy))?;
            let login = login_now(&copy).await;
            let export = match login {
                LoginNow::Reads => {
                    let identity = Identity::parse(&kit.export().entry())?;
                    export_now(&copy, &identity).await
                }
                LoginNow::Refused | LoginNow::NoAnswer => ExportNow::NotTried,
            };
            (login, export)
        }
        OffSite::None => (LoginNow::NoAnswer, ExportNow::NotTried),
    };
    let key = target
        .map(|target| {
            seal::key_of(target)
                .map_err(anyhow::Error::msg)?
                .map(Secret::new)
                .ok_or_else(|| refused("the off-site copy has no key for its metadata"))
        })
        .transpose()?;
    let copy = match (target, &key) {
        (Some(target), Some(seal)) => CopyNow::At {
            url: target.url.as_deref().unwrap_or_default(),
            seal,
            login,
        },
        (Some(_) | None, None) | (None, Some(_)) => CopyNow::None,
    };
    Ok(kit.misfits(&Now {
        issuer,
        map_keys,
        copy,
        export,
    }))
}

/// Whether the login of the kit still reads the copy.
async fn login_now(copy: &DavClient) -> LoginNow {
    match copy.list("").await {
        Ok(_) => LoginNow::Reads,
        Err(DavError::Status {
            status: 401 | 403, ..
        }) => LoginNow::Refused,
        Err(
            DavError::Status { .. }
            | DavError::Full { .. }
            | DavError::Http(_)
            | DavError::TooLarge(..)
            | DavError::Unusable(_)
            | DavError::Sealed(_)
            | DavError::Damaged(_)
            | DavError::Later(_),
        ) => LoginNow::NoAnswer,
    }
}

/// Whether the key of the kit opens the newest export. With several environments in the copy each has one, and one that opens is enough:
/// they are sealed to the same people.
async fn export_now(copy: &DavClient, identity: &Identity) -> ExportNow {
    let Ok(names) = copy.list(OFFSITE_DIR).await else {
        return ExportNow::NotTried;
    };
    let newest = names
        .iter()
        .filter_map(|name| Named::parse(name))
        .max_by_key(|named| named.day);
    let Some(newest) = newest else {
        return ExportNow::NotTried;
    };
    let at = format!("{OFFSITE_DIR}{}", newest.name);
    match copy.get(&at, None, MAX_EXPORT_BYTES).await {
        Ok(Some(file)) => match secrets::decrypt_with(identity, &file).map(Zeroizing::new) {
            Ok(_) => ExportNow::Opens,
            Err(_) => ExportNow::StaysClosed,
        },
        Ok(None) | Err(_) => ExportNow::NotTried,
    }
}

#[cfg(test)]
#[path = "kit_tests.rs"]
mod tests;
