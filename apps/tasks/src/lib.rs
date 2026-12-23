//! AzTasks: to-dos and reminders on the public azul API, a heavy app on azul's app frame (the widget
//! family every heavy Azlin app shares: `AppFrame`, `Sidebar`, `Preview`, `LocationBar`, `ActionSheet`):
//!
//! - the SIDEBAR (`ui_sidebar.rs`, the plan is `nav.rs`): smart lists with counts (Today, Upcoming,
//!   Scheduled, Flagged, All, Completed), the lists in their groups, the tags; a search line; collapsed
//!   it is the 18 px rail with quick-access buttons (New task last, nearest the thumb);
//! - the MAIN VIEW (`list.rs`, `layouts.rs`): a quick-add line that reads "Pay rent tomorrow 9am #home
//!   !high" (`parse.rs`, English and German) with chips of what it recognized, the tasks in sections,
//!   each row with its check box, priority, flag, due chip (red when overdue), repeat, list, steps,
//!   tags, files and notes; multi-select, drag to reorder; or a list's board, or the planned month;
//! - the PREVIEW (`ui_preview.rs`, `detail.rs`, `listedit.rs`): the task itself, its schedule, steps,
//!   notes, properties and files behind (?) buttons; the selection and the Preview follow the task at
//!   the top edge of the list while it scrolls (a phone's bottom pane too);
//! - the RIBBON (`ui_ribbon.rs`: Home and View - the views, the sorting, the sharing, the recurring
//!   rules) with File as the LOCATION (`ui_location.rs`; File's old items - settings, import and
//!   export, shortcuts, about, close - behind its `...`: `ui_more.rs`, a menu on a desktop and the
//!   quick-action sheet of `ui_sheet.rs` on a phone), the To-Do bar, the footer (`ui_status.rs`), the
//!   bar (Cmd+F: search the tasks, "/" runs a command) - `ui_bar.rs`, `bar_commands.rs`, `chrome.rs`, `backstage.rs`.
//!
//! The frame is `ui_frame.rs`; the commands every control runs are `chrome::Command`.
//!
//! Durable data are files in the layout of the user's S3 bucket (the azlin cloud storage
//! split): `tasks/<list>/<task>.json`, `tasks/<list>/list.json`, attachments next to their
//! task, `tasks/settings.json` (`model.rs`), written through `azlin-storage`'s `LocalDrive`
//! from an azul `Thread` (`store.rs`, `jobs.rs`), never from a callback. A completed
//! repeating task leaves its next occurrence behind (`recur.rs`). Reminders (`reminders.rs`)
//! show as a banner in the window and as an OS notification while the app runs.
//!
//! Environment: `AZTASKS_DATA` - the data folder (default `AZLIN_DATA`, the Azlin apps' data
//! root, else `<user data dir>/Azlin`);
//! `AZTASKS_TICK_MS` - how often reminders are checked (default 5000);
//! `AZTASKS_FORM=phone|desktop` - build the phone's layout or the desktop's whatever the window is
//! (the pictures and the scenario files of a desktop window use it for the phone preset).
//! Command line: `args.rs` (`--sample`, `--data`, `--screen`, `--theme`, `--mode`, `--view`,
//! `--size`). On stdout, for scripts: see `state.rs` and `jobs.rs`, plus `AZTASKS_REMINDER
//! <task>` and `AZTASKS_NOTIFICATION <kind> <task>`.

pub mod appearance;
pub mod args;
mod bar_commands;
pub mod backstage;
pub mod chrome;
pub mod detail;
pub mod e2e_ops;
pub mod ids;
mod import_other;
pub mod jobs;
pub mod l10n;
#[cfg(test)]
mod l10n_tests;
pub mod layouts;
pub mod list;
pub mod listedit;
pub mod model;
pub mod nav;
pub mod parse;
/// A to-do's repeat lives in the shared PIM crate.
pub use azul_pim::repeat as recur;
pub mod reminders;
pub mod repeat_form;
pub mod sample;
mod sample_de;
pub mod schedule;
pub mod share;
pub mod state;
pub mod store;
mod ui_bar;
pub mod ui_frame;
pub mod ui_kept;
pub mod ui_location;
pub mod ui_more;
pub mod ui_preview;
pub mod ui_ribbon;
pub mod ui_sheet;
pub mod ui_sidebar;
pub mod ui_status;
pub mod views;
// To-dos as iCalendar: azlin-pim's, shared with the Azlin Bridge's CalDAV task lists.
pub use azul_pim::vtodo;

