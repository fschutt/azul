//! "Backup servers..." of a drive (its menu in the sidebar): a server gets a key that only adds
//! backups to a folder of its own, `backups/<name>/`, as the two files `azdrive login` reads. Whoever
//! breaks into the server can add a backup, and cannot read, replace or delete one: the storage
//! nodes refuse it ([`azcloud_kit::SharedKeyring::create_backup_key`]). The dialog lists the
//! servers of an Azlin drive and takes a server's key back. A drive at another S3 provider has no
//! such call: the dialog shows the policy to paste there, and takes the key made with it.
//!
//! The files go into a new folder of the name of the server, readable by this user only; a folder
//! that is there is never written into. A key whose files could not be written is taken back.
//!
//! On stdout, without a secret: `AZDRIVE_BACKUP_HOST <drive id> added|removed <name>`.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use azcloud_kit::{
    host_files, host_folder, provider_policy, token::KEY_DAYS_MAX, DriveKey, HostFiles, HostKey,
    SharedKeyring, TokenServer,
};
use azul::{
    callbacks::{
        ButtonOnClickCallbackType, DropDownOnChoiceChangeCallbackType,
        TextInputOnTextInputCallbackType,
    },
    dialog::{FileDialog, FileOpenResult},
    dom::AttributeType,
    prelude::*,
    str::String as AzString,
    widgets::{ButtonType, DropDown, OnTextInputReturn, TextInputState, TextInputValid},
};
use azul_appkit::l10n::{self, t, t_args, Arg, Text};
use azul_storage::{
    config::{DriveAuth, DriveEntry, DriveLocation},
    ops,
    time::iso8601,
    verbs::retention,
    Drive,
};
use zeroize::Zeroizing;

use crate::{
    ids,
    jobs::Job,
    l10n::{cloud_error_text, token_error_text},
    paper, periods, spawn,
    ui_dialogs::{button, buttons, enter_presses, label, on_cancel_popup, text_line, typed_button},
    way::Way,
    with_state, DriveState, Popup,
};

/// How long a key works, as the dialog offers it: the words and the days.
const TERMS: [(&str, u32); 3] = [
    ("azdrive-hosts-term-year", KEY_DAYS_MAX),
    ("azdrive-hosts-term-quarter", 90),
    ("azdrive-hosts-term-month", 30),
];
/// The sets of one server that are looked through for its newest backup.
const SETS_LOOKED_AT: usize = 50;
/// The public key's file in the line for the server: `azdrive key create backups` writes it.
const LOGIN_LINE: &str =
    "azdrive login --from-link drive.json --credentials credentials.json --recipient backups.pub";

/// A server of the drive that makes backups.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Host {
    pub key_id: String,
    pub name: String,
    pub until: Option<u64>,
    /// When it made its newest backup; `None` while there is none, or nobody could look.
    pub last: Option<u64>,
}

/// The servers among the keys of a drive: the keys that only add, each in a folder of its own.
pub(crate) fn hosts_of(keys: &[DriveKey]) -> Vec<Host> {
    let mut hosts: Vec<Host> = keys
        .iter()
        .filter_map(|key| {
            Some(Host {
                key_id: key.access_key_id.clone(),
                name: key.host()?.to_string(),
                until: key.expires,
                last: None,
            })
        })
        .collect();
    hosts.sort_by(|a, b| (&a.name, a.until).cmp(&(&b.name, b.until)));
    hosts
}

/// The newest backup under the folder of the server `name`, by the time in its name. `raw` is the
/// bucket below any encryption: the backups are sealed to a key of their own and stand beside the
/// files of an encrypted drive, whose index does not know them.
fn last_backup(raw: &dyn Drive, name: &str) -> Option<u64> {
    let sets = ops::list_folder_all(raw, &host_folder(name)?).ok()?;
    sets.folders
        .iter()
        .take(SETS_LOOKED_AT)
        .filter_map(|set| ops::list_folder_all(raw, set).ok())
        .flat_map(|page| page.objects)
        .filter_map(|object| retention::parse_name(&object.key))
        .map(|backup| backup.created)
        .max()
}

