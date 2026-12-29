//! The window: the jobs on the left; the selected job's log and files on the right. It
//! reads the job folders again on a timer, so jobs started on the command line show up.

use std::collections::HashSet;

use azlin_watch::board::Board;
use azlin_watch_ui::Wish;
use azul::{
    dialog::{ExportResult, FileDialog},
    dom::ClipboardContent,
    notification::Notification,
    prelude::*,
    shells::{ShellThemeAccent, ShellThemeScope},
    time::SystemTimeDiff,
    vec::{StyledTextRunVec, U8Vec},
    widgets::{Button, ButtonType},
    window::PlatformCapability,
};
use serde_json::Value;

use crate::mesh::{join_notice, settings};

use crate::clock::seconds;
use crate::job::{Code, Job, Status, Store};

const TICK_MS: u64 = 700;
/// The work folder is walked only every so many ticks: a checkout has many files.
const FILES_EVERY: u32 = 5;
const JOBS_SHOWN: usize = 100;
const FILES_SHOWN: usize = 100;
const LOG_LINES: usize = 300;
/// Larger files are left to `azci get`.
const SAVE_LIMIT: u64 = 256 * 1024 * 1024;

#[derive(Clone, PartialEq)]
struct Row {
    number: Code,
    running: bool,
    label: String,
}

impl Row {
    fn read(job: &Job) -> Row {
        let state = job.state();
        let spec = job.spec();
        let command: String = spec.command.chars().take(28).collect();
        let engine = spec.engine.name().trim_start_matches("wasmer:");
        Row {
            number: job.code,
            running: matches!(state.status, Status::Preparing | Status::Running),
            label: format!(
                "{}  {}  {}  {engine}  {}",
                job.code,
                state.status.name(),
                seconds(state.duration_ms()),
                command.replace('\n', " ")
            ),
        }
    }
}

struct Ui {
    store: Store,
    selected: Option<Code>,
    /// The user picked a job; until then the newest one is shown.
    picked: bool,
    file: Option<String>,
    message: String,
    rows: Vec<Row>,
    log: String,
    /// The newest files first.
    files: Vec<String>,
    file_count: usize,
    ticks: u32,
    /// The requests to join that a serving machine on this computer holds open (the mirror of `azci node requests`).
    joins: Vec<Value>,
    /// The notifications posted for them, by id, so that each is posted once and withdrawn when it is answered.
    told: HashSet<String>,
    /// Decisions made with a button whose answer has not come back yet, by the name of the request.
    asked: Vec<String>,
    /// What the watch of the servers found, as this computer knows it.
    alerts: Board,
    /// Whether the system shows notifications (asked once) and whether `ci.toml` leaves them on.
    notify: bool,
}

impl Ui {
    /// Reads the jobs again. True when something on screen changed.
    fn refresh(&mut self, with_files: bool) -> bool {
        let jobs = self.store.jobs();
        let rows: Vec<Row> = jobs.iter().take(JOBS_SHOWN).map(Row::read).collect();
        let mut with_files = with_files;
        if !self.picked {
            let newest = rows.first().map(|r| r.number);
            if newest != self.selected {
                self.selected = newest;
                self.file = None;
                with_files = true;
            }
        }
        let job = self.selected.and_then(|n| self.store.job(n).ok());
        let log = job.as_ref().map_or_else(String::new, |j| j.log_tail(LOG_LINES));
        let mut changed = rows != self.rows || log != self.log;
        self.rows = rows;
        self.log = log;
        let joins = open_joins();
        changed |= joins != self.joins;
        self.joins = joins;
        if with_files {
            match alerts_now() {
                Ok(board) => {
                    changed |= board != self.alerts;
                    self.alerts = board;
                }
                Err(why) => {
                    changed |= why != self.message;
                    self.message = why;
                }
            }
            let mut all = job.map_or_else(Vec::new, |j| j.files());
            all.sort_by(|a, b| b.modified_ms.cmp(&a.modified_ms).then_with(|| a.path.cmp(&b.path)));
            let count = all.len();
            let files: Vec<String> = all.into_iter().take(FILES_SHOWN).map(|f| f.path).collect();
            changed |= files != self.files || count != self.file_count;
            self.files = files;
            self.file_count = count;
        }
        changed
    }
}

