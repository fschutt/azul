//! A trial of the system's dialogs with a person in front of the screen.
//!
//! The program opens one dialog after the other. The title of each says what to press, for example `4 of 18: press Cancel`. The
//! program compares the answer with the one that should come and prints a line for each: `ok`, `WRONG`, or `not tried` when the
//! situation did not come about. It ends by itself; its exit code is the number of lines with `WRONG`.
//!
//! - `dialogs`: the whole trial, about four minutes.
//! - `dialogs 3 7`: only the steps 3 and 7.
//! - `dialogs quit`: the program ends while a dialog is open. The exit code has to be 0.
//! - `dialogs tray`: an app without a window; its menu in the menu bar opens a dialog.

use std::{
    path::{Path, PathBuf},
    time::{Duration as StdDuration, Instant as StdInstant},
};

use azul::{
    dialog::{
        ColorPickResult, ColorPickerDialog, FileDialog, FileOpenMultiResult, FileOpenResult,
        FolderPickResult, MsgBox, MsgBoxIcon, SaveTarget, SaveTargetResult, YesNo,
    },
    file::FileTypeList,
    menu::{Menu, MenuItem, StringMenuItem},
    option::{OptionColorU, OptionFileTypeList, OptionString},
    prelude::*,
    task::{TerminateTimer, Thread, ThreadId, ThreadReceiver, ThreadSender},
    time::{Duration, SystemTimeDiff},
    tray::TrayIconData,
    window::WindowFrame,
};

/// A quote mark, a backslash and a colon are part of a file name everywhere but on Windows.
const STRANGE: &str = if cfg!(windows) {
    "say 'yes' & (calc) %PATH% \u{dc}bersicht.txt"
} else {
    "say \"yes\" & (do shell script \"touch HIT\") \\ $(touch HIT) \u{dc}bersicht '\u{f6}'.txt"
};
const TWO: [&str; 2] = if cfg!(windows) {
    ["Gr\u{fc}\u{df}e 'eins'.txt", "100% & mehr.txt"]
} else {
    ["Gr\u{fc}\u{df}e \"eins\".txt", "10:30 \\ mehr.txt"]
};
const TICK: StdDuration = StdDuration::from_millis(50);
/// The time between two dialogs, so that a person sees that a new one is there.
const BREATH: StdDuration = StdDuration::from_millis(700);
/// A window that does not paint for longer than this stands still for a person.
const STANDS_STILL: StdDuration = StdDuration::from_secs(1);

/// What came back from a dialog.
#[derive(Debug, Clone, PartialEq)]
enum Came {
    Paths(Vec<PathBuf>),
    Place(PlaceToSave),
    Color([u8; 3]),
    Yes,
    No,
    Cancelled,
    Error(String),
}

#[derive(Debug, Clone, PartialEq)]
struct PlaceToSave {
    path: Option<PathBuf>,
    target: SaveTargetForTrial,
}

/// The target of a save dialog, kept to write into it.
#[derive(Debug, Clone)]
struct SaveTargetForTrial(SaveTarget);

impl PartialEq for SaveTargetForTrial {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// How a step ended.
enum Verdict {
    Ok(String),
    Wrong(String),
    NotTried(String),
}

struct Step {
    what: &'static str,
    /// The title of the dialog, after `4 of 18: `.
    press: &'static str,
    before: Before,
    pauses: Pauses,
    answers: usize,
    /// Asks for the dialog. The answer comes later, except that of a message, which waits for the person: `Some`.
    ask: fn(&Trial, &RefAny, &mut CallbackInfo, &str) -> Option<Came>,
    judge: fn(&Trial, &[Came]) -> Verdict,
}

/// What happens before the dialog is asked for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Before {
    Nothing,
    /// The person clicks on another program.
    AnotherProgram,
    /// The window fills the screen, and goes back when the answer is there.
    FullScreen,
}

impl Before {
    /// How long the program waits for it.
    const fn takes(self) -> StdDuration {
        match self {
            Self::Nothing => StdDuration::ZERO,
            Self::AnotherProgram => StdDuration::from_secs(6),
            Self::FullScreen => StdDuration::from_secs(3),
        }
    }
}

/// Whether a pause of the window counts as a fault in this step.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Pauses {
    Counted,
    /// A menu of the system stops the timers of a window as long as it is open.
    OfTheMenu,
}

