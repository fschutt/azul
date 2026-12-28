//! End-to-end encryption on the screen: the bar above a message, the documents of an encrypted message, the
//! two switches of a message window, and File > Info > Encryption with the own keys and the contacts'.
//!
//! What the bar says is drawn here, above the sender line and outside the paper of the message, from what
//! the Thread found out ([`crate::crypt`]). No text of a message is in it but an address.

use std::sync::{Arc, Mutex, PoisonError};

use azmail_crypt::{
    display::{Bar, Lock, Quote, Remote, Seal as Signed},
    engine::{Cert, Validity},
    keybook::{Held, Offer},
    read::Closed,
    Error, Fingerprint, SecretText,
};
use azul::{
    callbacks::{ButtonOnClickCallbackType, ResumeCallbackType, TextInputOnTextInputCallbackType},
    dialog::FileDialog,
    option::{OptionFileTypeList, OptionString},
    prelude::*,
    str::String as AzString,
    widgets::{AlertKind, Button, ButtonType, InfoBar, OnTextInputReturn, TextInput, TextInputState, TextInputValid},
};
use azul_appkit::{
    backstage::{note, page as backstage_page, section},
    l10n::{label, t, t_args, Arg},
    share::CopyAnswer,
};

use crate::{
    account::Secret,
    compose::{self, ComposeFields, ComposeKind, SendDoubt},
    crypt::{self, Desk, KeyDone, KeyWork, Known, Missing, Named, Opening, Seal},
    ids, message, spawn_io, ui_backstage, ui_compose, ui_main,
    ui_share::Handed,
    with_app, IoDone, IoJob, MailApp, OpenMessage,
};

// ==== Threads ====

/// What the Thread is asked for.
#[derive(Clone)]
pub(crate) enum Job {
    Open(Opening),
    Keys { address: String, work: KeyWork },
}

/// What the Thread answers. The answer holds secrets that cannot be copied, so it is handed over once.
pub(crate) enum Answer {
    Opened(crypt::Opened),
    Keys { done: Result<KeyDone, Error>, known: Known },
}

/// An answer on its way to the window.
#[derive(Clone)]
pub(crate) struct Parcel(Arc<Mutex<Option<Answer>>>);

/// The Thread's part (blocking).
pub(crate) fn run(desk: &Desk, job: &Job) -> Parcel {
    let now = crate::now_unix();
    let answer = match job {
        Job::Open(asked) => Answer::Opened(crypt::open(desk, asked, now)),
        Job::Keys { address, work } => {
            let (done, known) = crypt::work(desk, address, work, now, &mut Web);
            Answer::Keys { done, known }
        }
    };
    Parcel(Arc::new(Mutex::new(Some(answer))))
}

/// The answer is there.
pub(crate) fn answered(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, account_id: &str, parcel: &Parcel) {
    let Some(answer) = parcel.0.lock().unwrap_or_else(PoisonError::into_inner).take() else {
        return;
    };
    match answer {
        Answer::Opened(mut opened) => {
            let offer = opened.offer;
            let shown = crypt::is_shown(s, account_id, &opened.path);
            if shown {
                // What the usual pane was loading for this message is of no use, or not allowed any more.
                ui_main::stop_pictures(s, info);
            }
            crypt::opened(s, account_id, &mut opened);
            if shown {
                // what stands inside is looked at like any mail
                crate::ui_fraud::look_again(s);
                ui_main::show_own_pictures(s, info, &app);
            }
            if offer == Some(Offer::Changed) {
                println!("AZMAIL_CRYPT_KEY_CHANGED {account_id}");
            }
            println!("AZMAIL_CRYPT_OPENED {account_id}");
            if let Some(kind) = shown.then(|| s.crypt.then.take()).flatten() {
                ui_compose::open_compose(s, info, app, kind);
            }
        }
        Answer::Keys { done, known } => {
            s.crypt.learn(account_id, known);
            finished(s, account_id, done);
        }
    }
}

pub(crate) fn desk(s: &MailApp, account_id: &str) -> Desk {
    Desk { root: s.root.clone(), account_id: account_id.to_string(), ring: s.keyrings.user() }
}

/// The HTTPS client of the key directories: no redirect, no cookies, at most the bytes asked for.
struct Web;

impl azmail_crypt::wkd::Fetch for Web {
    fn get(&mut self, url: &azmail_crypt::wkd::Url, limit: usize) -> azmail_crypt::wkd::Answer {
        use azmail_crypt::wkd::Answer as Got;
        use azul::{
            error::{HttpError, ResultHttpResponseHttpError},
            http::{HttpMethod, HttpRequestConfig},
        };
        let mut config = HttpRequestConfig::create().with_timeout(20).with_max_size(limit as u64).with_user_agent(crate::USER_AGENT);
        config.follow_redirects = false;
        match config.http_request_blocking(HttpMethod::Get, url.text(), azul::vec::U8Vec::from_vec(Vec::new()), "") {
            ResultHttpResponseHttpError::Ok(response) => {
                let location =
                    response.headers.as_ref().iter().find(|h| h.name.as_str().eq_ignore_ascii_case("location")).map(|h| h.value.as_str().to_string());
                Got::Response { status: response.status_code, location, body: response.body.as_ref().to_vec() }
            }
            // The system does not say whether a name is missing or its server is silent. Both places are the domain's
            // own, over a checked certificate, so asking the second one gives nobody else a say.
            ResultHttpResponseHttpError::Err(HttpError::DnsFailed(_)) => Got::NoSuchName,
            ResultHttpResponseHttpError::Err(HttpError::HttpStatus(status)) => {
                Got::Response { status: status.status_code, location: None, body: Vec::new() }
            }
            ResultHttpResponseHttpError::Err(_) => Got::Failed,
        }
    }
}

// ==== the message pane ====

/// The person opened a message: when it is signed or encrypted, or brings a key, a Thread reads it. This is
/// called for a click, a tap or a key, never for a message the list scrolls past.
pub(crate) fn open_message(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny) {
    crate::ui_contacts::read_once(s, info, app.clone());
    // What was asked for the message before is not done with this one.
    s.crypt.then = None;
    let Some(account) = s.current_account().map(|a| (a.id.clone(), a.email.clone())) else {
        return;
    };
    s.crypt.downloading = s.open.as_ref().filter(|open| open.fetching).map(|open| open.entry.path.clone());
    let Some(open) = s.open.as_ref().filter(|open| !open.fetching && open.view.is_some()) else {
        return;
    };
    let (folder, path) = (open.folder.clone(), open.entry.path.clone());
    let Some(raw) = s.message_store(&folder).and_then(|store| store.get(&path).ok()) else {
        return;
    };
    if !crypt::wants_opening(&raw) {
        return;
    }
    let view = open.view.as_ref();
    let from = view.map(|v| v.from.clone()).unwrap_or_default();
    let sent = view.and_then(|v| chrono::DateTime::parse_from_rfc3339(&v.date).ok()).map_or(0, |d| d.timestamp());
    let role = crate::folders::Role::of_key(&folder);
    let own = compose::bare_address(&from).is_some_and(|from| compose::same_address(&from, &account.1));
    let learn = !own && teaches(role, view.and_then(|v| v.doubt.as_ref()), open.entry.vouch.as_ref());
    if let Some(open) = s.open.as_mut() {
        open.crypt = crypt::closed(&raw, true);
    }
    let job = Job::Open(Opening { path, raw: Arc::new(raw), from, sent, learn });
    spawn_io(info, app, IoJob::Crypt { desk: desk(s, &account.0), job });
}