impl Ui {
    /// Posts the notification of each request to join that is new, withdraws those of requests that were answered or expired, and
    /// takes the answers of decisions made with a button. True when the screen changed.
    fn tell_joins(&mut self, info: &mut CallbackInfo) -> bool {
        let (post, withdraw) = join_notice::plan(&self.joins, &mut self.told);
        if self.notify {
            for notice in post {
                println!("AZCI_JOIN_NOTICE {}", notice.id);
                info.post_notification(Notification::create(notice.id, notice.title).with_body(notice.body));
            }
            for id in withdraw {
                info.withdraw_notification(id.as_str());
            }
        }
        let answered = self.take_answers();
        // a request that is gone needs no answer any more
        let open: HashSet<String> = self.joins.iter().filter_map(|r| r.get("handle").and_then(Value::as_str)).map(str::to_string).collect();
        let before = self.asked.len();
        self.asked.retain(|request| open.contains(request));
        answered || self.asked.len() != before
    }

    /// The answers of the serving machine to the decisions made with a button; the last one is the message. True when there was one.
    #[cfg(feature = "mesh")]
    fn take_answers(&mut self) -> bool {
        let mut said: Option<String> = None;
        self.asked.retain(|request| match crate::mesh::net::cli::take_result(request) {
            Some((_, answer)) => {
                said = Some(answer);
                false
            }
            None => true,
        });
        match said {
            Some(answer) => {
                self.message = answer;
                true
            }
            None => false,
        }
    }

    #[cfg(not(feature = "mesh"))]
    fn take_answers(&mut self) -> bool {
        false
    }
}

/// The data of a row of the job list.
struct PickJob {
    ui: RefAny,
    number: Code,
}

/// The data of a row of the file list.
struct PickFile {
    ui: RefAny,
    path: String,
}

/// The requests to join that are open now. Without the feature `mesh` there are none.
fn open_joins() -> Vec<Value> {
    #[cfg(feature = "mesh")]
    return crate::mesh::net::cli::open_requests_now();
    #[cfg(not(feature = "mesh"))]
    Vec::new()
}

/// What the watch found; an empty board on a computer in no network. Without the feature `mesh` there is none.
fn alerts_now() -> Result<Board, String> {
    #[cfg(feature = "mesh")]
    return crate::mesh::net::alert_net::board().map(Option::unwrap_or_default);
    #[cfg(not(feature = "mesh"))]
    Ok(Board::default())
}

/// What `azci alert WORDS` says.
fn alert_words(store: &Store, words: [&str; 2]) -> Result<String, String> {
    #[cfg(feature = "mesh")]
    return crate::mesh::net::alert_net::said(store, &words.map(str::to_string)).map(|lines| lines.join("\n"));
    #[cfg(not(feature = "mesh"))]
    Err(format!("this build has no mesh: {} {words:?}", store.root.display()))
}

/// The data of a button of the list of alerts.
struct PickAlert {
    ui: RefAny,
    wish: Wish,
}

/// The data of a button of the panel of requests to join.
struct PickJoin {
    ui: RefAny,
    handle: String,
    /// The code that stands beside the button: the one that the person compared.
    code: String,
    verb: &'static str,
}

fn text(content: &str, css: &str) -> Dom {
    Dom::create_p_with_text(content).with_css(css)
}

fn column(css: &str) -> Dom {
    Dom::create_div().with_css(format!("display: flex; flex-direction: column; {css}").as_str())
}

fn row(css: &str) -> Dom {
    Dom::create_div().with_css(format!("display: flex; flex-direction: row; {css}").as_str())
}