/// The dialog.
pub(crate) struct HostsDialog {
    pub drive_id: String,
    /// A drive at another provider: no list, and the person brings the key.
    pub foreign: bool,
    /// `None` until the token server answered.
    pub hosts: Option<Vec<Host>>,
    pub name: String,
    /// The place in [`TERMS`].
    pub term: usize,
    pub key_id: String,
    pub secret: Zeroizing<String>,
    pub error: Text,
    pub busy: bool,
    /// The folder the files of the last server are in.
    pub saved: Option<String>,
    /// The key whose Remove was pressed once: the second press takes it back.
    pub asked: Option<String>,
}

impl HostsDialog {
    fn new(drive_id: &str, foreign: bool) -> HostsDialog {
        HostsDialog {
            drive_id: drive_id.to_string(),
            foreign,
            hosts: None,
            name: String::new(),
            term: 0,
            key_id: String::new(),
            secret: Zeroizing::new(String::new()),
            error: Text::default(),
            busy: false,
            saved: None,
            asked: None,
        }
    }

    /// The folder of the server that is typed, or what is wrong with the form.
    pub(crate) fn folder(&self) -> Result<String, &'static str> {
        let folder = host_folder(&self.name).ok_or("azdrive-hosts-bad-name")?;
        let name = self.name.trim();
        if self
            .hosts
            .iter()
            .flatten()
            .any(|h| h.name.eq_ignore_ascii_case(name))
        {
            return Err("azdrive-hosts-name-taken");
        }
        if self.foreign && (self.key_id.trim().is_empty() || self.secret.trim().is_empty()) {
            return Err("azdrive-hosts-key-missing");
        }
        Ok(folder)
    }
}

/// Whether the drive's menu offers backup servers: a bucket of the user's own. A shared one is
/// its owner's to give keys for.
pub(crate) fn offered(entry: &DriveEntry) -> bool {
    matches!(
        &entry.location,
        DriveLocation::S3 {
            auth: DriveAuth::Azlin { .. } | DriveAuth::Keyring,
            ..
        }
    )
}

/// Opens the dialog for `drive_id` and asks for the drive's servers.
pub(crate) fn open(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, drive_id: &str) {
    let Some(index) = s.slot_index(drive_id) else {
        return;
    };
    let entry = &s.slots[index].entry;
    if !offered(entry) {
        return;
    }
    let foreign = entry.azlin().is_none();
    s.popups_opened += 1;
    s.popup
        .open(Popup::BackupHosts(HostsDialog::new(drive_id, foreign)));
    if !foreign {
        ask_for_hosts(info, app, s, drive_id);
    }
}

fn dialog(s: &mut DriveState) -> Option<&mut HostsDialog> {
    match s.popup.as_mut() {
        Some(Popup::BackupHosts(d)) => Some(d),
        _ => None,
    }
}

/// The drive's id at the token server and the server's address.
fn server_of(s: &DriveState, drive_id: &str) -> Option<(String, String)> {
    let fallback = s.token.url.clone();
    let index = s.slot_index(drive_id)?;
    periods::azlin_drive(&s.slots[index].entry, fallback.as_deref())
}

/// The bucket of an open drive, below its encryption.
fn raw_bucket(slot: &crate::Slot) -> Option<Arc<dyn Drive>> {
    #[cfg(feature = "encryption")]
    if let Some(auto) = &slot.auto {
        return Some(Arc::clone(auto.bucket()));
    }
    slot.drive.clone()
}

fn ask_for_hosts(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, drive_id: &str) {
    let Some((azlin_id, token_url)) = server_of(s, drive_id) else {
        if let Some(d) = dialog(s) {
            d.error = Text::key("azdrive-no-token-server");
        }
        return;
    };
    let keyring = s.keyrings.user().clone();
    let raw = s
        .slot_index(drive_id)
        .and_then(|index| raw_bucket(&s.slots[index]));
    let job = HostJob::List {
        drive_id: drive_id.to_string(),
        azlin_id,
        token_url,
        keyring,
        raw,
    };
    spawn(info, app, s, Job::Hosts(job));
}

// ==== The work ====

