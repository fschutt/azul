//! The Setup page's calls of the azctl library: each a typed function of `azctl::api` that
//! answers azctl's own struct or action document, no JSON in between. A call travels as words
//! (`setup <what> ...`) only inside AzCtl: the runner reads them back ([`SetupCall::of_args`]) to
//! pick the call, the plan's words become the run's (`--dry-run` to `--yes`), and the E2E's fake
//! gets them as a command line. A secret never is one of the words: it comes as the run's
//! variable [`azctl::api::SECRET_VAR`].

use azctl::api::{self, Failure};
use serde_json::Value;

use crate::runner::Answer;

/// A call of the Setup page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupCall {
    /// What the environment has set up (`api::setup_status`): it changes nothing.
    Status,
    /// The control database at `url` (its token in the secret).
    Connect { url: String, dry_run: bool },
    /// A new control database at Turso (the Platform API token in the secret).
    TursoCreate {
        org: String,
        database: String,
        group: String,
        dry_run: bool,
    },
    /// The control database's missing tables and columns.
    SchemaApply { dry_run: bool },
    /// The secrets store's identity on this computer and its layout (`local`: a store without a
    /// remote, on this computer).
    SecretsInit { local: bool, dry_run: bool },
    /// One secret (`file.key`), its value in the secret.
    SecretSet { key: String },
    /// Several secrets, a JSON object of names and values in the secret.
    SecretsSet,
    /// What is encrypted, each thing checked.
    Encryption,
    /// A recovery kit (`copy_user`: the login of the off-site copy that can only read, "" for a cluster without a copy). The secret is a
    /// JSON object with that login's password and, for a cluster that exists, the sheet from before.
    KitMake { cluster: String, copy_user: String },
    /// The environment's first cluster-map key. The secret is the recovery kit, whose root key vouches for it.
    MapKeyInit { dry_run: bool },
    /// The cluster-map key's next generation; the published maps and the price lists are signed again.
    MapKeyRotate { dry_run: bool },
    /// A setting of azctl's configuration.
    ConfigSet { key: String, value: String },
    /// This computer's GitHub token for the image build (in the secret).
    CiToken,
    /// The image build of the release `tag` in CI (`profile`: one hardware type, "" for all).
    CiBuild { tag: String, profile: String, dry_run: bool },
    /// A release prepared in the system's source folder.
    ReleasePrepare {
        tag: String,
        floor: String,
        min_from: String,
        approvers_min: u64,
        dry_run: bool,
    },
    /// The hardware types with their registration.
    Profiles,
    /// Hardware types into the control database (none named: every one of this version).
    ProfileRegister { slugs: Vec<String>, dry_run: bool },
    /// A silence of the alerts matching every one of `matchers`.
    SilenceAdd {
        matchers: Vec<String>,
        duration: String,
        reason: String,
    },
    /// A silence ended now.
    SilenceExpire { id: i64 },
    /// A test alert through the watcher's channels.
    AlertTest,
    /// The release keys and the approvers.
    ReleaseKeys,
    /// The development release key with its shares B and C (the passphrases in the secret).
    ReleaseKeyNew { share_b: String, share_c: String, dry_run: bool },
    /// The secrets store's files and when each last changed.
    SecretsList,
    /// The approver list, the phones paired with this computer, this computer.
    Approvers,
    /// A pairing begins: the code to show, the name the phone shows for this computer.
    PairStart { name: String },
    /// Waits for the phone that scanned the code: the six digits to compare.
    PairWait,
    /// The owner compared the digits (`same`): the phone paired, or the pairing stopped.
    PairConfirm { same: bool },
    /// A change of the approver list (the development key's passphrase in the secret);
    /// `ask_phone`: a current approver confirms on its phone.
    ApproverChange { op: api::ApproverOp, ask_phone: bool, dry_run: bool },
    /// A provider added: its name, its type, the fields that are no secrets (the secret ones in
    /// the secret, a JSON object of field to value).
    ProviderAdd { name: String, kind: String, fields: Vec<(String, String)> },
    /// A provider removed from azctl's configuration (its secrets stay in the store).
    ProviderRemove { name: String, dry_run: bool },
}