extern "C" fn layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let handle = data.clone();
    let Some(ui) = data.downcast_ref::<Ui>() else {
        return Dom::create_body();
    };

    let mut jobs = column(
        "width: 300px; flex-shrink: 0; min-height: 0px; overflow-y: auto; padding: 8px;",
    );
    for entry in &ui.rows {
        let mut button = Button::create(entry.label.as_str());
        if Some(entry.number) == ui.selected {
            button = button.with_button_type(ButtonType::Primary);
        }
        let pick = PickJob { ui: handle.clone(), number: entry.number };
        button.set_on_click(RefAny::new(pick), on_pick_job);
        jobs.add_child(button.dom().with_css("margin-bottom: 4px;"));
    }

    let mut detail = column("flex-grow: 1; min-width: 0px; min-height: 0px; padding: 8px;");
    match ui.rows.iter().find(|r| Some(r.number) == ui.selected) {
        None => {
            detail.add_child(text("No jobs yet.", "font-size: 18px;"));
            detail.add_child(text("In a git checkout, run:  azci run -- 'ls -l'", ""));
        }
        Some(selected) => {
            let mut head = row("align-items: center; flex-shrink: 0;");
            head.add_child(text(&selected.label, "flex-grow: 1; font-weight: bold;"));
            if selected.running {
                let mut stop = Button::create("Stop").with_button_type(ButtonType::Danger);
                stop.set_on_click(handle.clone(), on_stop);
                head.add_child(stop.dom());
            }
            detail.add_child(head);

            detail.add_child(
                column("flex-grow: 1; min-height: 0px; overflow: auto; border: 1px solid #8888; padding: 6px;")
                    .with_child(
                        Dom::create_pre_with_text(ui.log.as_str())
                            .with_css("font-family: monospace; font-size: 12px; margin: 0px;"),
                    ),
            );

            let mut head = row("align-items: center; flex-shrink: 0;");
            let title = if ui.file_count > ui.files.len() {
                format!("Files (the newest {} of {})", ui.files.len(), ui.file_count)
            } else {
                format!("Files ({})", ui.file_count)
            };
            head.add_child(text(&title, "flex-grow: 1; font-weight: bold;"));
            if ui.file.is_some() {
                let mut save = Button::create("Save file...");
                save.set_on_click(handle.clone(), on_save);
                head.add_child(save.dom());
            }
            detail.add_child(head);

            let mut files = column("height: 180px; flex-shrink: 0; overflow-y: auto;");
            for path in &ui.files {
                let mut button = Button::create(path.as_str());
                button = button.with_button_type(if ui.file.as_ref() == Some(path) {
                    ButtonType::Primary
                } else {
                    ButtonType::Link
                });
                let pick = PickFile { ui: handle.clone(), path: path.clone() };
                button.set_on_click(RefAny::new(pick), on_pick_file);
                files.add_child(button.dom().with_css("flex-shrink: 0;"));
            }
            detail.add_child(files);
        }
    }
    if !ui.message.is_empty() {
        detail.add_child(text(&ui.message, "flex-shrink: 0;"));
    }

    let mut content = column("flex-grow: 1; height: 100%; min-height: 0px;");
    if !ui.joins.is_empty() {
        content.add_child(join_panel(&ui, &handle));
    }
    if !ui.alerts.alerts.is_empty() {
        let on = |wish: Wish| -> (RefAny, azlin_watch_ui::Click) { (RefAny::new(PickAlert { ui: handle.clone(), wish }), on_alert) };
        let list = azlin_watch_ui::list(&ui.alerts, &|word| word.english().to_string(), &on);
        content.add_child(column("flex-shrink: 0; max-height: 240px; overflow-y: auto; padding: 8px; border-bottom: 1px solid #8888;").with_child(list));
    }
    content.add_child(
        row("flex-grow: 1; min-height: 0px;")
            .with_child(jobs)
            .with_child(detail),
    );
    ShellThemeScope::create(content)
        .with_accent(ShellThemeAccent::Blue)
        .body()
}

/// The panel of the requests to join, above the jobs: who asks, the code and the fingerprint to compare with the screen of that machine,
/// and the buttons. Only the founder can accept; another member sends the request on to the founder.
fn join_panel(ui: &Ui, handle: &RefAny) -> Dom {
    let mut panel = column("flex-shrink: 0; padding: 8px; border-bottom: 1px solid #8888;");
    panel.add_child(text(
        "A machine wants to join. Compare the code and the fingerprint with the screen of that machine, then decide.",
        "font-weight: bold; flex-shrink: 0;",
    ));
    for request in &ui.joins {
        let word = |key: &str| request.get(key).and_then(Value::as_str).unwrap_or("?").to_string();
        let flag = |key: &str| request.get(key).and_then(Value::as_bool) == Some(true);
        let (name, wanted) = (join_notice::clean(&word("name")), word("handle"));
        let line = format!(
            "\"{name}\" ({} {}, azci {}) wants to join {}: code {}, fingerprint {}",
            word("os"),
            word("arch"),
            word("azci"),
            word("served_by"),
            word("code"),
            word("fp")
        );
        let mut entry = row("align-items: center; flex-shrink: 0;");
        entry.add_child(text(&line, "flex-grow: 1;"));
        let button = |label: &str, kind: ButtonType, verb: &'static str| {
            let mut b = Button::create(label).with_button_type(kind);
            b.set_on_click(RefAny::new(PickJoin { ui: handle.clone(), handle: wanted.clone(), code: word("code"), verb }), on_join_decide);
            b.dom()
        };
        if ui.asked.contains(&wanted) {
            entry.add_child(text("waiting for the answer ...", ""));
        } else if flag("founder") {
            entry.add_child(button("Accept", ButtonType::Primary, "accept"));
            entry.add_child(button("Refuse", ButtonType::Danger, "refuse"));
        } else if flag("asked") {
            entry.add_child(text("sent to the founder", ""));
        } else {
            entry.add_child(button("Ask the founder", ButtonType::Primary, "ask"));
            entry.add_child(button("Refuse", ButtonType::Danger, "refuse"));
        }
        panel.add_child(entry);
    }
    panel
}