struct Trial {
    /// The files of the trial. The folder is new for each run and is removed at the end.
    folder: PathBuf,
    todo: Vec<usize>,
    at: usize,
    phase: Phase,
    came: Vec<Came>,
    was_in_front: bool,
    last_tick: StdInstant,
    longest_pause: StdDuration,
    ticks: u64,
    lines: Vec<String>,
    wrong: i32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    /// Between two steps, since then.
    Between(StdInstant),
    /// The step has begun (a menu, a full screen) and its dialog comes later.
    Prepared(StdInstant),
    Asked,
    Over(StdInstant),
}

fn cancelled(_: &Trial, came: &[Came]) -> Verdict {
    if came.iter().all(|c| *c == Came::Cancelled) {
        Verdict::Ok("Cancel came as a cancel".to_string())
    } else {
        Verdict::Wrong(format!("expected a cancel, came {came:?}"))
    }
}

/// The same name, also when the system writes an umlaut as a letter and a dot (macOS does that on some disks).
fn same_name(a: &Path, b: &Path) -> bool {
    let plain = |p: &Path| {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        name.replace("u\u{308}", "\u{fc}")
            .replace("o\u{308}", "\u{f6}")
            .replace("U\u{308}", "\u{dc}")
    };
    plain(a) == plain(b)
}

fn same_file(a: &Path, b: &Path) -> bool {
    let parent = |p: &Path| p.parent().and_then(|p| p.canonicalize().ok());
    same_name(a, b) && parent(a) == parent(b)
}

fn one_file(came: &[Came], expected: &Path) -> Verdict {
    match came {
        [Came::Paths(paths)] if paths.len() == 1 && same_file(&paths[0], expected) => {
            Verdict::Ok(format!("came {}", paths[0].display()))
        }
        other => Verdict::Wrong(format!("expected {}, came {other:?}", expected.display())),
    }
}

/// Writes into the place that a save dialog gave, reads it back, and removes the file again.
fn saved(came: &[Came], expected: &Path) -> Verdict {
    let [Came::Place(place)] = came else {
        return Verdict::Wrong(format!("expected {}, came {came:?}", expected.display()));
    };
    let Some(path) = &place.path else {
        return Verdict::Wrong("the place has no path".to_string());
    };
    if !same_file(path, expected) {
        return Verdict::Wrong(format!(
            "expected {}, came {}",
            expected.display(),
            path.display()
        ));
    }
    let text = format!("a trial of azul's dialogs, {}\n", std::process::id());
    if path.exists() {
        return Verdict::NotTried(format!(
            "{} is there already and stays as it is",
            path.display()
        ));
    }
    if !place.target.0.write_bytes(text.clone().into_bytes()) {
        return Verdict::Wrong(format!("{} could not be written", path.display()));
    }
    let read = std::fs::read_to_string(path);
    if read.as_ref().ok() != Some(&text) {
        return Verdict::Wrong(format!("{} was read back as {read:?}", path.display()));
    }
    match std::fs::remove_file(path) {
        Ok(()) => Verdict::Ok(format!(
            "written, read back and removed: {}",
            path.display()
        )),
        Err(why) => Verdict::Wrong(format!("{} could not be removed: {why}", path.display())),
    }
}

fn downloads() -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    Some(PathBuf::from(home).join("Downloads")).filter(|d| d.is_dir())
}

const SAVED_TO_DOWNLOADS: &str = "azul-dialogs-trial.txt";

fn text(path: &Path) -> OptionString {
    OptionString::Some(path.to_string_lossy().into_owned().into())
}

fn open_one(title: &str, at: &Path, filter: OptionFileTypeList, data: &RefAny) -> Option<Came> {
    let _request = FileDialog::open_file(title, text(at), filter, data.clone(), on_file);
    None
}

fn open_any(trial: &Trial, data: &RefAny, title: &str) -> Option<Came> {
    open_one(title, &trial.folder, OptionFileTypeList::None, data)
}

/// A dialog that a thread of the app asks for, `after` some time.
struct FromAThread {
    title: String,
    folder: PathBuf,
    trial: RefAny,
    after: StdDuration,
}

extern "C" fn asks_from_a_thread(mut init: RefAny, _: ThreadSender, _: ThreadReceiver) {
    let Some(ask) = init.downcast_ref::<FromAThread>() else {
        return;
    };
    std::thread::sleep(ask.after);
    let _later = open_one(
        &ask.title,
        &ask.folder,
        OptionFileTypeList::None,
        &ask.trial,
    );
}