/// The work of the dialog, on a worker thread.
pub(crate) enum HostJob {
    /// The drive's servers.
    List {
        drive_id: String,
        azlin_id: String,
        token_url: String,
        keyring: SharedKeyring,
        /// Where the backups are, when the drive is open.
        raw: Option<Arc<dyn Drive>>,
    },
    /// A key for the server `name`, and its files in a new folder of `into`.
    Add {
        drive_id: String,
        name: String,
        folder: String,
        entry: Box<DriveEntry>,
        source: KeySource,
        into: PathBuf,
    },
    /// The key of a server taken back.
    Remove {
        drive_id: String,
        azlin_id: String,
        token_url: String,
        keyring: SharedKeyring,
        key_id: String,
        name: String,
    },
}

/// Where the key of a new server comes from.
pub(crate) enum KeySource {
    /// The token server makes it.
    Azlin {
        azlin_id: String,
        token_url: String,
        keyring: SharedKeyring,
        days: u32,
    },
    /// The person made it at the provider.
    Given {
        key_id: String,
        secret: Zeroizing<String>,
    },
}

impl HostJob {
    /// Whether a close that cut it off would leave something half done: a key without its files.
    pub(crate) fn cuts_data(&self) -> bool {
        !matches!(self, HostJob::List { .. })
    }

    /// Whether it needs the keyring.
    pub(crate) fn asks_keyring(&self) -> bool {
        !matches!(
            self,
            HostJob::Add {
                source: KeySource::Given { .. },
                ..
            }
        )
    }
}

/// What the work came to.
pub(crate) enum HostOutcome {
    Listed {
        drive_id: String,
        result: Result<Vec<Host>, Text>,
    },
    /// The folder the files are in.
    Added {
        drive_id: String,
        name: String,
        result: Result<PathBuf, Text>,
    },
    Removed {
        drive_id: String,
        key_id: String,
        name: String,
        result: Result<(), Text>,
    },
}

/// Runs `call` against the token server at `url`.
fn with_server<T>(
    url: &str,
    keyring: &SharedKeyring,
    call: impl FnOnce(&TokenServer<'_>) -> azcloud_kit::CloudResult<T>,
) -> Result<T, Text> {
    let way = Way::to(url, keyring).map_err(|e| token_error_text(&e))?;
    let server = way.server().map_err(|e| token_error_text(&e))?;
    call(&server).map_err(|e| cloud_error_text(&e))
}

/// Writes the files of a server into the new folder `<into>/<name>`.
///
/// # Errors
///
/// Why not, as a key of the resources: the folder is there already, or it cannot be written. What
/// this call made is taken away again.
pub(crate) fn write_files(
    into: &Path,
    name: &str,
    files: &HostFiles,
) -> Result<PathBuf, &'static str> {
    let folder = into.join(name);
    let mut make = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut make, 0o700);
    make.create(&folder).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => "azdrive-hosts-folder-there",
        _ => "azdrive-hosts-not-written",
    })?;
    let link = folder.join(azcloud_kit::token::LINK_FILE);
    let credentials = folder.join(azcloud_kit::token::CREDENTIALS_FILE);
    let written = paper::write_private(&credentials, files.credentials.as_bytes())
        .and_then(|()| paper::write_private(&link, files.link.as_bytes()));
    if written.is_err() {
        // both are this call's, in a folder it made
        let _ = std::fs::remove_file(&credentials);
        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_dir(&folder);
        return Err("azdrive-hosts-not-written");
    }
    Ok(folder)
}

fn add(
    name: &str,
    prefix: &str,
    entry: &DriveEntry,
    source: KeySource,
    into: &Path,
) -> Result<PathBuf, Text> {
    // told before there is a key
    if into.join(name).exists() {
        return Err(Text::key("azdrive-hosts-folder-there"));
    }
    let files_of = |key: &HostKey| {
        host_files(entry, key).ok_or_else(|| Text::key("azdrive-hosts-not-written"))
    };
    match source {
        KeySource::Given { key_id, secret } => {
            let key = HostKey {
                access_key_id: key_id,
                secret_access_key: secret,
                prefix: prefix.to_string(),
                expires: None,
            };
            write_files(into, name, &files_of(&key)?).map_err(Text::key)
        }
        KeySource::Azlin {
            azlin_id,
            token_url,
            keyring,
            days,
        } => with_server(&token_url, &keyring, |server| {
            let key = keyring.create_backup_key(server, &azlin_id, prefix, days)?;
            let done =
                files_of(&key).and_then(|files| write_files(into, name, &files).map_err(Text::key));
            // nobody has the secret of a key without files: it goes
            Ok(match done {
                Ok(folder) => Ok(folder),
                Err(why) => match keyring.remove_key(server, &azlin_id, &key.access_key_id) {
                    Ok(()) => Err(why),
                    Err(e) => Err(why
                        .then(" ")
                        .then(Text::key("azdrive-hosts-key-left"))
                        .then(" ")
                        .then(cloud_error_text(&e))),
                },
            })
        })
        .and_then(|done| done),
    }
}

