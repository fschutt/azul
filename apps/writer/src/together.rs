//! A document that several people write at once (azlin-together does the work, azlin-together-ui the window's part): which of the open
//! documents are open with others, the timer that goes between them and the editor, and the Share sheet.
//!
//! A document others joined once is open to its links whenever it is open here: the space it lies in is kept beside this device's data,
//! `<the system's data folder>/AzWriter/together/<document>`. A document that came by a link has an id made of the link, so the same link opens the
//! same document again, with what was typed here in the meantime.

use std::path::PathBuf;

use azlin_together_ui::{
    doc::{LiveDoc, Says},
    home::Home,
    live::Relay,
    share::{self, Act, Share, ShareHost},
    start::{How, Starting, Wish},
};
use azul::{
    callbacks::{CallbackInfo, RefAny, TimerCallbackInfo, TimerCallbackReturn, Update},
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
};
use azul_appkit::l10n::t;
use azul_storage_azul::azul_keyring::AppKeyrings;

use crate::{
    app::{AppState, Screen},
    commands,
    model::DocumentModel,
};

/// How often a document that is open with others is looked at (ms).
const LOOK_MS: u64 = 80;

/// What AzWriter knows of the documents that are open with others.
#[derive(Default)]
pub struct Shared {
    /// By the id of the document.
    pub live: Vec<(String, LiveDoc)>,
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
    wants: Vec<(String, azlin_together::Right)>,
}

impl Shared {
    #[must_use]
    pub fn of(&self, id: &str) -> Option<&LiveDoc> {
        self.live.iter().find(|(doc, _)| doc == id).map(|(_, live)| live)
    }

    fn of_mut(&mut self, id: &str) -> Option<&mut LiveDoc> {
        self.live.iter_mut().find(|(doc, _)| doc == id).map(|(_, live)| live)
    }
}

/// The id of a document that came by a link, from the number of the shared document (32 hex digits).
fn id_of_shared(number: &str) -> String {
    format!("{PREFIX}{number}")
}

const PREFIX: &str = "shared-";

/// Whether a document came by a link: then its host says who may open it.
#[must_use]
pub fn is_guest(id: &str) -> bool {
    id.starts_with(PREFIX)
}