/// Whether a stranger's mail may bring a key: not from a folder of junk or of the own mail, not when programs read its
/// sender differently, and not when the domain it names says that it is false.
fn teaches(role: crate::folders::Role, doubt: Option<&message::Doubt>, vouch: Option<&crate::vouch::Vouch>) -> bool {
    use crate::folders::Role;
    !matches!(role, Role::Spam | Role::Trash | Role::Sent | Role::Drafts)
        && !matches!(doubt, Some(message::Doubt::Sender(_) | message::Doubt::Unquoted(_)))
        && !matches!(vouch, Some(crate::vouch::Vouch::Denied(_)))
}

/// The message in the pane was downloaded: it is opened when the person had opened it.
pub(crate) fn downloaded(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny) {
    if s.crypt.downloading.take().is_some_and(|path| s.open.as_ref().is_some_and(|open| open.entry.path == path)) {
        open_message(s, info, app);
    } else {
        peek_message(s);
    }
}

/// A message the list scrolled to: it says that it is encrypted and stays closed until it is tapped.
pub(crate) fn peek_message(s: &mut MailApp) {
    let raw = s.open.as_ref().filter(|open| open.view.is_some()).and_then(|open| s.message_store(&open.folder)?.get(&open.entry.path).ok());
    if let (Some(raw), Some(open)) = (raw, s.open.as_mut()) {
        open.crypt = crypt::closed(&raw, false).filter(|shown| !shown.rules.keep_text);
    }
}

/// Whether anything of the open message may be loaded from the net. Nothing of an encrypted one ever is.
pub(crate) fn may_fetch(open: &OpenMessage) -> bool {
    open.crypt.as_ref().is_none_or(|shown| shown.rules.remote == Remote::Usual)
}

/// What happens when the person answers, forwards or edits the open message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Hold {
    /// The window opens now.
    Go,
    /// The message has to be opened first.
    Open,
    /// It stays closed, and why. A draft or a mail of the Outbox that cannot be read must not open as an empty one:
    /// saving or sending that would replace it, here and on the server.
    Closed(String),
}

/// Whether an answer or a forward may bring anything of what stands inside the open message.
pub(crate) fn may_quote(shown: Option<&crypt::Shown>, kind: ComposeKind) -> bool {
    matches!(kind, ComposeKind::Draft | ComposeKind::Again) || shown.is_none_or(|shown| shown.rules.quote == Quote::All)
}

/// The address lines of the open message that do not count for the message window. Whoever sends an encrypted message on,
/// or files a draft back with a line of his own, writes them outside of the encryption; and of a message that may not be
/// quoted none counts.
fn lines_not_taken(shown: Option<&crypt::Shown>, kind: ComposeKind) -> Vec<&'static str> {
    if may_quote(shown, kind) { shown.map(|shown| shown.only_outside.clone()).unwrap_or_default() } else { vec!["reply-to", "to", "cc", "bcc"] }
}

/// The open message as a message window starts from it, without the lines that do not count: an answer goes to the sender
/// then. When nothing of it may be quoted, its subject is the one `outside`, which everybody could read on the way: the
/// real one can be of a text that somebody sent on without being able to read it.
pub(crate) fn to_answer(view: &message::MessageView, outside: &str, shown: Option<&crypt::Shown>, kind: ComposeKind) -> message::MessageView {
    let mut view = view.clone();
    if !may_quote(shown, kind) {
        view.subject = outside.to_string();
        view.attachments.clear();
    }
    for line in lines_not_taken(shown, kind) {
        match line {
            "reply-to" => view.reply_to.clear(),
            "to" => view.to.clear(),
            "cc" => view.cc.clear(),
            _ => view.bcc.clear(),
        }
    }
    view
}

/// Whom the message window for `kind` would have, had [`to_answer`] taken every line. `me` is the person's own address.
fn left_out(view: &message::MessageView, shown: Option<&crypt::Shown>, kind: ComposeKind, me: &str) -> Vec<String> {
    let is_mine = compose::bare_address(&view.from).is_some_and(|from| compose::same_address(&from, me));
    let wanted: &[&str] = match kind {
        // An answer to an own message goes to its recipients.
        ComposeKind::Reply if is_mine => &["to"],
        ComposeKind::Reply => &["reply-to"],
        ComposeKind::ReplyAll => &["reply-to", "to", "cc"],
        ComposeKind::Draft | ComposeKind::Again => &["to", "cc", "bcc"],
        _ => &[],
    };
    let mut out: Vec<String> = Vec::new();
    for line in lines_not_taken(shown, kind).into_iter().filter(|line| wanted.contains(line)) {
        let text = match line {
            "reply-to" => &view.reply_to,
            "to" => &view.to,
            "cc" => &view.cc,
            _ => &view.bcc,
        };
        for address in compose::split_addresses(text).iter().filter_map(|entry| compose::bare_address(entry)) {
            let is_there = compose::same_address(&address, me) || compose::same_address(&address, &view.from);
            if !is_there && !out.iter().any(|a| compose::same_address(a, &address)) {
                out.push(address);
            }
        }
    }
    out
}

/// Whether the message window for `kind` opens over an encrypted message in this state.
#[must_use]
pub(crate) fn hold(shown: &crypt::Shown, kind: ComposeKind) -> Hold {
    if kind == ComposeKind::New || shown.rules.keep_text {
        return Hold::Go;
    }
    // Being opened, or only scrolled past so far.
    if shown.busy || (shown.bar.is_none() && shown.parts.is_empty()) {
        return Hold::Open;
    }
    if !matches!(kind, ComposeKind::Draft | ComposeKind::Again) {
        return Hold::Go;
    }
    match shown.bar.as_ref().map(|bar| &bar.lock) {
        Some(Lock::Closed(why)) => Hold::Closed(closed_text(why)),
        // Not the whole message, or not one text: what the window would show is less than what is there.
        _ if shown.parts.is_empty() || shown.rules.quote == Quote::Nothing => Hold::Closed(error_text(&Error::Refused("draft-parts"))),
        _ => Hold::Go,
    }
}

/// Whether the message window for `kind` does not open now: the open message is opened first and the window comes with
/// its text, or it stays closed and the notice says why.
pub(crate) fn waits(s: &mut MailApp, info: &mut CallbackInfo, app: &RefAny, kind: ComposeKind) -> bool {
    let Some(shown) = s.open.as_ref().and_then(|open| open.crypt.as_ref()) else {
        return false;
    };
    let busy = shown.busy;
    match hold(shown, kind) {
        Hold::Go => false,
        Hold::Open => {
            if !busy {
                open_message(s, info, app.clone());
            }
            s.crypt.then = Some(kind);
            true
        }
        Hold::Closed(why) => {
            println!("AZMAIL_CRYPT_NOT_OPENED {}", kind.name());
            s.notice = why;
            true
        }
    }
}