use std::{path::PathBuf, sync::Arc};

use azul::{
    css::DarkLightMode,
    dom::{DomNodeId, ScrollIntoViewOptions, VirtualKeyCode},
    file::FilePath,
    notification::{Notification, NotificationEventType, NotificationSound},
    option::OptionDarkLightMode,
    prelude::*,
    shells::{ShellThemeAccent, ShellThemeScope},
    str::String as AzString,
    time::SystemTimeDiff,
    window::{PlatformCapability, WindowDecorations},
};
use azul_storage::{Drive, LocalDrive};

use crate::{
    args::{Args, Screen},
    chrome::Command,
    state::{Page, Tasks},
    views::{Smart, View},
};

/// The environment variable that asks for the phone's layout (`phone`) or the desktop's (`desktop`)
/// whatever the window is: what the scenarios and the pictures of a desktop window use for the phone
/// preset.
pub const FORM_VAR: &str = "AZTASKS_FORM";

/// The data folder's variable.
const DATA_VAR: &str = "AZTASKS_DATA";
/// The reminder tick's variable and default.
const TICK_VAR: &str = "AZTASKS_TICK_MS";
const TICK_MS: u64 = 5000;
/// The folder in the user's data folder when nothing else names one: the Azlin apps share
/// it (`notes/`, `tasks/`, ...), as they will share the user's bucket.
const DATA_DIR: &str = "Azlin";

/// Runs `f` on the app state; then drains the write queue and rebuilds.
pub(crate) fn with_tasks(
    data: &mut RefAny,
    info: &mut CallbackInfo,
    f: impl FnOnce(&mut CallbackInfo, &RefAny, &mut Tasks),
) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<Tasks>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    f(info, &app, s);
    jobs::pump(info, &app, s);
    Update::RefreshDom
}

// ==== Layout ====

extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // Reading the mode and the theme makes a switch of either rebuild the window; the layout's
    // language says the words (a switch of it too).
    let dark = matches!(info.get_mode(), DarkLightMode::Dark);
    let theme = info.get_theme().as_str().to_string();
    let app = data.clone();
    // Whether this layout is a phone's, by the engine's rule (it sees a desktop window that simulates a
    // phone): what an event handler asks.
    if let Some(mut s) = data.downcast_mut::<Tasks>() {
        s.phone = azul_appkit::form::phone_of(s.form);
        // a window that turned into a phone's (or a desktop's again) gets the sidebar of that form
        let s = &mut *s;
        azul_appkit::shell::follow_form_factor(&mut s.form_seen, &mut s.sidebar, s.phone);
    }
    let Some(guard) = data.downcast_ref::<Tasks>() else {
        return Dom::create_body();
    };
    let s = &*guard;
    let now = state::now();

    // The frame; File's pages (settings, shortcuts, about) are its body in place of the tasks while one is open.
    let content = ui_frame::frame(s, &app, &info, now, &theme, dark);
    let root = Dom::create_div()
        .with_css("position: relative; display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;")
        .with_child(content);
    // Ctrl or Cmd with F takes the keyboard to the bar from anywhere in the window
    let root = azul_appkit::command_bar::attach_shortcut::<Tasks>(root, &app);
    // LOOK: a hand-styled <body> kept the UA's 8 px margin (a white strip at the left and
    // bottom); the theme scope's own body (SMALL6) fills the window.
    ShellThemeScope::create(root)
        .with_accent(ShellThemeAccent::Leaf)
        .body()
        .with_callback(EventFilter::Window(WindowEventFilter::VirtualKeyDown), app.clone(), on_key)
        .with_callback(
            EventFilter::Window(WindowEventFilter::DroppedFile),
            app.clone(),
            detail::on_file_dropped,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::WindowFocusReceived),
            app.clone(),
            on_window_focus,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::CloseRequested),
            app,
            on_close_requested,
        )
}

