//! A mail that is a fraud: one sentence above it, and a question before its links and attachments open.
//!
//! What is found comes from [`crate::phish`]; this module shows it. The sentence stands above the mail for what is certain
//! only, one at a time, below the one about the mail's domain ([`crate::ui_vouch`]), which goes first. A link of a mail opens
//! in the browser at a click; it asks before only when it shows another address than it goes to, or when the mail is
//! suspicious. Every link says where it goes: its tooltip, and at a long press on a phone the question itself.

use azul::{
    callbacks::ButtonOnClickCallbackType,
    dom::{AttributeType, TabIndex},
    image::{RawImage, RawImageData, RawImageFormat},
    prelude::*,
    str::String as AzString,
    widgets::{AlertKind, InfoBar},
};
use azul_appkit::l10n::{label, t, t_args, Arg};
use std::sync::Arc;

use crate::{
    account::Account,
    folders::Role,
    fraud_run::{self, Answer, Answers, Marks},
    kept::{self, Kept, Unusable},
    ids,
    phish::{self, html, iban::Memory, FileSign, Look, Question, Shown, Surroundings, Warning},
    ui_ask::Ask,
    ui_main::{action_ref, on_action, Action},
    with_app, MailApp, OpenMessage,
};

/// The longest address that is written out in a question, in characters.
const MOST_SHOWN: usize = 300;
/// How deep the parts of a mail's page are nested at most (the sanitizer's own limit is 200).
const DEEPEST: usize = 400;

/// What the window knows of the person for one account: whom they know, what they answered, what the pass marked.
#[derive(Debug, Clone)]
pub(crate) struct Eyes {
    account_id: String,
    pub(crate) around: Arc<Surroundings>,
    answers: Answers,
    marks: Marks,
    /// What the model on this computer said ([`crate::ai_run::suspects`]).
    suspects: std::collections::BTreeSet<String>,
}

/// The look at an opened mail and at what is shown of it. `None` for what the person writes or sent themself: nobody forged it.
pub(crate) fn look(s: &mut MailApp, folder: &str, bytes: &[u8], shown: Shown<'_>) -> Option<Look> {
    if folder == crate::listing::OUTBOX_KEY || matches!(Role::of_key(folder), Role::Drafts | Role::Sent) {
        return None;
    }
    let eyes = eyes(s);
    let mut look = phish::look_shown(bytes, shown, &eyes.around);
    let mail = fraud_run::identity(bytes);
    look.add_model(eyes.suspects.contains(&mail));
    if eyes.marks.new_accounts.contains(&mail) && !eyes.answers.right.contains(&mail) {
        look.add_new_account();
    }
    look.mail = mail;
    Some(look)
}

/// What the look has to know, made once for an account and again after a Send/Receive, a change of the contacts or an
/// answer ([`forget`]).
fn eyes(s: &mut MailApp) -> &Eyes {
    let account = s.current_account().cloned();
    let id = account.as_ref().map(|a| a.id.clone()).unwrap_or_default();
    if s.eyes.as_ref().is_none_or(|eyes| eyes.account_id != id) {
        let (eyes, unusable) = open_eyes(s, account.as_ref(), id);
        s.eyes = Some(eyes);
        for why in &unusable {
            eprintln!("[azmail] {why}");
        }
        if let Some(why) = unusable.first() {
            s.notice = without(why);
        }
    }
    s.eyes.get_or_insert_with(|| Eyes { account_id: String::new(), around: Arc::default(), answers: Answers::default(), marks: Marks::default(), suspects: Default::default() })
}

