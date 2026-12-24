//! What a person chose for all Azlin apps: the design, light or dark, the language and the size of the text (feature `azul`). It is
//! kept in the shared config (`~/.azlin/config.json`, [`crate::azlin_config`]).
//!
//! - One choice changes one key of the file ([`choose`]). An app that saves something of its own never writes a look: it would put
//!   the one back that it started with, over what was chosen in another app since.
//! - An app that runs takes over what was chosen in another one within a second ([`watch`]). A switch of the command line
//!   (`--mode dark`) wins for its run.
//! - Cancel on a settings page takes back what was chosen on it, and nothing else ([`Tries`]): what nobody had chosen before is open
//!   again, and what was chosen in another app meanwhile stays.

use std::{
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::SystemTime,
};

use azul::{
    css::{AccessibilityPreferences, DarkLightMode},
    option::{OptionDarkLightMode, OptionF32},
    prelude::*,
    task::{Timer, TimerId},
    time::{Duration, SystemTimeDiff},
};

use crate::{
    args::{Choice, ChoiceOf, LanguagePref, LookChange, ModePref, TextSize, Theme},
    azlin_config::{AzlinConfig, ConfigState},
    ui::{save_settings, save_with, Kit},
};

/// What the shared config says of the look; `None`: nobody chose it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Look {
    pub(crate) theme: Option<Theme>,
    pub(crate) mode: Option<ModePref>,
    pub(crate) language: Option<LanguagePref>,
    pub(crate) text_size: Option<TextSize>,
}

impl Look {
    pub(crate) fn of(config: &AzlinConfig) -> Look {
        Look { theme: config.theme, mode: config.mode, language: config.language, text_size: config.text_size }
    }

    fn get(self, of: ChoiceOf) -> Option<Choice> {
        match of {
            ChoiceOf::Theme => self.theme.map(Choice::Theme),
            ChoiceOf::Mode => self.mode.map(Choice::Mode),
            ChoiceOf::Language => self.language.map(Choice::Language),
            ChoiceOf::TextSize => self.text_size.map(Choice::TextSize),
        }
    }

    /// The change that makes a file say of `of` what this says.
    fn at(self, of: ChoiceOf) -> LookChange {
        self.get(of).map_or(LookChange::Open(of), LookChange::Chosen)
    }

    fn put(&mut self, change: LookChange) {
        match change {
            LookChange::Chosen(Choice::Theme(theme)) => self.theme = Some(theme),
            LookChange::Chosen(Choice::Mode(mode)) => self.mode = Some(mode),
            LookChange::Chosen(Choice::Language(language)) => self.language = Some(language),
            LookChange::Chosen(Choice::TextSize(size)) => self.text_size = Some(size),
            LookChange::Open(ChoiceOf::Theme) => self.theme = None,
            LookChange::Open(ChoiceOf::Mode) => self.mode = None,
            LookChange::Open(ChoiceOf::Language) => self.language = None,
            LookChange::Open(ChoiceOf::TextSize) => self.text_size = None,
        }
    }

    pub(crate) fn choices(self) -> Vec<Choice> {
        ChoiceOf::ALL.into_iter().filter_map(|of| self.get(of)).collect()
    }

    /// What changed since the file said `before`. Not the rest: an app may show another mode than the file says until a person
    /// chooses one (`ui::mode_until_chosen`), and a new language does not change that.
    pub(crate) fn since(self, before: Look) -> Vec<LookChange> {
        ChoiceOf::ALL.into_iter().filter(|of| self.get(*of) != before.get(*of)).map(|of| self.at(of)).collect()
    }
}

/// What was chosen in this app since its settings page opened, and what the shared config said then: what Cancel takes back.
#[derive(Clone, Debug, Default)]
pub(crate) struct Tries {
    found: Look,
    chosen: Vec<ChoiceOf>,
}

impl Tries {
    pub(crate) fn new(found: Look) -> Tries {
        Tries { found, chosen: Vec::new() }
    }

    fn chose(&mut self, of: ChoiceOf) {
        if !self.chosen.contains(&of) {
            self.chosen.push(of);
        }
    }

