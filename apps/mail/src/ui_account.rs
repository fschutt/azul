//! The account wizard (File > Info > Add Account, or the empty message list's Add Account) and
//! Account Settings, on one account editor. Both are pages of the backstage under Info; the
//! wizard's Cancel goes back to where it was opened from (the mail window or File > Info) - with
//! or without an account, the window behind it is the real one.
//!
//! Outlook 2010's "Add New Account" is a wizard: who you are (name, address, password), the
//! incoming server, how mail leaves, and a last page that says what will happen. Account Settings
//! shows the same fields as the sections of a settings page (`ShellSettingsLayout`), with Save.
//! Both edit an [`AccountEditor`]; Finish / Save checks it, and the files are written on a thread
//! (`IoJob::SaveAccount`: `account.json` and SEND's `sending.json`), after which the secret goes
//! to the keyring and Send / Receive starts (`account_saved`).
//!
//! Field ids for scripts (`ids.rs`): `#__azmail_acct_name`, `_email`, `_secret`, `_imap_host`,
//! `_imap_port`, `_username`, `_folder`, `#__azmail_send_host`, `#__azmail_send_port`; an Azlin
//! account's `#__azmail_acct_kind` (the kind), `_token_url`, `_drive_id`, `_drive_token` and
//! `#__azmail_azlin_create_drive`.
//!
//! An Azlin account (the wizard's first page: "Azlin drive") has a token server, a drive id and
//! a drive token instead of the IMAP server and the password; "Create drive" makes one at
//! a development token server. Its sending is the same as an IMAP account's: from this computer.
//! An account on Azlin servers has neither: this device comes into it ([`crate::ui_space`]).
//!
//! Account Settings' last category, "Other programs", shows the Azlin Bridge's settings to copy
//! into other mail, file and calendar programs ([`crate::ui_bridge`]).

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CheckBoxOnToggleCallbackType, DropDownOnChoiceChangeCallbackType,
        SegmentedOnChangeCallbackType,
        ShellSettingsLayoutOnCategoryCallbackType, TextInputOnFocusLostCallbackType,
        TextAreaOnTextInputCallbackType, TextInputOnTextInputCallbackType, WizardOnEventCallbackType,
    },
    prelude::*,
    shells::{ShellSettingsLayout, ShellSettingsSection},
    str::String as AzString,
    widgets::{
        ButtonType, CheckBoxState, DropDown, OnTextInputReturn, Segmented, SegmentedState, TextArea, TextAreaState,
        TextInputState, TextInputValid, WizardEvent, WizardEventKind, WizardLayout,
    },
};

use azul_appkit::{
    help::with_help,
    l10n::{self, t, t_args, Arg},
};

use crate::{
    account::{self, Account, AccountForm, DriveAt, Incoming, Secret},
    azlin, dkim, relay,
    send::{SendRoute, SendSettings},
    sending::SendingForm,
    ids, ui_backstage, ui_space, with_app, IoJob, MailApp,
};

// The pages' words are keys of the resources (appkit's label says them).

/// The wizard's steps.
pub(crate) const WIZARD_STEPS: [&str; 4] = [
    "azmail-acct-step-account",
    "azmail-acct-step-incoming",
    "azmail-acct-step-sending",
    "azmail-acct-step-finish",
];
/// Account Settings' categories (the same fields).
pub(crate) const SETTINGS_CATEGORIES: [&str; 4] = [
    "azmail-acct-category-account",
    "azmail-acct-step-incoming",
    "azmail-acct-step-sending",
    "azmail-acct-category-other",
];
/// The account kinds of the wizard's first page.
pub(crate) const KINDS: [&str; 4] = [
    "azmail-acct-kind-imap",
    "azmail-acct-kind-pop3",
    "azmail-acct-kind-jmap",
    "azmail-acct-kind-azlin",
];

/// The segment of `KINDS` the form shows.
fn kind_index(form: &AccountForm) -> usize {
    if form.azlin {
        return 3;
    }
    match form.incoming {
        Incoming::Imap => 0,
        Incoming::Pop3 => 1,
        Incoming::Jmap => 2,
    }
}
/// What an Azlin account is, on the wizard's pages.
const AZLIN_NOTE: &str = "azmail-acct-azlin-note";
/// How an Azlin account's mail leaves (Azlin itself never sends mail).
const AZLIN_SENDING_NOTE: &str = "azmail-acct-azlin-sending-note";

const NOTE: &str = "font-size: 12px; margin-top: 4px; opacity: 0.75; \
                    @theme(flora) { opacity: 1; color: system:secondary-text; }";
/// A field's label; under flora flora's label (`.fl-label`): capitals in the label ink.
const LABEL: &str = "font-size: 12px; margin-top: 12px; margin-bottom: 4px; \
                     @theme(flora) { font-size: 11px; font-weight: bold; text-transform: uppercase; \
                     letter-spacing: 0.1em; color: system:secondary-text; }";
/// An error line: Material red under flat; flora's clay stone by day, its glow at night.
const ERROR: &str = "font-size: 13px; color: system:danger; margin-top: 12px;";
const PAGE: &str = "display: flex; flex-direction: column; max-width: 520px;";

/// An account being added or edited.
pub(crate) struct AccountEditor {
    pub(crate) form: AccountForm,
    pub(crate) secret: Secret,
    pub(crate) sending: SendingForm,
    /// The sending settings the form is applied over (the account's, or the defaults).
    pub(crate) settings: SendSettings,
    pub(crate) error: String,
    /// Editing an existing account (Account Settings): an empty secret keeps the saved one.
    pub(crate) editing: bool,
    /// The defaults the fields were drawn with (a new address redraws the placeholders).
    pub(crate) drawn: account::FormDefaults,
    /// The wizard's step, or the settings page's category.
    pub(crate) step: usize,
    /// Finish / Save was pressed and the files are being written.
    pub(crate) saving: bool,
    /// Where the wizard's Cancel goes: the backstage page it was opened from (File > Info), or
    /// `None` for the mail window.
    pub(crate) return_to: Option<usize>,
    /// A DKIM key made in this editor: its private half goes to the keyring when the account is
    /// saved, its public half into sending.json and the DNS record shown.
    pub(crate) dkim_new_key: Option<dkim::KeyPair>,
    /// A key is being made or DNS is being asked (on a thread).
    pub(crate) dkim_busy: bool,
    /// What the last "Check DNS" found, one line per record.
    pub(crate) dkim_report: Vec<String>,
    /// The session of a drive made with "Create drive" (its first credentials and drive
    /// token): the account's secret once it is saved.
    pub(crate) azlin_session: Option<Secret>,
    /// "Create drive" is asking the token server (on a thread).
    pub(crate) azlin_busy: bool,
    /// The recovery code of the drive "Create drive" made (encrypted as it was made):
    /// shown on the page this once. A secret.
    pub(crate) azlin_recovery: Option<Secret>,
    /// The user said they saved the recovery code ("Code written down"): the marker that says the code
    /// may not have been shown goes only then ([`AccountEditor::take_marker_job`]).
    pub(crate) azlin_code_saved: bool,
    /// The job that takes that marker away was started.
    azlin_marker_sent: bool,
    /// The Azlin Bridge's settings ("Other programs"), read when Account Settings opened.
    pub(crate) bridge: crate::ui_bridge::BridgeView,
    /// The way into an account on Azlin servers.
    pub(crate) space: ui_space::Page,
    /// The address discovery was last started for (once per address).
    discovery_asked: String,
    /// The address no server was found for.
    not_found: String,
    /// The person chose the account type: what discovery finds then leaves it alone.
    kind_chosen: bool,
}

impl AccountEditor {
    fn create(form: AccountForm, editing: bool, settings: SendSettings) -> AccountEditor {
        let drawn = form.defaults();
        AccountEditor {
            sending: SendingForm::from_settings(&settings),
            form,
            secret: Secret::new(String::new()),
            settings,
            error: String::new(),
            editing,
            drawn,
            step: 0,
            saving: false,
            return_to: None,
            dkim_new_key: None,
            dkim_busy: false,
            dkim_report: Vec::new(),
            azlin_session: None,
            azlin_busy: false,
            azlin_recovery: None,
            azlin_code_saved: false,
            azlin_marker_sent: false,
            bridge: crate::ui_bridge::BridgeView::default(),
            space: ui_space::Page::default(),
            discovery_asked: String::new(),
            not_found: String::new(),
            kind_chosen: false,
        }
    }

    /// The user says they saved the recovery code the page shows. Nothing without a code on the page.
    pub(crate) fn code_saved(&mut self) {
        if self.azlin_recovery.is_some() {
            self.azlin_code_saved = true;
        }
    }

    /// The job that takes away the marker of a recovery code that may not have been shown
    /// ([`crate::pending_code`]): only once the user has said they saved the code - never because the
    /// page received it, for a window closed or an app killed in between would then leave a drive
    /// whose code nobody has and no marker to say so (X-DELTA-SYNC4-15) - and once.
    pub(crate) fn take_marker_job(&mut self, root: &crate::store::DriveFolder) -> Option<IoJob> {
        if self.azlin_recovery.is_none() || !self.azlin_code_saved || self.azlin_marker_sent {
            return None;
        }
        self.azlin_marker_sent = true;
        Some(IoJob::ClearPendingCode { root: root.clone() })
    }