/// Where this device keeps what belongs to document `id` and to nobody else.
fn folder(id: &str) -> Option<PathBuf> {
    let data = azul::file::FilePath::get_data_dir().into_option().map(|dir| PathBuf::from(dir.inner.as_str()))?;
    Some(data.join("AzWriter").join("together").join(id))
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The name the others see: the one in the Share sheet, else the login name.
fn name(st: &AppState) -> String {
    let typed = st.shared.share.name.trim();
    if !typed.is_empty() {
        return typed.to_string();
    }
    login_name().unwrap_or_else(|| t("azshare-guest"))
}

fn login_name() -> Option<String> {
    ["AZWRITER_NAME", "USER", "USERNAME"].iter().filter_map(|key| std::env::var(key).ok()).find(|name| !name.trim().is_empty())
}

/// Opens document `id` with others. (Once: a second wish for the same document changes nothing.)
fn begin(st: &mut AppState, id: &str, how: Option<How>) {
    if st.shared.of(id).is_some() || st.shared.starting.iter().any(|(doc, _)| doc == id) {
        return;
    }
    let Some(folder) = folder(id) else {
        st.notice = t("azshare-state-not-kept");
        return;
    };
    let person = name(st);
    let keyring = st.shared.keyrings.get_or_insert_with(|| AppKeyrings::opened_for("a document that several people write")).background();
    let how = how.unwrap_or_else(|| {
        How::Home(Home { folder: folder.join("space"), state: folder.join("state"), keyring: keyring.clone(), name: person.clone() })
    });
    let doc = st.doc_by_id(id).map(|d| d.doc().clone()).filter(|d| !is_guest(id) || !d.is_blank());
    let wish = Wish { how, own: folder, id: id.to_string(), name: person, relay: Relay::Default, doc };
    st.shared.starting.push((id.to_string(), Starting::new(wish, keyring)));
    if let Some(doc) = st.open.iter_mut().find(|d| d.id == id) {
        doc.collab = true;
    }
}

/// From the timer of the main window: the document is shown or was opened, and if others joined it before, it is open to
/// them again. (The timer that goes between the others and the editor is made here and not by the button that shares: the sheet is a
/// window of its own, and a timer goes with its window.)
pub(crate) fn follow(st: &mut AppState, info: &mut CallbackInfo, app: &RefAny) {
    if !st.shared.ticking && !(st.shared.starting.is_empty() && st.shared.live.is_empty()) {
        st.shared.ticking = true;
        let timer = Timer::create(app.clone(), tick, info.get_system_time_fn())
            .with_interval(Duration::System(SystemTimeDiff::from_millis(LOOK_MS)));
        info.add_timer(TimerId::unique(), timer);
    }
    let Some(id) = st.doc().filter(|d| !d.is_read_only()).map(|d| d.id.clone()) else { return };
    if st.shared.followed == id {
        return;
    }
    st.shared.followed.clone_from(&id);
    if !is_guest(&id) && folder(&id).is_some_and(|f| Home::is_there(&f.join("space"))) {
        begin(st, &id, None);
    }
}

/// Opens the document a link leads to. `false`: it is no such link.
pub(crate) fn join(st: &mut AppState, link: &str) -> bool {
    let Some(invite) = azlin_together::invite::Invite::read(link) else { return false };
    let Some(number) = azlin_together_ui::start::id_of(&invite) else { return false };
    let id = id_of_shared(&number);
    if let Some(at) = st.index_of(&id) {
        st.active = at;
        st.screen = Screen::Editor;
    } else if !commands::show_document(st, DocumentModel::untitled(id.clone())) {
        return true;
    }
    begin(st, &id, Some(How::Link(invite)));
    true
}

/// Document `id` is deleted: with it goes what this device kept to open it to others.
pub(crate) fn forget(st: &mut AppState, id: &str) {
    closed(st, id);
    let is_name = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if let Some(folder) = folder(id).filter(|f| is_name && f.is_dir()) {
        let _ = std::fs::remove_dir_all(folder);
    }
}

/// Document `id` is not open any more.
fn closed(st: &mut AppState, id: &str) {
    st.shared.live.retain(|(doc, _)| doc != id);
    st.shared.starting.retain(|(doc, _)| doc != id);
}

/// Opens or closes the Share sheet of the shown document.
pub(crate) fn toggle_sheet(st: &mut AppState) -> Update {
    st.shared.share.open = !st.shared.share.open;
    st.shared.share.said = None;
    if st.shared.share.name.is_empty() {
        st.shared.share.name = login_name().unwrap_or_default();
    }
    Update::RefreshDom
}

/// The sentence of the shown document for the status bar: its state, else who has it open.
#[must_use]
pub(crate) fn status(st: &AppState) -> Option<String> {
    let id = &st.doc()?.id;
    let live = st.shared.of(id)?;
    if let Some(key) = share::state_key(live.says()) {
        return Some(t(key));
    }
    let names: Vec<String> = live.people().iter().map(share::person_words).collect();
    (!names.is_empty()).then(|| names.join(", "))
}

/// Whether the shown document can only be read, because its host says so.
#[must_use]
pub(crate) fn is_view_only(st: &AppState, id: &str) -> bool {
    st.shared.of(id).is_some_and(|live| matches!(live.says(), Says::ReadOnly | Says::Opening) || (!live.may_write() && live.says() != Says::Over))
}

impl ShareHost for AppState {
    fn share(&mut self) -> &mut Share {
        &mut self.shared.share
    }

    fn live(&mut self) -> Option<&mut LiveDoc> {
        let id = self.doc()?.id.clone();
        self.shared.of_mut(&id)
    }

    fn act(&mut self, info: &mut CallbackInfo, _app: &RefAny, act: Act) -> Update {
        match act {
            Act::Copy(right) => {
                let Some(id) = self.doc().map(|d| d.id.clone()) else { return Update::DoNothing };
                commands::sync_doc(self, info);
                begin(self, &id, None);
                self.shared.share.said = Some("azshare-making");
                self.shared.wants.push((id, right));
            }
            Act::Stop(right) => {
                if let Some(live) = self.live() {
                    live.stop_links(right);
                }
                self.shared.share.said = None;
            }
            Act::Join => {
                let link = self.shared.share.typed.clone();
                if join(self, &link) {
                    self.shared.share = Share { name: std::mem::take(&mut self.shared.share.name), ..Share::default() };
                } else {
                    self.shared.share.said = Some("azshare-no-link");
                }
            }
            Act::Close => self.shared.share.open = false,
        }
        Update::RefreshDom
    }
}

/// Everything that is open with others goes on.
extern "C" fn tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(mut guard) = data.downcast_mut::<AppState>() else { return TimerCallbackReturn::continue_unchanged() };
    let st = &mut *guard;
    let mut refresh = false;
    for (id, mut starting) in std::mem::take(&mut st.shared.starting) {
        match starting.look() {
            None => st.shared.starting.push((id, starting)),
            Some(Ok(live)) => {
                st.shared.live.push((id, live));
                refresh = true;
            }
            Some(Err(why)) => {
                st.notice = why;
                if let Some(doc) = st.open.iter_mut().find(|d| d.id == id) {
                    doc.collab = false;
                }
                refresh = true;
            }
        }
    }
    let now = now();
    // Nobody sits in front of a run without a window: a script reads what it needs, and takes the network away.
    let script = std::env::var("AZ_BACKEND").is_ok_and(|b| b == "headless");
    let off = script.then(|| std::env::var("AZWRITER_OFFLINE_FILE").ok()).flatten().is_some_and(|file| PathBuf::from(file).exists());
    let shown = st.doc().map(|d| d.id.clone()).filter(|_| st.screen == Screen::Editor);
    for (id, right) in std::mem::take(&mut st.shared.wants) {
        match st.shared.of_mut(&id) {
            Some(live) => live.want_link(right),
            None => st.shared.wants.push((id, right)),
        }
    }
    let mut gone = Vec::new();
    for (id, live) in &mut st.shared.live {
        let Some(doc) = st.open.iter_mut().find(|d| d.id == *id) else {
            gone.push(id.clone());
            continue;
        };
        if off != live.live.is_off() {
            live.live.set_off(off);
        }
        let looked = live.look(&mut doc.editor, &mut info.callback_info, shown.as_ref() == Some(id), now);
        if looked.changed {
            doc.touch();
        }
        if let Some(link) = live.link() {
            info.callback_info.set_clipboard_content(azul_appkit::secret_clipboard::content_of(&link, false));
            st.shared.share.said = Some("azshare-copied");
            refresh = true;
            if script {
                println!("AZWRITER_LINK {link}");
            }
        }
        refresh |= looked.people || looked.update != Update::DoNothing;
        if script && now.saturating_sub(st.shared.told) >= 1_000 {
            st.shared.told = now;
            let place = |at: Option<((u32, u32), (u32, u32))>| at.map_or(String::from("-"), |(caret, _)| format!("{}:{}", caret.0, caret.1));
            let people: Vec<String> = live.people().iter().map(|p| format!("{}@{}", p.name, place(p.caret))).collect();
            println!("AZWRITER_PEOPLE {now} {:?} me@{} {}", live.says(), place(live.place()), people.join(" "));
        }
    }
    gone.iter().for_each(|id| closed(st, id));
    if refresh {
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}