/// The files of the look that cannot be used are said: a look without them warns of less, or of what was answered.
fn open_eyes(s: &MailApp, account: Option<&Account>, account_id: String) -> (Eyes, Vec<Unusable>) {
    let mut unusable = Vec::new();
    let answers = or_none(Answers::read(&s.root, &account_id), &mut unusable);
    let marks = or_none(Marks::read(&s.root, &account_id), &mut unusable);
    let suspects = s.store().map(|store| or_none(crate::ai_run::suspects(&store), &mut unusable)).unwrap_or_default().mails;
    // the pass reads this one, and marks no new account while it cannot be used
    match kept::read::<Memory>(&crate::store::MailStore::new(crate::account::account_dir(&s.root, &account_id))) {
        Kept::NotThereYet | Kept::Read(_) => {}
        Kept::Unusable(why) => unusable.push(why),
    }
    let own: Vec<String> = s.accounts.iter().map(|a| a.email.clone()).collect();
    let around = match (account, s.store()) {
        (Some(_), Some(store)) => fraud_run::surroundings(&store, &own, &contacts(s), &answers),
        _ => Surroundings::new(),
    };
    (Eyes { marks, suspects, account_id, around: Arc::new(around), answers }, unusable)
}

/// What a file holds; nothing for this look when it cannot be used. It is only read here, so it stays as it is.
fn or_none<T: Default>(file: Kept<T>, unusable: &mut Vec<Unusable>) -> T {
    match file.or_empty() {
        Ok(contents) => contents,
        Err(why) => {
            unusable.push(why);
            T::default()
        }
    }
}

/// The sentence about a look that lacks one of its files.
fn without(why: &Unusable) -> String {
    match why {
        Unusable::CannotBeRead { file, .. } => t_args("azmail-fraud-file-unreadable", &[("file", Arg::from(*file))]),
        Unusable::Newer { file, .. } => t_args("azmail-fraud-file-newer", &[("file", Arg::from(*file))]),
    }
}

/// The names and addresses of the contacts that were read.
pub(crate) fn contacts(s: &MailApp) -> Vec<(String, String)> {
    s.contacts
        .contacts
        .iter()
        .flat_map(|contact| contact.emails.iter().map(|email| (contact.display_name(), email.value.clone())))
        .collect()
}

/// What was known has changed: it is read again at the next mail.
pub(crate) fn forget(s: &mut MailApp) {
    s.eyes = None;
}

/// The sentence of a warning.
pub(crate) fn sentence(warning: &Warning) -> String {
    let say = |key: &str, args: &[(&str, &str)]| {
        let args: Vec<(&str, Arg)> = args.iter().map(|(name, value)| (*name, Arg::from(*value))).collect();
        t_args(key, &args)
    };
    match warning {
        Warning::LooksLike { name, real } => say("azmail-fraud-looks-like", &[("name", name), ("real", real)]),
        Warning::NotOf { name, company } => say("azmail-fraud-not-of", &[("name", name), ("company", company)]),
        Warning::Claims { company, name } => say("azmail-fraud-claims", &[("company", company), ("name", name)]),
        Warning::OtherAddress { shown, name } => say("azmail-fraud-other-address", &[("shown", shown), ("name", name)]),
        Warning::Stranger { person, address } => say("azmail-fraud-stranger", &[("person", person), ("address", address)]),
        Warning::ReplyLooksLike { name, real } => say("azmail-fraud-reply-looks-like", &[("name", name), ("real", real)]),
        Warning::LinkLooksLike { name, real } => say("azmail-fraud-link-looks-like", &[("name", name), ("real", real)]),
        Warning::LinkHides { shown, name } => say("azmail-fraud-link-hides", &[("shown", shown), ("name", name)]),
        Warning::Program { file } => say("azmail-fraud-program", &[("file", file)]),
        Warning::NewAccount => t("azmail-fraud-new-account"),
    }
}

/// The bar above the mail. Its button takes it back for this sender, or for this bank account; what is wrong with a link
/// or a file has no such button.
pub(crate) fn bar(open: &OpenMessage, app: &RefAny) -> Option<Dom> {
    let warning = open.look.as_ref()?.warning.as_ref()?;
    let mut bar = InfoBar::create(sentence(warning)).with_kind(AlertKind::Danger).with_icon("warning");
    if let Some((key, action)) = answer_to(warning) {
        bar = bar.with_action(label(key)).with_on_action(action_ref(app, action), on_action as ButtonOnClickCallbackType);
    }
    Some(bar.dom().with_id(ids::FRAUD_BAR))
}