    /// Another app changed it: that is the newer word, and Cancel leaves it.
    fn overtaken(&mut self, change: LookChange) {
        self.found.put(change);
        self.chosen.retain(|of| *of != change.of());
    }

    pub(crate) fn way_back(&self) -> Vec<LookChange> {
        self.chosen.iter().map(|of| self.found.at(*of)).collect()
    }
}

/// Whether the file was asked to take a change yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tried {
    NotYet,
    /// The file could not be written. It is tried again with the next save, and the windows go on taking over what other apps choose.
    InVain,
}

struct Asked {
    /// Counts up, in the order in which they were made.
    number: u64,
    change: LookChange,
    tried: Tried,
}

#[derive(Default)]
struct Waiting {
    last: u64,
    asked: Vec<Asked>,
}

/// The choices on their way into the shared config.
pub(crate) struct SharedLook {
    path: PathBuf,
    /// What the file said when this app last read it, and what this app wrote since.
    said: Mutex<Look>,
    /// One leaves the list when it is written.
    waiting: Mutex<Waiting>,
    /// Held while the file is written, so that a later choice is never written before an earlier one.
    writer: Mutex<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SharedLook {
    pub(crate) fn new(path: PathBuf, said: Look) -> SharedLook {
        SharedLook { path, said: Mutex::new(said), waiting: Mutex::default(), writer: Mutex::new(()) }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// What the file said when this app last read it, and what this app wrote since.
    pub(crate) fn said(&self) -> Look {
        *lock(&self.said)
    }

    /// What the file says once it has taken what waits.
    pub(crate) fn will_say(&self) -> Look {
        let mut look = self.said();
        for asked in &lock(&self.waiting).asked {
            look.put(asked.change);
        }
        look
    }

    /// Remembers `changes` for the next [`SharedLook::write`]; whether there is something to write.
    pub(crate) fn ask(&self, changes: &[LookChange]) -> bool {
        let mut waiting = lock(&self.waiting);
        for change in changes {
            waiting.last += 1;
            let number = waiting.last;
            waiting.asked.push(Asked { number, change: *change, tried: Tried::NotYet });
        }
        !waiting.asked.is_empty()
    }

    /// Whether a choice is on its way to the file: what the file says is older than what the window shows.
    fn is_ahead(&self) -> bool {
        lock(&self.waiting).asked.iter().any(|asked| asked.tried == Tried::NotYet)
    }

    /// The file says what another app chose: a choice of this one that never got there is older.
    fn overtaken(&self, of: ChoiceOf) {
        lock(&self.waiting).asked.retain(|asked| asked.tried == Tried::NotYet || asked.change.of() != of);
    }

    /// Writes what waits (on a worker thread). Nothing waits any more when another worker took it along.
    pub(crate) fn write(&self) -> std::io::Result<()> {
        let _one_at_a_time = lock(&self.writer);
        let (changes, last) = {
            let waiting = lock(&self.waiting);
            (waiting.asked.iter().map(|asked| asked.change).collect::<Vec<LookChange>>(), waiting.last)
        };
        if changes.is_empty() {
            return Ok(());
        }
        let written = AzlinConfig::choose(&self.path, &changes);
        let mut waiting = lock(&self.waiting);
        match written {
            Ok(_config) => {
                waiting.asked.retain(|asked| asked.number > last);
                // Only what this app wrote: what another app chose since the last look is still news for the next one.
                let mut said = lock(&self.said);
                for change in &changes {
                    said.put(*change);
                }
                Ok(())
            }
            Err(e) => {
                for asked in waiting.asked.iter_mut().filter(|asked| asked.number <= last) {
                    asked.tried = Tried::InVain;
                }
                Err(e)
            }
        }
    }
}

/// The mode azul is told: `None` follows the system.
pub(crate) fn mode_option(mode: ModePref) -> OptionDarkLightMode {
    match mode {
        ModePref::System => OptionDarkLightMode::None,
        ModePref::Light => OptionDarkLightMode::Some(DarkLightMode::Light),
        ModePref::Dark => OptionDarkLightMode::Some(DarkLightMode::Dark),
    }
}

/// Shows `choice` in the windows of this app, at once.
pub(crate) fn show(info: &mut CallbackInfo, choice: Choice) {
    match choice {
        Choice::Theme(theme) => info.set_theme(theme.name()),
        Choice::Mode(mode) => info.set_mode(mode_option(mode)),
        Choice::Language(language) => info.set_locale(language.tag()),
        Choice::TextSize(size) => show_text_size(info, size),
    }
}

fn show_text_size(info: &mut CallbackInfo, size: TextSize) {
    let text_scale = size.factor().map_or(OptionF32::None, OptionF32::Some);
    info.set_accessibility_override(AccessibilityPreferences { text_scale, ..AccessibilityPreferences::default() }, true);
}

/// Whether `choice` is one that this app takes: a pinned app has a design of its own.
pub(crate) fn takes(kit: &Kit, choice: Choice) -> bool {
    match choice {
        Choice::Theme(_) => kit.pinned_theme.is_none(),
        Choice::Mode(_) | Choice::Language(_) | Choice::TextSize(_) => true,
    }
}

/// A person chose `choice` in this app: every window shows it at once, it is kept for all Azlin apps, and it wins over a switch of the
/// command line from now on.
pub(crate) fn choose(kit_ref: &RefAny, info: &mut CallbackInfo, choice: Choice) {
    let mut kit = kit_ref.clone();
    {
        let Some(mut guard) = kit.downcast_mut::<Kit>() else {
            return;
        };
        let k: &mut Kit = &mut guard;
        if !takes(k, choice) {
            return;
        }
        k.settings.choose(choice);
        k.args.forget(choice);
        if let Some(tries) = &mut k.tries {
            tries.chose(choice.of());
        }
    }
    show(info, choice);
    save_with(kit_ref, info, &[LookChange::Chosen(choice)]);
}

// ==== What was chosen in another app ====

/// How often the shared config is looked at.
const LOOK_EVERY_MS: u64 = 1000;
/// A file that changed less than this ago is read again at the next look.
const SETTLED_AFTER: std::time::Duration = std::time::Duration::from_secs(3);

/// The file as it was last looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stamp {
    /// There is none.
    Absent,
    /// Changed at this time, this long.
    Changed(SystemTime, u64),
    /// The system does not say. The file is not read then; the next look asks again.
    NotKnown,
}

impl Stamp {
    pub(crate) fn of(path: &Path) -> Stamp {
        match std::fs::metadata(path) {
            Ok(file) => file.modified().map_or(Stamp::NotKnown, |at| Stamp::Changed(at, file.len())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Stamp::Absent,
            Err(_) => Stamp::NotKnown,
        }
    }

    /// Whether a second change would show: some disks count the time of a file in steps of two seconds, and a change in the same step
    /// has the same stamp.
    fn is_settled(self, now: SystemTime) -> bool {
        match self {
            Stamp::Absent | Stamp::NotKnown => true,
            // a time that lies ahead is one of a clock that was set: it says nothing of now
            Stamp::Changed(at, _) => now.duration_since(at).map_or(true, |age| age > SETTLED_AFTER),
        }
    }
}

struct Watch {
    kit: RefAny,
    /// The file as it was last looked at; `None`: not yet, or a moment after it changed.
    seen: Option<Stamp>,
}

/// Looks every second whether another app wrote the shared config, and shows what was chosen there. An app without a shared config
/// (`AZLIN_CONFIG=off`, a `--shot` run) has nothing to look at.
pub(crate) fn watch(kit_ref: &RefAny, info: &mut CallbackInfo) {
    let mut kit = kit_ref.clone();
    if !kit.downcast_ref::<Kit>().is_some_and(|k| k.shared.is_some()) {
        return;
    }
    let timer = Timer::create(RefAny::new(Watch { kit: kit_ref.clone(), seen: None }), on_look, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(LOOK_EVERY_MS)));
    info.add_timer(TimerId::unique(), timer);
}

/// What this app shows of `of` while nobody has chosen it.
fn by_itself(kit: &Kit, of: ChoiceOf) -> Choice {
    match of {
        ChoiceOf::Theme => Choice::Theme(Theme::default()),
        ChoiceOf::Mode => Choice::Mode(kit.mode_by_itself),
        ChoiceOf::Language => Choice::Language(LanguagePref::System),
        ChoiceOf::TextSize => Choice::TextSize(TextSize::System),
    }
}

/// What this app makes of `changes`: the ones it takes.
pub(crate) fn heard(kit: &Kit, changes: &[LookChange]) -> Vec<Choice> {
    let choice = |change: &LookChange| match *change {
        LookChange::Chosen(choice) => choice,
        LookChange::Open(of) => by_itself(kit, of),
    };
    changes.iter().map(choice).filter(|choice| takes(kit, *choice)).collect()
}

/// Whether the windows show `choice`, or something that wins over it: a switch of the command line wins for its run.
pub(crate) fn shows(kit: &Kit, choice: Choice) -> bool {
    match choice {
        Choice::Theme(theme) => kit.args.theme.is_some() || kit.settings.theme == theme,
        Choice::Mode(mode) => kit.args.mode.is_some() || kit.settings.mode == mode,
        Choice::Language(language) => kit.args.language.is_some() || kit.settings.language() == language,
        Choice::TextSize(size) => kit.settings.text_size() == size,
    }
}

/// The file says `look` now: the choices that the windows are to show. An open settings page is told too: Cancel leaves what another app
/// chose.
pub(crate) fn take_in(k: &mut Kit, shared: &SharedLook, look: Look) -> Vec<Choice> {
    let changes = look.since(shared.said());
    *lock(&shared.said) = look;
    for change in &changes {
        shared.overtaken(change.of());
        if let Some(tries) = &mut k.tries {
            tries.overtaken(*change);
        }
    }
    let heard = heard(k, &changes);
    if let Some(snapshot) = &mut k.snapshot {
        for choice in &heard {
            snapshot.take_over(*choice);
        }
    }
    let news: Vec<Choice> = heard.into_iter().filter(|choice| !shows(k, *choice)).collect();
    for choice in &news {
        k.settings.choose(*choice);
    }
    news
}

extern "C" fn on_look(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(mut watch) = data.downcast_mut::<Watch>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let mut kit = watch.kit.clone();
    let Some(mut k) = kit.downcast_mut::<Kit>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let Some(shared) = k.shared.clone() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    // a choice of this window that is not in the file yet is newer than the file
    if shared.is_ahead() {
        return TimerCallbackReturn::continue_unchanged();
    }
    let now = Stamp::of(shared.path());
    if Some(now) == watch.seen {
        return TimerCallbackReturn::continue_unchanged();
    }
    watch.seen = Some(now).filter(|stamp| stamp.is_settled(SystemTime::now()));
    let config = match AzlinConfig::read(shared.path()) {
        ConfigState::Ok { config, .. } => config,
        // no file, or one that is no config: the windows stay as they are
        ConfigState::Absent | ConfigState::Broken { .. } => return TimerCallbackReturn::continue_unchanged(),
    };
    let look = Look::of(&config);
    let open_again = look.since(shared.said()).iter().any(|change| matches!(change, LookChange::Open(_)));
    let news = take_in(&mut k, &shared, look);
    drop(k);
    if open_again {
        // the app's own file still has what it had taken over, and would show it at the next start
        save_settings(&watch.kit, &mut info.callback_info);
    }
    if news.is_empty() {
        return TimerCallbackReturn::continue_unchanged();
    }
    for choice in news {
        show(&mut info.callback_info, choice);
    }
    TimerCallbackReturn::continue_and_refresh_dom()
}

/// What the main window needs at its start besides the design and the mode, which are in the app's config: the language and the size of
/// the text.
pub(crate) fn show_at_start(kit_ref: &RefAny, info: &mut CallbackInfo) {
    let mut kit = kit_ref.clone();
    let Some((language, size)) = kit.downcast_ref::<Kit>().map(|k| (k.language(), k.settings.text_size())) else {
        return;
    };
    if language != LanguagePref::System {
        show(info, Choice::Language(language));
    }
    if size != TextSize::System {
        show(info, Choice::TextSize(size));
    }
}

#[cfg(test)]
#[path = "shared_look_test.rs"]
mod shared_look_test;