/// Does the work.
pub(crate) fn run(job: HostJob) -> HostOutcome {
    match job {
        HostJob::List {
            drive_id,
            azlin_id,
            token_url,
            keyring,
            raw,
        } => HostOutcome::Listed {
            result: with_server(&token_url, &keyring, |server| keyring.drive_keys(server, &azlin_id)).map(
                |keys| {
                    let mut hosts = hosts_of(&keys);
                    for host in &mut hosts {
                        host.last = raw.as_deref().and_then(|raw| last_backup(raw, &host.name));
                    }
                    hosts
                },
            ),
            drive_id,
        },
        HostJob::Add {
            drive_id,
            name,
            folder,
            entry,
            source,
            into,
        } => HostOutcome::Added {
            result: add(&name, &folder, &entry, source, &into),
            drive_id,
            name,
        },
        HostJob::Remove {
            drive_id,
            azlin_id,
            token_url,
            keyring,
            key_id,
            name,
        } => HostOutcome::Removed {
            result: with_server(&token_url, &keyring, |server| {
                keyring.remove_key(server, &azlin_id, &key_id)
            }),
            drive_id,
            key_id,
            name,
        },
    }
}

/// What the work came to, into the dialog if it is still that drive's, else into the status line.
pub(crate) fn finished(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut DriveState,
    outcome: HostOutcome,
) {
    let (drive_id, failed) = match &outcome {
        HostOutcome::Listed { drive_id, result } => {
            (drive_id.clone(), result.as_ref().err().cloned())
        }
        HostOutcome::Added {
            drive_id, result, ..
        } => (drive_id.clone(), result.as_ref().err().cloned()),
        HostOutcome::Removed {
            drive_id, result, ..
        } => (drive_id.clone(), result.as_ref().err().cloned()),
    };
    let mut again = false;
    match &outcome {
        HostOutcome::Added {
            name,
            result: Ok(_),
            ..
        } => {
            println!("AZDRIVE_BACKUP_HOST {drive_id} added {name}");
            again = true;
        }
        HostOutcome::Removed {
            name,
            result: Ok(()),
            ..
        } => {
            println!("AZDRIVE_BACKUP_HOST {drive_id} removed {name}");
        }
        // the answer may have been lost on its way: the list says what there is now
        HostOutcome::Added { result: Err(_), .. } | HostOutcome::Removed { result: Err(_), .. } => {
            again = true
        }
        HostOutcome::Listed { .. } => {}
    }
    let Some(d) = dialog(s).filter(|d| d.drive_id == drive_id) else {
        if let Some(why) = failed {
            s.error(Text::key("azdrive-hosts-failed").then(" ").then(why));
        }
        return;
    };
    again &= !d.foreign;
    match outcome {
        HostOutcome::Listed { result, .. } => match result {
            Ok(hosts) => d.hosts = Some(hosts),
            Err(why) if d.error.is_empty() => d.error = why,
            Err(_) => {}
        },
        HostOutcome::Added { result, .. } => {
            d.busy = false;
            match result {
                Ok(folder) => {
                    d.saved = Some(folder.display().to_string());
                    d.name.clear();
                    d.key_id.clear();
                    d.secret = Zeroizing::new(String::new());
                    d.error = Text::default();
                }
                Err(why) => d.error = why,
            }
        }
        HostOutcome::Removed { key_id, result, .. } => {
            d.busy = false;
            d.asked = None;
            match result {
                Ok(()) => {
                    if let Some(hosts) = d.hosts.as_mut() {
                        hosts.retain(|h| h.key_id != key_id);
                    }
                    d.error = Text::default();
                }
                Err(why) => d.error = why,
            }
        }
    }
    if again {
        ask_for_hosts(info, app, s, &drive_id);
    }
}