/// The user is back at the window: what another device or program changed meanwhile is read.
extern "C" fn on_window_focus(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    if let Some(mut s) = data.downcast_mut::<Tasks>() {
        if s.reading.is_over() {
            jobs::look(&mut info, &app, &mut s);
        }
    }
    Update::DoNothing
}

/// The window is asked to close (its close button, Cmd+Q): what was typed into the detail pane
/// is kept first (a close is no blur), then the close waits until the queued writes landed
/// (`jobs.rs` closes the window then) and says once what did not land. Without the hold the
/// batch in flight was stopped and every write queued behind it was lost.
extern "C" fn on_close_requested(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<Tasks>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    s.commit_drafts();
    s.end_undo();
    let failures = s.queue.failures().len();
    match s.close_hold.request(s.is_busy(), failures) {
        store::MainClose::Close => Update::DoNothing,
        store::MainClose::Wait => {
            println!("AZTASKS_CLOSE_WAITS {}", s.queue.pending() + s.queue.in_flight());
            jobs::pump(&mut info, &app, s);
            // Last: the veto rides on whatever this callback queued.
            info.prevent_window_close();
            Update::DoNothing
        }
        store::MainClose::Tell => {
            s.files.last_error = azul_appkit::l10n::t_args(
                "aztasks-changes-not-written",
                &[("count", azul_appkit::l10n::Arg::from(failures))],
            );
            info.prevent_window_close();
            Update::RefreshDom
        }
    }
}

// ==== Keyboard ====

/// Where the keyboard focus is, for the single-key shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    /// Nothing has the focus, or a task row has: every single key is a command.
    Free,
    /// A control that is no text field (a button, a tree row): N and Delete are commands;
    /// Space, Backspace and Alt+arrows stay the control's.
    Control,
    /// A text field: only Cmd keys are commands.
    Typing,
}

/// The command a key press means, if any.
fn command_of(key: VirtualKeyCode, cmd: bool, alt: bool, focus: Focus) -> Option<Command> {
    if cmd {
        let smart = |n: usize| Some(Command::Show(Smart::ALL[n]));
        return match key {
            VirtualKeyCode::N => Some(Command::NewTask),
            VirtualKeyCode::Comma => Some(Command::Settings),
            VirtualKeyCode::Key1 => smart(0),
            VirtualKeyCode::Key2 => smart(1),
            VirtualKeyCode::Key3 => smart(2),
            VirtualKeyCode::Key4 => smart(3),
            VirtualKeyCode::Key5 => smart(4),
            VirtualKeyCode::Key6 => smart(5),
            _ => None,
        };
    }
    let free = focus == Focus::Free;
    match key {
        VirtualKeyCode::N if focus != Focus::Typing => Some(Command::NewTask),
        VirtualKeyCode::Delete if focus != Focus::Typing => Some(Command::Delete),
        VirtualKeyCode::Back if free => Some(Command::Delete),
        VirtualKeyCode::Space if free => Some(Command::Complete),
        VirtualKeyCode::Up if alt && free => Some(Command::MoveUp),
        VirtualKeyCode::Down if alt && free => Some(Command::MoveDown),
        _ => None,
    }
}