/// How serious a line of the bar is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    Good,
    Plain,
    Warning,
    Danger,
}

/// A line of the bar: its icon, its text and how serious it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) icon: &'static str,
    pub(crate) text: String,
    pub(crate) tone: Tone,
}

/// The words of the bar, in the order they are shown: encryption, then the signature, then what warns. Green is only what
/// the person confirmed: a signature by a key whose fingerprint they compared, or by their own. The first key that
/// comes with a mail may be a stranger's who writes somebody else's address.
#[must_use]
pub(crate) fn lines(bar: &Bar) -> Vec<Line> {
    let line = |icon, text, tone| Line { icon, text, tone };
    let mut out = Vec::new();
    match &bar.lock {
        Lock::None => {}
        // No green: a stranger can encrypt to anybody.
        Lock::Encrypted => out.push(line("lock", t("azmail-crypt-encrypted"), Tone::Plain)),
        Lock::Partly => out.push(line("lock_open", t("azmail-crypt-partly-encrypted"), Tone::Warning)),
        Lock::Closed(why) => out.push(line("lock", closed_text(why), Tone::Danger)),
    }
    let named = |key: &str, address: &str| t_args(key, &[("name", Arg::from(address))]);
    match &bar.seal {
        Signed::None => {}
        Signed::Signed { address, verified: true } => out.push(line("verified", named("azmail-crypt-signed-verified", address), Tone::Good)),
        Signed::Signed { address, verified: false } => out.push(line("draw", named("azmail-crypt-signed", address), Tone::Plain)),
        Signed::KeyChanged { address, .. } => out.push(line("key", named("azmail-crypt-key-changed", address), Tone::Warning)),
        Signed::Other { address } => out.push(line("gpp_maybe", named("azmail-crypt-signed-by-other", address), Tone::Warning)),
        Signed::NotValid => out.push(line("gpp_bad", t("azmail-crypt-not-valid"), Tone::Danger)),
        Signed::UnknownKey(_) => out.push(line("key", t("azmail-crypt-unknown-key"), Tone::Plain)),
        Signed::Expired { address } => out.push(line("key", named("azmail-crypt-signer-expired", address), Tone::Warning)),
        Signed::Revoked { address } => out.push(line("key", named("azmail-crypt-signer-revoked", address), Tone::Danger)),
        Signed::Weak => out.push(line("draw", t("azmail-crypt-weak"), Tone::Warning)),
    }
    if bar.partly_signed {
        out.push(line("warning", t("azmail-crypt-partly-signed"), Tone::Warning));
    }
    if bar.other_sender {
        out.push(line("gpp_maybe", t("azmail-crypt-other-sender"), Tone::Danger));
    }
    out
}

/// Why an encrypted part is closed.
fn closed_text(why: &Closed) -> String {
    match why {
        Closed::NoKey(_) => t("azmail-crypt-key-missing"),
        Closed::Error(error) => error_text(error),
    }
}

/// What went wrong, for a person.
#[must_use]
pub(crate) fn error_text(error: &Error) -> String {
    match error {
        Error::KeyMissing => t("azmail-crypt-key-missing"),
        Error::WrongPassphrase => t("azmail-crypt-wrong-passphrase"),
        Error::Damaged => t("azmail-crypt-damaged"),
        Error::Refused("no-integrity" | "weak-cipher") => t("azmail-crypt-not-safe"),
        Error::Refused("key-too-weak" | "key-not-usable" | "no-self-signature") => t("azmail-crypt-key-not-usable"),
        Error::Refused("user-id") => t("azmail-crypt-key-other-address"),
        Error::Refused("own-key-incomplete") => t("azmail-crypt-own-incomplete"),
        Error::Refused("key-book-version" | "own-keys-version" | "own-key-version") => t("azmail-crypt-newer-files"),
        Error::Keyring(_) | Error::Refused("keyring-lost-the-entry") => t("azmail-crypt-no-keyring"),
        other => t_args("azmail-crypt-error", &[("why", Arg::from(other.code()))]),
    }
}

/// The bar above the open message; `None` when there is nothing to say.
pub(crate) fn bar_dom(open: &OpenMessage) -> Option<Dom> {
    let shown = open.crypt.as_ref()?;
    let mut said = match &shown.bar {
        Some(bar) => lines(bar),
        None if shown.rules.keep_text => return None,
        None if shown.busy => vec![Line { icon: "lock", text: t("azmail-crypt-opening"), tone: Tone::Plain }],
        None => vec![Line { icon: "lock", text: t("azmail-crypt-encrypted"), tone: Tone::Plain }],
    };
    if said.is_empty() {
        return None;
    }
    let mut column = Dom::create_div().with_css("display: flex; flex-direction: column; flex-shrink: 0;");
    for line in said.drain(..) {
        let kind = match line.tone {
            Tone::Good => AlertKind::Success,
            Tone::Plain => AlertKind::Info,
            Tone::Warning => AlertKind::Warning,
            Tone::Danger => AlertKind::Danger,
        };
        column.add_child(InfoBar::create(line.text).with_kind(kind).with_icon(line.icon).dom());
    }
    Some(column.with_id(ids::CRYPT_BAR))
}

/// The documents [`body`] shows. `None`: the usual pane shows the message.
pub(crate) fn documents(open: &OpenMessage) -> Option<&[crypt::Part]> {
    let shown = open.crypt.as_ref()?;
    (!shown.is_usual() && !(shown.parts.is_empty() && shown.rules.keep_text)).then_some(&shown.parts[..])
}

/// The documents of a message that the usual pane does not show: each on a paper of its own, with a line above
/// that says whether it was encrypted. `None`: the usual pane shows it.
pub(crate) fn body(s: &MailApp, open: &OpenMessage) -> Option<Dom> {
    let parts = documents(open)?;
    let mut column = Dom::create_div().with_css("display: flex; flex-direction: column; min-width: 0px;");
    let several = parts.len() > 1;
    for part in parts {
        if several {
            let text = match (part.encrypted, part.signed) {
                (true, true) => "azmail-crypt-part-both",
                (true, false) => "azmail-crypt-encrypted",
                (false, true) => "azmail-crypt-part-signed",
                (false, false) => "azmail-crypt-part-plain",
            };
            column.add_child(
                Dom::create_span_with_text(label(text))
                    .with_css("padding: 6px 14px 2px 14px; font-size: 0.75rem; font-weight: 700; color: system:secondary-text;"),
            );
        }
        let html = part.sanitized.as_ref().filter(|_| !s.plain_text);
        column.add_child(ui_main::document(s, html, &part.view.text));
    }
    Some(column)
}

// ==== the message window ====

/// The switches of a message window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Switches {
    pub(crate) sign: bool,
    pub(crate) encrypt: bool,
    /// It answers or forwards a message that was encrypted.
    pub(crate) from_encrypted: bool,
    /// Addresses of that message that were not taken over ([`left_out`]).
    pub(crate) left_out: Vec<String>,
}