// ==== The dialog ====

struct HostRef {
    app: RefAny,
    key_id: String,
}

#[derive(Clone, Copy)]
enum Field {
    Name,
    KeyId,
    Secret,
}

struct FieldRef {
    app: RefAny,
    field: Field,
}

fn field(
    app: &RefAny,
    value: &str,
    words: &str,
    placeholder: &str,
    which: Field,
    id: AzString,
) -> Vec<Dom> {
    let base = match which {
        Field::Secret => TextInput::create_password(),
        Field::Name | Field::KeyId => TextInput::create(),
    };
    let input = base
        .with_text(AzString::from(value))
        .with_placeholder(l10n::label(placeholder))
        .with_accessibility_name(l10n::label(words))
        .with_on_text_input(
            RefAny::new(FieldRef {
                app: app.clone(),
                field: which,
            }),
            on_typed as TextInputOnTextInputCallbackType,
        );
    vec![
        label(words),
        enter_presses(input, app.clone(), on_add).dom().with_id(id),
    ]
}

fn host_row(app: &RefAny, host: &Host, asked: bool) -> Dom {
    let until = host
        .until
        .map(|at| iso8601(at).chars().take(10).collect::<String>());
    let words = match until {
        Some(day) => t_args(
            "azdrive-hosts-until",
            &[
                ("name", Arg::from(host.name.as_str())),
                ("day", Arg::from(day)),
            ],
        ),
        None => host.name.clone(),
    };
    let last = match host.last {
        Some(at) => {
            let minute: String = iso8601(at).chars().take(16).collect();
            t_args(
                "azdrive-hosts-last",
                &[("when", Arg::from(minute.replace('T', " ")))],
            )
        }
        None => t("azdrive-hosts-no-backup"),
    };
    let remove = if asked {
        "azdrive-hosts-remove-sure"
    } else {
        "azdrive-hosts-remove"
    };
    let data = RefAny::new(HostRef {
        app: app.clone(),
        key_id: host.key_id.clone(),
    });
    let kind = if asked {
        ButtonType::Danger
    } else {
        ButtonType::Default
    };
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; padding: 4px 0px;")
        .with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: column; flex-grow: 1; min-width: 0px;")
                .with_child(Dom::create_span_with_text(AzString::from(words)))
                .with_child(
                    Dom::create_span_with_text(AzString::from(last))
                        .with_css("font-size: 12px; opacity: 0.75;"),
                ),
        )
        .with_child(
            Button::with_type(l10n::label(remove), kind)
                .with_on_click(data, on_remove as ButtonOnClickCallbackType)
                .dom()
                // several rows, one word each: a screen reader says whose
                .with_attribute(AttributeType::AriaLabel(AzString::from(t_args(
                    "azdrive-hosts-remove-named",
                    &[("name", Arg::from(host.name.as_str()))],
                )))),
        )
}

/// A text to take along - a command, a policy - with Copy.
fn copied(app: &RefAny, text: &str, copy: ButtonOnClickCallbackType) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; margin-top: 6px;")
        .with_child(
            Dom::create_div()
                .with_css("font-family: monospace; font-size: 12px; user-select: text; padding: 8px; white-space: pre-wrap; border: 1px solid system:separator;")
                .with_child(Dom::create_div_with_text(AzString::from(text))),
        )
        .with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; margin-top: 4px;")
                .with_child(button("azdrive-bridge-copy", app, copy)),
        )
}

fn policy_of(s: &DriveState, d: &HostsDialog) -> Option<String> {
    let index = s.slot_index(&d.drive_id)?;
    let DriveLocation::S3 { bucket, .. } = &s.slots[index].entry.location else {
        return None;
    };
    Some(provider_policy(bucket, &host_folder(&d.name)?))
}