/// Where a pairing stands, as its calls answer it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairStep {
    /// The code to show.
    Started(api::PairStart),
    /// A phone scanned it: the digits to compare.
    Code(api::PairCode),
    /// Paired.
    Paired(api::PairedView),
}

/// What a setup call that is no change answered (a change answers an action document).
#[derive(Debug, Clone, PartialEq)]
pub enum SetupBody {
    Status(api::SetupDoc),
    Encryption(api::EncryptionDoc),
    Profiles(Vec<api::ProfileView>),
    ReleaseKeys(api::ReleaseKeysDoc),
    SecretsList(api::SecretsListDoc),
    Approvers(api::ApproversDoc),
    Pair(PairStep),
    /// The one place where a new root key is, until the person has the sheet.
    Kit(api::KitSheet),
}

/// The words after `setup <what>` as `--name value` pairs and lone switches; none when a word is
/// neither (the call stays unknown then).
struct Flags<'a> {
    values: Vec<(&'a str, &'a str)>,
    switches: Vec<&'a str>,
}

impl<'a> Flags<'a> {
    fn of(words: &[&'a str], values: &[&str], switches: &[&str]) -> Option<Flags<'a>> {
        let mut f = Flags { values: Vec::new(), switches: Vec::new() };
        let mut rest = words.iter().copied();
        while let Some(w) = rest.next() {
            if values.contains(&w) {
                f.values.push((w, rest.next()?));
            } else if switches.contains(&w) {
                f.switches.push(w);
            } else {
                return None;
            }
        }
        Some(f)
    }

    fn value(&self, name: &str) -> Option<&'a str> {
        self.values.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
    }

    fn all(&self, name: &str) -> Vec<String> {
        self.values.iter().filter(|(n, _)| *n == name).map(|(_, v)| (*v).to_string()).collect()
    }

    fn has(&self, name: &str) -> bool {
        self.switches.contains(&name)
    }

    /// A plan (`--dry-run`) or the run after the confirm (`--yes`); none with both or neither:
    /// a change never runs without one of them.
    fn dry_run(&self) -> Option<bool> {
        match (self.has("--dry-run"), self.has("--yes")) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            _ => None,
        }
    }
}

/// The switches of a change that is planned first.
const PLANNED: [&str; 2] = ["--dry-run", "--yes"];