/// The switches a message window starts with: an answer to an encrypted message and a draft that was
/// encrypted start encrypted.
pub(crate) fn start(s: &mut MailApp, account_id: &str, from: &str, kind: ComposeKind) -> Switches {
    let original = s.open.as_ref().and_then(|open| open.crypt.as_ref());
    let encrypted = kind != ComposeKind::New && original.is_some_and(|shown| shown.rules.answer_encrypted);
    let root = s.root.clone();
    let address = compose::bare_address(from).unwrap_or_default();
    let left_out = s.open.as_ref().and_then(|open| Some(left_out(open.view.as_ref()?, original, kind, &address))).unwrap_or_default();
    let has_key = s.crypt.known(&root, account_id).own_for(&address, crate::now_unix()).is_some();
    Switches { sign: encrypted && has_key, encrypt: encrypted, from_encrypted: encrypted, left_out }
}

/// The recipients of a message: To and Cc, then Bcc.
fn recipients(fields: &ComposeFields) -> (Vec<String>, Vec<String>) {
    let to_and_cc = [&fields.to, &fields.cc].into_iter().flat_map(|line| compose::split_addresses(line)).collect();
    (to_and_cc, compose::split_addresses(&fields.bcc))
}

/// Who of the recipients has no key, while Encrypt is on.
pub(crate) fn missing(known: &Known, fields: &ComposeFields, now: i64) -> Missing {
    let (to_and_cc, bcc) = recipients(fields);
    let (_, mut missing) = crypt::parties(known, &to_and_cc, now);
    let (_, more) = crypt::parties(known, &bcc, now);
    missing.nobody.extend(more.nobody);
    missing.changed.extend(more.changed);
    missing.unverified.extend(more.unverified);
    missing
}

/// How the message is sent, or what has to be asked first. `None`: as a mail always is (there is no own key).
pub(crate) fn order(
    s: &mut MailApp,
    account_id: &str,
    fields: &ComposeFields,
    switches: &Switches,
    accepted: &[SendDoubt],
    now: i64,
) -> Result<Option<Seal>, SendDoubt> {
    let (root, desk) = (s.root.clone(), desk(s, account_id));
    decide(s.crypt.known(&root, account_id), desk, fields, switches, accepted, now)
}

/// [`order`] with the keys at hand.
fn decide(
    known: &Known,
    desk: Desk,
    fields: &ComposeFields,
    switches: &Switches,
    accepted: &[SendDoubt],
    now: i64,
) -> Result<Option<Seal>, SendDoubt> {
    let asked = |doubt: SendDoubt| !accepted.contains(&doubt);
    let address = compose::bare_address(&fields.from).unwrap_or_default();
    let Some(own) = known.own_for(&address, now).map(|own| own.cert.clone()) else {
        return match (switches.encrypt || switches.sign, switches.from_encrypted) {
            (true, _) if asked(SendDoubt::NoOwnKey) => Err(SendDoubt::NoOwnKey),
            (false, true) if asked(SendDoubt::InClear) => Err(SendDoubt::InClear),
            _ => Ok(None),
        };
    };
    let (to_and_cc, bcc) = recipients(fields);
    let mut order = Seal { desk, sign: switches.sign, encrypt: false, own, address, to_and_cc: Vec::new(), bcc: Vec::new() };
    if !switches.encrypt {
        return if switches.from_encrypted && asked(SendDoubt::InClear) { Err(SendDoubt::InClear) } else { Ok(Some(order)) };
    }
    let (named, none) = crypt::parties(known, &to_and_cc, now);
    let (hidden, none_hidden) = crypt::parties(known, &bcc, now);
    if !none.changed.is_empty() || !none_hidden.changed.is_empty() {
        return Err(SendDoubt::KeyChanged);
    }
    if !none.nobody.is_empty() || !none_hidden.nobody.is_empty() {
        // Unencrypted only after this very question was answered.
        return if asked(SendDoubt::NoKey) { Err(SendDoubt::NoKey) } else { Ok(Some(order)) };
    }
    (order.encrypt, order.to_and_cc, order.bcc) = (true, named, hidden);
    Ok(Some(order))
}

/// The own key a message is kept under while Encrypt is on. A message that is meant to be encrypted and cannot
/// be kept encrypted is not written anywhere.
pub(crate) enum Keep {
    Plain,
    Sealed(Box<Cert>),
    Nowhere,
}

/// How the draft and the crash copy of a message are kept.
pub(crate) fn keep(s: &mut MailApp, account_id: &str, from: &str, switches: &Switches) -> Keep {
    // With Encrypt switched off in an answer to an encrypted message its text is still in the window: until the person
    // has said at Send that it may go out in clear, it is not written in clear either.
    if !switches.encrypt && !switches.from_encrypted {
        return Keep::Plain;
    }
    let root = s.root.clone();
    let address = compose::bare_address(from).unwrap_or_default();
    match s.crypt.known(&root, account_id).own_for(&address, crate::now_unix()) {
        Some(own) => Keep::Sealed(Box::new(own.cert.clone())),
        None => Keep::Nowhere,
    }
}

impl Clone for Keep {
    fn clone(&self) -> Keep {
        match self {
            Keep::Plain => Keep::Plain,
            Keep::Sealed(cert) => Keep::Sealed(cert.clone()),
            Keep::Nowhere => Keep::Nowhere,
        }
    }
}

impl Keep {
    /// The bytes that may be written.
    ///
    /// # Errors
    ///
    /// When nothing may be written: the message is to be encrypted and there is no key for it.
    pub(crate) fn bytes(&self, message: Vec<u8>, now: i64) -> Result<Vec<u8>, Error> {
        match self {
            Keep::Plain => Ok(message),
            Keep::Sealed(own) => crypt::kept(own, &message, now),
            Keep::Nowhere => Err(Error::KeyMissing),
        }
    }
}

/// Under the ribbon: whom the window did not take over from an encrypted message and, while Encrypt is on, who has no key or
/// whose key changed.
pub(crate) fn compose_bar(
    s: &MailApp,
    account_id: &str,
    fields: &ComposeFields,
    switches: &Switches,
    find: (RefAny, ButtonOnClickCallbackType),
) -> Option<Dom> {
    let listed = |key: &str, who: &[String]| t_args(key, &[("who", Arg::from(who.join(", ")))]);
    let mut column = Dom::create_div().with_css("display: flex; flex-direction: column; flex-shrink: 0;");
    if !switches.left_out.is_empty() {
        column.add_child(InfoBar::create(listed("azmail-crypt-left-out", &switches.left_out)).with_kind(AlertKind::Info).with_icon("key").dom());
    }
    let known = s.crypt.seen(account_id).filter(|_| switches.encrypt);
    let Some(known) = known else {
        return (!switches.left_out.is_empty()).then(|| column.with_id(ids::COMPOSE_CRYPT_BAR));
    };
    let now = crate::now_unix();
    let address = compose::bare_address(&fields.from).unwrap_or_default();
    if known.own_for(&address, now).is_none() {
        column.add_child(InfoBar::create(label("azmail-crypt-no-own-key")).with_kind(AlertKind::Warning).with_icon("key").dom());
        return Some(column.with_id(ids::COMPOSE_CRYPT_BAR));
    }
    let missing = missing(known, fields, now);
    if missing.is_empty() && missing.unverified.is_empty() && switches.left_out.is_empty() {
        return None;
    }
    if !missing.changed.is_empty() {
        column.add_child(InfoBar::create(listed("azmail-crypt-changed-for", &missing.changed)).with_kind(AlertKind::Warning).with_icon("key").dom());
    }
    if !missing.nobody.is_empty() {
        column.add_child(
            InfoBar::create(listed("azmail-crypt-no-key-for", &missing.nobody))
                .with_kind(AlertKind::Warning)
                .with_icon("key_off")
                .with_action(label("azmail-crypt-find-keys"))
                .with_on_action(find.0, find.1)
                .dom(),
        );
    }
    if !missing.unverified.is_empty() {
        column.add_child(InfoBar::create(listed("azmail-crypt-unverified-for", &missing.unverified)).with_kind(AlertKind::Info).with_icon("key").dom());
    }
    Some(column.with_id(ids::COMPOSE_CRYPT_BAR))
}

