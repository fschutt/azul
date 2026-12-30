//! The documents of a program that are open with others: which they are, the timer that goes between them and the editor, the Share
//! sheet's buttons, and links that are opened. A program says what its documents are ([`Program`]).
//!
//! A document others joined once is open to its links whenever it is open here: the space it lies in is kept beside this device's data,
//! `<the system's data folder>/<program>/together/<document>`. A document that came by a link has an id made of the link, so the same link opens
//! the same document again, with what was typed here in the meantime.

use std::path::PathBuf;

use azlin_together::{invite::Invite, Right};
use azul::{
    callbacks::{CallbackInfo, RefAny, TimerCallbackInfo, TimerCallbackReturn, Update},
    dom::Dom,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    widgets::{RichTextDoc, RichTextEditorState},
};
use azul_appkit::{
    copying::Copying,
    l10n::{t, t_args, Arg},
    update::app::released_document_level,
};
use azul_storage_azul::azul_keyring::AppKeyrings;

use crate::{
    kept::TextMark,
    doc::{LiveDoc, Says, Trouble},
    home::Home,
    live::Relay,
    share::{self, Act, Share, ShareHost, Whose},
    start::{How, Starting, Wish},
};

/// How often a document that is open with others is looked at (ms).
const LOOK_MS: u64 = 80;
const PREFIX: &str = "shared-";
/// How often it is asked whether a file is written that has to say what it was made from (ms).
const MARK_AGAIN_MS: u64 = 1_000;
/// How often it is read which level of documents the signed list of releases names (ms). A check that brings a new list comes every six hours.
const LEVEL_AGAIN_MS: u64 = 60_000;
/// So long the word that this device leaves has to get out: the program may end right after it.
const LEAVING: std::time::Duration = std::time::Duration::from_millis(250);
/// A window that stays open after all is with the others again after so long (ms).
const LEFT_MS: u64 = 3_000;

/// What became of the wish to show a document that came by a link.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    /// The window shows it.
    Here,
    /// Its file is being read, and the window shows it then.
    Coming,
    /// Nothing can be read yet: ask again.
    Later,
    /// There is no room for it.
    No,
}

/// What is in a file that the program found in the place of its own.
#[must_use]
#[derive(Clone, Debug)]
pub enum Found {
    /// The document is not open with others: the file counts.
    Alone,
    /// The document has all of it, and this is its text.
    Known(RichTextDoc),
    /// Something was changed there: the document with it.
    New(RichTextDoc),
}

/// What a program is for its documents that are open with others.
pub trait Program: Sized + 'static {
    /// The name of its folder in the system's data folder.
    const NAME: &'static str;
    /// The app kit of the program: through it the documents hear what the signed list of releases said.
    fn kit(&self) -> &RefAny;
    fn with_others(&self) -> &WithOthers;
    fn with_others_mut(&mut self) -> &mut WithOthers;
    /// The id of the text the window shows, if it is one that can be shared.
    fn shown(&self) -> Option<String>;
    /// The text of `id`; `None`: it is not open any more.
    fn text(&self, id: &str) -> Option<RichTextDoc>;
    /// The text of the file of `id`, when the window has a newer one that was not written yet.
    fn older_file(&self, id: &str) -> Option<RichTextDoc>;
    /// What the file of `id` said it was written from, when it was read or written last ([`WithOthers::saving`]).
    fn text_mark(&self, id: &str) -> Option<TextMark>;
    /// The text of `id` in the window was made from the text of this mark, and its file is to say so: it is written again, also when it has the
    /// same text. (But not over a text that the program has not read: another device wrote that in the meantime.)
    fn set_text_mark(&mut self, id: &str, mark: TextMark);
    /// Runs `f` on the editor of `id`.
    fn on_editor<R>(&mut self, id: &str, f: impl FnOnce(&mut RichTextEditorState) -> R) -> Option<R>;
    /// Others changed `id`, or the person did: it is to be saved, its pages are old.
    fn changed(&mut self, id: &str);
    /// Shows the document `id` that came by a link: with the text of its file, if this device had it before ([`WithOthers::is_awaited`]), else an
    /// empty one.
    fn show(&mut self, id: &str, info: &mut CallbackInfo, app: &RefAny) -> Show;
    fn say(&mut self, words: String);
    /// What was typed and not reported yet goes into the document.
    fn sync(&mut self, info: &mut CallbackInfo);
    /// `id` is open with others now, or not any more.
    fn mark(&mut self, _id: &str, _is_with_others: bool) {}
}