/// `items` as owned words.
fn owned(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

/// `words` and the switch of a plan or a run.
fn planned(mut words: Vec<String>, dry_run: bool) -> Vec<String> {
    words.push(if dry_run { "--dry-run" } else { "--yes" }.to_string());
    words
}

impl SetupCall {
    /// The call the words after `setup` name, if any.
    #[must_use]
    pub fn of_args(words: &[&str]) -> Option<SetupCall> {
        let (what, rest) = words.split_first()?;
        let f = |values: &[&str], switches: &[&str]| Flags::of(rest, values, switches);
        Some(match *what {
            "status" if rest.is_empty() => SetupCall::Status,
            "connect" => {
                let f = f(&["--url"], &PLANNED)?;
                SetupCall::Connect { url: f.value("--url")?.to_string(), dry_run: f.dry_run()? }
            }
            "turso-create" => {
                let f = f(&["--org", "--database", "--group"], &PLANNED)?;
                SetupCall::TursoCreate {
                    org: f.value("--org")?.to_string(),
                    database: f.value("--database")?.to_string(),
                    group: f.value("--group")?.to_string(),
                    dry_run: f.dry_run()?,
                }
            }
            "schema-apply" => SetupCall::SchemaApply { dry_run: f(&[], &PLANNED)?.dry_run()? },
            "secrets-init" => {
                let f = f(&[], &["--local", "--dry-run", "--yes"])?;
                SetupCall::SecretsInit { local: f.has("--local"), dry_run: f.dry_run()? }
            }
            "secret-set" => SetupCall::SecretSet { key: f(&["--key"], &[])?.value("--key")?.to_string() },
            "secrets-set" if rest.is_empty() => SetupCall::SecretsSet,
            "encryption" if rest.is_empty() => SetupCall::Encryption,
            "kit-make" => {
                let f = f(&["--cluster", "--copy-user"], &[])?;
                SetupCall::KitMake {
                    cluster: f.value("--cluster")?.to_string(),
                    copy_user: f.value("--copy-user").unwrap_or_default().to_string(),
                }
            }
            "map-key-init" => SetupCall::MapKeyInit { dry_run: f(&[], &PLANNED)?.dry_run()? },
            "map-key-rotate" => SetupCall::MapKeyRotate { dry_run: f(&[], &PLANNED)?.dry_run()? },
            "config-set" => {
                let f = f(&["--key", "--value"], &[])?;
                SetupCall::ConfigSet {
                    key: f.value("--key")?.to_string(),
                    value: f.value("--value").unwrap_or_default().to_string(),
                }
            }
            "ci-token" if rest.is_empty() => SetupCall::CiToken,
            "ci-build" => {
                let f = f(&["--tag", "--profile"], &PLANNED)?;
                SetupCall::CiBuild {
                    tag: f.value("--tag")?.to_string(),
                    profile: f.value("--profile").unwrap_or_default().to_string(),
                    dry_run: f.dry_run()?,
                }
            }
            "release-prepare" => {
                let f = f(&["--tag", "--floor", "--min-from", "--approvers-min"], &PLANNED)?;
                SetupCall::ReleasePrepare {
                    tag: f.value("--tag")?.to_string(),
                    floor: f.value("--floor")?.to_string(),
                    min_from: f.value("--min-from")?.to_string(),
                    approvers_min: f.value("--approvers-min")?.parse().ok()?,
                    dry_run: f.dry_run()?,
                }
            }
            "profiles" if rest.is_empty() => SetupCall::Profiles,
            "profile-register" => {
                let f = f(&["--slug"], &PLANNED)?;
                SetupCall::ProfileRegister { slugs: f.all("--slug"), dry_run: f.dry_run()? }
            }
            "silence-add" => {
                let f = f(&["--match", "--for", "--reason"], &[])?;
                SetupCall::SilenceAdd {
                    matchers: f.all("--match"),
                    duration: f.value("--for")?.to_string(),
                    reason: f.value("--reason")?.to_string(),
                }
            }
            "silence-expire" => SetupCall::SilenceExpire { id: f(&["--id"], &[])?.value("--id")?.parse().ok()? },
            "alert-test" if rest.is_empty() => SetupCall::AlertTest,
            "release-keys" if rest.is_empty() => SetupCall::ReleaseKeys,
            "secrets-list" if rest.is_empty() => SetupCall::SecretsList,
            "approvers" if rest.is_empty() => SetupCall::Approvers,
            "pair-start" => SetupCall::PairStart { name: f(&["--name"], &[])?.value("--name")?.to_string() },
            "pair-wait" if rest.is_empty() => SetupCall::PairWait,
            "pair-confirm" => {
                let same = match f(&["--same"], &[])?.value("--same")? {
                    "yes" => true,
                    "no" => false,
                    _ => return None,
                };
                SetupCall::PairConfirm { same }
            }
            "approver-change" => {
                let f = f(&["--add", "--remove", "--replace-with"], &["--ask-phone", "--dry-run", "--yes"])?;
                let op = match (f.value("--add"), f.value("--remove"), f.value("--replace-with")) {
                    (Some(d), None, None) => api::ApproverOp::Add { device: d.to_string() },
                    (None, Some(d), None) => api::ApproverOp::Remove { device: d.to_string() },
                    (None, Some(old), Some(new)) => {
                        api::ApproverOp::Replace { remove: old.to_string(), add: new.to_string() }
                    }
                    _ => return None,
                };
                SetupCall::ApproverChange { op, ask_phone: f.has("--ask-phone"), dry_run: f.dry_run()? }
            }
            "provider-add" => {
                let f = f(&["--name", "--type", "--set"], &[])?;
                let mut fields = Vec::new();
                for set in f.all("--set") {
                    let (k, v) = set.split_once('=')?;
                    fields.push((k.to_string(), v.to_string()));
                }
                SetupCall::ProviderAdd {
                    name: f.value("--name")?.to_string(),
                    kind: f.value("--type")?.to_string(),
                    fields,
                }
            }
            "provider-remove" => {
                let f = f(&["--name"], &PLANNED)?;
                SetupCall::ProviderRemove { name: f.value("--name")?.to_string(), dry_run: f.dry_run()? }
            }
            "release-key-new" => {
                let f = f(&["--share-b", "--share-c"], &PLANNED)?;
                SetupCall::ReleaseKeyNew {
                    share_b: f.value("--share-b")?.to_string(),
                    share_c: f.value("--share-c")?.to_string(),
                    dry_run: f.dry_run()?,
                }
            }
            _ => return None,
        })
    }

    /// Its words, `setup` first (what the E2E's fake runs, what the markers name). A plan's words
    /// end in `--dry-run`, its run's in `--yes` ([`crate::actions::ActionRequest`] adds them).
    #[must_use]
    pub fn args(&self) -> Vec<String> {
        let mut w = owned(&["setup", self.what()]);
        let add = |w: &mut Vec<String>, name: &str, value: &str| {
            w.push(name.to_string());
            w.push(value.to_string());
        };
        match self {
            SetupCall::Connect { url, dry_run } => {
                add(&mut w, "--url", url);
                return planned(w, *dry_run);
            }
            SetupCall::TursoCreate { org, database, group, dry_run } => {
                add(&mut w, "--org", org);
                add(&mut w, "--database", database);
                add(&mut w, "--group", group);
                return planned(w, *dry_run);
            }
            SetupCall::SecretsInit { local, dry_run } => {
                if *local {
                    w.push("--local".to_string());
                }
                return planned(w, *dry_run);
            }
            SetupCall::SecretSet { key } => add(&mut w, "--key", key),
            SetupCall::KitMake { cluster, copy_user } => {
                add(&mut w, "--cluster", cluster);
                if !copy_user.is_empty() {
                    add(&mut w, "--copy-user", copy_user);
                }
            }
            SetupCall::MapKeyRotate { dry_run } => return planned(w, *dry_run),
            SetupCall::ConfigSet { key, value } => {
                add(&mut w, "--key", key);
                add(&mut w, "--value", value);
            }
            SetupCall::CiBuild { tag, profile, dry_run } => {
                add(&mut w, "--tag", tag);
                if !profile.is_empty() {
                    add(&mut w, "--profile", profile);
                }
                return planned(w, *dry_run);
            }
            SetupCall::ReleasePrepare { tag, floor, min_from, approvers_min, dry_run } => {
                add(&mut w, "--tag", tag);
                add(&mut w, "--floor", floor);
                add(&mut w, "--min-from", min_from);
                add(&mut w, "--approvers-min", &approvers_min.to_string());
                return planned(w, *dry_run);
            }
            SetupCall::ProfileRegister { slugs, dry_run } => {
                for s in slugs {
                    add(&mut w, "--slug", s);
                }
                return planned(w, *dry_run);
            }
            SetupCall::SilenceAdd { matchers, duration, reason } => {
                for m in matchers {
                    add(&mut w, "--match", m);
                }
                add(&mut w, "--for", duration);
                add(&mut w, "--reason", reason);
            }
            SetupCall::SilenceExpire { id } => add(&mut w, "--id", &id.to_string()),
            SetupCall::ReleaseKeyNew { share_b, share_c, dry_run } => {
                add(&mut w, "--share-b", share_b);
                add(&mut w, "--share-c", share_c);
                return planned(w, *dry_run);
            }
            SetupCall::SchemaApply { dry_run } | SetupCall::MapKeyInit { dry_run } => return planned(w, *dry_run),
            SetupCall::PairStart { name } => add(&mut w, "--name", name),
            SetupCall::PairConfirm { same } => add(&mut w, "--same", if *same { "yes" } else { "no" }),
            SetupCall::ApproverChange { op, ask_phone, dry_run } => {
                match op {
                    api::ApproverOp::Add { device } => add(&mut w, "--add", device),
                    api::ApproverOp::Remove { device } => add(&mut w, "--remove", device),
                    api::ApproverOp::Replace { remove, add: new } => {
                        add(&mut w, "--remove", remove);
                        add(&mut w, "--replace-with", new);
                    }
                }
                if *ask_phone {
                    w.push("--ask-phone".to_string());
                }
                return planned(w, *dry_run);
            }
            SetupCall::ProviderAdd { name, kind, fields } => {
                add(&mut w, "--name", name);
                add(&mut w, "--type", kind);
                for (k, v) in fields {
                    add(&mut w, "--set", &format!("{k}={v}"));
                }
            }
            SetupCall::ProviderRemove { name, dry_run } => {
                add(&mut w, "--name", name);
                return planned(w, *dry_run);
            }
            SetupCall::Status
            | SetupCall::SecretsSet
            | SetupCall::Encryption
            | SetupCall::CiToken
            | SetupCall::Profiles
            | SetupCall::AlertTest
            | SetupCall::ReleaseKeys
            | SetupCall::SecretsList
            | SetupCall::Approvers
            | SetupCall::PairWait => {}
        }
        w
    }

    /// The word after `setup`.
    fn what(&self) -> &'static str {
        match self {
            SetupCall::Status => "status",
            SetupCall::Connect { .. } => "connect",
            SetupCall::TursoCreate { .. } => "turso-create",
            SetupCall::SchemaApply { .. } => "schema-apply",
            SetupCall::SecretsInit { .. } => "secrets-init",
            SetupCall::SecretSet { .. } => "secret-set",
            SetupCall::SecretsSet => "secrets-set",
            SetupCall::Encryption => "encryption",
            SetupCall::KitMake { .. } => "kit-make",
            SetupCall::MapKeyInit { .. } => "map-key-init",
            SetupCall::MapKeyRotate { .. } => "map-key-rotate",
            SetupCall::ConfigSet { .. } => "config-set",
            SetupCall::CiToken => "ci-token",
            SetupCall::CiBuild { .. } => "ci-build",
            SetupCall::ReleasePrepare { .. } => "release-prepare",
            SetupCall::Profiles => "profiles",
            SetupCall::ProfileRegister { .. } => "profile-register",
            SetupCall::SilenceAdd { .. } => "silence-add",
            SetupCall::SilenceExpire { .. } => "silence-expire",
            SetupCall::AlertTest => "alert-test",
            SetupCall::ReleaseKeys => "release-keys",
            SetupCall::ReleaseKeyNew { .. } => "release-key-new",
            SetupCall::SecretsList => "secrets-list",
            SetupCall::Approvers => "approvers",
            SetupCall::PairStart { .. } => "pair-start",
            SetupCall::PairWait => "pair-wait",
            SetupCall::PairConfirm { .. } => "pair-confirm",
            SetupCall::ApproverChange { .. } => "approver-change",
            SetupCall::ProviderAdd { .. } => "provider-add",
            SetupCall::ProviderRemove { .. } => "provider-remove",
        }
    }

    /// The command path its document's envelope names: the change's label (`setup <what>`).
    #[must_use]
    pub fn command(&self) -> &'static str {
        match self {
            SetupCall::Status => "setup status",
            SetupCall::Connect { .. } => "setup connect",
            SetupCall::TursoCreate { .. } => "setup turso-create",
            SetupCall::SchemaApply { .. } => "setup schema-apply",
            SetupCall::SecretsInit { .. } => "setup secrets-init",
            SetupCall::SecretSet { .. } => "setup secret-set",
            SetupCall::SecretsSet => "setup secrets-set",
            SetupCall::Encryption => "setup encryption",
            SetupCall::KitMake { .. } => "setup kit-make",
            SetupCall::MapKeyInit { .. } => "setup map-key-init",
            SetupCall::MapKeyRotate { .. } => "setup map-key-rotate",
            SetupCall::ConfigSet { .. } => "setup config-set",
            SetupCall::CiToken => "setup ci-token",
            SetupCall::CiBuild { .. } => "setup ci-build",
            SetupCall::ReleasePrepare { .. } => "setup release-prepare",
            SetupCall::Profiles => "setup profiles",
            SetupCall::ProfileRegister { .. } => "setup profile-register",
            SetupCall::SilenceAdd { .. } => "setup silence-add",
            SetupCall::SilenceExpire { .. } => "setup silence-expire",
            SetupCall::AlertTest => "setup alert-test",
            SetupCall::ReleaseKeys => "setup release-keys",
            SetupCall::ReleaseKeyNew { .. } => "setup release-key-new",
            SetupCall::SecretsList => "setup secrets-list",
            SetupCall::Approvers => "setup approvers",
            SetupCall::PairStart { .. } => "setup pair-start",
            SetupCall::PairWait => "setup pair-wait",
            SetupCall::PairConfirm { .. } => "setup pair-confirm",
            SetupCall::ApproverChange { .. } => "setup approver-change",
            SetupCall::ProviderAdd { .. } => "setup provider-add",
            SetupCall::ProviderRemove { .. } => "setup provider-remove",
        }
    }

    /// The call on the library, as one run with `io` on `env`.
    ///
    /// # Errors
    /// The library's failure (its kind and words).
    pub fn run(&self, io: azctl::Io, env: Option<&str>) -> Result<Answer, Failure> {
        let body = |b: SetupBody| Answer::Setup(Box::new(b));
        match self {
            SetupCall::Status => api::setup_status(io, env).map(|d| body(SetupBody::Status(d))),
            SetupCall::Connect { url, dry_run } => api::setup_connect(io, env, url, *dry_run).map(Answer::Action),
            SetupCall::TursoCreate { org, database, group, dry_run } => {
                api::setup_turso_create(io, env, org, database, group, *dry_run).map(Answer::Action)
            }
            SetupCall::SchemaApply { dry_run } => api::setup_schema_apply(io, env, *dry_run).map(Answer::Action),
            // the plan is an action; the run answers the new identity's recovery key as data, for
            // the recovery step alone (crate::recovery)
            SetupCall::SecretsInit { local, dry_run: true } => {
                api::secrets_init_plan(io, env, *local).map(Answer::Action)
            }
            SetupCall::SecretsInit { local, dry_run: false } => {
                api::secrets_init(io, env, *local).map(Answer::SecretsInit)
            }
            SetupCall::SecretSet { key } => api::setup_secret_set(io, env, key).map(Answer::Action),
            SetupCall::SecretsSet => api::setup_secrets_set(io, env).map(Answer::Action),
            SetupCall::Encryption => api::setup_encryption(io, env).map(|d| body(SetupBody::Encryption(d))),
            SetupCall::KitMake { cluster, copy_user } => {
                api::setup_kit_make(io, env, cluster, copy_user).map(|d| body(SetupBody::Kit(d)))
            }
            SetupCall::MapKeyInit { dry_run } => api::setup_map_key_init(io, env, *dry_run).map(Answer::Action),
            SetupCall::MapKeyRotate { dry_run } => api::setup_map_key_rotate(io, env, *dry_run).map(Answer::Action),
            SetupCall::ConfigSet { key, value } => api::setup_config_set(io, key, value).map(Answer::Action),
            SetupCall::CiToken => api::setup_ci_token(io).map(Answer::Action),
            SetupCall::CiBuild { tag, profile, dry_run } => {
                let profile = (!profile.is_empty()).then_some(profile.as_str());
                api::setup_ci_build(io, tag, profile, *dry_run).map(Answer::Action)
            }
            SetupCall::ReleasePrepare { tag, floor, min_from, approvers_min, dry_run } => {
                api::setup_release_prepare(io, tag, floor, min_from, *approvers_min, *dry_run).map(Answer::Action)
            }
            SetupCall::Profiles => api::profiles(io, env).map(|v| body(SetupBody::Profiles(v))),
            SetupCall::ProfileRegister { slugs, dry_run } => {
                api::profile_register(io, env, slugs, *dry_run).map(Answer::Action)
            }
            SetupCall::SilenceAdd { matchers, duration, reason } => {
                api::silence_add(io, env, matchers, duration, reason).map(Answer::Action)
            }
            SetupCall::SilenceExpire { id } => api::silence_expire(io, env, *id).map(Answer::Action),
            SetupCall::AlertTest => api::alert_test(io, env).map(Answer::Action),
            SetupCall::ReleaseKeys => api::release_keys(io, env).map(|d| body(SetupBody::ReleaseKeys(d))),
            SetupCall::ReleaseKeyNew { share_b, share_c, dry_run } => {
                api::release_key_new(io, share_b, share_c, *dry_run).map(Answer::Action)
            }
            SetupCall::SecretsList => api::secrets_list(io, env).map(|d| body(SetupBody::SecretsList(d))),
            SetupCall::Approvers => api::approvers(io, env).map(|d| body(SetupBody::Approvers(d))),
            SetupCall::PairStart { name } => {
                super::pairing::start(io, name).map(|p| body(SetupBody::Pair(PairStep::Started(p))))
            }
            SetupCall::PairWait => super::pairing::wait().map(|c| body(SetupBody::Pair(PairStep::Code(c)))),
            SetupCall::PairConfirm { same } => {
                super::pairing::confirm(io, *same).map(|v| body(SetupBody::Pair(PairStep::Paired(v))))
            }
            SetupCall::ApproverChange { op, ask_phone, dry_run } => {
                api::setup_approver_change(io, env, op, *ask_phone, *dry_run).map(Answer::Action)
            }
            SetupCall::ProviderAdd { name, kind, fields } => {
                let fields = fields.iter().cloned().collect();
                api::provider_add(io, env, name, kind, fields, false).map(Answer::Action)
            }
            SetupCall::ProviderRemove { name, dry_run } => {
                api::provider_remove(io, env, name, *dry_run).map(Answer::Action)
            }
        }
    }
}

