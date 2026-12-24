//! What a person chose for all Azlin apps: the design, light or dark, the language and the size of the text (feature `azul`). It is
//! kept in the shared config (`~/.azlin/config.json`, [`crate::azlin_config`]).
//!
//! - One choice changes one key of the file ([`choose`]). An app that saves something of its own never writes a look: it would put
//!   the one back that it started with, over what was chosen in another app since.
//! - An app that runs takes over what was chosen in another one within a second ([`watch`]). A switch of the command line
//!   (`--mode dark`) wins for its run.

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
    args::{Choice, LanguagePref, ModePref, TextSize, Theme},
    azlin_config::{AzlinConfig, ConfigState},
    ui::{save_with, Kit},
};

/// What the shared config says of the look; `None`: nobody chose it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Look {
    pub(crate) theme: Option<Theme>,
    pub(crate) mode: Option<ModePref>,
    pub(crate) language: Option<LanguagePref>,
    pub(crate) text_size: Option<TextSize>,
}

/// `now`, when it is another one than `before`.
fn changed<T: PartialEq>(now: Option<T>, before: Option<T>) -> Option<T> {
    now.filter(|now| before.as_ref() != Some(now))
}

impl Look {
    pub(crate) fn of(config: &AzlinConfig) -> Look {
        Look { theme: config.theme, mode: config.mode, language: config.language, text_size: config.text_size }
    }

    pub(crate) fn choices(self) -> Vec<Choice> {
        let said = [
            self.theme.map(Choice::Theme),
            self.mode.map(Choice::Mode),
            self.language.map(Choice::Language),
            self.text_size.map(Choice::TextSize),
        ];
        said.into_iter().flatten().collect()
    }

    /// What was chosen since the file said `before`. Not the rest: an app may show another mode than the file says until a person
    /// chooses one (`ui::mode_until_chosen`), and a new language does not change that.
    pub(crate) fn since(self, before: Look) -> Look {
        Look {
            theme: changed(self.theme, before.theme),
            mode: changed(self.mode, before.mode),
            language: changed(self.language, before.language),
            text_size: changed(self.text_size, before.text_size),
        }
    }
}

/// The choices on their way into the shared config.
pub(crate) struct SharedLook {
    path: PathBuf,
    /// What the file said when the app started.
    at_start: Look,
    /// In the order in which they were made; one leaves the list when it was written, or when it could not be.
    waiting: Mutex<Vec<Choice>>,
    /// Held while the file is written, so that a later choice is never written before an earlier one.
    writer: Mutex<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SharedLook {
    pub(crate) fn new(path: PathBuf, at_start: Look) -> SharedLook {
        SharedLook { path, at_start, waiting: Mutex::new(Vec::new()), writer: Mutex::new(()) }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn at_start(&self) -> Look {
        self.at_start
    }

    /// Remembers `choices` for the next [`SharedLook::write`].
    pub(crate) fn ask(&self, choices: &[Choice]) {
        lock(&self.waiting).extend_from_slice(choices);
    }

    /// Whether a choice is not in the file yet: what the file says is older than what the window shows.
    fn is_ahead(&self) -> bool {
        !lock(&self.waiting).is_empty()
    }

    /// Writes what waits (on a worker thread). Nothing waits any more when another worker took it along.
    pub(crate) fn write(&self) -> std::io::Result<()> {
        let _one_at_a_time = lock(&self.writer);
        let choices = lock(&self.waiting).clone();
        if choices.is_empty() {
            return Ok(());
        }
        let written = AzlinConfig::choose(&self.path, &choices);
        lock(&self.waiting).drain(..choices.len());
        written.map(|_config| ())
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
    }
    show(info, choice);
    save_with(kit_ref, info, &[choice]);
}

// ==== What was chosen in another app ====

/// How often the shared config is looked at.
const LOOK_EVERY_MS: u64 = 1000;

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
}

struct Watch {
    kit: RefAny,
    /// The file as it was last looked at; `None`: not yet.
    seen: Option<Stamp>,
    /// What it said then.
    said: Look,
}

/// Looks every second whether another app wrote the shared config, and shows what was chosen there. An app without a shared config
/// (`AZLIN_CONFIG=off`, a `--shot` run) has nothing to look at.
pub(crate) fn watch(kit_ref: &RefAny, info: &mut CallbackInfo) {
    let mut kit = kit_ref.clone();
    let Some(said) = kit.downcast_ref::<Kit>().and_then(|k| k.shared.as_ref().map(|shared| shared.at_start())) else {
        return;
    };
    let timer = Timer::create(RefAny::new(Watch { kit: kit_ref.clone(), seen: None, said }), on_look, info.get_system_time_fn())
        .with_interval(Duration::System(SystemTimeDiff::from_millis(LOOK_EVERY_MS)));
    info.add_timer(TimerId::unique(), timer);
}

/// What of `chosen` this app takes and does not show yet: a switch of the command line wins for its run.
pub(crate) fn news(kit: &Kit, chosen: Look) -> Vec<Choice> {
    let shows = |choice: Choice| match choice {
        Choice::Theme(theme) => kit.args.theme.is_some() || kit.settings.theme == theme,
        Choice::Mode(mode) => kit.args.mode.is_some() || kit.settings.mode == mode,
        Choice::Language(language) => kit.args.language.is_some() || kit.settings.language() == language,
        Choice::TextSize(size) => kit.settings.text_size() == size,
    };
    chosen.choices().into_iter().filter(|choice| takes(kit, *choice) && !shows(*choice)).collect()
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
    let now = Some(Stamp::of(shared.path()));
    if now == watch.seen {
        return TimerCallbackReturn::continue_unchanged();
    }
    watch.seen = now;
    let config = match AzlinConfig::read(shared.path()) {
        ConfigState::Ok { config, .. } => config,
        // no file, or one that is no config: the windows stay as they are
        ConfigState::Absent | ConfigState::Broken { .. } => return TimerCallbackReturn::continue_unchanged(),
    };
    let look = Look::of(&config);
    let news = news(&k, look.since(watch.said));
    watch.said = look;
    if news.is_empty() {
        return TimerCallbackReturn::continue_unchanged();
    }
    for choice in news {
        k.settings.choose(choice);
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