extern "C" fn on_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(key) = info.get_current_keyboard_state().current_virtual_keycode.into_option() else {
        return Update::DoNothing;
    };
    let mods = info.get_key_modifiers();
    let cmd = mods.primary_down();
    let focus = match info.get_focused_node().into_option() {
        None => Focus::Free,
        Some(node) => {
            let row = info
                .get_node_id(node)
                .into_option()
                .is_some_and(|id| ids::is_task_row(id.as_str()));
            let typing = info
                .get_node_attribute(node, "contenteditable")
                .into_option()
                .is_some_and(|v| v.as_str() == "true");
            if typing {
                Focus::Typing
            } else if row {
                Focus::Free
            } else {
                Focus::Control
            }
        }
    };
    let free = focus == Focus::Free;
    // Cmd+7 .. Cmd+9: the first three lists.
    let list_key = match key {
        VirtualKeyCode::Key7 => Some(0),
        VirtualKeyCode::Key8 => Some(1),
        VirtualKeyCode::Key9 => Some(2),
        _ => None,
    };
    if let (true, Some(n)) = (cmd, list_key) {
        info.prevent_default();
        return with_tasks(&mut data, &mut info, |_info, _app, s| {
            let order = views::lists_in_nav_order(&s.lists);
            if let Some(&li) = order.get(n) {
                let id = s.lists[li].id.clone();
                s.show(View::List(id));
            }
        });
    }
    if key == VirtualKeyCode::Escape {
        return with_tasks(&mut data, &mut info, |info, _app, s| {
            // The system's BACK arrives as an Escape: a phone's open drawer closes first (`AppFrame`), and a step back in the app
            // does not leave it as well.
            if info.is_system_back() {
                if s.phone && s.sidebar == azul::widgets::SidebarState::Expanded {
                    return;
                }
                if s.sheet.is_some() || s.confirm.is_some() || s.page.is_some() || s.editing_list.is_some() {
                    info.prevent_default();
                }
            }
            if s.sheet.is_some() {
                s.sheet = None;
            } else if s.confirm.is_some() {
                s.confirm = None;
            } else if s.page.is_some() {
                s.page = None;
            } else if s.editing_list.is_some() {
                s.commit_drafts();
                s.editing_list = None;
            }
        });
    }
    if free && !cmd && matches!(key, VirtualKeyCode::Up | VirtualKeyCode::Down) && !mods.alt {
        info.prevent_default();
        return with_tasks(&mut data, &mut info, |info, _app, s| {
            s.step_selection(key == VirtualKeyCode::Down, mods.shift);
            s.sync_drafts();
            reveal_selected(info, s);
        });
    }
    let Some(command) = command_of(key, cmd, mods.alt, focus) else {
        return Update::DoNothing;
    };
    info.prevent_default();
    with_tasks(&mut data, &mut info, |info, app, s| {
        chrome::run(info, app, s, command);
    })
}

/// Scrolls the row of the selected task into view (a key moved the selection past the list's edge); the
/// list reports that scroll as the selection's own, so the Preview stays on the task the key chose.
fn reveal_selected(info: &mut CallbackInfo, s: &Tasks) {
    let Some(task) = s.selected_task() else {
        return;
    };
    let dom = info.get_hit_node().dom;
    let node = info.get_node_id_by_id_attribute(dom, ids::task_row(&task.id));
    if node.into_raw() != 0 {
        info.scroll_node_into_view(DomNodeId { dom, node }, ScrollIntoViewOptions::nearest());
    }
}

// ==== Reminders ====

/// Shows the reminders due now: in the banner, and as an OS notification when the settings
/// ask for it. Each is marked shown (in its file) so it shows once. Returns whether any did.
pub(crate) fn check_reminders(info: &mut CallbackInfo, app: &RefAny, s: &mut Tasks) -> bool {
    if !s.reading.is_over() {
        return false;
    }
    let now = state::now();
    let due = reminders::due_now(&s.tasks, now, s.settings.reminder_time);
    if due.is_empty() {
        return false;
    }
    for i in due {
        let Some(at) = reminders::reminder_at(&s.tasks[i], s.settings.reminder_time) else {
            continue;
        };
        s.tasks[i].reminded = Some(at);
        let id = s.tasks[i].id.clone();
        if !s.banners.contains(&id) {
            s.banners.push(id.clone());
        }
        println!("AZTASKS_REMINDER {id}");
        if s.settings.notifications {
            let t = &s.tasks[i];
            let body = match views::due_label(t, now.date()) {
                Some(due) => azul_appkit::l10n::t_args(
                    "aztasks-notification-due",
                    &[
                        ("title", azul_appkit::l10n::Arg::from(t.title.as_str())),
                        ("due", azul_appkit::l10n::Arg::from(due)),
                    ],
                ),
                None => t.title.clone(),
            };
            let sound = if s.settings.sounds {
                NotificationSound::Default
            } else {
                NotificationSound::Silent
            };
            info.post_notification(
                Notification::create(format!("aztasks-{id}"), azul_appkit::l10n::t("aztasks-reminder"))
                    .with_body(body)
                    .with_action("complete", azul_appkit::l10n::t("aztasks-cmd-complete"))
                    .with_action("snooze", azul_appkit::l10n::t("aztasks-snooze"))
                    .with_sound(sound)
                    .with_payload(id.as_str())
                    .with_callback(app.clone(), on_notification),
            );
        }
        s.save_task(i);
    }
    jobs::pump(info, app, s);
    true
}