    /// The secret the account is saved with: the typed one (an IMAP account's password or
    /// token; an Azlin account's drive token, as a session the first Send/Receive refreshes), a
    /// new drive's session; `None` when nothing was typed (editing: the saved one stays), and for
    /// an account on Azlin servers, whose device keeps its own keys.
    fn secret_to_save(&self, account: &Account) -> Option<Secret> {
        if account.is_on_servers() {
            return None;
        }
        let typed = Some(self.secret.clone()).filter(|secret| !secret.is_empty());
        let Some(link) = &account.azlin else {
            return typed;
        };
        match typed {
            Some(token) => Some(Secret::new(
                azlin::AzlinSession::with_token(&link.drive_id, token.expose()).to_secret(),
            )),
            None => self.azlin_session.clone(),
        }
    }

    /// The public half of the key the account signs with: one made here, else the saved one.
    pub(crate) fn dkim_public_key(&self) -> String {
        match &self.dkim_new_key {
            Some(pair) => pair.public_key.clone(),
            None => self
                .settings
                .dkim
                .as_ref()
                .map(|d| d.public_key.clone())
                .unwrap_or_default(),
        }
    }

    /// The key typed for the relay service, trimmed: `None` when the route is no relay or the field is empty.
    pub(crate) fn relay_key_typed(&self) -> Option<Secret> {
        let typed = self.sending.relay_key.trim();
        // A mode B account (the drive names its mail server) keeps the mailbox password the same way.
        ((self.sending.relay || self.settings.azlin_submission) && !typed.is_empty())
            .then(|| Secret::new(typed.to_string()))
    }

    /// The relay route is chosen, no key is typed, and none is saved for this service: a saved route of the same
    /// service has its key in the keyring (an empty field keeps it).
    fn relay_key_missing(&self) -> bool {
        if !self.sending.relay || self.relay_key_typed().is_some() {
            return false;
        }
        let kept = match &self.settings.route {
            SendRoute::Relay { preset, .. } => {
                self.editing && self.sending.relay_service().is_some_and(|p| p.id == preset)
            }
            _ => false,
        };
        !kept
    }

    /// The answer to the question about the servers `hosts` ([`hosts_question`]).
    fn answer_hosts(&mut self, hosts: Vec<String>, answer: HostsAnswer) {
        match answer {
            HostsAnswer::Send => self.form.approved.extend(hosts),
            // the usual names at the domain of the address stand in the fields again, and the person can type others
            HostsAnswer::Keep => self.form.discovered = None,
        }
        self.drawn = self.form.defaults();
        self.error.clear();
    }

    /// The sending settings the form describes: the route and STARTTLS, then DKIM.
    fn sending_settings(&self) -> Result<SendSettings, String> {
        let applied = self.sending.apply(&self.settings)?;
        if self.relay_key_missing() {
            return Err(t("azmail-relay-enter-key"));
        }
        // Submission signs in to the outgoing server of the Servers page: never unencrypted
        // to another computer.
        if let Ok(account) = self.form.to_account() {
            crate::sending::check_submission(&applied, &account.smtp.host, account.smtp.port)?;
        }
        let new_key = self
            .dkim_new_key
            .as_ref()
            .map(|pair| pair.public_key.as_str())
            .unwrap_or_default();
        self.sending
            .apply_dkim(applied, &self.form.email, new_key, crate::now_unix())
    }
}

/// A DKIM key was made (on a thread): kept in the editor until the account is saved.
pub(crate) fn dkim_key_made(s: &mut MailApp, result: Result<dkim::KeyPair, String>) {
    let Some(editor) = s.editor.as_mut() else {
        return;
    };
    editor.dkim_busy = false;
    match result {
        Ok(pair) => {
            println!("AZMAIL_DKIM_KEY_MADE");
            editor.dkim_new_key = Some(pair);
            editor.sending.dkim = true;
            editor.dkim_report.clear();
            editor.error.clear();
        }
        Err(e) => editor.error = e,
    }
}

/// "Check DNS" is done (on a thread).
pub(crate) fn dkim_checked(s: &mut MailApp, report: &dkim::DnsReport) {
    let Some(editor) = s.editor.as_mut() else {
        return;
    };
    editor.dkim_busy = false;
    editor.dkim_report = dkim_report_lines(report);
    println!(
        "AZMAIL_DKIM_CHECKED {}",
        if report.dkim == dkim::Published::Matches {
            "published"
        } else {
            "not-published"
        }
    );
}

/// File > Info > Add Account: the wizard, on an empty form (or `prefill`). Its Cancel returns to
/// File > Info when it was opened in the backstage, else to the mail window.
pub(crate) fn open_wizard(s: &mut MailApp, prefill: Option<AccountForm>) {
    let mut form = prefill.unwrap_or_default();
    // An Azlin account's empty token server field stands for the one this run was told.
    form.token_default = s.endpoints.token_url.clone().unwrap_or_default();
    let mut editor = AccountEditor::create(form, false, crate::sending::start_settings());
    editor.return_to = s.backstage.map(|_| ui_backstage::PAGE_INFO);
    s.editor = Some(editor);
    s.backstage = Some(ui_backstage::PAGE_ADD_ACCOUNT);
}

/// File > Info > Account Settings for the current account - the first one while Local Folders
/// are shown - (the wizard when there is none).
pub(crate) fn open_settings(s: &mut MailApp) {
    match s
        .current_account()
        .or(s.accounts.first())
        .map(|a| a.id.clone())
    {
        Some(id) => open_settings_with_error(s, &id, String::new()),
        None => open_wizard(s, None),
    }
}

/// Account Settings for account `account_id`, saying `error` (a refused sign-in).
pub(crate) fn open_settings_with_error(s: &mut MailApp, account_id: &str, error: String) {
    let Some(account) = s.accounts.iter().find(|a| a.id == account_id).cloned() else {
        return;
    };
    // A Send / Receive that ran by itself failed while an account is being typed: what is typed stays,
    // the error stands on its page, or in the status bar when the page is another account's.
    if !error.is_empty() {
        if let Some(editor) = s.editor.as_mut() {
            if editor.editing && editor.form.email == account.email {
                editor.error = error;
            } else {
                s.notice = error;
            }
            return;
        }
    }
    let settings = SendSettings::load(&s.root, &account.id);
    let mut form = AccountForm::from_account(&account);
    form.token_default = s.endpoints.token_url.clone().unwrap_or_default();
    let mut editor = AccountEditor::create(form, true, settings);
    editor.error = error;
    editor.bridge = crate::ui_bridge::BridgeView::load();
    if account.is_on_servers() {
        editor.space = ui_space::Page::of_saved(&account.id);
    }
    editor.return_to = s.backstage.map(|_| ui_backstage::PAGE_INFO);
    s.editor = Some(editor);
    s.backstage = Some(ui_backstage::PAGE_SETTINGS);
}

/// The files are written: the account joins the list (or replaces itself), its typed secret
/// goes to the keyring, the backstage closes and Send / Receive starts.
pub(crate) fn account_saved(
    s: &mut MailApp,
    info: &mut CallbackInfo,
    app: RefAny,
    account: Account,
    editing: bool,
) {
    let typed = s
        .editor
        .as_ref()
        .and_then(|e| e.secret_to_save(&account));
    // A DKIM key made in the editor: into the keyring and memory, now that sending.json names
    // its public half.
    let new_dkim_key = s
        .editor
        .as_mut()
        .and_then(|e| e.dkim_new_key.take())
        .map(|pair| pair.private_pem);
    if let Some(key) = new_dkim_key {
        crate::remember_dkim_key(s, info, &app, &account.id, key);
    }
    // The key of a relay service typed in the editor: into the keyring and memory.
    let new_relay_key = s.editor.as_mut().and_then(|e| {
        let typed = e.relay_key_typed();
        e.sending.relay_key.clear();
        typed
    });
    if let Some(key) = new_relay_key {
        crate::remember_relay_key(s, info, &app, &account.id, key);
    }
    let index = match s.accounts.iter().position(|a| a.id == account.id) {
        Some(i) => {
            s.accounts[i] = account.clone();
            i
        }
        None => {
            s.accounts.push(account.clone());
            s.accounts.len() - 1
        }
    };
    if let Some(secret) = typed {
        crate::remember_secret(s, info, &app, &account, secret);
    }
    s.editor = None;
    s.backstage = None;
    s.notice = if editing {
        t("azmail-acct-saved")
    } else {
        t_args("azmail-acct-added", &[("address", Arg::from(account.email.as_str()))])
    };
    s.show_account(index);
    crate::start_sync(s, info, app);
}

// ==== Checking ====

/// What is wrong with the editor's step `step` (the wizard's steps; Save checks them all).
fn check_step(s: &MailApp, editor: &AccountEditor, step: usize) -> Result<(), String> {
    // Added a second time it would replace the first with its signature, its DKIM key and its servers.
    if step == 0 && !editor.editing && already_added(&s.accounts, &editor.form.email) {
        return Err(t_args(
            "azmail-acct-exists",
            &[("address", Arg::from(editor.form.email.trim()))],
        ));
    }
    match step {
        0 if editor.form.azlin => {
            if !account::is_email(&editor.form.email) {
                return Err(t("azmail-acct-enter-address"));
            }
            Ok(())
        }
        1 if editor.form.azlin => {
            editor.form.to_account().map_err(|e| form_error(&e))?;
            let id = account::account_id(&editor.form.email).unwrap_or_default();
            match editor.form.drive_at {
                DriveAt::Servers if editor.space.is_in(&id) => Ok(()),
                DriveAt::Servers => Err(t("azmail-space-connect-first")),
                DriveAt::Bucket if has_drive_token(s, editor, &id) => Ok(()),
                DriveAt::Bucket => Err(t("azmail-acct-enter-token")),
            }
        }
        0 => {
            if !account::is_email(&editor.form.email) {
                return Err(t("azmail-acct-enter-address"));
            }
            let id = account::account_id(&editor.form.email).unwrap_or_default();
            let have_secret = !editor.secret.is_empty()
                || editor.editing
                || s.secrets.contains_key(&id)
                || crate::test_secret().is_some();
            if !have_secret {
                return Err(t(if editor.form.xoauth2 {
                    "azmail-acct-paste-token"
                } else {
                    "azmail-acct-enter-password"
                }));
            }
            Ok(())
        }
        1 => editor.form.to_account().map(|_| ()).map_err(|e| form_error(&e)),
        2 => editor.sending_settings().map(|_| ()),
        _ => Ok(()),
    }
}

