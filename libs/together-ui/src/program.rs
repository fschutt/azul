//! The documents of a program that are open with others: which they are, the timer that goes between them and the editor, the Share
//! sheet's buttons, and links that are opened. A program says what its documents are ([`Program`]).
//!
//! A document others joined once is open to its links whenever it is open here: the space it lies in is kept beside this device's data,
//! `<the system's data folder>/<program>/together/<document>`. A document that came by a link has an id made of the link, so the same link opens
//! the same document again, with what was typed here in the meantime.

use std::path::PathBuf;

use azlin_together::Right;
use azul::{
    callbacks::{CallbackInfo, RefAny, TimerCallbackInfo, TimerCallbackReturn, Update},
    dom::Dom,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
    widgets::{RichTextDoc, RichTextEditorState},
};
use azul_appkit::l10n::{t, t_args, Arg};
use azul_storage_azul::azul_keyring::AppKeyrings;

use crate::{
    doc::{LiveDoc, Says, Trouble},
    home::Home,
    live::Relay,
    share::{self, Act, Share, ShareHost},
    start::{How, Starting, Wish},
};

/// How often a document that is open with others is looked at (ms).
const LOOK_MS: u64 = 80;
const PREFIX: &str = "shared-";

/// What a program is for its documents that are open with others.
pub trait Program: Sized + 'static {
    /// The name of its folder in the system's data folder.
    const NAME: &'static str;
    fn with_others(&self) -> &WithOthers;
    fn with_others_mut(&mut self) -> &mut WithOthers;
    /// The id of the text the window shows, if it is one that can be shared.
    fn shown(&self) -> Option<String>;
    /// The text of `id`; `None`: it is not open any more.
    fn text(&self, id: &str) -> Option<RichTextDoc>;
    /// Runs `f` on the editor of `id`.
    fn on_editor<R>(&mut self, id: &str, f: impl FnOnce(&mut RichTextEditorState) -> R) -> Option<R>;
    /// Others changed `id`, or the person did: it is to be saved, its pages are old.
    fn changed(&mut self, id: &str);
    /// Shows the document `id` that came by a link; one that is not there yet is an empty one. `false`: there is no room.
    fn show(&mut self, id: &str, info: &mut CallbackInfo, app: &RefAny) -> bool;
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

    fn of_mut(&mut self, id: &str) -> Option<&mut LiveDoc> {
        self.live.iter_mut().find(|(doc, _)| doc == id).map(|(_, live)| live)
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
        let Some(live) = self.of(id) else { return false };
        live.built();
        matches!(live.says(), Says::ReadOnly | Says::Opening) || (!live.may_write() && live.says() != Says::Over)
    }

    /// The program is about to write its file of `id` with this Markdown. To be said each time: a file with another text was changed by
    /// somebody else.
    pub fn saving(&self, id: &str, markdown: &str) {
        if let Some(live) = self.of(id) {
            live.saving(markdown);
        }
    }

    /// The program found `file` in the place of its own file of `id`, which is open with others: the text to show then. `None`: the one it
    /// shows, because nobody changed anything.
    #[must_use]
    pub fn with_file(&self, id: &str, file: &RichTextDoc) -> Option<RichTextDoc> {
        self.of(id).map_or_else(|| Some(file.clone()), |live| live.with_file(file))
    }

    /// The sentence for the status bar: the state of `id`, else who has it open.
    #[must_use]
    pub fn status(&self, id: &str) -> Option<String> {
        let live = self.of(id)?;
        if let Some(key) = share::state_key(live.says()) {
            return Some(t(key));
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

/// Opens document `id` with others. (Once: a second wish for the same document changes nothing.)
fn begin<P: Program>(app: &mut P, id: &str, how: Option<How>) {
    let all = app.with_others();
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
    let all = app.with_others_mut();
    let keyring = all.keyrings.get_or_insert_with(|| AppKeyrings::opened_for("a document that several people write")).background();
    let how = how.unwrap_or_else(|| {
        How::Home(Home { folder: folder.join("space"), state: folder.join("state"), keyring: keyring.clone(), name: person.clone() })
    });
    let wish = Wish { how, own: folder, id: id.to_string(), name: person, relay: Relay::Default, doc };
    all.starting.push((id.to_string(), Starting::new(wish, keyring)));
    app.mark(id, true);
}

/// From a timer of the main window: the document is shown or was opened, and if others joined it before, it is open to
/// them again. (The timer that goes between the others and the editor is made here and not by the button that shares: the sheet is a
/// window of its own, and a timer goes with its window.)
pub fn follow<P: Program>(app: &mut P, info: &mut CallbackInfo, data: &RefAny) {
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
    let Some(invite) = azlin_together::invite::Invite::read(link) else { return false };
    let Some(number) = crate::start::id_of(&invite) else { return false };
    let id = format!("{PREFIX}{number}");
    if app.show(&id, info, data) {
        begin(app, &id, Some(How::Link(invite)));
    }
    true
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
    if share.name.is_empty() {
        share.name = login_name().unwrap_or_default();
    }
    Update::RefreshDom
}

/// The Share sheet, while it is open.
#[must_use]
pub fn sheet<P: Program>(app: &P, data: &RefAny) -> Option<Dom> {
    let all = app.with_others();
    let id = app.shown().unwrap_or_default();
    all.share.open.then(|| share::sheet::<P>(&all.share, all.of(&id), is_guest(&id), data))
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
    let text_file = script.then(|| std::env::var("AZSHARE_TEXT_FILE").ok()).flatten();
    for (id, right) in std::mem::take(&mut app.with_others_mut().wants) {
        match app.with_others_mut().of_mut(&id) {
            Some(live) => live.want_link(right),
            None => app.with_others_mut().wants.push((id, right)),
        }
    }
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
            }
        }
        if script && now.saturating_sub(app.with_others().told) >= 1_000 {
            app.with_others_mut().told = now;
            tell(&live, now);
        }
        // (A document that is not open any more is open to nobody, until it is shown again.)
        let Some(looked) = looked else {
            app.with_others_mut().followed.clear();
            continue;
        };
        app.with_others_mut().live.push((id.clone(), live));
        if looked.changed {
            app.changed(&id);
        }
        if let (Some(file), Some(doc)) = (text_file.as_ref().filter(|_| shown.as_ref() == Some(&id)), app.text(&id)) {
            let new = format!("{file}.new");
            if let Err(e) = std::fs::write(&new, doc.plain_text().as_str()).and_then(|()| std::fs::rename(&new, file)) {
                eprintln!("AZSHARE_TEXT_FILE {file}: {e}");
            }
        }
        if let Some(link) = link {
            info.callback_info.set_clipboard_content(azul_appkit::secret_clipboard::content_of(&link, false));
            app.share().said = Some("azshare-copied");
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

/// A script hears who is there.
fn tell(live: &LiveDoc, now: u64) {
    let place = |at: Option<((u32, u32), (u32, u32))>| at.map_or(String::from("-"), |(caret, _)| format!("{}:{}", caret.0, caret.1));
    let people: Vec<String> = live.people().iter().map(|p| format!("{}@{}", p.name, place(p.caret))).collect();
    println!("AZSHARE_PEOPLE {now} {:?} me@{} {}", live.says(), place(live.place()), people.join(" "));
}