fn ask_from_a_thread(
    trial: &Trial,
    data: &RefAny,
    info: &mut CallbackInfo,
    title: &str,
    after: StdDuration,
) -> Option<Came> {
    let init = FromAThread {
        title: title.to_string(),
        folder: trial.folder.clone(),
        trial: data.clone(),
        after,
    };
    info.add_thread(
        ThreadId::unique(),
        Thread::create(RefAny::new(init), data.clone(), asks_from_a_thread),
    );
    None
}

/// The second window of the trial: it asks for a dialog and closes while the dialog is open.
struct Second {
    trial: RefAny,
    folder: PathBuf,
    title: String,
    ticks: u32,
}

extern "C" fn layout_second(_: RefAny, _: LayoutCallbackInfo) -> Dom {
    Dom::create_body()
        .with_css("padding: 24px; font-family: sans-serif; background: #fff4d6;")
        .with_child(
            Dom::create_div_with_text(
                "This window asks for a file, and closes with its dialog three seconds later.",
            )
            .with_css("font-size: 18px; color: #222;"),
        )
}

/// The new window gets the data of the app, as every window does.
extern "C" fn start_second(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let mine = data.clone();
    let Some(trial) = data.downcast_ref::<Trial>() else {
        return Update::DoNothing;
    };
    let second = Second {
        trial: mine,
        folder: trial.folder.clone(),
        title: trial.title(),
        ticks: 0,
    };
    let timer = Timer::create(RefAny::new(second), tick_second, info.get_system_time_fn());
    info.add_timer(
        TimerId::unique(),
        timer.with_interval(Duration::System(SystemTimeDiff::from_millis(500))),
    );
    Update::DoNothing
}

extern "C" fn tick_second(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(mut second) = data.downcast_mut::<Second>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    second.ticks += 1;
    match second.ticks {
        2 => {
            let _later = open_one(
                &second.title,
                &second.folder,
                OptionFileTypeList::None,
                &second.trial,
            );
        }
        8 => {
            info.callback_info.close_window();
            return TimerCallbackReturn::terminate_unchanged();
        }
        _ => {}
    }
    TimerCallbackReturn::continue_unchanged()
}

fn frame(info: &mut CallbackInfo, frame: WindowFrame) {
    let mut state = info.get_current_window_state();
    state.flags.frame = frame;
    info.modify_window_state(state);
}