/// Whether the account `id` has a drive token: a typed one, one of a new drive, or a saved one.
fn has_drive_token(s: &MailApp, editor: &AccountEditor, id: &str) -> bool {
    // A saved account that was on Azlin servers until now has none yet.
    let was_on_servers = s.accounts.iter().any(|a| a.id == id && a.is_on_servers());
    !editor.secret.is_empty()
        || editor.azlin_session.is_some()
        || (editor.editing && !was_on_servers)
        || s.secrets.get(id).is_some_and(|secret| !secret.is_empty())
}

/// Whether an account of the address `email` is there already (`account::account_id` names it).
fn already_added(accounts: &[Account], email: &str) -> bool {
    account::account_id(email).is_some_and(|id| accounts.iter().any(|a| a.id == id))
}

/// What is wrong with the form, in the window's language (azlin-mail-core's `FormError`).
fn form_error(e: &account::FormError) -> String {
    match e {
        account::FormError::BadEmail => t("azmail-form-bad-email"),
        account::FormError::NoImapHost => t("azmail-form-no-imap-host"),
        account::FormError::NoIncomingHost(name) => {
            t_args("azmail-form-no-incoming-host", &[("protocol", Arg::from(*name))])
        }
        account::FormError::BadPort { field, value } => t_args(
            "azmail-form-bad-port",
            &[("field", Arg::from(*field)), ("value", Arg::from(value.as_str()))],
        ),
        account::FormError::PlainNotLocal(host) => {
            t_args("azmail-form-plain-not-local", &[("host", Arg::from(host.as_str()))])
        }
        account::FormError::OtherHosts(hosts) => {
            t_args("azmail-form-other-hosts", &[("hosts", Arg::from(hosts.join(", ")))])
        }
        account::FormError::NoTokenServer => t("azmail-form-no-token-server"),
        account::FormError::BadTokenServer(why) => why.clone(),
        account::FormError::NoDrive => t("azmail-form-no-drive"),
    }
}

/// Finish / Save: every step checked, then the files written on a thread.
fn save(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny) {
    let checked = {
        let Some(editor) = s.editor.as_ref() else {
            return;
        };
        (0..3)
            .try_for_each(|step| check_step(s, editor, step).map_err(|e| (step, e)))
            .and_then(|()| {
                let account = editor.form.to_account().map_err(|e| (1, form_error(&e)))?;
                let settings = editor.sending_settings().map_err(|e| (2, e))?;
                Ok((account, settings, editor.editing))
            })
    };
    let Some(editor) = s.editor.as_mut() else {
        return;
    };
    match checked {
        Err((step, error)) => {
            editor.step = step;
            editor.error = error;
        }
        Ok((account, settings, editing)) => {
            let settings = crate::sending::settings_for_account(&account, settings);
            editor.error.clear();
            editor.saving = true;
            crate::spawn_io(
                info,
                app,
                IoJob::SaveAccount {
                    root: s.root.clone(),
                    account,
                    settings,
                    editing,
                },
            );
        }
    }
}

// ==== The pages ====

/// File > Info > Add Account: the wizard.
pub(crate) fn wizard_page(s: &MailApp, app: &RefAny) -> Dom {
    let Some(editor) = s.editor.as_ref() else {
        return Dom::create_div();
    };
    let step = editor.step.min(WIZARD_STEPS.len() - 1);
    let mut page = Dom::create_div().with_css(PAGE);
    match step {
        0 => page.add_child(account_fields(editor, app)),
        1 => page.add_child(server_fields(s, editor, app)),
        2 => page.add_child(sending_fields(editor, app)),
        _ => page.add_child(finish_summary(editor)),
    }
    if !editor.error.is_empty() {
        page.add_child(Dom::create_span_with_text(editor.error.as_str()).with_css(ERROR));
    }
    if editor.saving {
        page.add_child(
            Dom::create_span_with_text(l10n::label("azmail-acct-saving")).with_css(NOTE),
        );
    }
    // Cancel always: the mail window is there with or without an account.
    WizardLayout::create(l10n::label("azmail-acct-add-title"), strings(&WIZARD_STEPS))
        .with_page(page)
        .with_current_step(step)
        .with_labels(
            l10n::label("azmail-acct-back"),
            l10n::label("azmail-acct-next"),
            l10n::label("azmail-acct-step-finish"),
            l10n::label("kit-button-cancel"),
        )
        .with_can_go_next(!editor.saving)
        .with_on_event(app.clone(), on_wizard_event as WizardOnEventCallbackType)
        .dom()
}

/// File > Account Settings: the same fields as sections, and Save.
pub(crate) fn settings_page(s: &MailApp, app: &RefAny) -> Dom {
    let Some(editor) = s.editor.as_ref() else {
        return Dom::create_div();
    };
    let layout = ShellSettingsLayout::create(strings(&SETTINGS_CATEGORIES))
        .with_search_placeholder(l10n::label("kit-settings-search"))
        .with_section(ShellSettingsSection::create(
            l10n::label(SETTINGS_CATEGORIES[0]),
            account_fields(editor, app),
        ))
        .with_section(ShellSettingsSection::create(
            l10n::label(SETTINGS_CATEGORIES[1]),
            server_fields(s, editor, app),
        ))
        .with_section(ShellSettingsSection::create(
            l10n::label(SETTINGS_CATEGORIES[2]),
            sending_fields(editor, app),
        ))
        .with_section(ShellSettingsSection::create(
            l10n::label(SETTINGS_CATEGORIES[3]),
            crate::ui_bridge::section(&editor.bridge, app),
        ))
        .with_active_category(editor.step.min(SETTINGS_CATEGORIES.len() - 1))
        .with_on_category(
            app.clone(),
            on_settings_category as ShellSettingsLayoutOnCategoryCallbackType,
        )
        .dom();
    let mut footer = Dom::create_div().with_css(
        "display: flex; flex-direction: row; align-items: center; padding: 10px 16px; \
         flex-shrink: 0;",
    );
    if !editor.error.is_empty() {
        footer.add_child(
            Dom::create_span_with_text(editor.error.as_str())
                .with_css(
                    "flex-grow: 1; font-size: 13px; color: system:danger;",
                ),
        );
    } else {
        footer.add_child(Dom::create_div().with_css("flex-grow: 1;"));
    }
    footer.add_child(
        Button::with_type(l10n::label("azmail-acct-save"), ButtonType::Primary)
            .with_on_click(app.clone(), on_settings_save as ButtonOnClickCallbackType)
            .dom(),
    );
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;")
        .with_child(layout)
        .with_child(footer)
}

/// Keys of the resources (or plain words) in the window's language.
fn strings(items: &[&str]) -> Vec<AzString> {
    items.iter().map(|s| l10n::label(s)).collect()
}

/// A form field.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Name,
    Email,
    Secret,
    Username,
    ImapHost,
    ImapPort,
    JmapUrl,
    Folder,
    SendHost,
    SendPort,
    DkimDomain,
    DkimSelector,
    RelayRegion,
    RelayLogin,
    RelayKey,
    TokenUrl,
    DriveId,
}

/// A form check box.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Flag {
    Plain,
    Xoauth2,
    Pop3Delete,
    StartTls,
    Dkim,
}

struct FieldRef {
    app: RefAny,
    field: Field,
}

struct FlagRef {
    app: RefAny,
    flag: Flag,
}

/// Whether the password may go to servers that only DNS names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HostsAnswer {
    Send,
    Keep,
}

/// A button of [`hosts_question`]: a yes counts for the servers that the question named.
struct HostsRef {
    app: RefAny,
    hosts: Vec<String>,
    answer: HostsAnswer,
}

pub(crate) fn label(text: &str) -> Dom {
    Dom::create_span_with_text(l10n::label(text)).with_css(LABEL)
}

/// A note line: a key of the resources, or words as they are.
pub(crate) fn note(text: &str) -> Dom {
    Dom::create_span_with_text(l10n::label(text)).with_css(NOTE)
}

fn input(app: &RefAny, kind: TextInput, field: Field, value: &str, placeholder: &str, id: AzString) -> Dom {
    let mut input = kind
        .with_text(value)
        .with_placeholder(l10n::label(placeholder))
        .with_on_text_input(
            RefAny::new(FieldRef {
                app: app.clone(),
                field,
            }),
            on_field as TextInputOnTextInputCallbackType,
        );
    if field == Field::Email {
        input = input.with_on_focus_lost(
            RefAny::new(FieldRef {
                app: app.clone(),
                field,
            }),
            on_email_done as TextInputOnFocusLostCallbackType,
        );
    }
    input.dom().with_id(id)
}

fn check(app: &RefAny, checked: bool, flag: Flag, text: &str) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row; align-items: center; margin-top: 12px;")
        .with_child(
            CheckBox::create(checked)
                .with_accessibility_name(l10n::label(text))
                .with_on_toggle(
                    RefAny::new(FlagRef {
                        app: app.clone(),
                        flag,
                    }),
                    on_flag as CheckBoxOnToggleCallbackType,
                )
                .dom(),
        )
        .with_child(
            Dom::create_span_with_text(l10n::label(text))
                .with_css("margin-left: 8px; cursor: pointer;")
                .with_callback(
                    EventFilter::Hover(HoverEventFilter::Click),
                    RefAny::new(FlagRef {
                        app: app.clone(),
                        flag,
                    }),
                    on_flag_label,
                ),
        )
}