extern "C" fn on_join_decide(mut data: RefAny, _info: CallbackInfo) -> Update {
    let picked = data.downcast_ref::<PickJoin>().map(|p| (p.ui.clone(), p.handle.clone(), p.code.clone(), p.verb));
    let Some((mut handle, request, code, verb)) = picked else {
        return Update::DoNothing;
    };
    let Some(mut ui) = handle.downcast_mut::<Ui>() else {
        return Update::DoNothing;
    };
    #[cfg(feature = "mesh")]
    {
        match crate::mesh::net::cli::decide_now(&request, verb, &code) {
            Ok(()) => {
                ui.asked.push(request.clone());
                ui.message = format!("{verb} sent for {request}; the serving machine answers in a moment");
            }
            Err(why) => ui.message = why,
        }
    }
    #[cfg(not(feature = "mesh"))]
    {
        // drop: a build without the mesh has nobody to send them to, and says so
        let _ = (&request, &code, verb);
        ui.message = "this build has no mesh".to_string();
    }
    Update::RefreshDom
}

/// Text for the clipboard.
fn plain_clip(text: &str) -> ClipboardContent {
    ClipboardContent {
        plain_text: text.into(),
        styled_runs: StyledTextRunVec::create(),
        html: azul::option::OptionString::None,
        files: azul::vec::StringVec::create(),
        image: azul::option::OptionU8Vec::None,
        link: azul::option::OptionString::None,
        concealed: false,
    }
}

extern "C" fn on_alert(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let picked = data.downcast_ref::<PickAlert>().map(|p| (p.ui.clone(), p.wish.clone()));
    let Some((mut handle, wish)) = picked else {
        return Update::DoNothing;
    };
    let Some(mut ui) = handle.downcast_mut::<Ui>() else {
        return Update::DoNothing;
    };
    let done = match &wish {
        Wish::CopyPrompt { alert } => alert_words(&ui.store, ["prompt", alert]).map(|prompt| {
            info.set_clipboard_content(plain_clip(&prompt));
            "prompt copied".to_string()
        }),
        Wish::Seen { alert } => alert_words(&ui.store, ["seen", alert]),
    };
    ui.message = done.unwrap_or_else(|why| why);
    match alerts_now() {
        Ok(board) => ui.alerts = board,
        Err(why) => ui.message = why,
    }
    Update::RefreshDom
}

extern "C" fn on_pick_job(mut data: RefAny, _info: CallbackInfo) -> Update {
    let picked = data.downcast_ref::<PickJob>().map(|p| (p.ui.clone(), p.number));
    let Some((mut handle, number)) = picked else {
        return Update::DoNothing;
    };
    let Some(mut ui) = handle.downcast_mut::<Ui>() else {
        return Update::DoNothing;
    };
    ui.selected = Some(number);
    ui.picked = true;
    // a log that the user picked stays past its time; the newest job, shown by default, is left as it is
    let _ = ui.store.job(number).map(|job| job.pin());
    ui.file = None;
    ui.message.clear();
    ui.refresh(true);
    Update::RefreshDom
}

extern "C" fn on_pick_file(mut data: RefAny, _info: CallbackInfo) -> Update {
    let picked = data.downcast_ref::<PickFile>().map(|p| (p.ui.clone(), p.path.clone()));
    let Some((mut handle, path)) = picked else {
        return Update::DoNothing;
    };
    let Some(mut ui) = handle.downcast_mut::<Ui>() else {
        return Update::DoNothing;
    };
    ui.file = Some(path);
    ui.message.clear();
    Update::RefreshDom
}

extern "C" fn on_stop(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut ui) = data.downcast_mut::<Ui>() else {
        return Update::DoNothing;
    };
    let Some(job) = ui.selected.and_then(|n| ui.store.job(n).ok()) else {
        return Update::DoNothing;
    };
    // The supervisor stops the job; the timer shows it when it has.
    ui.message = match job.request_cancel() {
        Ok(()) => format!("Stopping job {}", job.code),
        Err(why) => format!("Job {} could not be stopped: {why}", job.code),
    };
    Update::RefreshDom
}