/// Find Keys: the directories of the domains of the recipients without a key are asked.
pub(crate) fn find_keys(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, account_id: &str, fields: &ComposeFields) {
    let root = s.root.clone();
    let addresses = missing(s.crypt.known(&root, account_id), fields, crate::now_unix()).nobody;
    if addresses.is_empty() {
        return;
    }
    let address = compose::bare_address(&fields.from).unwrap_or_default();
    let job = Job::Keys { address, work: KeyWork::LookUp { addresses } };
    spawn_io(info, app, IoJob::Crypt { desk: desk(s, account_id), job });
}

/// The person takes the changed keys of these recipients: the answer to "The key of a recipient changed".
pub(crate) fn take_changed(s: &mut MailApp, info: &mut CallbackInfo, app: &RefAny, account_id: &str, fields: &ComposeFields) {
    let root = s.root.clone();
    let mut known = s.crypt.known(&root, account_id).clone();
    let address = compose::bare_address(&fields.from).unwrap_or_default();
    for changed in missing(&known, fields, crate::now_unix()).changed {
        let Some(seen) = known.book.contact(&changed).and_then(|contact| contact.changed.as_ref()).map(|held| held.cert.fingerprint.clone()) else {
            continue;
        };
        known.book.take_changed(&changed, &seen);
        let job = Job::Keys { address: address.clone(), work: KeyWork::Decide { address: changed, seen, take: true } };
        spawn_io(info, app.clone(), IoJob::Crypt { desk: desk(s, account_id), job });
    }
    // The window goes on with the answer at once; the Thread writes it down.
    s.crypt.learn(account_id, known);
}

// ==== File > Info > Encryption ====

/// A recovery file that was just made, on the screen until the person leaves it.
struct NewRecovery {
    key: Fingerprint,
    file: String,
    code: SecretText,
    /// It was handed to a phone's share sheet, which does not say whether the person kept it.
    shared: bool,
}

/// Where a file went that the person was to keep.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Went {
    /// It is written where the person chose.
    Saved,
    /// A phone's share sheet has it, which does not say whether the person kept it.
    Sheet,
    /// Nowhere: the person cancelled, or it failed.
    Nowhere,
}

impl NewRecovery {
    /// The key that has a recovery file now, when this answer of saving proves it: a dialog that was cancelled does not,
    /// and a share sheet that came up does not either.
    fn saved(&mut self, went: Went) -> Option<Fingerprint> {
        match went {
            Went::Saved => Some(self.key.clone()),
            Went::Sheet => {
                self.shared = true;
                None
            }
            Went::Nowhere => None,
        }
    }

    /// The person is done with it: with a share sheet their word is all there is.
    fn done(self) -> Option<Fingerprint> {
        self.shared.then_some(self.key)
    }
}

/// A key file and its passphrase.
type KeyFile = (Vec<u8>, Option<Arc<SecretText>>);

/// The page's state.
#[derive(Default)]
pub(crate) struct Page {
    pub(crate) account: String,
    pub(crate) busy: bool,
    pub(crate) notice: String,
    recovery: Option<NewRecovery>,
    /// The key file that is being imported, and its passphrase.
    importing: Option<KeyFile>,
    /// A key file that needs its passphrase, and what is typed.
    locked: Option<(Vec<u8>, Secret)>,
    /// A key file that names several addresses, and those that were not answered yet.
    choosing: Option<(Vec<u8>, Vec<Named>)>,
    /// A file with secret keys for the account's address, until the person said that they are theirs.
    is_it_mine: Option<(KeyFile, Vec<Named>)>,
    /// The question that is open.
    ask: Option<Act>,
}

/// What a button of the page does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Act {
    Create,
    Import,
    Unlock,
    Add(Named),
    AddAll,
    ImportMine,
    Recovery(Fingerprint),
    SaveRecovery,
    RecoveryDone,
    SavePublic(Fingerprint),
    Expiry(Fingerprint, bool),
    Revoke(Fingerprint),
    DeleteOwn(Fingerprint),
    Verify(String, Fingerprint),
    Unverify(String, Fingerprint),
    Take(String, Fingerprint),
    Keep(String, Fingerprint),
    Remove(String),
    Cancel,
}

impl Act {
    /// What is asked before it is done; `None`: it is done at once.
    fn question(&self) -> Option<&'static str> {
        match self {
            Act::Revoke(_) => Some("azmail-crypt-ask-revoke"),
            Act::DeleteOwn(_) => Some("azmail-crypt-ask-delete"),
            Act::Verify(..) => Some("azmail-crypt-ask-verify"),
            _ => None,
        }
    }

    /// The word on its button.
    fn word(&self) -> &'static str {
        match self {
            Act::Create => "azmail-crypt-create",
            Act::Import | Act::Unlock => "azmail-crypt-import",
            Act::Add(_) => "azmail-crypt-add",
            Act::AddAll => "azmail-crypt-add-all",
            Act::ImportMine => "azmail-crypt-import-mine",
            Act::Recovery(_) => "azmail-crypt-make-recovery",
            Act::SaveRecovery => "azmail-crypt-save-file",
            Act::RecoveryDone => "azmail-crypt-code-noted",
            Act::SavePublic(_) => "azmail-crypt-save-public",
            Act::Expiry(_, true) => "azmail-crypt-expire",
            Act::Expiry(_, false) => "azmail-crypt-never-expire",
            Act::Revoke(_) => "azmail-crypt-revoke",
            Act::DeleteOwn(_) | Act::Remove(_) => "azmail-crypt-delete",
            Act::Verify(..) => "azmail-crypt-verify",
            Act::Unverify(..) => "azmail-crypt-unverify",
            Act::Take(..) => "azmail-crypt-take",
            Act::Keep(..) => "azmail-crypt-keep",
            Act::Cancel => "kit-button-cancel",
        }
    }
}

/// Two years: how long a key lasts that is given an end.
const EXPIRY_SECS: i64 = 2 * 365 * 24 * 3600;
/// The largest key file that is read.
const KEY_FILE_MAX: usize = 8 * 1024 * 1024;