/// What the user did with a reminder's notification.
extern "C" fn on_notification(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(event) = info.get_notification_event().into_option() else {
        return Update::DoNothing;
    };
    let id = event.payload.as_str().to_string();
    let kind = match event.kind {
        NotificationEventType::Activated => "activated",
        NotificationEventType::ActionInvoked => "action",
        NotificationEventType::Dismissed => "dismissed",
        NotificationEventType::Failed => "failed",
    };
    println!("AZTASKS_NOTIFICATION {kind} {id}");
    let action = event.action_id.as_str().to_string();
    let reason = event.reason.as_str().to_string();
    with_tasks(&mut data, &mut info, |_info, _app, s| {
        let Some(i) = s.index_of(&id) else {
            return;
        };
        match kind {
            "activated" => {
                let list = s.tasks[i].list.clone();
                s.show(View::List(list));
                s.select(&id, false, false);
                s.sync_drafts();
                s.banners.retain(|b| *b != id);
            }
            "action" if action == "complete" => {
                if !s.tasks[i].is_done() {
                    s.toggle_done(i, state::now());
                }
            }
            "action" if action == "snooze" => {
                s.snooze(&id, state::now());
            }
            "failed" => {
                s.os_notifications.1 = reason.clone();
            }
            _ => {}
        }
    })
}

/// Every few seconds: the reminders due, a new day (the views move on), what another device changed in
/// the folder, and the write queue (a safety net; every change pumps it already).
extern "C" fn on_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<Tasks>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let s = &mut *guard;
    let mut refresh = check_reminders(&mut info.callback_info, &app, s);
    let now = state::now();
    if now.date() != s.clock.date() {
        if s.todo_day == s.clock.date() {
            s.todo_day = now.date();
        }
        s.clock = now;
        refresh = true;
    }
    s.keep_typed_notes();
    jobs::tick(&mut info.callback_info, &app, s);
    jobs::pump(&mut info.callback_info, &app, s);
    if refresh {
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}

// ==== Start ====

/// The window is up: read the files (on a thread) and start the reminder tick.
extern "C" fn startup(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let tick = std::env::var(TICK_VAR)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&ms| ms >= 100)
        .unwrap_or(TICK_MS);
    with_tasks(&mut data, &mut info, |info, app, s| {
        // The system's language needs nothing.
        if s.language != azul_appkit::args::LanguagePref::System {
            info.set_locale(s.language.tag());
        }
        jobs::look(info, app, s);
        let get_time = info.get_system_time_fn();
        info.add_timer(
            TimerId::unique(),
            Timer::create(app.clone(), on_tick, get_time)
                .with_interval(Duration::System(SystemTimeDiff::from_millis(tick))),
        );
        println!("AZTASKS_STARTED {}", s.root.display());
    })
}

/// The data folder: `--data`, else `AZTASKS_DATA`, else `AZLIN_DATA` (the root every Azlin app
/// shares), else `<user data dir>/Azlin`.
fn data_root(args: &Args) -> PathBuf {
    root_from(
        args.data.as_deref(),
        std::env::var(DATA_VAR).ok().as_deref(),
        std::env::var(azul_appkit::data::DATA_VAR).ok().as_deref(),
        FilePath::get_data_dir()
            .into_option()
            .map(|dir| PathBuf::from(dir.inner.as_str())),
    )
}