fn pair(left: Dom, right: Dom) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: row;")
        .with_child(Dom::create_div().with_css("flex-grow: 1;").with_child(left))
        .with_child(Dom::create_div().with_css("width: 90px; margin-left: 8px;").with_child(right))
}

/// Step 1: who you are - and, in the wizard, the kind of account.
fn account_fields(editor: &AccountEditor, app: &RefAny) -> Dom {
    let f = &editor.form;
    let secret_label = if f.xoauth2 {
        "azmail-acct-oauth-token"
    } else {
        "azmail-acct-password"
    };
    let secret_placeholder = if editor.editing {
        "azmail-acct-keep-saved"
    } else {
        ""
    };
    let mut page = Dom::create_div().with_css("display: flex; flex-direction: column;");
    if !editor.editing {
        // The kind first: an IMAP server's mail, or the user's own Azlin drive.
        let kind_note = if f.azlin {
            AZLIN_NOTE
        } else {
            match f.incoming {
                Incoming::Imap => "azmail-acct-imap-note",
                Incoming::Pop3 => "azmail-acct-pop3-note",
                Incoming::Jmap => "azmail-acct-jmap-note",
            }
        };
        page.add_child(with_help(label("azmail-acct-type"), kind_note));
        page.add_child(
            Segmented::create(strings(&KINDS))
                .with_selected_index(kind_index(f))
                .with_on_change(app.clone(), on_kind as SegmentedOnChangeCallbackType)
                .dom()
                .with_id(ids::ACCT_KIND),
        );
    }
    let page = page
        .with_child(label("azmail-acct-your-name"))
        .with_child(input(
            app,
            TextInput::create(),
            Field::Name,
            &f.name,
            "azmail-acct-name-example",
            ids::ACCT_NAME,
        ))
        .with_child(label("azmail-acct-address"))
        .with_child(input(
            app,
            TextInput::create_email(),
            Field::Email,
            &f.email,
            "azmail-acct-address-example",
            ids::ACCT_EMAIL,
        ));
    if f.azlin {
        // The drive and its token are the next page's.
        return page;
    }
    let mut page = page
        // A token runs out: a grant the provider's tool gives is renewed before each sign-in.
        .with_child(with_help(
            label(secret_label),
            if f.xoauth2 { "azmail-acct-oauth-grant-note" } else { "azmail-acct-app-password-note" },
        ))
        .with_child(input(
            app,
            TextInput::create_password(),
            Field::Secret,
            editor.secret.expose(),
            secret_placeholder,
            ids::ACCT_SECRET,
        ));
    if !editor.drawn.note.is_empty() {
        // The provider's note in the window's language (azlin-mail-core's English without it).
        let shown = match account::provider_for(&f.email) {
            Some(provider) => l10n::app_word(
                "AzMail",
                &format!("provider-{}", provider.name.to_ascii_lowercase()),
                &editor.drawn.note,
            ),
            None => editor.drawn.note.clone(),
        };
        page.add_child(note(&shown));
    }
    page.with_child(check(
        app,
        f.xoauth2,
        Flag::Xoauth2,
        "azmail-acct-use-oauth",
    ))
}

/// Step 2 of an Azlin account: where its drive is, the fields for that, and the folder on this computer.
fn azlin_fields(s: &MailApp, editor: &AccountEditor, app: &RefAny) -> Dom {
    let f = &editor.form;
    let default_folder = account::account_id(&f.email)
        .map(|id| account::account_dir(&s.root, &id).path().display().to_string())
        .unwrap_or_default();
    let drive = match f.drive_at {
        DriveAt::Bucket => bucket_fields(editor, app),
        DriveAt::Servers => ui_space::fields(editor, app),
    };
    Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_child(ui_space::ways(f.drive_at, app))
        .with_child(drive)
        .with_child(label("azmail-acct-local-folder"))
        .with_child(input(
            app,
            TextInput::create(),
            Field::Folder,
            &f.folder,
            &default_folder,
            ids::ACCT_FOLDER,
        ))
}

/// The token server, the drive and its token - or a new drive.
fn bucket_fields(editor: &AccountEditor, app: &RefAny) -> Dom {
    let f = &editor.form;
    let token_placeholder: &str = if f.token_default.is_empty() {
        "azmail-acct-token-server-example"
    } else {
        &f.token_default
    };
    let secret_placeholder = if editor.editing || editor.azlin_session.is_some() {
        "azmail-acct-keep-token"
    } else {
        "dt_..."
    };
    let mut page = Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_child(label("azmail-acct-token-server"))
        .with_child(input(
            app,
            TextInput::create(),
            Field::TokenUrl,
            &f.token_url,
            token_placeholder,
            ids::ACCT_TOKEN_URL,
        ))
        .with_child(label("azmail-acct-drive-id"))
        .with_child(input(
            app,
            TextInput::create(),
            Field::DriveId,
            &f.drive_id,
            "d_...",
            ids::ACCT_DRIVE_ID,
        ))
        .with_child(label("azmail-acct-drive-token"))
        .with_child(input(
            app,
            TextInput::create_password(),
            Field::Secret,
            editor.secret.expose(),
            secret_placeholder,
            ids::ACCT_DRIVE_TOKEN,
        ))
        .with_child(note("azmail-acct-drive-token-note"));
    if !editor.editing {
        page.add_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; margin-top: 12px;")
                .with_child(
                    Button::create(l10n::label("azmail-acct-create-drive"))
                        .with_on_click(app.clone(), on_create_drive as ButtonOnClickCallbackType)
                        .dom()
                        .with_id(ids::AZLIN_CREATE_DRIVE),
                ),
        );
        page.add_child(note("azmail-acct-new-drive-test-only"));
        if editor.azlin_busy {
            page.add_child(note("azmail-acct-asking-drive"));
        } else if editor.azlin_session.is_some() {
            page.add_child(note(&new_drive_note(
                f.drive_id.trim(),
                editor.azlin_recovery.as_ref().map(Secret::expose),
            )));
        }
        // The code is on the page: the user says when it is written down.
        if editor.azlin_recovery.is_some() && !editor.azlin_code_saved {
            page.add_child(
                Dom::create_div()
                    .with_css("display: flex; flex-direction: row; margin-top: 12px;")
                    .with_child(
                        Button::create(l10n::label("azmail-acct-code-saved"))
                            .with_on_click(app.clone(), on_code_saved as ButtonOnClickCallbackType)
                            .dom()
                            .with_id(ids::AZLIN_CODE_SAVED),
                    ),
            );
        }
    }
    page
}

/// The words of [`hosts_question`].
fn hosts_words(editor: &AccountEditor, hosts: &[String]) -> String {
    let domain = account::email_domain(&editor.form.email).unwrap_or_default();
    t_args(
        "azmail-acct-other-hosts",
        &[("domain", Arg::from(domain)), ("hosts", Arg::from(hosts.join(", ")))],
    )
}

/// The question about servers that lie outside of the address's domain and that only DNS names ([`AccountForm::hosts_to_ask`]): whoever runs the network
/// answers DNS. `None` when there is nothing to ask.
fn hosts_question(editor: &AccountEditor, app: &RefAny) -> Option<Dom> {
    let hosts = editor.form.hosts_to_ask();
    if hosts.is_empty() {
        return None;
    }
    let button = |text: &str, answer: HostsAnswer, id: AzString| {
        let data = RefAny::new(HostsRef {
            app: app.clone(),
            hosts: hosts.clone(),
            answer,
        });
        Button::create(l10n::label(text))
            .with_on_click(data, on_hosts_answer as ButtonOnClickCallbackType)
            .dom()
            .with_id(id)
    };
    Some(
        Dom::create_div()
            .with_css("display: flex; flex-direction: column; margin-bottom: 8px;")
            .with_child(Dom::create_span_with_text(hosts_words(editor, &hosts)).with_css("font-size: 13px;"))
            .with_child(
                Dom::create_div()
                    .with_css("display: flex; flex-direction: row; margin-top: 8px;")
                    .with_child(button("azmail-acct-other-hosts-keep", HostsAnswer::Keep, ids::ACCT_HOSTS_KEEP))
                    .with_child(Dom::create_div().with_css("width: 8px;"))
                    .with_child(button("azmail-acct-other-hosts-send", HostsAnswer::Send, ids::ACCT_HOSTS_SEND)),
            ),
    )
}

/// Step 2: the incoming server, or an Azlin account's drive, under the question about a server that only DNS names.
fn server_fields(s: &MailApp, editor: &AccountEditor, app: &RefAny) -> Dom {
    let fields = if editor.form.azlin {
        azlin_fields(s, editor, app)
    } else {
        incoming_fields(s, editor, app)
    };
    match hosts_question(editor, app) {
        Some(question) => Dom::create_div()
            .with_css("display: flex; flex-direction: column;")
            .with_child(question)
            .with_child(fields),
        None => fields,
    }
}