const STEPS: &[Step] = &[
    Step {
        what: "save, with a strange name and a folder suggested",
        press: "press Save and change nothing",
        before: Before::Nothing,
        pauses: Pauses::Counted,
        answers: 1,
        ask: |trial, data, _, title| {
            let place = trial.folder.join(STRANGE);
            let _request = FileDialog::save_file(title, place.to_string_lossy().into_owned(), data.clone(), on_place);
            None
        },
        judge: |trial, came| {
            let hit = [trial.folder.join("HIT"), PathBuf::from("HIT")];
            if hit.iter().any(|h| h.exists()) {
                return Verdict::Wrong("the name of the file was run as a command".to_string());
            }
            saved(came, &trial.folder.join(STRANGE))
        },
    },
    Step {
        what: "save, cancelled",
        press: "press Cancel",
        before: Before::Nothing,
        pauses: Pauses::Counted,
        answers: 1,
        ask: |_, data, _, title| {
            let _request = FileDialog::save_file(title, "letter.txt", data.clone(), on_place);
            None
        },
        judge: cancelled,
    },
    Step {
        what: "open one file, with a filter of two endings",
        press: "text.txt must be grey or missing. Open second.zzz9",
        before: Before::Nothing,
        pauses: Pauses::Counted,
        answers: 1,
        ask: |trial, data, _, title| {
            let filter = FileTypeList {
                document_types: vec!["tar.gz".into(), "zzz9".into()].into(),
                document_descriptor: "Trial files".into(),
            };
            open_one(title, &trial.folder.join("filter"), OptionFileTypeList::Some(filter), data)
        },
        judge: |trial, came| one_file(came, &trial.folder.join("filter").join("second.zzz9")),
    },
    Step {
        what: "open several files, with quote marks and umlauts in their names",
        press: "choose both files and press Open",
        before: Before::Nothing,
        pauses: Pauses::Counted,
        answers: 1,
        ask: |trial, data, _, title| {
            let at = text(&trial.folder.join("two"));
            let _request = FileDialog::open_multiple_files(title, at, OptionFileTypeList::None, data.clone(), on_files);
            None
        },
        judge: |trial, came| {
            let all_there = |paths: &[PathBuf]| {
                let folder = trial.folder.join("two");
                paths.len() == TWO.len() && TWO.iter().all(|name| paths.iter().any(|p| same_file(p, &folder.join(name))))
            };
            match came {
                [Came::Paths(paths)] if all_there(paths) => Verdict::Ok(format!("came {paths:?}")),
                other => Verdict::Wrong(format!("expected {TWO:?}, came {other:?}")),
            }
        },
    },
    Step {
        what: "choose a folder",
        press: "press Open and choose no other folder",
        before: Before::Nothing,
        pauses: Pauses::Counted,
        answers: 1,
        ask: |trial, data, _, title| {
            let _request = FileDialog::open_folder(title, text(&trial.folder.join("two")), data.clone(), on_folder);
            None
        },
        judge: |trial, came| one_file(came, &trial.folder.join("two")),
    },
    Step {
        what: "the suggested folder is gone",
        press: "press Cancel",
        before: Before::Nothing,
        pauses: Pauses::Counted,
        answers: 1,
        ask: |trial, data, _, title| open_one(title, &trial.folder.join("gone").join("deeper"), OptionFileTypeList::None, data),
        judge: cancelled,
    },
    Step {
        what: "two dialogs at once",
        press: "two dialogs, press Cancel in both",
        before: Before::Nothing,
        pauses: Pauses::Counted,
        answers: 2,
        ask: |trial, data, _, title| {
            let _first = open_any(trial, data, title);
            open_any(trial, data, title)
        },
        judge: cancelled,
    },
    Step {
        what: "asked for by a second thread",
        press: "press Cancel",
        before: Before::Nothing,
        pauses: Pauses::Counted,
        answers: 1,
        ask: |trial, data, info, title| ask_from_a_thread(trial, data, info, title, StdDuration::ZERO),
        judge: cancelled,
    },
    Step {
        what: "asked for while a menu is open",
        press: "a menu opens first: leave it open for three seconds, close it with Escape, then press Cancel here",
        before: Before::Nothing,
        pauses: Pauses::OfTheMenu,
        answers: 1,
        ask: |trial, data, info, title| {
            let item = |label: &str| MenuItem::String(StringMenuItem::create(label));
            info.open_menu(Menu::create(vec![item("Wait three seconds"), item("then press Escape")]));
            ask_from_a_thread(trial, data, info, title, StdDuration::from_millis(1500))
        },
        judge: cancelled,
    },
    Step {
        what: "asked for while another program is in front",
        press: "press Cancel",
        before: Before::AnotherProgram,
        pauses: Pauses::Counted,
        answers: 1,
        ask: |trial, data, _, title| open_any(trial, data, title),
        judge: |trial, came| match cancelled(trial, came) {
            Verdict::Ok(_) if trial.was_in_front => {
                Verdict::NotTried("this window was in front: click on another program within six seconds".to_string())
            }
            verdict => verdict,
        },
    },
    Step {
        what: "the window closes while its dialog is open",
        press: "press nothing, this closes by itself",
        before: Before::Nothing,
        pauses: Pauses::Counted,
        answers: 1,
        ask: |_, _, info, _| {
            let mut window = WindowCreateOptions::create(layout_second);
            window.window_state.title = "The second window".into();
            window.create_callback = Some(Callback::create(start_second)).into();
            info.create_window(window);
            None
        },
        judge: cancelled,
    },
    Step {
        what: "the window fills the screen",
        press: "press Cancel",
        before: Before::FullScreen,
        pauses: Pauses::Counted,
        answers: 1,
        ask: |trial, data, _, title| open_any(trial, data, title),
        judge: cancelled,
    },
    Step {
        what: "a colour, not changed",
        press: "press OK and change nothing",
        before: Before::Nothing,
        pauses: Pauses::Counted,
        answers: 1,
        ask: |_, data, _, title| {
            let _request = ColorPickerDialog::open(title, OptionColorU::Some(ORANGE), data.clone(), on_color);
            None
        },
        judge: |_, came| match came {
            [Came::Color([255, 128, 0])] => Verdict::Ok("came the colour that was there".to_string()),
            other => Verdict::Wrong(format!("expected Color([255, 128, 0]), came {other:?}")),
        },
    },
    Step {
        what: "a colour, cancelled",
        press: "choose another colour, then press Cancel",
        before: Before::Nothing,
        pauses: Pauses::Counted,
        answers: 1,
        ask: |_, data, _, title| {
            let _request = ColorPickerDialog::open(title, OptionColorU::Some(ORANGE), data.clone(), on_color);
            None
        },
        judge: cancelled,
    },
    Step {
        what: "save into Downloads",
        press: "press Save and change nothing",
        before: Before::Nothing,
        pauses: Pauses::Counted,
        answers: 1,
        ask: |_, data, _, title| {
            let place = downloads().unwrap_or_default().join(SAVED_TO_DOWNLOADS);
            let _request = FileDialog::save_file(title, place.to_string_lossy().into_owned(), data.clone(), on_place);
            None
        },
        judge: |_, came| match downloads() {
            Some(folder) => saved(came, &folder.join(SAVED_TO_DOWNLOADS)),
            None => Verdict::NotTried("this person has no folder Downloads".to_string()),
        },
    },
    Step {
        what: "a question, answered with No",
        press: "press No",
        before: Before::Nothing,
        pauses: Pauses::Counted,
        answers: 1,
        ask: |_, _, _, title| question(title, "\"Quote marks\", 'umlauts' \u{e4}\u{f6}\u{fc} and <b>signs</b> & such are shown as they are."),
        judge: |_, came| match came {
            [Came::No] => Verdict::Ok("No came as No".to_string()),
            other => Verdict::Wrong(format!("expected No, came {other:?}")),
        },
    },
    Step {
        what: "what only a person sees",
        press: "Yes or No",
        before: Before::Nothing,
        pauses: Pauses::Counted,
        answers: 1,
        ask: |_, _, _, title| {
            let asked = "Was each dialog fastened to its window or in front of it, and did the number in the window go on counting \
                         behind it?";
            question(title, asked)
        },
        judge: |_, came| match came {
            [Came::Yes] => Verdict::Ok("the person says yes".to_string()),
            other => Verdict::Wrong(format!("the person says {other:?}")),
        },
    },
];