/// [`data_root`] from its sources: the switch, `AZTASKS_DATA` (`tasks_var`), `AZLIN_DATA`
/// (`azlin_var`) and the user's data folder.
fn root_from(
    flag: Option<&std::path::Path>,
    tasks_var: Option<&str>,
    azlin_var: Option<&str>,
    user_data: Option<PathBuf>,
) -> PathBuf {
    if let Some(dir) = flag {
        return dir.to_path_buf();
    }
    if let Some(dir) = tasks_var.filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    if let Some(dir) = azlin_var.map(str::trim).filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    user_data
        .map(|dir| dir.join(DATA_DIR))
        .unwrap_or_else(|| PathBuf::from("AzTasks-data"))
}

pub fn start() {
    let args = match Args::parse(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(message) => {
            let help = message == args::HELP;
            if help {
                println!("{message}");
            } else {
                eprintln!("{message}");
            }
            std::process::exit(if help { 0 } else { 2 });
        }
    };
    let root = data_root(&args);
    if let Err(e) = std::fs::create_dir_all(&root) {
        eprintln!("[aztasks] could not make the data folder {}: {e}", root.display());
    }
    let drive: Arc<dyn Drive> = Arc::new(LocalDrive::new(root.clone()));
    let view = args.view.clone().unwrap_or(View::Smart(Smart::Today));
    let mut s = Tasks::new(drive, root.clone(), view);
    s.sample_requested = args.sample;
    match args.screen {
        Screen::Main => {}
        Screen::Settings => s.page = Some(Page::Settings),
        Screen::Shortcuts => s.page = Some(Page::Shortcuts),
        Screen::About => s.page = Some(Page::About),
    }
    // Asked once: on Linux the probe is a D-Bus round trip.
    let cap = PlatformCapability::notifications();
    s.os_notifications = if cap.available {
        (true, cap.backend.as_str().to_string())
    } else {
        (
            false,
            format!("{}: {}", cap.backend.as_str(), cap.reason.as_str()),
        )
    };
    eprintln!(
        "[aztasks] data folder {}; notifications: {}",
        root.display(),
        s.os_notifications.1
    );

    // The appearance kept from the last run (read before the window: the first frame needs
    // it); `--theme` / `--mode` win for this run.
    if let Ok(bytes) = s.drive.get(&appearance::settings_key()) {
        let (saved, problem) = azul_appkit::settings::AppSettings::parse(&String::from_utf8_lossy(&bytes));
        if let Some(problem) = problem {
            eprintln!("[aztasks] {}: {problem}", appearance::settings_key());
        }
        s.appearance = saved;
    }
    let (theme, mode) = appearance::effective(&args, &s.appearance);
    let mut config = AppConfig::create()
        .with_theme(theme.name())
        .with_mode(match mode {
            azul_appkit::args::ModePref::Light => OptionDarkLightMode::Some(DarkLightMode::Light),
            azul_appkit::args::ModePref::Dark => OptionDarkLightMode::Some(DarkLightMode::Dark),
            azul_appkit::args::ModePref::System => OptionDarkLightMode::None,
        });
    // The kit's icons: Material, and Haiku's under flora with `azul-appkit/haiku-icons`.
    azul_appkit::ui::add_kit_icons(&mut config);
    // Calmet UI, the typeface of every Azlin app.
    azul_appkit::typeface::use_calmet(&mut config);
    // AzTasks' words after appkit's; the run's language (`--language`, else the file's).
    let _words = crate::l10n::register(&mut config);
    // The debug server's op that loads the sample (a phone has no command line).
    e2e_ops::register_ops(&mut config);
    s.language = appearance::language(&args, &s.appearance);
    // Desktop or phone: `AZTASKS_FORM`, else the window decides; a phone starts with the drawer shut (the
    // rail), a desktop with the sidebar open.
    s.form = azul_appkit::form::form_from_env(FORM_VAR);
    s.sidebar = azul_appkit::form::initial_sidebar(s.form, azul_appkit::form::touch_platform(), false);
    let app = azlin_app_identity::this_app!().create_app(RefAny::new(s), config);
    let mut window = WindowCreateOptions::create(layout);
    let (w, h) = args.size.unwrap_or((1280.0, 800.0));
    window.window_state.size.dimensions = LogicalSize::create(w, h);
    window.window_state.title = AzString::from("AzTasks");
    window.window_state.flags.decorations = WindowDecorations::NoTitle;
    window.create_callback = Some(Callback::create(startup)).into();
    // a phone's window draws under the system bars: the tab strip takes the status bar's place (`azul_appkit::shell`)
    app.run(azul_appkit::shell::for_the_phone(window));
}