/// The dialog's title and content.
pub(crate) fn dialog_parts(d: &HostsDialog, s: &DriveState, app: &RefAny) -> (String, Dom) {
    let drive = s.drive_name(&crate::browse::Place::folder(&d.drive_id, ""));
    let mut body = Dom::create_div()
        .with_id(ids::HOSTS)
        // a phone's window is narrower than the dialog likes to be
        .with_css("display: flex; flex-direction: column; min-width: 280px; max-width: 520px;");
    for host in d.hosts.iter().flatten() {
        body.add_child(host_row(
            app,
            host,
            d.asked.as_deref() == Some(host.key_id.as_str()),
        ));
    }
    if let Some(folder) = &d.saved {
        body.add_child(
            text_line(
                &l10n::Phrase::new("azdrive-hosts-saved")
                    .arg("folder", folder.as_str())
                    .into(),
            )
            .with_id(ids::HOSTS_SAVED),
        );
        body.add_child(copied(app, LOGIN_LINE, on_copy_login));
    }
    let mut fields = field(
        app,
        &d.name,
        "azdrive-hosts-name",
        "web1",
        Field::Name,
        ids::HOSTS_NAME,
    );
    if d.foreign {
        if let Some(policy) = policy_of(s, d) {
            fields.push(label("azdrive-hosts-policy"));
            fields.push(copied(app, &policy, on_copy_policy));
        }
        fields.extend(field(
            app,
            &d.key_id,
            "azdrive-hosts-key-id",
            "",
            Field::KeyId,
            ids::HOSTS_KEY_ID,
        ));
        fields.extend(field(
            app,
            &d.secret,
            "azdrive-hosts-secret",
            "",
            Field::Secret,
            ids::HOSTS_SECRET,
        ));
    } else {
        let terms: Vec<&str> = TERMS.iter().map(|(words, _)| *words).collect();
        fields.push(label("azdrive-hosts-term"));
        fields.push(
            DropDown::create(l10n::labels(&terms))
                .with_selected(d.term)
                .with_accessibility_name(l10n::label("azdrive-hosts-term"))
                .with_on_choice_change(app.clone(), on_term as DropDownOnChoiceChangeCallbackType)
                .dom()
                .with_id(ids::HOSTS_TERM),
        );
    }
    for part in fields {
        body.add_child(part);
    }
    if !d.error.is_empty() {
        body.add_child(text_line(&d.error).with_css("color: system:danger;"));
    }
    body.add_child(buttons(vec![
        button("azdrive-ribbon-close", app, on_cancel_popup),
        typed_button(
            if d.busy {
                "azdrive-hosts-busy"
            } else {
                "azdrive-hosts-save"
            },
            ButtonType::Primary,
            app,
            on_add,
        )
        .with_id(ids::HOSTS_ADD),
    ]));
    (
        t_args("azdrive-hosts-title", &[("name", Arg::from(drive))]),
        body,
    )
}

extern "C" fn on_typed(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    let mut update = Update::DoNothing;
    let target = data
        .downcast_ref::<FieldRef>()
        .map(|r| (r.app.clone(), r.field));
    if let Some((mut app, field)) = target {
        let text = Zeroizing::new(state.get_text().as_str().to_string());
        update = with_state(&mut app, &mut info, |_info, _app, s| {
            let Some(d) = dialog(s) else {
                return;
            };
            match field {
                Field::Name => d.name = text.to_string(),
                Field::KeyId => d.key_id = text.to_string(),
                Field::Secret => d.secret = text,
            }
            d.error = Text::default();
        });
        // the policy names the folder of the server: it follows the name; nothing else is drawn anew
        let redraw = matches!(field, Field::Name)
            && app.downcast_ref::<DriveState>().is_some_and(
                |s| matches!(s.popup.as_ref(), Some(Popup::BackupHosts(d)) if d.foreign),
            );
        if !redraw {
            update = Update::DoNothing;
        }
    }
    OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    }
}

extern "C" fn on_term(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    with_state(&mut data, &mut info, |_info, _app, s| {
        if let Some(d) = dialog(s) {
            d.term = index.min(TERMS.len() - 1);
        }
    })
}