fn answer_to(warning: &Warning) -> Option<(&'static str, Action)> {
    match warning {
        Warning::LooksLike { .. } | Warning::NotOf { .. } | Warning::Claims { .. } | Warning::OtherAddress { .. } | Warning::Stranger { .. } => Some(("azmail-fraud-honest", Action::FraudHonest)),
        Warning::NewAccount => Some(("azmail-fraud-account-right", Action::FraudAccountRight)),
        Warning::ReplyLooksLike { .. } | Warning::LinkLooksLike { .. } | Warning::LinkHides { .. } | Warning::Program { .. } => None,
    }
}

/// The person's answer to the bar of the open mail: what to keep, and the bar is gone. `None` when there is nothing to answer.
pub(crate) fn answer(s: &mut MailApp, account_right: bool) -> Option<(String, Answer)> {
    let look = s.open.as_ref()?.look.clone()?;
    let account_id = s.current_account()?.id.clone();
    let answer = if account_right { Answer::Right(look.mail) } else { Answer::Honest(look.sender) };
    eyes(s);
    if let Some(eyes) = &mut s.eyes {
        eyes.answers.add(answer.clone());
        let mut around = (*eyes.around).clone();
        around.honest.clone_from(&eyes.answers.honest);
        eyes.around = Arc::new(around);
    }
    look_again(s);
    Some((account_id, answer))
}

/// Looks at the open mail once more, with what is known now: an answer, a code in a picture, what stands in an encrypted one.
pub(crate) fn look_again(s: &mut MailApp) {
    let Some((folder, path, codes)) = s.open.as_ref().map(|open| (open.folder.clone(), open.entry.path.clone(), open.codes.clone())) else { return };
    let Some(Ok(bytes)) = s.message_store(&folder).map(|store| store.get(&path)) else { return };
    let inside: Vec<_> = s.open.as_ref().and_then(|open| open.crypt.as_ref()).map(|shown| shown.parts.iter().map(|part| part.bytes.clone()).collect()).unwrap_or_default();
    let documents: Vec<&[u8]> = inside.iter().map(|document| document.expose()).collect();
    let pages: Vec<String> = s.open.as_ref().map(|open| pages(s, open).into_iter().map(str::to_string).collect()).unwrap_or_default();
    let pages: Vec<&str> = pages.iter().map(String::as_str).collect();
    let look = look(s, &folder, &bytes, Shown { documents: &documents, pages: &pages, codes: &codes });
    if let Some(open) = &mut s.open {
        open.look = look;
    }
}

/// The most codes of one mail that are looked at, and the largest picture that is read, in pixels.
const MOST_CODES: usize = 16;
const MOST_PIXELS: usize = 4_000_000;

/// The QR codes of a decoded picture of the open mail: their addresses are looked at like its links.
pub(crate) fn add_codes(s: &mut MailApp, codes: Vec<String>) {
    if let Some(open) = &mut s.open {
        for code in codes {
            if open.codes.len() < MOST_CODES && !open.codes.contains(&code) {
                open.codes.push(code);
            }
        }
    }
    look_again(s);
}