/// Opens the page for the account shown, else the first one.
pub(crate) fn open_page(s: &mut MailApp) {
    let account = s.current_account().or_else(|| s.accounts.first()).map(|a| a.id.clone()).unwrap_or_default();
    let root = s.root.clone();
    let _ = s.crypt.known(&root, &account);
    s.editor = None;
    s.backstage = Some(ui_backstage::PAGE_CRYPT);
    s.crypt.page = Page { account, ..Page::default() };
}

struct ActRef {
    app: RefAny,
    act: Act,
}

fn button(app: &RefAny, act: &Act, kind: ButtonType) -> Dom {
    Button::with_type(label(act.word()), kind)
        .with_on_click(RefAny::new(ActRef { app: app.clone(), act: act.clone() }), on_act as ButtonOnClickCallbackType)
        .dom()
        .with_css("flex-shrink: 0; margin: 4px 8px 4px 0px;")
}

fn buttons(app: &RefAny, acts: &[Act]) -> Dom {
    let mut row = Dom::create_div().with_css("display: flex; flex-direction: row; flex-wrap: wrap; align-items: center;");
    for act in acts {
        row.add_child(button(app, act, ButtonType::Secondary));
    }
    row
}

/// A question with its two buttons, where the button that asks it stands.
fn question(app: &RefAny, act: &Act) -> Dom {
    let text = act.question().unwrap_or_default();
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; padding: 4px 0px;")
        .with_child(Dom::create_span_with_text(label(text)).with_css("font-weight: 700; overflow-wrap: anywhere;"))
        .with_child(
            Dom::create_div()
                .with_css("display: flex; flex-direction: row; flex-wrap: wrap;")
                .with_child(button(app, act, ButtonType::Primary))
                .with_child(button(app, &Act::Cancel, ButtonType::Secondary)),
        )
        .with_id(ids::CRYPT_QUESTION)
}

fn day(secs: i64) -> String {
    message::short_date_in(&message::rfc3339_utc(secs), &chrono::Local).split(' ').next().unwrap_or_default().to_string()
}

fn line(text: &str, css: &str) -> Dom {
    Dom::create_span_with_text(text).with_css(format!("overflow-wrap: anywhere; {css}"))
}

/// A key's fingerprint, large enough to be compared digit by digit.
fn fingerprint(value: &Fingerprint) -> Dom {
    line(&value.groups(), "font-family: monospace; user-select: text; font-size: 0.875rem; padding: 2px 0px;")
}

fn block(id: AzString) -> Dom {
    Dom::create_div()
        .with_css("display: flex; flex-direction: column; padding: 10px 0px; max-width: 720px; border-bottom: 1px solid system:separator;")
        .with_id(id)
}

/// Until when a key is valid.
fn validity(cert: &Cert, now: i64) -> String {
    match cert.for_encryption(now) {
        Validity::Revoked => t("azmail-crypt-state-revoked"),
        Validity::Expired(at) => t_args("azmail-crypt-state-expired", &[("date", Arg::from(day(at)))]),
        _ => match cert.expires {
            Some(at) => t_args("azmail-crypt-state-until", &[("date", Arg::from(day(at)))]),
            None => t("azmail-crypt-state-valid"),
        },
    }
}

fn own_key(s: &MailApp, app: &RefAny, index: usize, own: &azmail_crypt::custody::OwnKey, now: i64) -> Dom {
    let fpr = &own.cert.fingerprint;
    let mut view = block(ids::crypt_own(index))
        .with_child(line(&own.address, "font-weight: 700;"))
        .with_child(fingerprint(fpr))
        .with_child(line(&validity(&own.cert, now), "font-size: 0.8125rem;"));
    if !own.saved {
        view.add_child(line(&t("azmail-crypt-no-recovery"), "font-size: 0.8125rem; color: system:secondary-text;"));
    }
    let asked = s.crypt.page.ask.as_ref().filter(|ask| matches!(ask, Act::Revoke(f) | Act::DeleteOwn(f) if f == fpr));
    match asked {
        Some(ask) => view.with_child(question(app, ask)),
        None => {
            let mut acts = vec![Act::Recovery(fpr.clone()), Act::SavePublic(fpr.clone())];
            if !own.cert.revoked {
                acts.push(Act::Expiry(fpr.clone(), own.cert.expires.is_none()));
                acts.push(Act::Revoke(fpr.clone()));
            }
            acts.push(Act::DeleteOwn(fpr.clone()));
            view.with_child(buttons(app, &acts))
        }
    }
}

fn state_of(held: &Held, now: i64) -> String {
    match held.cert.for_encryption(now) {
        Validity::Valid if held.verified.is_some() => t("azmail-crypt-state-verified"),
        Validity::Valid => t("azmail-crypt-state-first"),
        _ => validity(&held.cert, now),
    }
}

fn contact(s: &MailApp, app: &RefAny, index: usize, address: &str, contact: &azmail_crypt::keybook::Contact, now: i64) -> Dom {
    let mut view = block(ids::crypt_contact(index)).with_child(line(address, "font-weight: 700;"));
    let mut acts = Vec::new();
    if let Some(held) = &contact.key {
        view.add_child(fingerprint(&held.cert.fingerprint));
        view.add_child(line(&state_of(held, now), "font-size: 0.8125rem;"));
        let fpr = held.cert.fingerprint.clone();
        acts.push(if held.verified.is_some() { Act::Unverify(address.to_string(), fpr) } else { Act::Verify(address.to_string(), fpr) });
    }
    if let Some(changed) = &contact.changed {
        view.add_child(line(&t("azmail-crypt-changed-key"), "font-weight: 700; padding-top: 6px;"));
        view.add_child(fingerprint(&changed.cert.fingerprint));
        view.add_child(buttons(app, &[Act::Take(address.to_string(), changed.cert.fingerprint.clone()), Act::Keep(address.to_string(), changed.cert.fingerprint.clone())]));
    }
    if let Some(ask) = s.crypt.page.ask.as_ref().filter(|ask| matches!(ask, Act::Verify(a, _) if a == address)) {
        return view.with_child(question(app, ask));
    }
    acts.push(Act::Remove(address.to_string()));
    view.with_child(buttons(app, &acts))
}

/// The buttons under the own keys. Without a key in use a new one can be made, also beside a revoked or expired one, which
/// stays for the messages encrypted to it.
fn ways_to_a_key(known: &Known, email: &str, now: i64) -> &'static [Act] {
    if known.own_for(email, now).is_some() { &[Act::Import] } else { &[Act::Create, Act::Import] }
}

/// The most contacts the page lists.
const CONTACTS_SHOWN: usize = 200;

/// For which addresses the keys of a file are taken: each has its own button. All at once only when every key names one
/// address, as in a file of many contacts: a key that names several may name somebody whose key it is not.
fn choice(app: &RefAny, named: &[Named]) -> Dom {
    let mut view = block(ids::CRYPT_CHOICE).with_child(line(&t("azmail-crypt-choose"), "font-weight: 700;"));
    for one in named.iter().take(CONTACTS_SHOWN) {
        view.add_child(line(&one.address, "padding-top: 6px;"));
        view.add_child(fingerprint(&one.fingerprint));
        view.add_child(buttons(app, &[Act::Add(one.clone())]));
    }
    if named.len() > CONTACTS_SHOWN {
        view.add_child(note(&t_args("azmail-held-more", &[("count", Arg::from(named.len() - CONTACTS_SHOWN))])));
    }
    view.with_child(buttons(app, if one_address_each(named) { &[Act::AddAll, Act::Cancel] } else { &[Act::Cancel] }))
}