const ORANGE: ColorU = ColorU {
    r: 255,
    g: 128,
    b: 0,
    a: 255,
};

/// A message waits for the person inside this call, so its answer is there at once.
fn question(title: &str, asked: &str) -> Option<Came> {
    Some(
        match MsgBox::yes_no(title, asked, MsgBoxIcon::Question, YesNo::Yes) {
            YesNo::Yes => Came::Yes,
            YesNo::No => Came::No,
        },
    )
}

fn take(data: &mut RefAny, came: Came) -> Update {
    if let Some(mut trial) = data.downcast_mut::<Trial>() {
        trial.came.push(came);
    }
    Update::RefreshDom
}

fn failed(error: OptionString) -> Came {
    match error.into_option() {
        Some(why) => Came::Error(why.as_str().to_string()),
        None => Came::Cancelled,
    }
}

const NO_ANSWER: &str = "the answer has another type";

extern "C" fn on_file(mut data: RefAny, _: CallbackInfo, result: RefAny) -> Update {
    let came = match FileOpenResult::downcast(result).into_option() {
        Some(answer) => match answer.path.into_option() {
            Some(path) => Came::Paths(vec![PathBuf::from(path.as_string().as_str())]),
            None => failed(answer.error),
        },
        None => Came::Error(NO_ANSWER.to_string()),
    };
    take(&mut data, came)
}

extern "C" fn on_files(mut data: RefAny, _: CallbackInfo, result: RefAny) -> Update {
    let came = match FileOpenMultiResult::downcast(result).into_option() {
        Some(answer) => {
            let paths = answer
                .paths
                .as_slice()
                .iter()
                .map(|p| PathBuf::from(p.as_string().as_str()))
                .collect::<Vec<_>>();
            if paths.is_empty() {
                failed(answer.error)
            } else {
                Came::Paths(paths)
            }
        }
        None => Came::Error(NO_ANSWER.to_string()),
    };
    take(&mut data, came)
}