/// What a program knows of the documents that are open with others.
#[derive(Default)]
pub struct WithOthers {
    /// By the id of the document.
    live: Vec<(String, LiveDoc)>,
    starting: Vec<(String, Starting)>,
    keyrings: Option<AppKeyrings>,
    pub share: Share,
    /// The timer runs.
    ticking: bool,
    /// When a script was told last who is there (ms).
    told: u64,
    /// The document that was looked at last by [`follow`].
    followed: String,
    /// Links that are wanted, until their document is open.
    wants: Vec<(String, Right)>,
    /// The documents that came by a link, until the window has their text.
    joins: Vec<Join>,
    /// When the window was closed, or was to be (ms).
    left_at: Option<u64>,
    /// The highest level of documents that the signed list of releases named, and when that was read (ms).
    level: u16,
    level_read: Option<u64>,
}

struct Join {
    id: String,
    invite: Invite,
    show: Show,
}

impl std::fmt::Debug for WithOthers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WithOthers({} open)", self.live.len())
    }
}

impl WithOthers {
    #[must_use]
    pub fn of(&self, id: &str) -> Option<&LiveDoc> {
        self.live.iter().find(|(doc, _)| doc == id).map(|(_, live)| live)
    }

    /// Whether `id` is open with others, or is being opened.
    #[must_use]
    pub fn has(&self, id: &str) -> bool {
        self.of(id).is_some() || self.starting.iter().any(|(doc, _)| doc == id)
    }

    fn of_mut(&mut self, id: &str) -> Option<&mut LiveDoc> {
        self.live.iter_mut().find(|(doc, _)| doc == id).map(|(_, live)| live)
    }

    /// Whether it is time to read again which level of documents the signed list of releases names: at the first look, and a minute after the last one.
    fn is_level_due(&mut self, now: u64) -> bool {
        let is_due = self.level_read.is_none_or(|at| now.saturating_sub(at) >= LEVEL_AGAIN_MS);
        if is_due {
            self.level_read = Some(now);
        }
        is_due
    }

    /// Every document that is open hears the level that the list names, so it asks for an update when a manager raised it above what this program knows.
    fn tell_level(&mut self) {
        for (_, live) in &mut self.live {
            live.live.together.set_released_level(self.level);
        }
    }

    /// The editor of `id` hands out `state` after a change of the person ([`LiveDoc::adopt`]).
    #[must_use]
    pub fn adopt(&self, id: &str, ours: &RichTextEditorState, state: RichTextEditorState, info: &CallbackInfo) -> (RichTextEditorState, Update) {
        match self.of(id) {
            Some(live) => live.adopt(ours, state, info),
            None => (state, Update::DoNothing),
        }
    }

    /// The window is built with the editor of `id`. `true`: it is to be read only, because the host of the document says so.
    #[must_use]
    pub fn built(&self, id: &str) -> bool {
        if let Some(live) = self.of(id) {
            live.built();
        }
        self.reads_only(id)
    }

    /// The host of the document `id` lets this person only read it, or has not said yet: a tool that changes the text does nothing then.
    #[must_use]
    pub fn reads_only(&self, id: &str) -> bool {
        self.of(id).is_some_and(|live| matches!(live.says(), Says::ReadOnly | Says::NeedsUpdate | Says::Opening) || (!live.may_write() && live.says() != Says::Over))
    }

    /// The program is about to write `doc`, the text of `id` as it is now, into its file. The file is to have the mark; `None`: the one it
    /// had, if it had one. To be said each time: what the file has beside the text of that mark did not reach the others.
    #[must_use]
    pub fn saving(&mut self, id: &str, doc: &RichTextDoc) -> Option<TextMark> {
        self.of_mut(id)?.saving(doc, now())
    }