/// What the QR codes in a picture say. Runs on the Thread that decodes the pictures.
pub(crate) fn codes_in(image: &RawImage) -> Vec<String> {
    let RawImageData::U8(pixels) = &image.pixels else { return Vec::new() };
    let (channels, order) = match image.data_format {
        RawImageFormat::R8 => (1, [0, 0, 0]),
        RawImageFormat::RG8 => (2, [0, 0, 0]),
        RawImageFormat::RGB8 => (3, [0, 1, 2]),
        RawImageFormat::BGR8 => (3, [2, 1, 0]),
        RawImageFormat::RGBA8 => (4, [0, 1, 2]),
        RawImageFormat::BGRA8 => (4, [2, 1, 0]),
        _ => return Vec::new(),
    };
    let pixels: &[u8] = pixels.as_ref();
    let count = image.width.saturating_mul(image.height);
    if count > MOST_PIXELS || pixels.len() < count * channels {
        return Vec::new();
    }
    let grey = |pixel: &[u8]| {
        let [red, green, blue] = order.map(|at| u32::from(pixel[at]));
        let grey = (red * 299 + green * 587 + blue * 114) / 1000;
        // what can be seen through lies on white paper
        let solid = if channels == 2 || channels == 4 { u32::from(pixel[channels - 1]) } else { 255 };
        u8::try_from((grey * solid + 255 * (255 - solid)) / 255).unwrap_or(255)
    };
    let luma: Vec<u8> = pixels.chunks_exact(channels).take(count).map(grey).collect();
    azlin_qr_read::read(image.width, image.height, &luma)
}

/// A link of the mail.
struct LinkRef {
    app: RefAny,
    text: String,
    href: String,
}

/// The sanitized pages the pane shows, in their order: the mail's own, or the documents of an encrypted one.
pub(crate) fn pages<'a>(s: &MailApp, open: &'a OpenMessage) -> Vec<&'a str> {
    if s.plain_text {
        return Vec::new();
    }
    match crate::ui_crypt::documents(open) {
        Some(parts) => parts.iter().filter_map(|part| part.sanitized.as_ref()).map(|page| page.xhtml.as_str()).collect(),
        None => open.sanitized.iter().map(|page| page.xhtml.as_str()).collect(),
    }
}

/// Gives the links of a mail's page their click, their long press and their tooltip. `pages` are the sanitized documents that
/// are shown, in their order: a node does not say its text, so it is taken from there.
pub(crate) fn with_links(mut body: Dom, pages: &[&str], app: &RefAny) -> Dom {
    let links: Vec<html::Anchor> = pages.iter().flat_map(|page| html::read(page).links).collect();
    let mut at = 0;
    give_links(&mut body, &links, &mut at, app, 0);
    body
}

fn give_links(dom: &mut Dom, links: &[html::Anchor], at: &mut usize, app: &RefAny, depth: usize) {
    if let Some(href) = dom.root.get_attribute(AzString::from("href")).into_option() {
        let href = href.as_str().to_string();
        let text = text_of(links, at, &href);
        if let Some(target) = target_of(&href) {
            let link = || RefAny::new(LinkRef { app: app.clone(), text: text.clone(), href: href.clone() });
            let plain = dom.swap_with_default();
            *dom = plain
                .with_attribute(AttributeType::Title(AzString::from(target)))
                .with_tab_index(TabIndex::Auto)
                .with_callback(EventFilter::Hover(HoverEventFilter::Click), link(), on_link)
                .with_callback(EventFilter::Hover(HoverEventFilter::LongPress), link(), on_link_held);
        }
    }
    if depth < DEEPEST {
        for child in dom.children.as_mut() {
            give_links(child, links, at, app, depth + 1);
        }
    }
}

/// The text of the next link to `href`: the page and `links` are the same document in the same order. A link that is not found
/// takes no other's text.
fn text_of(links: &[html::Anchor], at: &mut usize, href: &str) -> String {
    let Some(after) = links.iter().skip(*at).position(|link| link.href == href.trim()) else { return String::new() };
    *at += after + 1;
    links[*at - 1].text.clone()
}

/// Where a link goes, for its tooltip; `None` for one that nothing opens.
fn target_of(href: &str) -> Option<String> {
    if crate::mailto::parse(href).is_some() {
        return Some(href.chars().take(MOST_SHOWN).collect());
    }
    phish::target_of(href)
}

extern "C" fn on_link(data: RefAny, info: CallbackInfo) -> Update {
    clicked(data, info, false)
}