/// The name and the bytes of `file` of the job, for "Save as"; the error says why there are none.
fn read_file(job: &Job, file: &str) -> Result<(String, Vec<u8>), String> {
    let path = job.file(file)?;
    if path.metadata().map_or(0, |m| m.len()) > SAVE_LIMIT {
        return Err(format!("{file} is over 256 MiB. Use: azci get {} {file}", job.code));
    }
    let bytes = std::fs::read(&path).map_err(|why| format!("{file} could not be read: {why}"))?;
    let name = path
        .file_name()
        .map_or_else(|| "file".to_string(), |n| n.to_string_lossy().into_owned());
    Ok((name, bytes))
}

extern "C" fn on_save(mut data: RefAny, _info: CallbackInfo) -> Update {
    // The state is not borrowed while the dialog is open: the timer goes on.
    let wanted = data
        .downcast_ref::<Ui>()
        .and_then(|ui| Some((ui.store.job(ui.selected?).ok()?, ui.file.clone()?)));
    let Some((job, file)) = wanted else {
        return Update::DoNothing;
    };
    match read_file(&job, &file) {
        Ok((name, bytes)) => {
            let _request = FileDialog::export_bytes(name.as_str(), "application/octet-stream", U8Vec::from_vec(bytes), data, on_saved);
            Update::DoNothing
        }
        Err(why) => say(&mut data, why),
    }
}

/// The person answered where the file goes (a cancel says nothing).
extern "C" fn on_saved(mut data: RefAny, _info: CallbackInfo, result: RefAny) -> Update {
    let Some(answer) = ExportResult::downcast(result).into_option() else {
        return say(&mut data, "The system did not answer".to_string());
    };
    match (answer.saved_as.into_option(), answer.error.into_option()) {
        (Some(name), _) => say(&mut data, format!("Saved {}", name.as_str())),
        (None, Some(why)) => say(&mut data, format!("Not saved: {}", why.as_str())),
        (None, None) => Update::DoNothing,
    }
}

fn say(data: &mut RefAny, message: String) -> Update {
    if let Some(mut ui) = data.downcast_mut::<Ui>() {
        ui.message = message;
    }
    Update::RefreshDom
}

extern "C" fn on_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(mut ui) = data.downcast_mut::<Ui>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    ui.ticks = ui.ticks.wrapping_add(1);
    let with_files = ui.ticks % FILES_EVERY == 0;
    let mut changed = ui.refresh(with_files);
    changed |= ui.tell_joins(&mut info.callback_info);
    if changed {
        TimerCallbackReturn::continue_and_refresh_dom()
    } else {
        TimerCallbackReturn::continue_unchanged()
    }
}

extern "C" fn on_window_created(mut data: RefAny, mut info: CallbackInfo) -> Update {
    if let Some(ui) = data.downcast_ref::<Ui>() {
        // for scripts: the window is up
        println!("AZCI_WINDOW jobs={}", ui.rows.len());
    }
    let get_time = info.get_system_time_fn();
    info.add_timer(
        TimerId::unique(),
        Timer::create(data, on_tick, get_time)
            .with_interval(Duration::System(SystemTimeDiff::from_millis(TICK_MS))),
    );
    Update::DoNothing
}

pub fn open(store: Store) {
    // asked once: on Linux the probe is a D-Bus round trip. Where the system shows none, the panel is the only place a request shows.
    let notify = settings::load(&store).notifications_on() && PlatformCapability::notifications().available;
    let mut ui = Ui {
        store,
        selected: None,
        picked: false,
        file: None,
        message: String::new(),
        rows: Vec::new(),
        log: String::new(),
        files: Vec::new(),
        file_count: 0,
        ticks: 0,
        joins: Vec::new(),
        told: HashSet::new(),
        alerts: Board::default(),
        asked: Vec::new(),
        notify,
    };
    ui.refresh(true);
    let mut config = AppConfig::create().with_theme("flora");
    azul_fonts_calmet::use_as_default(&mut config);
    let app = App::create(RefAny::new(ui), config);
    let mut window = WindowCreateOptions::create(layout);
    window.window_state.title = "AzCI".into();
    window.window_state.size.dimensions = LogicalSize::create(1040.0, 700.0);
    window.create_callback = Some(Callback::create(on_window_created)).into();
    app.run(window);
}