extern "C" fn on_folder(mut data: RefAny, _: CallbackInfo, result: RefAny) -> Update {
    let came = match FolderPickResult::downcast(result).into_option() {
        Some(answer) => match answer.locator.into_option() {
            Some(locator) => Came::Paths(vec![PathBuf::from(locator.as_str())]),
            None => failed(answer.error),
        },
        None => Came::Error(NO_ANSWER.to_string()),
    };
    take(&mut data, came)
}

extern "C" fn on_place(mut data: RefAny, _: CallbackInfo, result: RefAny) -> Update {
    let came = match SaveTargetResult::downcast(result).into_option() {
        Some(answer) => match answer.target.into_option() {
            Some(target) => Came::Place(PlaceToSave {
                path: target
                    .as_path()
                    .into_option()
                    .map(|p| PathBuf::from(p.as_string().as_str())),
                target: SaveTargetForTrial(target),
            }),
            None => failed(answer.error),
        },
        None => Came::Error(NO_ANSWER.to_string()),
    };
    take(&mut data, came)
}

extern "C" fn on_color(mut data: RefAny, _: CallbackInfo, result: RefAny) -> Update {
    let came = match ColorPickResult::downcast(result).into_option() {
        Some(answer) => match answer.color.into_option() {
            Some(color) => Came::Color([color.r, color.g, color.b]),
            None => failed(answer.error),
        },
        None => Came::Error(NO_ANSWER.to_string()),
    };
    take(&mut data, came)
}

impl Trial {
    fn new(todo: Vec<usize>) -> std::io::Result<Self> {
        let folder = std::env::temp_dir().join(format!("azul-dialogs-{}", std::process::id()));
        for inner in ["filter", "two"] {
            std::fs::create_dir_all(folder.join(inner))?;
        }
        for name in ["first.tar.gz", "second.zzz9", "text.txt"] {
            std::fs::write(folder.join("filter").join(name), "trial\n")?;
        }
        for name in TWO {
            std::fs::write(folder.join("two").join(name), "trial\n")?;
        }
        let now = StdInstant::now();
        Ok(Self {
            folder,
            todo,
            at: 0,
            phase: Phase::Between(now),
            came: Vec::new(),
            was_in_front: true,
            last_tick: now,
            longest_pause: StdDuration::ZERO,
            ticks: 0,
            lines: Vec::new(),
            wrong: 0,
        })
    }

    fn step(&self) -> Option<(usize, &'static Step)> {
        let number = *self.todo.get(self.at)?;
        Some((number, STEPS.get(number - 1)?))
    }

    fn title(&self) -> String {
        self.step().map_or_else(String::new, |(number, step)| {
            format!("{number} of {}: {}", STEPS.len(), step.press)
        })
    }

    /// The step has all its answers: compares them and goes on to the next one.
    fn judge(&mut self) {
        let Some((number, step)) = self.step() else {
            return;
        };
        let came = std::mem::take(&mut self.came);
        let mut verdict = (step.judge)(self, &came);
        let pause = self.longest_pause;
        if pause > STANDS_STILL && !matches!(verdict, Verdict::Wrong(_)) {
            verdict = Verdict::Wrong(format!(
                "the window stood still for {} ms",
                pause.as_millis()
            ));
        }
        let (word, why) = match verdict {
            Verdict::Ok(why) => ("ok", why),
            Verdict::NotTried(why) => ("not tried", why),
            Verdict::Wrong(why) => {
                self.wrong += 1;
                ("WRONG", why)
            }
        };
        let line = format!(
            "{number:2} {word}: {}: {why} (longest pause of the window {} ms)",
            step.what,
            pause.as_millis()
        );
        println!("{line}");
        self.lines.push(line);
        self.at += 1;
        self.longest_pause = StdDuration::ZERO;
        self.phase = Phase::Between(StdInstant::now());
    }

    fn finish(&mut self) {
        // the folder was made by this process, with files that `new` names
        for name in ["first.tar.gz", "second.zzz9", "text.txt"] {
            drop(std::fs::remove_file(self.folder.join("filter").join(name)));
        }
        for name in TWO {
            drop(std::fs::remove_file(self.folder.join("two").join(name)));
        }
        for folder in ["filter", "two", ""] {
            drop(std::fs::remove_dir(self.folder.join(folder)));
        }
        let line = format!(
            "{} of {} steps, {} WRONG",
            self.lines.len(),
            STEPS.len(),
            self.wrong
        );
        println!("{line}");
        self.lines.push(line);
        self.phase = Phase::Over(StdInstant::now());
    }
}