    /// The program found `file` with the mark `mark` in the place of its own file of `id`, which has the text `mine` in the window.
    /// When something was changed in it, the program is to have that text from now on, and to say so ([`WithOthers::replaced`]).
    pub fn with_file(&mut self, id: &str, file: &RichTextDoc, mark: Option<TextMark>, mine: Option<&RichTextDoc>) -> Found {
        if let Some(live) = self.of_mut(id) {
            return live.with_file(file, mark, mine);
        }
        let starting = self.starting.iter_mut().find(|(doc, _)| doc == id);
        starting.map_or(Found::Alone, |(_, starting)| starting.with_file(file, mark, mine))
    }

    /// Whether `id` came by a link and waits for the text of its file. When there is no such file, it is an empty document.
    #[must_use]
    pub fn is_awaited(&self, id: &str) -> bool {
        self.joins.iter().any(|join| join.id == id)
    }

    /// The same for the document that the window shows: what was changed in the file goes into its editor, and with the next look to the
    /// others. The program builds its window again then.
    pub fn take_file(&mut self, id: &str, editor: &mut RichTextEditorState, info: CallbackInfo, file: &RichTextDoc, mark: Option<TextMark>) -> Found {
        let found = self.with_file(id, file, mark, Some(&editor.doc));
        if let Found::New(both) = &found {
            let before = editor.doc.clone();
            let people = self.of(id).map_or_else(Vec::new, |live| live.people().to_vec());
            // drop: the window is built again whatever the editor asks for
            let _ = editor.take_in(info, both.clone(), crate::editor::everybody(&people));
            if let Some(live) = self.of_mut(id) {
                live.fell_behind(&before);
                live.unsaid = true;
            }
        }
        found
    }

    /// The program gave the editor of `id` another text: it goes to the others like one that was typed.
    pub fn replaced(&mut self, id: &str) {
        if let Some(live) = self.of_mut(id) {
            live.unsaid = true;
        }
    }

    /// The sentences for the status bar: the state of `id` and of its text, else who has it open.
    #[must_use]
    pub fn status(&self, id: &str) -> Option<String> {
        let live = self.of(id)?;
        let state = share::state_words(live.says(), &live.source());
        if !state.is_empty() {
            return Some(state.join(" "));
        }
        let names: Vec<String> = live.people().iter().map(share::person_words).collect();
        (!names.is_empty()).then(|| names.join(", "))
    }

    fn closed(&mut self, id: &str) {
        self.live.retain(|(doc, _)| doc != id);
        self.starting.retain(|(doc, _)| doc != id);
    }
}

/// Whether a document came by a link: then its host says who may open it.
#[must_use]
pub fn is_guest(id: &str) -> bool {
    id.starts_with(PREFIX)
}