/// Whether no key is there for two addresses.
fn one_address_each(named: &[Named]) -> bool {
    let keys: std::collections::BTreeSet<String> = named.iter().map(|one| one.fingerprint.hex()).collect();
    keys.len() == named.len()
}

/// The page's content.
pub(crate) fn page(s: &MailApp, app: &RefAny) -> Dom {
    let (state, now) = (&s.crypt.page, crate::now_unix());
    let mut children = Vec::new();
    if let Some(account) = s.accounts.iter().find(|a| a.id == state.account) {
        children.push(note(&account.sender()));
    }
    if !state.notice.is_empty() {
        children.push(note(&state.notice));
    }
    if let Some(NewRecovery { code, .. }) = &state.recovery {
        children.push(
            block(ids::CRYPT_RECOVERY)
                .with_child(line(&t("azmail-crypt-code-title"), "font-weight: 700;"))
                .with_child(line(code.expose(), "font-family: monospace; user-select: text; font-size: 1rem; padding: 6px 0px;"))
                .with_child(line(&t("azmail-crypt-code-once"), "font-size: 0.8125rem;"))
                .with_child(buttons(app, &[Act::SaveRecovery, Act::RecoveryDone])),
        );
    }
    if let Some((_, typed)) = &state.locked {
        children.push(
            block(ids::CRYPT_PASSPHRASE)
                .with_child(line(&t("azmail-crypt-passphrase"), "font-weight: 700;"))
                .with_child(
                    TextInput::create_password()
                        .with_text(typed.expose())
                        .with_on_text_input(app.clone(), on_passphrase as TextInputOnTextInputCallbackType)
                        .dom()
                        .with_css("max-width: 420px;"),
                )
                .with_child(buttons(app, &[Act::Unlock, Act::Cancel])),
        );
    }
    if let Some((_, named)) = &state.choosing {
        children.push(choice(app, named));
    }
    if let Some((_, named)) = &state.is_it_mine {
        let who = named.first().map_or("", |one| one.address.as_str());
        let mut view = block(ids::CRYPT_CHOICE).with_child(line(&t_args("azmail-crypt-ask-mine", &[("who", Arg::from(who))]), "font-weight: 700;"));
        for one in named {
            view.add_child(fingerprint(&one.fingerprint));
        }
        children.push(view.with_child(buttons(app, &[Act::ImportMine, Act::Cancel])));
    }
    let Some(known) = s.crypt.seen(&state.account).filter(|_| !state.account.is_empty()) else {
        children.push(note("azmail-info-no-account"));
        return backstage_page("azmail-crypt-title", children);
    };
    if let Some(problem) = &known.problem {
        children.push(note(&error_text(problem)));
        return backstage_page("azmail-crypt-title", children);
    }
    children.push(section("azmail-crypt-own-keys"));
    for (index, own) in known.own.iter().enumerate() {
        children.push(own_key(s, app, index, own, now));
    }
    let email = s.accounts.iter().find(|a| a.id == state.account).map_or("", |a| a.email.as_str());
    children.push(buttons(app, ways_to_a_key(known, email, now)).with_id(ids::CRYPT_ADD));
    children.push(section("azmail-crypt-contacts"));
    let count = known.book.contacts().count();
    if count == 0 {
        children.push(note("azmail-crypt-no-contacts"));
    }
    // A changed key first: it waits for an answer.
    let mut contacts: Vec<_> = known.book.contacts().collect();
    contacts.sort_by_key(|(_, c)| c.changed.is_none());
    for (index, (address, one)) in contacts.into_iter().take(CONTACTS_SHOWN).enumerate() {
        children.push(contact(s, app, index, address, one, now));
    }
    if count > CONTACTS_SHOWN {
        children.push(note(&t_args("azmail-held-more", &[("count", Arg::from(count - CONTACTS_SHOWN))])));
    }
    backstage_page("azmail-crypt-title", children)
}

extern "C" fn on_passphrase(mut app: RefAny, _info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let typed = state.get_text().as_str().to_string();
    let _ = with_app(&mut app, |s, _| {
        if let Some((_, text)) = s.crypt.page.locked.as_mut() {
            *text = Secret::new(typed);
        }
    });
    OnTextInputReturn { update: Update::DoNothing, valid: TextInputValid::Yes }
}