/// "Choose a folder...": the form is checked first, then the system asks where the files go.
extern "C" fn on_add(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let mut ready = false;
    let update = with_state(&mut data, &mut info, |_info, _app, s| {
        let Some(d) = dialog(s).filter(|d| !d.busy) else {
            return;
        };
        match d.folder() {
            Ok(_) => ready = true,
            Err(why) => d.error = Text::key(why),
        }
    });
    if ready {
        let _request = FileDialog::open_directory(
            l10n::label("azdrive-hosts-where"),
            OptionString::None,
            data.clone(),
            on_folder,
        );
    }
    update
}

extern "C" fn on_folder(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let picked = FileOpenResult::downcast(result)
        .into_option()
        .and_then(|picked| picked.path.into_option())
        .map(|path| PathBuf::from(path.inner.as_str()));
    let Some(into) = picked else {
        return Update::DoNothing; // cancelled
    };
    with_state(&mut data, &mut info, |info, app, s| {
        start_add(info, app, s, into)
    })
}

/// The files of the server in the dialog into a new folder of `into`.
pub(crate) fn start_add(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState, into: PathBuf) {
    let Some(d) = dialog(s).filter(|d| !d.busy) else {
        return;
    };
    let folder = match d.folder() {
        Ok(folder) => folder,
        Err(why) => {
            d.error = Text::key(why);
            return;
        }
    };
    let (drive_id, name, foreign) = (d.drive_id.clone(), d.name.trim().to_string(), d.foreign);
    let (days, key_id) = (TERMS[d.term].1, d.key_id.trim().to_string());
    let secret = Zeroizing::new(d.secret.trim().to_string());
    let Some(index) = s.slot_index(&drive_id) else {
        return;
    };
    let entry = Box::new(s.slots[index].entry.clone());
    let source = if foreign {
        Some(KeySource::Given { key_id, secret })
    } else {
        server_of(s, &drive_id).map(|(azlin_id, token_url)| KeySource::Azlin {
            azlin_id,
            token_url,
            keyring: s.keyrings.user().clone(),
            days,
        })
    };
    let Some(d) = dialog(s) else {
        return;
    };
    let Some(source) = source else {
        d.error = Text::key("azdrive-no-token-server");
        return;
    };
    d.busy = true;
    d.saved = None;
    d.error = Text::default();
    spawn(
        info,
        app,
        s,
        Job::Hosts(HostJob::Add {
            drive_id,
            name,
            folder,
            entry,
            source,
            into,
        }),
    );
}

extern "C" fn on_remove(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, key_id)) = data
        .downcast_ref::<HostRef>()
        .map(|r| (r.app.clone(), r.key_id.clone()))
    else {
        return Update::DoNothing;
    };
    with_state(&mut app, &mut info, |info, app, s| {
        let Some(d) = dialog(s).filter(|d| !d.busy) else {
            return;
        };
        // the server makes no more backups after this: asked once more, in the button's place
        if d.asked.as_deref() != Some(key_id.as_str()) {
            d.asked = Some(key_id.clone());
            return;
        }
        let drive_id = d.drive_id.clone();
        let name = d
            .hosts
            .iter()
            .flatten()
            .find(|h| h.key_id == key_id)
            .map(|h| h.name.clone());
        let (Some(name), Some((azlin_id, token_url))) = (name, server_of(s, &drive_id)) else {
            return;
        };
        if let Some(d) = dialog(s) {
            d.busy = true;
        }
        let keyring = s.keyrings.user().clone();
        let job = HostJob::Remove {
            drive_id,
            azlin_id,
            token_url,
            keyring,
            key_id,
            name,
        };
        spawn(info, app, s, Job::Hosts(job));
    })
}

extern "C" fn on_copy_login(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, _app, s| {
        crate::ui_bridge::clipboard(info, LOGIN_LINE);
        s.copying.asked(crate::copying::Copied::Quietly);
    })
}

extern "C" fn on_copy_policy(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_state(&mut data, &mut info, |info, _app, s| {
        let policy = match s.popup.as_ref() {
            Some(Popup::BackupHosts(d)) => policy_of(s, d),
            _ => None,
        };
        if let Some(policy) = policy {
            crate::ui_bridge::clipboard(info, &policy);
            s.copying.asked(crate::copying::Copied::Quietly);
        }
    })
}

#[cfg(test)]
#[path = "backup_host_test.rs"]
mod backup_host_test;