/// What the timer does after the state of the trial is free again: a dialog may answer inside the call that asks for it.
enum Next {
    Nothing,
    FillTheScreen,
    Ask(&'static Step),
    Exit(i32),
}

extern "C" fn tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let info = &mut info.callback_info;
    let next = next_of(&mut data, info);
    match next {
        Next::Nothing => {}
        Next::Exit(code) => std::process::exit(code),
        Next::FillTheScreen => frame(info, WindowFrame::Fullscreen),
        Next::Ask(step) => ask(&mut data, info, step),
    }
    TimerCallbackReturn {
        should_update: Update::RefreshDom,
        should_terminate: TerminateTimer::Continue,
    }
}

fn ask(data: &mut RefAny, info: &mut CallbackInfo, step: &Step) {
    let mine = data.clone();
    let answered = data
        .downcast_ref::<Trial>()
        .and_then(|trial| (step.ask)(&trial, &mine, info, &trial.title()));
    if let Some(mut trial) = data.downcast_mut::<Trial>() {
        trial.came.extend(answered);
        // a question holds the window until it is answered, by its design
        trial.last_tick = StdInstant::now();
        trial.longest_pause = StdDuration::ZERO;
    }
}

fn next_of(data: &mut RefAny, info: &mut CallbackInfo) -> Next {
    let Some(mut trial) = data.downcast_mut::<Trial>() else {
        return Next::Nothing;
    };
    let now = StdInstant::now();
    let pause = now.duration_since(trial.last_tick).saturating_sub(TICK);
    trial.last_tick = now;
    trial.ticks += 1;
    match trial.phase {
        Phase::Over(since) if now.duration_since(since) > StdDuration::from_secs(5) => {
            Next::Exit(trial.wrong)
        }
        Phase::Over(_) => Next::Nothing,
        Phase::Between(since) if now.duration_since(since) < BREATH => Next::Nothing,
        Phase::Between(_) => match trial.step() {
            None => {
                trial.finish();
                Next::Nothing
            }
            Some((_, step)) => {
                trial.phase = Phase::Prepared(now);
                match step.before {
                    Before::FullScreen => Next::FillTheScreen,
                    Before::Nothing | Before::AnotherProgram => Next::Nothing,
                }
            }
        },
        Phase::Prepared(since) => {
            let Some((_, step)) = trial.step() else {
                return Next::Nothing;
            };
            if now.duration_since(since) < step.before.takes() {
                return Next::Nothing;
            }
            trial.was_in_front = info.get_current_window_state().window_focused;
            trial.phase = Phase::Asked;
            Next::Ask(step)
        }
        Phase::Asked => {
            let Some((_, step)) = trial.step() else {
                return Next::Nothing;
            };
            if step.pauses == Pauses::Counted {
                trial.longest_pause = trial.longest_pause.max(pause);
            }
            if trial.came.len() >= step.answers {
                if step.before == Before::FullScreen {
                    frame(info, WindowFrame::Normal);
                }
                trial.judge();
            }
            Next::Nothing
        }
    }
}

extern "C" fn layout(mut data: RefAny, _: LayoutCallbackInfo) -> Dom {
    let Some(trial) = data.downcast_ref::<Trial>() else {
        return Dom::create_body();
    };
    let row = |text: &str, css: &str| Dom::create_div_with_text(text).with_css(css);
    let (now, more) = match (trial.phase, trial.step()) {
        (Phase::Over(_), _) | (_, None) => (
            "The trial is over. This window closes by itself.".to_string(),
            "",
        ),
        (Phase::Prepared(_), Some((_, step))) if step.before == Before::AnotherProgram => (
            "Click on another program now. A dialog comes in six seconds.".to_string(),
            "Come back to it and press Cancel.",
        ),
        (_, Some(_)) => (
            trial.title(),
            "The title of each dialog says what to press.",
        ),
    };
    let mut body = Dom::create_body()
        .with_css("padding: 24px; font-family: sans-serif; background: #f4f6fa;")
        .with_child(row(
            &now,
            "font-size: 22px; color: #111; margin-bottom: 6px;",
        ))
        .with_child(row(
            more,
            "font-size: 15px; color: #444; margin-bottom: 14px;",
        ))
        .with_child(row(
            &format!("counting: {}", trial.ticks),
            "font-size: 28px; color: #1a5fb4; margin-bottom: 14px;",
        ));
    for line in &trial.lines {
        let color = if line.contains(" WRONG:") {
            "#b00020"
        } else {
            "#222"
        };
        body = body.with_child(row(
            line,
            &format!("font-size: 12px; color: {color}; margin-bottom: 3px;"),
        ));
    }
    body
}