/// Whether `command` is a setup call's document that is no action.
#[must_use]
pub fn handles(command: &str) -> bool {
    matches!(
        command,
        "setup status"
            | "setup encryption"
            | "setup profiles"
            | "setup release-keys"
            | "setup secrets-list"
            | "setup approvers"
    )
}

/// The document of `command` (the E2E's fake prints them) as the typed call answers it.
///
/// # Errors
/// A document that does not read as the call's struct.
pub fn read_body(command: &str, v: Value) -> Result<SetupBody, String> {
    let e = |e: serde_json::Error| e.to_string();
    match command {
        "setup status" => serde_json::from_value(v).map(SetupBody::Status).map_err(e),
        "setup encryption" => serde_json::from_value(v).map(SetupBody::Encryption).map_err(e),
        "setup release-keys" => serde_json::from_value(v).map(SetupBody::ReleaseKeys).map_err(e),
        "setup secrets-list" => serde_json::from_value(v).map(SetupBody::SecretsList).map_err(e),
        "setup approvers" => serde_json::from_value(v).map(SetupBody::Approvers).map_err(e),
        "setup profiles" => {
            let rows = v.get("profiles").cloned().unwrap_or(Value::Array(Vec::new()));
            serde_json::from_value(rows).map(SetupBody::Profiles).map_err(e)
        }
        other => Err(format!("{other} is no setup document")),
    }
}

/// The setup document in the slot `key` of the app.
#[must_use]
pub fn body<'a>(s: &'a crate::AzCtl, key: &str) -> Option<&'a SetupBody> {
    match s.doc(key).map(|d| &d.body) {
        Some(crate::model::Body::Setup(b)) => Some(b.as_ref()),
        _ => None,
    }
}