fn incoming_fields(s: &MailApp, editor: &AccountEditor, app: &RefAny) -> Dom {
    let f = &editor.form;
    let d = &editor.drawn;
    let default_folder = account::account_id(&f.email)
        .map(|id| account::account_dir(&s.root, &id).path().display().to_string())
        .unwrap_or_default();
    let server_label = match f.incoming {
        Incoming::Imap => "azmail-acct-imap-server",
        Incoming::Pop3 => "azmail-acct-pop3-server",
        Incoming::Jmap => "azmail-acct-jmap-server",
    };
    let mut page = Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_child(label(server_label))
        .with_child(pair(
            input(app, TextInput::create(), Field::ImapHost, &f.imap_host, &d.imap_host, ids::ACCT_IMAP_HOST),
            input(app, TextInput::create(), Field::ImapPort, &f.imap_port, &d.imap_port, ids::ACCT_IMAP_PORT),
        ));
    if !editor.not_found.is_empty() && editor.not_found.eq_ignore_ascii_case(f.email.trim()) && f.imap_host.is_empty() {
        page.add_child(note("azmail-acct-server-not-found"));
    }
    if f.incoming == Incoming::Jmap {
        page.add_child(label("azmail-acct-jmap-url"));
        page.add_child(input(
            app,
            TextInput::create(),
            Field::JmapUrl,
            &f.jmap_url,
            "azmail-acct-jmap-url-example",
            ids::ACCT_JMAP_URL,
        ));
    }
    if f.incoming == Incoming::Pop3 {
        page.add_child(with_help(
            check(app, f.pop3_delete, Flag::Pop3Delete, "azmail-acct-pop3-delete"),
            "azmail-acct-pop3-delete-note",
        ));
    }
    page
        .with_child(label("azmail-acct-user-name"))
        .with_child(input(
            app,
            TextInput::create(),
            Field::Username,
            &f.username,
            &d.username,
            ids::ACCT_USERNAME,
        ))
        .with_child(label("azmail-acct-local-folder"))
        .with_child(input(
            app,
            TextInput::create(),
            Field::Folder,
            &f.folder,
            &default_folder,
            ids::ACCT_FOLDER,
        ))
        .with_child(check(
            app,
            f.plain,
            Flag::Plain,
            "azmail-acct-unencrypted",
        ))
}

/// Step 3: how mail leaves.
fn sending_fields(editor: &AccountEditor, app: &RefAny) -> Dom {
    let sending = &editor.sending;
    let mut page = Dom::create_div().with_css("display: flex; flex-direction: column;");
    if editor.form.azlin && editor.settings.azlin_submission {
        // Mode B: the mail leaves through the server the drive names; the only thing to enter is the mailbox password.
        let host = editor.form.smtp_host.trim().to_string();
        let saved = editor.editing;
        return page
            .with_child(note(&t_args(
                "azmail-acct-server-note",
                &[("host", Arg::from(host.as_str()))],
            )))
            .with_child(with_help(label("azmail-acct-server-password"), "azmail-acct-server-password-note"))
            .with_child(input(
                app,
                TextInput::create_password(),
                Field::RelayKey,
                &sending.relay_key,
                if saved { "azmail-acct-keep-saved" } else { "" },
                ids::RELAY_KEY,
            ));
    }
    let direct = !sending.smtp && !sending.submission && !sending.relay;
    let title = label("azmail-acct-send-mail");
    let title = match (editor.form.azlin, direct) {
        (true, true) => with_help(title, &format!("{} {}", t(AZLIN_SENDING_NOTE), t("azmail-acct-direct-note"))),
        (true, false) => with_help(title, AZLIN_SENDING_NOTE),
        (false, true) => with_help(title, "azmail-acct-direct-note"),
        (false, false) => title,
    };
    page = page
        .with_child(title)
        .with_child(
            Segmented::create(strings(&crate::sending::ROUTE_CHOICES))
                .with_selected_index(sending.route_index())
                .with_on_change(app.clone(), on_route as SegmentedOnChangeCallbackType)
                .dom(),
        );
    if sending.smtp {
        page.add_child(label("azmail-acct-smtp-server"));
        page.add_child(pair(
            input(
                app,
                TextInput::create(),
                Field::SendHost,
                &sending.host,
                &editor.drawn.smtp_host,
                ids::SEND_HOST,
            ),
            input(
                app,
                TextInput::create(),
                Field::SendPort,
                &sending.port,
                &crate::sending::SUBMISSION_PORT.to_string(),
                ids::SEND_PORT,
            ),
        ));
    } else if sending.submission {
        // The account's own outgoing server (the Servers page), signed in.
        let (host, port) = match editor.form.to_account() {
            Ok(account) => (account.smtp.host, account.smtp.port),
            Err(_) => (
                editor.drawn.smtp_host.clone(),
                editor.drawn.smtp_port.parse().unwrap_or(account::SMTPS_PORT),
            ),
        };
        let protection = t(if port == account::SMTPS_PORT {
            "azmail-acct-tls-implicit"
        } else {
            "azmail-acct-tls-starttls"
        });
        let text = t_args(
            "azmail-acct-submission-note",
            &[
                ("host", Arg::from(host.as_str())),
                ("port", Arg::from(u32::from(port))),
                ("protection", Arg::from(protection)),
            ],
        );
        page.add_child(note(&text));
    } else if sending.relay {
        page.add_child(relay_fields(editor, app));
    }
    // A relay's protection is the service's own (implicit TLS or STARTTLS, always on).
    if !sending.relay {
        page.add_child(check(
            app,
            sending.starttls,
            Flag::StartTls,
            "azmail-acct-starttls",
        ));
    }
    page.with_child(signature_field(editor, app))
        .with_child(dkim_fields(editor, app))
}

/// Sending through a relay service (beta): which one, its region and login when it has them, its key.
fn relay_fields(editor: &AccountEditor, app: &RefAny) -> Dom {
    let sending = &editor.sending;
    let names: Vec<&str> = relay::PRESETS.iter().map(|p| p.name).collect();
    let mut page = Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_child(label("azmail-relay-service"))
        .with_child(
            DropDown::create(l10n::labels(&names))
                .with_selected(sending.relay_preset)
                .with_accessibility_name(l10n::label("azmail-relay-service"))
                .with_on_choice_change(app.clone(), on_relay_service as DropDownOnChoiceChangeCallbackType)
                .dom()
                .with_id(ids::RELAY_SERVICE),
        );
    let Some(service) = sending.relay_service() else {
        return page;
    };
    if service.regional {
        page.add_child(label("azmail-relay-region"));
        page.add_child(input(
            app,
            TextInput::create(),
            Field::RelayRegion,
            &sending.relay_region,
            "azmail-relay-region-example",
            ids::RELAY_REGION,
        ));
    }
    if service.login == relay::Login::Typed {
        page.add_child(label("azmail-relay-login"));
        page.add_child(input(
            app,
            TextInput::create(),
            Field::RelayLogin,
            &sending.relay_login,
            "",
            ids::RELAY_LOGIN,
        ));
    }
    // The key of the service: kept in the system keyring. An empty field keeps the one a saved relay has.
    let saved = editor.editing && matches!(editor.settings.route, SendRoute::Relay { .. });
    page.add_child(label("azmail-relay-key"));
    page.add_child(input(
        app,
        TextInput::create_password(),
        Field::RelayKey,
        &sending.relay_key,
        if saved { "azmail-acct-keep-saved" } else { "" },
        ids::RELAY_KEY,
    ));
    page.add_child(note(&l10n::app_word(
        "AzMail",
        &format!("relay-secret-{}", service.id),
        service.secret,
    )));
    let region = match sending.relay_region.trim() {
        "" => "region",
        typed => typed,
    };
    page.add_child(note(&t_args(
        "azmail-relay-note",
        &[
            ("service", Arg::from(service.name)),
            ("host", Arg::from(service.host.replace("{region}", region).as_str())),
            ("port", Arg::from(u32::from(service.port))),
            ("docs", Arg::from(service.docs)),
        ],
    )));
    page
}

