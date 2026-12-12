//! The window: the jobs on the left; the selected job's log and files on the right. It
//! reads the job folders again on a timer, so jobs started on the command line show up.

use azul::{
    dialog::FileDialog,
    prelude::*,
    shells::{ShellThemeAccent, ShellThemeScope},
    time::SystemTimeDiff,
    vec::U8Vec,
    widgets::{Button, ButtonType},
};

use crate::job::{seconds, Job, Status, Store};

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
    number: u64,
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
            number: job.number,
            running: matches!(state.status, Status::Preparing | Status::Running),
            label: format!(
                "{}  {}  {}  {engine}  {}",
                job.number,
                state.status.name(),
                seconds(state.duration_ms()),
                command.replace('\n', " ")
            ),
        }
    }
}

struct Ui {
    store: Store,
    selected: Option<u64>,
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
        if with_files {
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

/// The data of a row of the job list.
struct PickJob {
    ui: RefAny,
    number: u64,
}

/// The data of a row of the file list.
struct PickFile {
    ui: RefAny,
    path: String,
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

    let content = row("flex-grow: 1; height: 100%; min-height: 0px;")
        .with_child(jobs)
        .with_child(detail);
    ShellThemeScope::create(content)
        .with_accent(ShellThemeAccent::Blue)
        .body()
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
        Ok(()) => format!("Stopping job {}", job.number),
        Err(why) => format!("Job {} could not be stopped: {why}", job.number),
    };
    Update::RefreshDom
}

fn save(job: &Job, file: &str) -> String {
    let path = match job.file(file) {
        Ok(path) => path,
        Err(why) => return why,
    };
    if path.metadata().map_or(0, |m| m.len()) > SAVE_LIMIT {
        return format!("{file} is over 256 MB. Use: azci get {} {file}", job.number);
    }
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(why) => return format!("{file} could not be read: {why}"),
    };
    let name = path
        .file_name()
        .map_or_else(|| "file".to_string(), |n| n.to_string_lossy().into_owned());
    if FileDialog::save_bytes(name.as_str(), "application/octet-stream", U8Vec::from_vec(bytes)) {
        format!("Saved {name}")
    } else {
        format!("{name} was not saved")
    }
}

extern "C" fn on_save(mut data: RefAny, _info: CallbackInfo) -> Update {
    // The state is not borrowed while the dialog is open: the timer goes on.
    let wanted = data
        .downcast_ref::<Ui>()
        .and_then(|ui| Some((ui.store.job(ui.selected?).ok()?, ui.file.clone()?)));
    let Some((job, file)) = wanted else {
        return Update::DoNothing;
    };
    let message = save(&job, &file);
    if let Some(mut ui) = data.downcast_mut::<Ui>() {
        ui.message = message;
    }
    Update::RefreshDom
}

extern "C" fn on_tick(mut data: RefAny, _info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(mut ui) = data.downcast_mut::<Ui>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    ui.ticks = ui.ticks.wrapping_add(1);
    let with_files = ui.ticks % FILES_EVERY == 0;
    if ui.refresh(with_files) {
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
    };
    ui.refresh(true);
    let app = App::create(RefAny::new(ui), AppConfig::create().with_theme("flora"));
    let mut window = WindowCreateOptions::create(layout);
    window.window_state.title = "AzCI".into();
    window.window_state.size.dimensions = LogicalSize::create(1040.0, 700.0);
    window.create_callback = Some(Callback::create(on_window_created)).into();
    app.run(window);
}