/// Where this device keeps what belongs to document `id` and to nobody else.
fn folder<P: Program>(id: &str) -> Option<PathBuf> {
    let is_name = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let data = azul::file::FilePath::get_data_dir().into_option().map(|dir| PathBuf::from(dir.inner.as_str()))?;
    is_name.then(|| data.join(P::NAME).join("together").join(id))
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn login_name() -> Option<String> {
    ["AZSHARE_NAME", "USER", "USERNAME"].iter().filter_map(|key| std::env::var(key).ok()).find(|name| !name.trim().is_empty())
}

/// `id` is not open to this person any more, and will be by another link: what they wrote since is in the program's text. The mark of the text
/// which that was made from.
fn leave<P: Program>(app: &mut P, id: &str) -> Option<TextMark> {
    let text = app.text(id);
    let all = app.with_others_mut();
    let mark = text.and_then(|text| all.saving(id, &text));
    all.live.retain(|(doc, _)| doc != id);
    if let Some(mark) = mark {
        app.set_text_mark(id, mark);
    }
    mark
}

/// The text of the file, when the window has a newer one, and what the file says that it was made from. `left`: what the window's text was
/// made from ([`leave`]); the file is older then, and was made from another text.
fn made_from<P: Program>(app: &P, id: &str, left: Option<TextMark>) -> (Option<RichTextDoc>, Option<TextMark>) {
    left.map_or_else(|| (app.older_file(id), app.text_mark(id)), |mark| (None, Some(mark)))
}

/// The document was opened. Its file has to say what it was made from before somebody goes on in it who does not take part: else nobody knows
/// what they removed.
fn mark_file<P: Program>(app: &mut P, id: &str, live: &mut LiveDoc, now: u64) {
    if live.mark_at.is_none_or(|at| now < at) {
        return;
    }
    if app.older_file(id).is_some() {
        // (It will be written, or is just now, perhaps with what it said before.)
        live.mark_at = Some(now + MARK_AGAIN_MS);
        return;
    }
    live.mark_at = None;
    if let Some(mark) = live.mark().filter(|mark| app.text_mark(id) != Some(*mark)) {
        app.set_text_mark(id, mark);
    }
}

/// Opens document `id` with others. (Once: a second wish for the same document changes nothing, but for a new link to one that is over.)
fn begin<P: Program>(app: &mut P, id: &str, how: Option<How>) {
    let is_over = how.is_some() && app.with_others().of(id).is_some_and(|live| live.says() == Says::Over);
    let left = if is_over { leave(app, id) } else { None };
    let all = app.with_others_mut();
    if all.of(id).is_some() || all.starting.iter().any(|(doc, _)| doc == id) {
        return;
    }
    let Some(folder) = folder::<P>(id) else {
        app.say(t("azshare-state-not-kept"));
        return;
    };
    // The name the others see: the one in the Share sheet, else the login name.
    let typed = all.share.name.trim().to_string();
    let person = Some(typed).filter(|name| !name.is_empty()).or_else(login_name).unwrap_or_else(|| t("azshare-guest"));
    let doc = app.text(id).filter(|d| !is_guest(id) || !d.is_blank());
    let (file, mark) = made_from(app, id, left);
    let all = app.with_others_mut();
    let keyring = all.keyrings.get_or_insert_with(|| AppKeyrings::opened_for("a document that several people write")).background();
    let how = how.unwrap_or_else(|| {
        How::Home(Home { folder: folder.join("space"), state: folder.join("state"), keyring: keyring.clone(), name: person.clone() })
    });
    let wish = Wish { how, own: folder, id: id.to_string(), name: person, relay: Relay::Default, doc, file, mark };
    all.starting.push((id.to_string(), Starting::new(wish, keyring)));
    app.mark(id, true);
}

/// From a timer of the main window: the document is shown or was opened, and if others joined it before, it is open to
/// them again. (The timer that goes between the others and the editor is made here and not by the button that shares: the sheet is a
/// window of its own, and a timer goes with its window.)
pub fn follow<P: Program>(app: &mut P, info: &mut CallbackInfo, data: &RefAny) {
    for join in std::mem::take(&mut app.with_others_mut().joins) {
        go_on(app, join, info, data);
    }
    let all = app.with_others_mut();
    if !all.ticking && !(all.starting.is_empty() && all.live.is_empty()) {
        all.ticking = true;
        let timer = Timer::create(data.clone(), tick::<P>, info.get_system_time_fn())
            .with_interval(Duration::System(SystemTimeDiff::from_millis(LOOK_MS)));
        info.add_timer(TimerId::unique(), timer);
    }
    let Some(id) = app.shown() else { return };
    if app.with_others().followed == id {
        return;
    }
    app.with_others_mut().followed.clone_from(&id);
    if !is_guest(&id) && folder::<P>(&id).is_some_and(|f| Home::is_there(&f.join("space"))) {
        begin(app, &id, None);
    }
}

/// Opens the document a link leads to. `false`: it is no such link.
pub fn join<P: Program>(app: &mut P, link: &str, info: &mut CallbackInfo, data: &RefAny) -> bool {
    let Some(invite) = Invite::read(link) else { return false };
    let Some(number) = crate::start::id_of(&invite) else { return false };
    let id = format!("{PREFIX}{number}");
    app.with_others_mut().joins.retain(|join| join.id != id);
    go_on(app, Join { id, invite, show: Show::Later }, info, data);
    true
}

/// A document that came by a link is open to others once the window has the text this device had of it.
fn go_on<P: Program>(app: &mut P, mut join: Join, info: &mut CallbackInfo, data: &RefAny) {
    if join.show == Show::Later {
        // (While it is asked it counts as awaited.)
        let id = join.id.clone();
        app.with_others_mut().joins.push(join);
        let show = app.show(&id, info, data);
        let joins = &mut app.with_others_mut().joins;
        let Some(at) = joins.iter().position(|join| join.id == id) else { return };
        join = joins.remove(at);
        join.show = show;
    }
    match join.show {
        Show::No => {}
        Show::Here => begin(app, &join.id, Some(How::Link(join.invite))),
        Show::Coming if app.text(&join.id).is_some() => begin(app, &join.id, Some(How::Link(join.invite))),
        Show::Coming | Show::Later => app.with_others_mut().joins.push(join),
    }
}

/// Document `id` is deleted: with it goes what this device kept to open it to others.
pub fn forget<P: Program>(app: &mut P, id: &str) {
    app.with_others_mut().closed(id);
    if let Some(folder) = folder::<P>(id).filter(|f| f.is_dir()) {
        if let Err(e) = std::fs::remove_dir_all(&folder) {
            app.say(format!("{}: {e}", folder.display()));
        }
    }
}

/// Opens or closes the Share sheet of the shown document.
pub fn toggle_sheet<P: Program>(app: &mut P) -> Update {
    let share = &mut app.with_others_mut().share;
    share.open = !share.open;
    share.said = None;
    share.copying = Copying::default();
    if share.name.is_empty() {
        share.name = login_name().unwrap_or_default();
    }
    Update::RefreshDom
}

/// The Share sheet, while it is open.
#[must_use]
pub fn sheet<P: Program>(app: &P, data: &RefAny) -> Option<Dom> {
    let all = app.with_others();
    let shown = app.shown();
    let whose = match shown.as_deref() {
        None => Whose::NoDocument,
        Some(id) if is_guest(id) => Whose::Guest,
        Some(_) => Whose::Own,
    };
    all.share.open.then(|| share::sheet::<P>(&all.share, shown.and_then(|id| all.of(&id)), whose, now(), data))
}

impl<P: Program> ShareHost for P {
    fn share(&mut self) -> &mut Share {
        &mut self.with_others_mut().share
    }

    fn act(&mut self, info: &mut CallbackInfo, app: &RefAny, act: Act) -> Update {
        let shown = self.shown();
        match act {
            Act::Copy(right) => {
                let Some(id) = shown else { return Update::DoNothing };
                self.sync(info);
                begin(self, &id, None);
                self.share().said = Some("azshare-making");
                self.with_others_mut().wants.push((id, right));
            }
            Act::Stop(right) => {
                if let Some(live) = shown.and_then(|id| self.with_others_mut().of_mut(&id)) {
                    live.stop_links(right);
                }
                self.share().said = None;
            }
            Act::Join => {
                let link = self.share().typed.clone();
                if join(self, &link, info, app) {
                    let name = std::mem::take(&mut self.share().name);
                    *self.share() = Share { name, ..Share::default() };
                } else {
                    self.share().said = Some("azshare-no-link");
                }
            }
            Act::Close => self.share().open = false,
        }
        Update::RefreshDom
    }
}

/// Those whose keys came: they are open, or cannot be.
fn started<P: Program>(app: &mut P) -> bool {
    let mut refresh = false;
    for (id, mut starting) in std::mem::take(&mut app.with_others_mut().starting) {
        if let Some(text) = app.on_editor(&id, |editor| editor.doc.clone()) {
            starting.typed(&text);
        }
        match starting.look() {
            None => app.with_others_mut().starting.push((id, starting)),
            Some(Ok(live)) => {
                app.with_others_mut().live.push((id, live));
                refresh = true;
            }
            Some(Err(why)) => {
                app.say(why);
                app.mark(&id, false);
                refresh = true;
            }
        }
    }
    refresh
}

/// Everything that is open with others goes on.
extern "C" fn tick<P: Program>(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(mut guard) = data.downcast_mut::<P>() else { return TimerCallbackReturn::continue_unchanged() };
    let app = &mut *guard;
    let mut refresh = started(app);
    let now = now();
    // Nobody sits in front of a run without a window: a script reads what it needs, and takes the network away.
    let script = std::env::var("AZ_BACKEND").is_ok_and(|b| b == "headless");
    let off = script.then(|| std::env::var("AZSHARE_OFFLINE_FILE").ok()).flatten().is_some_and(|file| PathBuf::from(file).exists());
    let off = off || app.with_others().left_at.is_some_and(|at| now.saturating_sub(at) < LEFT_MS);
    let text_file = script.then(|| std::env::var("AZSHARE_TEXT_FILE").ok()).flatten();
    for (id, right) in std::mem::take(&mut app.with_others_mut().wants) {
        match app.with_others_mut().of_mut(&id) {
            Some(live) => live.want_link(right),
            None => app.with_others_mut().wants.push((id, right)),
        }
    }
    if app.with_others_mut().is_level_due(now) {
        app.with_others_mut().level = released_document_level(app.kit(), &P::NAME.to_ascii_lowercase());
    }
    app.with_others_mut().tell_level();
    let shown = app.shown();
    for (id, mut live) in std::mem::take(&mut app.with_others_mut().live) {
        if off != live.live.is_off() {
            live.live.set_off(off);
        }
        let looked = app.on_editor(&id, |editor| live.look(editor, &mut info.callback_info, shown.as_ref() == Some(&id), now));
        let link = live.link();
        for trouble in live.take_troubles() {
            refresh = true;
            match trouble {
                Trouble::NoLink => app.share().said = Some("azshare-not-made"),
                Trouble::LeftBehind(folder) => app.say(t_args("azshare-left-behind", &[("folder", Arg::from(folder.display().to_string().as_str()))])),
                Trouble::CopyDiffers(from) => app.say(share::differs_words(&from, None)),
                Trouble::CopyLeftBehind { from, at } => app.say(share::differs_words(&from, Some(&at))),
            }
        }
        if script && now.saturating_sub(app.with_others().told) >= 1_000 {
            app.with_others_mut().told = now;
            tell(&live, now);
        }
        // (A document that is not open any more is open to nobody, until it is shown again.)
        let Some(looked) = looked else {
            live.note_shown(now);
            app.with_others_mut().followed.clear();
            continue;
        };
        if looked.changed {
            app.changed(&id);
        }
        mark_file(app, &id, &mut live, now);
        app.with_others_mut().live.push((id.clone(), live));
        if let (Some(file), Some(doc)) = (text_file.as_ref().filter(|_| shown.as_ref() == Some(&id)), app.text(&id)) {
            let new = format!("{file}.new");
            if let Err(e) = std::fs::write(&new, doc.plain_text().as_str()).and_then(|()| std::fs::rename(&new, file)) {
                eprintln!("AZSHARE_TEXT_FILE {file}: {e}");
            }
        }
        if let Some(link) = link {
            info.callback_info.set_clipboard_content(azul_appkit::secret_clipboard::content_of(&link, false));
            app.share().copying.asked(());
            refresh = true;
            if script {
                println!("AZSHARE_LINK {link}");
            }
        }
        refresh |= looked.people || looked.update != Update::DoNothing;
    }
    if refresh {
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}

/// The window closes. The others hear it now, and not when nothing came from here for long enough.
pub fn window_closes<P: Program>(app: &mut P) {
    let all = app.with_others_mut();
    let mut is_heard = false;
    for (_, live) in &mut all.live {
        is_heard |= !live.live.together.connected_to().is_empty();
        live.live.set_off(true);
    }
    if is_heard {
        all.left_at = Some(now());
        std::thread::sleep(LEAVING);
    }
}

/// A script hears who is there.
fn tell(live: &LiveDoc, now: u64) {
    let place = |at: Option<((u32, u32), (u32, u32))>| at.map_or(String::from("-"), |(caret, _)| format!("{}:{}", caret.0, caret.1));
    let people: Vec<String> = live.people().iter().map(|p| format!("{}@{}", p.name, place(p.caret))).collect();
    println!("AZSHARE_PEOPLE {now} {:?} me@{} {}", live.says(), place(live.place()), people.join(" "));
}

#[cfg(test)]
#[path = "program_test.rs"]
mod program_test;