/// The entry point of the Android build: the activity loads the library and this constructor starts the app.
#[cfg(target_os = "android")]
#[ctor::ctor(unsafe)]
fn azul_android_init() {
    start();
}

#[cfg(test)]
mod data_tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn the_data_root_is_the_switch_else_aztasks_data_else_azlin_data_else_the_users_azlin_folder() {
        let user = Some(PathBuf::from("/Users/a/Library/Application Support"));
        assert_eq!(
            root_from(
                Some(Path::new("/tmp/x")),
                Some("/srv/t"),
                Some("/srv/a"),
                user.clone()
            ),
            PathBuf::from("/tmp/x")
        );
        assert_eq!(
            root_from(None, Some("/srv/t"), Some("/srv/a"), user.clone()),
            PathBuf::from("/srv/t")
        );
        assert_eq!(
            root_from(None, None, Some(" /srv/a "), user.clone()),
            PathBuf::from("/srv/a"),
            "AZLIN_DATA, the root every Azlin app shares"
        );
        assert_eq!(
            root_from(None, Some(""), Some(" "), user),
            PathBuf::from("/Users/a/Library/Application Support/Azlin")
        );
        assert_eq!(
            root_from(None, None, None, None),
            PathBuf::from("AzTasks-data")
        );
    }
}

#[cfg(test)]
mod key_tests {
    use super::*;

    #[test]
    fn single_keys_are_commands_only_while_no_text_field_has_the_focus() {
        use Focus::{Control, Free, Typing};
        assert_eq!(command_of(VirtualKeyCode::N, false, false, Free), Some(Command::NewTask));
        assert_eq!(command_of(VirtualKeyCode::N, false, false, Control), Some(Command::NewTask));
        assert_eq!(command_of(VirtualKeyCode::N, false, false, Typing), None, "typing an n");
        assert_eq!(command_of(VirtualKeyCode::Space, false, false, Free), Some(Command::Complete));
        assert_eq!(command_of(VirtualKeyCode::Space, false, false, Control), None, "the button's");
        assert_eq!(command_of(VirtualKeyCode::Delete, false, false, Control), Some(Command::Delete));
        assert_eq!(command_of(VirtualKeyCode::Back, false, false, Typing), None);
        assert_eq!(command_of(VirtualKeyCode::Up, false, true, Free), Some(Command::MoveUp));
        assert_eq!(command_of(VirtualKeyCode::Up, false, false, Free), None, "the selection's");
    }

    #[test]
    fn cmd_keys_work_everywhere() {
        use Focus::{Free, Typing};
        assert_eq!(command_of(VirtualKeyCode::N, true, false, Typing), Some(Command::NewTask));
        assert_eq!(
            command_of(VirtualKeyCode::Key2, true, false, Typing),
            Some(Command::Show(Smart::Upcoming))
        );
        // Cmd+F is the bar's: its own shortcut on the frame, so the window's keys leave it alone
        assert_eq!(command_of(VirtualKeyCode::F, true, false, Typing), None);
        assert_eq!(command_of(VirtualKeyCode::Comma, true, false, Free), Some(Command::Settings));
    }
}