extern "C" fn on_act(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, act)) = data.downcast_ref::<ActRef>().map(|r| (r.app.clone(), r.act.clone())) else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, app| {
        run_act(s, &mut info, &app, act);
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// A button of the page was pressed.
fn run_act(s: &mut MailApp, info: &mut CallbackInfo, app: &RefAny, act: Act) {
    if s.crypt.page.busy {
        return;
    }
    if act.question().is_some() && s.crypt.page.ask.as_ref() != Some(&act) {
        s.crypt.page.ask = Some(act);
        return;
    }
    s.crypt.page.ask = None;
    s.crypt.page.notice.clear();
    let now = crate::now_unix();
    let work = match act {
        Act::Create => {
            let Some(user_id) = s.accounts.iter().find(|a| a.id == s.crypt.page.account).map(crate::account::Account::sender) else {
                return;
            };
            KeyWork::Create { user_id }
        }
        Act::Import => {
            let _request = FileDialog::open_multiple_files(
                label("azmail-crypt-import"),
                OptionString::None,
                OptionFileTypeList::None,
                app.clone(),
                on_key_file as ResumeCallbackType,
            );
            return;
        }
        Act::Unlock => {
            let Some((file, typed)) = s.crypt.page.locked.take() else {
                return;
            };
            KeyWork::Import { file, passphrase: Some(Arc::new(SecretText::new(typed.expose().to_string()))), mine: false }
        }
        Act::ImportMine => {
            let Some(((file, passphrase), _)) = s.crypt.page.is_it_mine.take() else {
                return;
            };
            KeyWork::Import { file, passphrase, mine: true }
        }
        Act::Add(one) => {
            let Some((file, rest)) = s.crypt.page.choosing.as_mut() else {
                return;
            };
            rest.retain(|named| *named != one);
            let (file, done) = (file.clone(), rest.is_empty());
            if done {
                s.crypt.page.choosing = None;
            }
            KeyWork::Add { file, chosen: vec![one] }
        }
        Act::AddAll => {
            let Some((file, chosen)) = s.crypt.page.choosing.take() else {
                return;
            };
            KeyWork::Add { file, chosen }
        }
        Act::Recovery(fpr) => KeyWork::Recovery(fpr),
        Act::SaveRecovery => {
            let Some((of, bytes)) = s.crypt.page.recovery.as_ref().map(|made| (made.key.clone(), made.file.clone().into_bytes())) else {
                return;
            };
            save(s, info, app, "azmail-recovery.asc", bytes, move |s, info, app, went| {
                let made = s.crypt.page.recovery.as_mut().filter(|made| made.key == of);
                if let Some(key) = made.and_then(|made| made.saved(went)) {
                    start_work(s, info, app.clone(), KeyWork::Saved(key));
                }
            });
            return;
        }
        Act::RecoveryDone => {
            let Some(key) = s.crypt.page.recovery.take().and_then(NewRecovery::done) else {
                return;
            };
            KeyWork::Saved(key)
        }
        Act::SavePublic(fpr) => {
            let account = s.crypt.page.account.clone();
            let found = s
                .crypt
                .seen(&account)
                .and_then(|known| known.own.iter().find(|own| own.cert.fingerprint == fpr))
                .map(|own| (own.address.clone(), crypt::public_file(&own.cert)));
            if let Some((address, file)) = found {
                save(s, info, app, &format!("{address}.asc"), file.into_bytes(), |_s, _info, _app, _went| {});
            }
            return;
        }
        Act::Expiry(fpr, ends) => KeyWork::Expiry(fpr, ends.then_some(now + EXPIRY_SECS)),
        Act::Revoke(fpr) => KeyWork::Revoke(fpr),
        Act::DeleteOwn(fpr) => KeyWork::DeleteOwn(fpr),
        Act::Verify(address, fingerprint) => KeyWork::Verify { address, fingerprint, on: true },
        Act::Unverify(address, fingerprint) => KeyWork::Verify { address, fingerprint, on: false },
        Act::Take(address, seen) => KeyWork::Decide { address, seen, take: true },
        Act::Keep(address, seen) => KeyWork::Decide { address, seen, take: false },
        Act::Remove(address) => KeyWork::Remove { address },
        Act::Cancel => {
            s.crypt.page.locked = None;
            s.crypt.page.choosing = None;
            s.crypt.page.is_it_mine = None;
            return;
        }
    };
    start_work(s, info, app.clone(), work);
}

fn start_work(s: &mut MailApp, info: &mut CallbackInfo, app: RefAny, work: KeyWork) {
    let account_id = s.crypt.page.account.clone();
    let Some(address) = s.accounts.iter().find(|a| a.id == account_id).map(|a| a.email.clone()) else {
        return;
    };
    s.crypt.page.busy = true;
    if let KeyWork::Import { file, passphrase, .. } = &work {
        s.crypt.page.importing = Some((file.clone(), passphrase.clone()));
    }
    spawn_io(info, app, IoJob::Crypt { desk: desk(s, &account_id), job: Job::Keys { address, work } });
}

/// Saves a file where the person says, or offers it to the phone's share sheet. The page says what came of it, and `then` gets where it went.
fn save(
    s: &mut MailApp,
    info: &mut CallbackInfo,
    app: &RefAny,
    name: &str,
    bytes: Vec<u8>,
    then: impl FnOnce(&mut MailApp, &mut CallbackInfo, &RefAny, Went) + 'static,
) {
    if s.can_share {
        let handed = crate::ui_share::share_file(s, info, name, bytes);
        s.crypt.page.notice = crate::ui_share::notice_of(&handed);
        let went = match handed {
            Handed::Shown => Went::Sheet,
            Handed::Unsupported(_) | Handed::Failed(_) | Handed::Refused(_) => Went::Nowhere,
        };
        then(s, info, app, went);
        return;
    }
    azul_appkit::share::save_as(app, name, "application/pgp-keys", bytes, move |app, info, answer| {
        with_app(app, |s, app| {
            s.crypt.page.notice = answer.sentence().unwrap_or_default();
            let went = match answer {
                CopyAnswer::Saved(_) => Went::Saved,
                CopyAnswer::Cancelled | CopyAnswer::Failed(_) => Went::Nowhere,
            };
            then(s, info, &app, went);
        });
        Update::RefreshDom
    });
}

/// A key file was picked.
extern "C" fn on_key_file(mut app: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let paths = match azul_appkit::picked::paths(result).or_say(|why| azul_appkit::picked::tell::<MailApp>(&mut app, |s| s.crypt.page.notice = why)) {
        Ok(paths) => paths,
        Err(update) => return update,
    };
    let Some(path) = paths.into_iter().next() else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, app| {
        match azul_appkit::files::read_outside(&path) {
            Ok(file) if file.len() <= KEY_FILE_MAX => start_work(s, &mut info, app, KeyWork::Import { file, passphrase: None, mine: false }),
            Ok(_) => s.crypt.page.notice = t("azmail-crypt-key-not-usable"),
            Err(e) => {
                s.crypt.page.notice =
                    t_args("azmail-error-read", &[("path", Arg::from(path.display().to_string())), ("why", Arg::from(e.to_string()))]);
            }
        }
        Update::RefreshDom
    })
    .unwrap_or(Update::DoNothing)
}

/// The Thread worked on the keys.
fn finished(s: &mut MailApp, account_id: &str, done: Result<KeyDone, Error>) {
    println!("AZMAIL_CRYPT_KEYS {account_id} {}", done.as_ref().map_or_else(Error::code, |_| "ok"));
    let notice = match &done {
        // What the page said meanwhile (a file was saved) stays.
        Ok(KeyDone::Nothing) => s.crypt.page.notice.clone(),
        Ok(KeyDone::Recovery { .. }) => String::new(),
        Ok(KeyDone::Imported { contacts, waiting, .. }) if contacts.is_empty() && waiting.is_empty() => t("azmail-crypt-imported-own"),
        Ok(KeyDone::Imported { contacts, waiting, .. }) => {
            let said = |key: &str, who: &[String]| (!who.is_empty()).then(|| t_args(key, &[("who", Arg::from(who.join(", ")))]));
            [said("azmail-crypt-imported", contacts), said("azmail-crypt-changed-for", waiting)].into_iter().flatten().collect::<Vec<_>>().join("\n")
        }
        Ok(KeyDone::Choose(_) | KeyDone::IsItMine(_)) => String::new(),
        Ok(KeyDone::Found { found, asked }) => t_args("azmail-crypt-found", &[("found", Arg::from(*found)), ("asked", Arg::from(*asked))]),
        Err(why) => error_text(why),
    };
    if matches!(done, Ok(KeyDone::Found { .. })) {
        s.notice = notice;
        return;
    }
    if s.crypt.page.account != account_id {
        return;
    }
    s.crypt.page.busy = false;
    s.crypt.page.notice = notice;
    let file = s.crypt.page.importing.take();
    if matches!(done, Err(Error::WrongPassphrase)) {
        s.crypt.page.locked = file.map(|(file, _)| (file, Secret::new(String::new())));
        return;
    }
    match done {
        Ok(KeyDone::Recovery { key, file, code }) => s.crypt.page.recovery = Some(NewRecovery { key, file, code, shared: false }),
        Ok(KeyDone::Choose(named)) => s.crypt.page.choosing = file.map(|(file, _)| (file, named)),
        Ok(KeyDone::IsItMine(named)) => s.crypt.page.is_it_mine = file.map(|file| (file, named)),
        _ => {}
    }
}

/// The IO job's part of the Thread.
pub(crate) fn io(desk: &Desk, job: &Job) -> IoDone {
    IoDone::Crypt { account_id: desk.account_id.clone(), parcel: run(desk, job) }
}

#[cfg(test)]
#[path = "ui_crypt_test.rs"]
mod ui_crypt_test;