/// A relay service was chosen in the drop-down.
extern "C" fn on_relay_service(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    with_app(&mut data, |s, _| {
        if let Some(editor) = s.editor.as_mut() {
            let before = editor.sending.relay_preset;
            editor.sending.relay_preset = index.min(relay::PRESETS.len().saturating_sub(1));
            if editor.sending.relay_preset != before {
                // What was typed for one service is no value of another.
                editor.sending.relay_region.clear();
                editor.sending.relay_login.clear();
                editor.sending.relay_key.clear();
            }
            editor.error.clear();
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// The account's signature: plain text, under every new message, reply and forward.
fn signature_field(editor: &AccountEditor, app: &RefAny) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; margin-top: 16px;")
        .with_child(label("azmail-acct-signature"))
        .with_child(
            TextArea::create()
                .with_text(editor.sending.signature.as_str())
                .with_placeholder(l10n::label("azmail-acct-signature-hint"))
                .with_on_text_input(app.clone(), on_signature as TextAreaOnTextInputCallbackType)
                .dom()
                .with_id(ids::SIGNATURE)
                .with_css("min-height: 72px;"),
        )
}

/// Client-side DKIM: on or off, the domain and selector, the key, the DNS record to publish,
/// what DNS has now, and the notes on DMARC, SPF, reverse DNS and port 25.
fn dkim_fields(editor: &AccountEditor, app: &RefAny) -> Dom {
    let sending = &editor.sending;
    let mut page = Dom::create_div()
        .with_css("display: flex; flex-direction: column; margin-top: 16px;")
        .with_child(with_help(
            check(app, sending.dkim, Flag::Dkim, "azmail-acct-dkim"),
            "azmail-acct-dkim-what",
        ));
    if !sending.dkim {
        return page;
    }
    let address_domain = account::email_domain(&editor.form.email).unwrap_or_default();
    let saved_selector = editor
        .settings
        .dkim
        .as_ref()
        .map(|d| d.selector.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| dkim::default_selector(crate::now_unix()));
    page.add_child(label("azmail-acct-domain-selector"));
    page.add_child(pair(
        input(
            app,
            TextInput::create(),
            Field::DkimDomain,
            &sending.dkim_domain,
            &address_domain,
            ids::DKIM_DOMAIN,
        ),
        input(
            app,
            TextInput::create(),
            Field::DkimSelector,
            &sending.dkim_selector,
            &saved_selector,
            ids::DKIM_SELECTOR,
        ),
    ));
    let public_key = editor.dkim_public_key();
    let create_label = if public_key.is_empty() {
        "azmail-acct-create-key"
    } else {
        "azmail-acct-create-new-key"
    };
    let check_dns = if public_key.is_empty() {
        None
    } else {
        Some(
            Button::create(l10n::label("azmail-acct-check-dns"))
                .with_on_click(app.clone(), on_dkim_check as ButtonOnClickCallbackType)
                .dom()
                .with_id(ids::DKIM_CHECK)
                .with_css("margin-left: 8px;"),
        )
    };
    let mut buttons = Dom::create_div()
        .with_css("display: flex; flex-direction: row; margin-top: 12px;")
        .with_child(
            Button::create(l10n::label(create_label))
                .with_on_click(app.clone(), on_dkim_create as ButtonOnClickCallbackType)
                .dom()
                .with_id(ids::DKIM_CREATE),
        );
    if let Some(check_dns) = check_dns {
        buttons.add_child(check_dns);
    }
    page.add_child(buttons);
    if editor.dkim_busy {
        page.add_child(note("azmail-acct-working"));
    }
    if public_key.is_empty() {
        return page;
    }
    let domain = match sending.dkim_domain.trim() {
        "" => address_domain.clone(),
        typed => typed.to_string(),
    };
    let selector = match sending.dkim_selector.trim() {
        "" => saved_selector,
        typed => typed.to_string(),
    };
    let record_css = "font-family: monospace; font-size: 12px; user-select: text; overflow-wrap: anywhere; \
                      margin-top: 4px;";
    page.add_child(with_help(
        label("azmail-acct-publish-txt"),
        &["azmail-dkim-note-spf", "azmail-dkim-note-ptr", "azmail-dkim-note-port"].map(t).join(" "),
    ));
    page.add_child(
        Dom::create_span_with_text(dkim::record_name(&selector, &domain))
            .with_css(record_css)
            .with_id(ids::DKIM_NAME),
    );
    page.add_child(
        Dom::create_span_with_text(dkim::record_value(&public_key))
            .with_css(record_css)
            .with_id(ids::DKIM_VALUE),
    );
    page.add_child(label("azmail-acct-zone-line"));
    page.add_child(
        Dom::create_span_with_text(dkim::zone_line(&selector, &domain, &public_key))
            .with_css(record_css),
    );
    if editor.dkim_new_key.is_some() {
        page.add_child(note("azmail-acct-new-key-note"));
    }
    for line in &editor.dkim_report {
        page.add_child(note(line));
    }
    page.with_child(note(&dmarc_note(&domain, editor.form.email.trim())))
}

/// The DMARC record to publish, under the DKIM record, for `domain` and the sender `address`.
fn dmarc_note(domain: &str, address: &str) -> String {
    let domain = dkim::domain_name(domain);
    let (dmarc_name, dmarc_value) = dkim::dmarc_record(&domain, address);
    t_args("azmail-dkim-note-dmarc", &[("name", Arg::from(dmarc_name)), ("value", Arg::from(dmarc_value))])
}

/// "Check DNS"'s report as the Sending page shows it: one line for DKIM, DMARC and SPF each.
fn dkim_report_lines(report: &dkim::DnsReport) -> Vec<String> {
    let dkim = match &report.dkim {
        dkim::Published::Matches => t("azmail-dkim-published"),
        dkim::Published::Different(key) if key.is_empty() => t("azmail-dkim-revoked"),
        dkim::Published::Different(key) => {
            t_args("azmail-dkim-other-key", &[("key", Arg::from(key.as_str()))])
        }
        dkim::Published::Missing => t("azmail-dkim-missing"),
        dkim::Published::Unknown(why) => {
            t_args("azmail-dkim-unknown", &[("why", Arg::from(why.as_str()))])
        }
    };
    // the text of whoever runs the DNS server: a real record has about a hundred letters
    let shown = |record: &str| Arg::from(azul_pim::shortened::shortened(record, 300));
    let dmarc = match &report.dmarc {
        Some(record) => t_args("azmail-dkim-dmarc", &[("record", shown(record))]),
        None => t("azmail-dkim-no-dmarc"),
    };
    let spf = match &report.spf {
        Some(record) if record.to_ascii_lowercase().contains("-all") => {
            t_args("azmail-dkim-spf-hard", &[("record", shown(record))])
        }
        Some(record) => t_args("azmail-dkim-spf", &[("record", shown(record))]),
        None => t("azmail-dkim-no-spf"),
    };
    // What the world sees is asked of public servers, and the window says of which.
    let asked = t_args("azmail-dkim-asked", &[("servers", Arg::from(dkim::asked_servers().join(", ")))]);
    vec![dkim, dmarc, spf, asked]
}

/// "Create key": a new RSA key on a thread ([`dkim_key_made`] takes it).
extern "C" fn on_dkim_create(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, |s, app| {
        let Some(editor) = s.editor.as_mut() else {
            return Update::DoNothing;
        };
        if editor.dkim_busy {
            return Update::DoNothing;
        }
        editor.dkim_busy = true;
        editor.error.clear();
        crate::spawn_io(&mut info, app, IoJob::DkimKey);
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// "Check DNS": the DKIM, DMARC and SPF records on a thread ([`dkim_checked`] shows them).
extern "C" fn on_dkim_check(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, |s, app| {
        let Some(editor) = s.editor.as_mut() else {
            return Update::DoNothing;
        };
        if editor.dkim_busy {
            return Update::DoNothing;
        }
        let settings = match editor.sending_settings() {
            Ok(settings) => settings,
            Err(e) => {
                editor.error = e;
                return Update::RefreshDom;
            }
        };
        let Some(dkim) = settings.dkim else {
            return Update::DoNothing;
        };
        editor.dkim_busy = true;
        editor.dkim_report.clear();
        crate::spawn_io(
            &mut info,
            app,
            IoJob::DkimCheck {
                selector: dkim.selector,
                domain: dkim.domain,
                public_key: dkim.public_key,
            },
        );
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// Step 4: what Finish does.
fn finish_summary(editor: &AccountEditor) -> Dom {
    let f = &editor.form;
    let d = &editor.drawn;
    let server = if f.azlin && f.drive_at == DriveAt::Servers {
        t("azmail-space-summary")
    } else if f.azlin {
        let token = if f.token_url.trim().is_empty() {
            f.token_default.trim()
        } else {
            f.token_url.trim()
        };
        t_args(
            "azmail-acct-azlin-drive-at",
            &[("drive", Arg::from(f.drive_id.trim())), ("server", Arg::from(token))],
        )
    } else if f.imap_host.trim().is_empty() {
        d.imap_host.clone()
    } else {
        f.imap_host.trim().to_string()
    };
    let sending = editor
        .sending_settings()
        .map(|settings| crate::sending::describe(&settings))
        .unwrap_or_default();
    let line = |text: String| Dom::create_span_with_text(text).with_css("margin-top: 6px;");
    Dom::create_div()
        .with_css("display: flex; flex-direction: column;")
        .with_child(line(t_args(
            "azmail-acct-summary-account",
            &[("address", Arg::from(f.email.trim()))],
        )))
        .with_child(line(t_args(
            "azmail-acct-summary-incoming",
            &[("server", Arg::from(server))],
        )))
        .with_child(line(t_args(
            "azmail-acct-summary-sending",
            &[("how", Arg::from(sending))],
        )))
}

// ==== Callbacks ====

extern "C" fn on_signature(mut data: RefAny, _info: CallbackInfo, state: TextAreaState) -> OnTextInputReturn {
    let text = state.get_text().as_str().to_string();
    let _ = with_app(&mut data, |s, _| {
        if let Some(editor) = s.editor.as_mut() {
            editor.sending.signature = text;
        }
    });
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}

extern "C" fn on_field(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let target = data
        .downcast_ref::<FieldRef>()
        .map(|r| (r.app.clone(), r.field));
    if let Some((mut app, field)) = target {
        let text = state.get_text().as_str().to_string();
        if let Some(mut s) = app.downcast_mut::<MailApp>() {
            if let Some(editor) = s.editor.as_mut() {
                let f = &mut editor.form;
                match field {
                    Field::Name => f.name = text,
                    Field::Email => f.email = text,
                    Field::Secret => editor.secret = Secret::new(text),
                    Field::Username => f.username = text,
                    Field::ImapHost => f.imap_host = text,
                    Field::ImapPort => f.imap_port = text,
                    Field::JmapUrl => f.jmap_url = text,
                    Field::Folder => f.folder = text,
                    Field::SendHost => editor.sending.host = text,
                    Field::SendPort => editor.sending.port = text,
                    Field::DkimDomain => editor.sending.dkim_domain = text,
                    Field::DkimSelector => editor.sending.dkim_selector = text,
                    Field::RelayRegion => editor.sending.relay_region = text,
                    Field::RelayLogin => editor.sending.relay_login = text,
                    Field::RelayKey => editor.sending.relay_key = text,
                    Field::TokenUrl => f.token_url = text,
                    Field::DriveId => f.drive_id = text,
                }
            }
        }
    }
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}

/// "Send it there" or "Don't send" under [`hosts_question`].
extern "C" fn on_hosts_answer(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut app, hosts, answer)) = data
        .downcast_ref::<HostsRef>()
        .map(|r| (r.app.clone(), r.hosts.clone(), r.answer))
    else {
        return Update::DoNothing;
    };
    let Some(mut s) = app.downcast_mut::<MailApp>() else {
        return Update::DoNothing;
    };
    let Some(editor) = s.editor.as_mut() else {
        return Update::DoNothing;
    };
    editor.answer_hosts(hosts, answer);
    Update::RefreshDom
}

/// Leaving the address field redraws the page when the address changed what the empty fields
/// stand for (the provider's servers and note).
extern "C" fn on_email_done(mut data: RefAny, mut info: CallbackInfo, _state: TextInputState) -> Update {
    let Some(mut app) = data.downcast_ref::<FieldRef>().map(|r| r.app.clone()) else {
        return Update::DoNothing;
    };
    // The window's own handle, for the job below: cloned before the app is borrowed.
    let handle = app.clone();
    let Some(mut s) = app.downcast_mut::<MailApp>() else {
        return Update::DoNothing;
    };
    let Some(editor) = s.editor.as_mut() else {
        return Update::DoNothing;
    };
    // The servers of an address nobody has told us: asked for once, on a thread (documents and DNS).
    let email = editor.form.email.trim().to_string();
    let ask = !editor.form.azlin
        && account::is_email(&email)
        && !email.eq_ignore_ascii_case(&editor.discovery_asked)
        && account::provider_for(&email).is_none();
    if ask {
        editor.discovery_asked.clone_from(&email);
        let job = IoJob::Discover {
            email,
            isp_database: s.isp_database,
        };
        crate::spawn_io(&mut info, handle, job);
    }
    let Some(editor) = s.editor.as_mut() else {
        return Update::DoNothing;
    };
    let now = editor.form.defaults();
    if now == editor.drawn {
        return Update::DoNothing;
    }
    editor.drawn = now;
    Update::RefreshDom
}

/// Discovery came back (on the UI thread): its servers are the defaults of the form while it has that address.
pub(crate) fn discovered(s: &mut MailApp, email: &str, found: Option<azmail_core::autoconfig::Found>) {
    let Some(editor) = s.editor.as_mut() else {
        return;
    };
    let Some(found) = found else {
        editor.not_found = email.to_string();
        return;
    };
    if editor.form.email.trim().eq_ignore_ascii_case(email) {
        println!("AZMAIL_DISCOVERED {} {:?} {:?}", found.imap.host, found.source, found.preferred());
        // The account type the domain offers, unless the person chose one: JMAP before IMAP before POP3.
        if !editor.kind_chosen && !editor.editing && !editor.form.azlin {
            if let Some(preferred) = found.preferred() {
                editor.form.incoming = preferred;
            }
        }
        editor.form.set_discovered(email, found);
        editor.drawn = editor.form.defaults();
    }
}

fn set_flag(data: &mut RefAny, checked: Option<bool>) -> Update {
    let Some((mut app, flag)) = data
        .downcast_ref::<FlagRef>()
        .map(|r| (r.app.clone(), r.flag))
    else {
        return Update::DoNothing;
    };
    let Some(mut s) = app.downcast_mut::<MailApp>() else {
        return Update::DoNothing;
    };
    let Some(editor) = s.editor.as_mut() else {
        return Update::DoNothing;
    };
    let value = match flag {
        Flag::Plain => &mut editor.form.plain,
        Flag::Xoauth2 => &mut editor.form.xoauth2,
        Flag::Pop3Delete => &mut editor.form.pop3_delete,
        Flag::StartTls => &mut editor.sending.starttls,
        Flag::Dkim => &mut editor.sending.dkim,
    };
    *value = checked.unwrap_or(!*value);
    editor.error.clear();
    Update::RefreshDom
}

extern "C" fn on_flag(mut data: RefAny, _info: CallbackInfo, state: CheckBoxState) -> Update {
    set_flag(&mut data, Some(state.checked))
}

extern "C" fn on_flag_label(mut data: RefAny, _info: CallbackInfo) -> Update {
    set_flag(&mut data, None)
}

/// The wizard's account type: an IMAP server (0), a POP3 server (1), a JMAP server (2) or an Azlin drive (3).
extern "C" fn on_kind(mut data: RefAny, _info: CallbackInfo, state: SegmentedState) -> Update {
    with_app(&mut data, |s, _| {
        if let Some(editor) = s.editor.as_mut() {
            let before = editor.form.incoming;
            editor.kind_chosen = true;
            editor.form.azlin = state.selected_index == 3;
            editor.form.incoming = match state.selected_index {
                1 => Incoming::Pop3,
                2 => Incoming::Jmap,
                _ => Incoming::Imap,
            };
            if editor.form.incoming != before {
                // The server typed for one protocol is no server for another: the new one's defaults stand.
                editor.form.imap_host.clear();
                editor.form.imap_port.clear();
                editor.drawn = editor.form.defaults();
            }
            editor.error.clear();
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// "Create drive": a drive at the token server, on a thread ([`drive_created`] takes
/// it). The token server is the typed one, else the one this run was told - in a TEST build; a
/// shipped build makes the drive at the live token server, whatever is typed (the drive is then
/// refreshed there and nowhere else: [`azlin::Endpoints::token_url_for`]).
extern "C" fn on_create_drive(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, |s, app| {
        let endpoints = s.endpoints.clone();
        let Some(editor) = s.editor.as_mut() else {
            return Update::DoNothing;
        };
        if editor.azlin_busy {
            return Update::DoNothing;
        }
        let url = endpoints
            .token_url_for(editor.form.token_url.trim())
            .unwrap_or_default();
        if url.is_empty() {
            editor.error = form_error(&account::FormError::NoTokenServer);
            return Update::RefreshDom;
        }
        if let Err(e) = azlin::check_token_url(&url) {
            editor.error = e.to_string();
            return Update::RefreshDom;
        }
        editor.azlin_busy = true;
        editor.error.clear();
        crate::spawn_io(
            &mut info,
            app,
            IoJob::CreateDrive {
                token_url: url,
                name: String::from("AzMail"),
                root: s.root.clone(),
                keyring: s.keyrings.user(),
            },
        );
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// "Create drive" is answered: the drive's id goes into its field, and its session (the
/// first credentials, the drive token) is the account's secret once Finish saves it.
/// What the account page says of a drive "Create drive" made: that Finish adds it, and
/// - "we always encrypt" - its recovery code, shown this once.
pub(crate) fn new_drive_note(drive_id: &str, recovery_code: Option<&str>) -> String {
    match recovery_code {
        Some(code) => t_args(
            "azmail-acct-new-drive-encrypted",
            &[("drive", Arg::from(drive_id)), ("code", Arg::from(code))],
        ),
        None => t_args("azmail-acct-new-drive", &[("drive", Arg::from(drive_id))]),
    }
}

/// "Code written down": the recovery code the page shows is written down, so the marker that said it
/// might not have been shown goes (X-DELTA-SYNC4-15).
extern "C" fn on_code_saved(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, |s, app| {
        let root = s.root.clone();
        let Some(editor) = s.editor.as_mut() else {
            return Update::DoNothing;
        };
        editor.code_saved();
        if let Some(job) = editor.take_marker_job(&root) {
            crate::spawn_io(&mut info, app, job);
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// "Create drive" is answered: the job the answer starts, if any ([`editor_got_drive`]).
pub(crate) fn drive_created(
    s: &mut MailApp,
    result: Result<(azlin::AzlinSession, Option<String>), String>,
) -> Option<IoJob> {
    let root = s.root.clone();
    let editor = s.editor.as_mut()?;
    editor_got_drive(editor, result, &root)
}

/// What "Create drive"'s answer does to the editor: the drive, its session and - encrypted as
/// it was made - its recovery code, shown on the page. It never takes the marker of that code away
/// ([`AccountEditor::take_marker_job`]: only the user's "Code written down" does); the one job it
/// returns, when the page has a code, writes into the marker that the page showed it
/// (X-DELTA-APPS3-5), and the caller starts it - so what the receipt starts is this function's
/// return value and a test asserts it (X-DELTA-APPS3-10).
fn editor_got_drive(
    editor: &mut AccountEditor,
    result: Result<(azlin::AzlinSession, Option<String>), String>,
    root: &crate::store::DriveFolder,
) -> Option<IoJob> {
    editor.azlin_busy = false;
    match result {
        Ok((session, recovery)) => {
            println!(
                "AZMAIL_AZLIN_DRIVE_CREATED {}{}",
                session.drive_id,
                if recovery.is_some() { " encrypted" } else { "" }
            );
            editor.form.drive_id = session.drive_id.clone();
            editor.secret = Secret::new(String::new());
            editor.azlin_session = Some(Secret::new(session.to_secret()));
            editor.azlin_recovery = recovery.map(Secret::new);
            editor.azlin_code_saved = false;
            editor.azlin_marker_sent = false;
            editor.error.clear();
            editor
                .azlin_recovery
                .is_some()
                .then(|| IoJob::MarkCodeShown {
                    root: root.clone(),
                    drive_id: session.drive_id.clone(),
                })
        }
        Err(e) => {
            editor.error = t_args(
                "azmail-acct-no-drive",
                &[("why", Arg::from(l10n::t_label(&e)))],
            );
            None
        }
    }
}

extern "C" fn on_route(mut data: RefAny, _info: CallbackInfo, state: SegmentedState) -> Update {
    with_app(&mut data, |s, _| {
        if let Some(editor) = s.editor.as_mut() {
            editor.sending.choose_route(state.selected_index);
            editor.error.clear();
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

extern "C" fn on_wizard_event(mut data: RefAny, mut info: CallbackInfo, event: WizardEvent) -> Update {
    with_app(&mut data, |s, app| {
        let Some(step) = s.editor.as_ref().map(|e| e.step) else {
            return Update::DoNothing;
        };
        match event.kind {
            WizardEventKind::Back => {
                if let Some(editor) = s.editor.as_mut() {
                    editor.step = step.saturating_sub(1);
                    editor.error.clear();
                }
            }
            WizardEventKind::Next => {
                let checked = s
                    .editor
                    .as_ref()
                    .map(|editor| check_step(s, editor, step))
                    .unwrap_or(Ok(()));
                if let Some(editor) = s.editor.as_mut() {
                    match checked {
                        Ok(()) => {
                            editor.step = (step + 1).min(WIZARD_STEPS.len() - 1);
                            editor.error.clear();
                        }
                        Err(error) => editor.error = error,
                    }
                }
            }
            WizardEventKind::Step => {
                if let Some(editor) = s.editor.as_mut() {
                    if event.step < step {
                        editor.step = event.step;
                        editor.error.clear();
                    }
                }
            }
            WizardEventKind::Finish => save(s, &mut info, app),
            WizardEventKind::Cancel => {
                if s.editor.as_ref().is_some_and(|e| e.saving) {
                    return Update::DoNothing;
                }
                s.backstage = s.editor.take().and_then(|e| e.return_to);
            }
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

extern "C" fn on_settings_category(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    with_app(&mut data, |s, _| {
        if let Some(editor) = s.editor.as_mut() {
            editor.step = index;
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

extern "C" fn on_settings_save(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, |s, app| {
        save(s, &mut info, app);
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

#[cfg(test)]
mod tests {
    use super::{dkim_report_lines, dmarc_note, new_drive_note};
    use crate::dkim::{DnsReport, Published};

    #[test]
    fn the_dmarc_record_to_publish_is_on_the_page() {
        let _words = crate::l10n::in_english();
        let note = dmarc_note("example.org", "ada@example.org");
        assert!(note.contains("_dmarc.example.org"), "{note}");
        assert!(note.contains("v=DMARC1; p=none; rua=mailto:ada@example.org"), "{note}");
    }

    /// "We always encrypt": a drive AzMail made is encrypted as it was made, and its page shows
    /// the recovery code (shown once: it is stored nowhere).
    #[test]
    fn a_new_drives_note_shows_its_recovery_code_once() {
        let _words = crate::l10n::in_english();
        let code = "0123A-4567B-89CDE-FGHJK-MNPQRS";
        let note = new_drive_note("d_1", Some(code));
        assert!(note.contains(code), "{note}");
        assert!(note.contains("encrypted"), "{note}");
        assert!(!new_drive_note("d_1", None).contains("RECOVERY"));
    }

    #[test]
    fn the_dns_check_reads_as_one_line_per_record() {
        let _words = crate::l10n::in_english();
        let lines = dkim_report_lines(&DnsReport {
            dkim: Published::Matches,
            dmarc: Some(String::from("v=DMARC1; p=none")),
            spf: Some(String::from("v=spf1 mx -all")),
        });
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert!(lines[3].starts_with("DNS servers: "), "{lines:?}");
        assert!(lines[0].contains("found, with this key"), "{lines:?}");
        assert_eq!(lines[1], "DMARC: v=DMARC1; p=none");
        assert!(lines[2].starts_with("SPF (v=spf1 mx -all)"), "{lines:?}");
        assert!(
            lines[2].contains("~all"),
            "a hard -all is pointed out: {lines:?}"
        );
        let missing = dkim_report_lines(&DnsReport {
            dkim: Published::Missing,
            dmarc: None,
            spf: None,
        });
        assert!(missing[0].contains("not found"), "{missing:?}");
        assert!(missing[1].contains("no record"), "{missing:?}");
        assert!(missing[2].contains("no record"), "{missing:?}");
        let other = dkim_report_lines(&DnsReport {
            dkim: Published::Different(String::from("MIIBother")),
            dmarc: None,
            spf: Some(String::from("v=spf1 ~all")),
        });
        assert!(other[0].contains("MIIBother"), "{other:?}");
        assert!(!other[2].contains("-all"), "{other:?}");
        let offline = dkim_report_lines(&DnsReport {
            dkim: Published::Unknown(String::from("timed out")),
            dmarc: None,
            spf: None,
        });
        assert!(offline[0].contains("timed out"), "{offline:?}");
    }

    /// X-DELTA-SYNC4-15. The marker of a new drive's recovery code that may not have been shown stays
    /// when the page RECEIVES the code and goes when the user says they saved it. RED on the code
    /// before: the receipt of the code started the job that took the marker away.
    #[test]
    fn x_delta_sync4_15_the_marker_goes_when_the_user_saved_the_code_not_when_the_page_has_it() {
        use super::{editor_got_drive, AccountEditor};
        use crate::{
            account::AccountForm,
            pending_code::{self, Pending},
            send::SendSettings,
            testutil::{MailFolder, TempDir},
            IoJob,
        };
        let dir = TempDir::new("pending-lifecycle");
        let root = dir.folder();
        let mut editor =
            AccountEditor::create(AccountForm::default(), false, SendSettings::default());
        // "Create drive" wrote the marker before it published the recovery wrap, then answered.
        pending_code::note(&dir.0, "d_1").unwrap();
        let session = crate::azlin::AzlinSession::with_token("d_1", "dt_token");
        let code = String::from("0123A-4567B-89CDE-FGHJK-MNPQRS");
        let started = editor_got_drive(&mut editor, Ok((session, Some(code))), &root);
        // The page has the code. Nobody has written it down yet.
        assert!(
            editor.take_marker_job(&root).is_none(),
            "the receipt of the code takes nothing away"
        );
        // The ONE job the receipt starts says in the marker that the page showed the code; it never
        // takes the marker away (X-DELTA-APPS3-10: the old spawn of `ClearPendingCode` in the
        // receipt's handler was pinned by no test - what the receipt starts is this return value).
        let Some(IoJob::MarkCodeShown {
            root: marked,
            drive_id,
        }) = started
        else {
            panic!(
                "the receipt of the code starts the job that marks the code shown, and no other"
            );
        };
        pending_code::shown(&marked.path(), &drive_id).unwrap();
        assert_eq!(
            pending_code::read(&dir.0),
            Ok(Some(Pending {
                drive_id: String::from("d_1"),
                shown: true,
            })),
            "the marker stays, and now says the page showed the code"
        );
        // The window is closed here, or the app is killed: the marker is what the next start finds.
        // The user says they saved it: the one job that takes the marker away.
        editor.code_saved();
        let Some(IoJob::ClearPendingCode { root: cleared }) = editor.take_marker_job(&root) else {
            panic!("the user's confirmation starts the job");
        };
        assert_eq!(cleared, root);
        pending_code::clear(&cleared.path()).unwrap();
        assert_eq!(pending_code::read(&dir.0), Ok(None));
        assert!(editor.take_marker_job(&root).is_none(), "once");
    }

    /// A drive made without a code (a build without the encryption) has nothing to confirm.
    #[test]
    fn x_delta_sync4_15_a_drive_without_a_code_has_nothing_to_confirm() {
        use super::{editor_got_drive, AccountEditor};
        use crate::{
            account::AccountForm,
            send::SendSettings,
            testutil::{MailFolder, TempDir},
        };
        let dir = TempDir::new("pending-no-code");
        let root = dir.folder();
        let mut editor =
            AccountEditor::create(AccountForm::default(), false, SendSettings::default());
        let session = crate::azlin::AzlinSession::with_token("d_2", "dt_token");
        let started = editor_got_drive(&mut editor, Ok((session, None)), &root);
        assert!(started.is_none(), "no code on the page: no marker to write");
        editor.code_saved();
        assert!(editor.take_marker_job(&root).is_none());
    }

    /// X-DELTA-APPS3-5. After 78c14d7ee the marker also survives a code the page SHOWED and a user who
    /// wrote it down and pressed Finish without the button, and the next start told that user the code
    /// "was never shown", that AzMail "was stopped" and that the drive "is empty: make a new drive" -
    /// all false, the last advice that points an account at an empty drive. The sentence is chosen by
    /// the marker's `shown`: each case is told what is true of it.
    #[test]
    fn x_delta_apps3_5_the_start_says_what_is_true_of_a_code_that_was_shown_and_of_one_that_never_was(
    ) {
        use crate::{
            pending_code,
            testutil::{MailFolder, TempDir},
        };
        let _words = crate::l10n::in_english();
        let dir = TempDir::new("pending-notice");
        let root = dir.folder();
        // The page never had the code (the app was stopped before it could).
        pending_code::note(&dir.0, "d_1").unwrap();
        let never = crate::pending_code_notice(&root).expect("a marker is a notice");
        assert!(
            never.contains("never shown") && never.contains("Create another drive"),
            "{never}"
        );
        assert!(
            crate::pending_code_notice(&root).is_none(),
            "said once: the marker went"
        );
        // The page showed it and nobody confirmed it.
        pending_code::note(&dir.0, "d_2").unwrap();
        pending_code::shown(&dir.0, "d_2").unwrap();
        let shown = crate::pending_code_notice(&root).expect("a marker is a notice");
        assert!(
            shown.contains("d_2") && shown.contains("was shown"),
            "{shown}"
        );
        for lie in ["never shown", "Create another drive", "is empty", "was closed"] {
            assert!(
                !shown.contains(lie),
                "{lie:?} is false of a code that was shown: {shown}"
            );
        }
    }
}

#[cfg(test)]
#[path = "ui_account_relay_test.rs"]
mod ui_account_relay_test;

#[cfg(test)]
#[path = "ui_account_hosts_test.rs"]
mod ui_account_hosts_test;