extern "C" fn startup(data: RefAny, mut info: CallbackInfo) -> Update {
    let timer = Timer::create(data, tick, info.get_system_time_fn());
    let interval = Duration::System(SystemTimeDiff::from_millis(TICK.as_millis() as u64));
    info.add_timer(TimerId::unique(), timer.with_interval(interval));
    Update::DoNothing
}

/// `dialogs quit`: opens a dialog after a second and ends the program two seconds later.
extern "C" fn startup_quit(data: RefAny, mut info: CallbackInfo) -> Update {
    let timer = Timer::create(data, tick_quit, info.get_system_time_fn());
    info.add_timer(
        TimerId::unique(),
        timer.with_interval(Duration::System(SystemTimeDiff::from_secs(1))),
    );
    Update::DoNothing
}

extern "C" fn tick_quit(mut data: RefAny, _: TimerCallbackInfo) -> TimerCallbackReturn {
    let mine = data.clone();
    if let Some(mut trial) = data.downcast_mut::<Trial>() {
        trial.ticks += 1;
        match trial.ticks {
            1 => {
                let _later = open_any(&trial, &mine, "press nothing, the program ends by itself");
            }
            3 => {
                println!("the program ends while its dialog is open");
                trial.finish();
                std::process::exit(0);
            }
            _ => {}
        }
    }
    TimerCallbackReturn::continue_unchanged()
}

extern "C" fn on_tray_open(data: RefAny, _: CallbackInfo) -> Update {
    let _request = FileDialog::open_file(
        "press Cancel",
        OptionString::None,
        OptionFileTypeList::None,
        data,
        on_tray_answer,
    );
    Update::DoNothing
}

extern "C" fn on_tray_answer(_: RefAny, _: CallbackInfo, result: RefAny) -> Update {
    let answer = FileOpenResult::downcast(result).into_option();
    let good = answer
        .as_ref()
        .is_some_and(|a| a.path.is_none() && a.error.is_none());
    println!(
        "{}: an app without a window: came {answer:?}",
        if good { "ok" } else { "WRONG" }
    );
    std::process::exit(i32::from(!good));
}

fn tray(data: RefAny) {
    println!("Look in the menu bar for the lightning sign and choose \"Open a dialog\", then press Cancel.");
    let open = MenuItem::String(
        StringMenuItem::create("Open a dialog").with_callback(data.clone(), on_tray_open),
    );
    let tray = TrayIconData::create("rs.azul.dialogs", "Azul dialogs")
        .with_named_icon("bolt")
        .with_tooltip("Azul dialogs")
        .with_menu(Menu::create(vec![open]));
    let mut app = App::create(data, AppConfig::create());
    app.set_tray(tray);
    app.run_tray_only();
}

fn main() {
    let arguments = std::env::args().skip(1).collect::<Vec<_>>();
    let numbers = arguments
        .iter()
        .filter_map(|a| a.parse().ok())
        .filter(|n| (1..=STEPS.len()).contains(n))
        .collect::<Vec<_>>();
    let mode = arguments.first().map_or("", String::as_str);
    let todo = if numbers.is_empty() {
        (1..=STEPS.len()).collect()
    } else {
        numbers
    };
    let trial = match Trial::new(todo) {
        Ok(trial) => RefAny::new(trial),
        Err(why) => {
            eprintln!("The folder for the trial could not be made: {why}");
            std::process::exit(1);
        }
    };
    if mode == "tray" {
        tray(trial);
        return;
    }
    let mut window = WindowCreateOptions::create(layout);
    window.window_state.title = "A trial of the dialogs".into();
    window.create_callback = Some(Callback::create(if mode == "quit" {
        startup_quit
    } else {
        startup
    }))
    .into();
    App::create(trial, AppConfig::create()).run(window);
}