/// A long press: where does it go?
extern "C" fn on_link_held(data: RefAny, info: CallbackInfo) -> Update {
    clicked(data, info, true)
}

fn clicked(mut data: RefAny, mut info: CallbackInfo, only_show: bool) -> Update {
    let Some((mut app, text, href)) = data.downcast_ref::<LinkRef>().map(|link| (link.app.clone(), link.text.clone(), link.href.clone())) else {
        return Update::DoNothing;
    };
    with_app(&mut app, |s, app| {
        // the finger that showed the question by a long press goes up on the link
        if s.ask.is_some() {
            return Update::DoNothing;
        }
        if let Some(mailto) = crate::mailto::parse(&href) {
            crate::ui_compose::open_mailto(s, &mut info, app, &mailto);
            return Update::RefreshDom;
        }
        match asks(s, &text, &href) {
            Question::No if !only_show => {
                open_web(&href);
                Update::DoNothing
            }
            question => {
                s.ask = Some(Ask::Link { href, question });
                Update::RefreshDom
            }
        }
    })
    .unwrap_or(Update::DoNothing)
}

/// Whether a link of the open mail asks.
fn asks(s: &mut MailApp, text: &str, href: &str) -> Question {
    let look = s.open.as_ref().and_then(|open| open.look.clone()).unwrap_or_default();
    let around = eyes(s).around.clone();
    phish::question(text, href, &look, &around)
}

/// Opens a web address in the browser: one that [`phish::is_web`] read, so that it goes where it was said to go.
pub(crate) fn open_web(href: &str) {
    if !phish::is_web(href) {
        return;
    }
    let opened = azul::url::Url::parse(href).into_result().is_ok_and(|url| url.open());
    println!("AZMAIL_LINK_OPENED {opened}");
}

/// The title and the text of the question about a link: where it goes, why it asks, and its whole address.
pub(crate) fn link_question(href: &str, question: &Question) -> (String, String) {
    let target = phish::target_of(href).unwrap_or_default();
    let why = match question {
        Question::No => String::new(),
        Question::OtherTarget { shown, .. } => t_args("azmail-ask-link-other", &[("shown", Arg::from(shown.as_str()))]),
        Question::Suspicious { .. } => t("azmail-ask-link-suspicious"),
    };
    let mut address: String = href.chars().filter(|c| !c.is_control()).take(MOST_SHOWN).collect();
    if href.chars().count() > MOST_SHOWN {
        address.push('…');
    }
    let detail = if why.is_empty() { address } else { format!("{why}\n{address}") };
    (t_args("azmail-ask-link", &[("target", Arg::from(target))]), detail)
}

/// What an attachment is opened or saved for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileWish {
    Open,
    Save,
}

/// The question before an attachment that asks for a password or is a program; `None` when nothing is wrong with it.
pub(crate) fn file_question(s: &MailApp, index: usize, wish: FileWish) -> Option<Ask> {
    let open = s.open.as_ref()?;
    let sign = open.look.as_ref()?.files.iter().find(|(at, _)| *at == index).map(|(_, sign)| *sign)?;
    let file = open.view.as_ref()?.attachments.get(index)?.name.clone();
    Some(Ask::File { index, wish, file: crate::phish::shown_file(&file), sign })
}

/// The title and the text of the question about an attachment.
pub(crate) fn file_text(file: &str, sign: FileSign, wish: FileWish) -> (String, String) {
    let why = match sign {
        FileSign::Page => "azmail-ask-file-page",
        FileSign::Program => "azmail-ask-file-program",
    };
    let title = match wish {
        FileWish::Open => "azmail-ask-file",
        FileWish::Save => "azmail-ask-file-save",
    };
    (t_args(title, &[("file", Arg::from(file))]), t(why))
}

#[cfg(test)]
#[path = "ui_fraud_test.rs"]
mod ui_fraud_test;
