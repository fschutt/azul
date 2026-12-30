//! A user service for a program that has to keep running: a systemd user unit, a launchd agent or a scheduled task.
//!
//! The text of the unit and the commands that install it are made from plain values, so they can be read without installing
//! anything. `install` and `remove` take the function that runs the commands. A service opens no port of its own: what it runs says so.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_run_program::{End, Env, Input, Output, Program, Run as Start, Time, DESKTOP, SYSTEM};

/// The service manager of a system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Manager {
    Systemd,
    Launchd,
    Schtasks,
}

impl Manager {
    pub fn word(self) -> &'static str {
        match self {
            Manager::Systemd => "systemd user unit",
            Manager::Launchd => "launchd agent",
            Manager::Schtasks => "scheduled task",
        }
    }
}

/// The manager of the system this program runs on.
pub fn manager_here() -> Option<Manager> {
    if cfg!(target_os = "macos") {
        Some(Manager::Launchd)
    } else if cfg!(windows) {
        Some(Manager::Schtasks)
    } else if cfg!(unix) {
        Some(Manager::Systemd)
    } else {
        None
    }
}

/// What the service runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    /// A name of letters, digits and `-`.
    pub name: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub folder: PathBuf,
    /// Environment variables the program needs, as `NAME=value`.
    pub env: Vec<(String, String)>,
    pub about: String,
}

/// A name that is safe in a file name, a label and a task name.
pub fn clean_name(text: &str) -> String {
    let name: String = text.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' }).collect();
    let name = name.trim_matches('-');
    if name.len() <= 60 {
        return name.to_string();
    }
    // two long names can begin alike
    let digest = crate::cache::id_of(azul_crypto::hash::HashRole::Id, &[text.as_bytes()]);
    format!("{}-{}", &name[..51], &digest[digest.len() - 8..])
}

/// A word of a line that systemd splits. `%` begins a specifier in every line.
fn systemd_word(text: &str) -> String {
    if text.chars().all(|c| c.is_ascii_alphanumeric() || "/._-:=+,@".contains(c)) && !text.is_empty() {
        text.to_string()
    } else {
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%"))
    }
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The file of the unit, below `home`.
pub fn unit_path(manager: Manager, home: &Path, unit: &Unit) -> Option<PathBuf> {
    match manager {
        Manager::Systemd => Some(home.join(".config/systemd/user").join(format!("{}.service", unit.name))),
        Manager::Launchd => Some(home.join("Library/LaunchAgents").join(format!("io.azlin.{}.plist", unit.name))),
        Manager::Schtasks => Some(home.join("AppData").join("Local").join("azci").join("tasks").join(format!("{}.json", unit.name))),
    }
}

/// The first word of a scheduled task: `azci __task FILE`. A task holds one line and no variables, so the file says the rest, as a unit file does on the
/// other systems.
pub static TASK: &str = "__task";

/// The file of a scheduled task.
#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Task {
    folder: String,
    env: Vec<(String, String)>,
    args: Vec<String>,
}

const MOST_TASK_BYTES: usize = 64 << 10;

/// What the file says that the words of a scheduled task name.
fn of_the_task(words: &[String]) -> Result<Task, String> {
    let [file] = words else { return Err(format!("{TASK} wants one word: the file of the task")) };
    let bytes = crate::fsio::read_capped(Path::new(file), MOST_TASK_BYTES)?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{file}: {e}"))
}

/// The service of a scheduled task: `program` with the words, the folder and the variables of the file.
fn start_of(program: PathBuf, task: Task) -> Start {
    let env = Env::WholeOfThePerson { because: "Windows gives a task the variables of the login, as systemd gives a service those of the user" };
    let time = Time::NoLimit { because: "a service runs until the person ends it" };
    let start = Start::new(Program::File(program), task.args, env, time).folder(task.folder).input(Input::Closed).out(Output::Ours).err(Output::Ours);
    // the jobs that a listener started are processes of their own and go on when it is started again, as `KillMode=process` says in a unit of systemd
    task.env.into_iter().fold(start, |start, (name, value)| start.variable(name, value)).what_it_leaves_may_stay()
}

/// `azci __task FILE`: runs until the service ends, and ends with its exit code.
pub fn run_task(words: &[String]) -> Result<u8, String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let ran = start_of(program, of_the_task(words)?).run().map_err(|why| why.to_string())?;
    Ok(match ran.end {
        End::Code(code) => u8::try_from(code).unwrap_or(1),
        End::Signal(_) | End::OverTime(_) | End::Quiet(_) | End::TooMuch | End::Stopped | End::NotKnown(_) => 1,
    })
}

/// What neither a service of azci nor anything it starts needs, as far as the systemd of a user can take it away: new rights, sockets of odd parts of
/// the kernel, 32 bit, and calls that only a machine's own programs make. Folders and another user take root: `azci native setup --print` has the
/// lines. macOS and Windows have no such words for an agent and a task; there the lock of the engine (`engine_lock.rs`) is what holds.
static WALLS: &str = "NoNewPrivileges=yes\nRestrictRealtime=yes\nRestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK\nSystemCallArchitectures=native\nSystemCallFilter=~@clock @module @raw-io @reboot @swap bpf perf_event_open userfaultfd add_key request_key keyctl\nSystemCallErrorNumber=EPERM\n";

/// A watcher whose jobs all run in WebAssembly makes no namespace. The box of a native job is made of them, and a member of the network can ask the
/// listener for one.
fn makes_boxes(unit: &Unit) -> bool {
    unit.args.iter().any(|arg| arg == "--native" || arg == "__serve")
}

/// The text of the unit file.
pub fn unit_text(manager: Manager, unit: &Unit) -> String {
    match manager {
        Manager::Systemd => {
            let exec: Vec<String> = std::iter::once(unit.program.display().to_string()).chain(unit.args.iter().cloned()).map(|w| systemd_word(&w).replace('$', "$$")).collect();
            let env: String = unit.env.iter().map(|(k, v)| format!("Environment={}\n", systemd_word(&format!("{k}={v}")))).collect();
            // the jobs that a listener or a watcher started are processes of their own and go on when it is restarted (an update); it takes them up again
            let kill = if unit.args.iter().any(|arg| arg == "__serve" || arg == "__ci-watch") { "KillMode=process\n" } else { "" };
            // what its native jobs may take of the machine all together
            let slice = if unit.args.iter().any(|arg| arg == "--native") { format!("Slice={}\n", crate::own_limits::SLICE) } else { String::new() };
            format!(
                "[Unit]\nDescription={}\nStartLimitIntervalSec=0\n\n[Service]\nType=simple\n{WALLS}{}{slice}{kill}WorkingDirectory={}\n{env}ExecStart={}\nRestart=on-failure\nRestartSec=1\nRestartSteps=5\nRestartMaxDelaySec=30\n\n[Install]\nWantedBy=default.target\n",
                unit.about.replace('\n', " "),
                if makes_boxes(unit) { "" } else { "RestrictNamespaces=yes\n" },
                // the whole line is the path: with quotes it would not begin with a slash
                unit.folder.display().to_string().replace('%', "%%"),
                exec.join(" ")
            )
        }
        Manager::Launchd => {
            let words: String = std::iter::once(unit.program.display().to_string())
                .chain(unit.args.iter().cloned())
                .map(|w| format!("    <string>{}</string>\n", xml(&w)))
                .collect();
            let env: String = if unit.env.is_empty() {
                String::new()
            } else {
                let items: String = unit.env.iter().map(|(k, v)| format!("    <key>{}</key><string>{}</string>\n", xml(k), xml(v))).collect();
                format!("  <key>EnvironmentVariables</key>\n  <dict>\n{items}  </dict>\n")
            };
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>io.azlin.{}</string>\n  <key>ProgramArguments</key>\n  <array>\n{words}  </array>\n  <key>WorkingDirectory</key><string>{}</string>\n{env}  <key>RunAtLoad</key><true/>\n  <key>KeepAlive</key><true/>\n</dict>\n</plist>\n",
                xml(&unit.name),
                xml(&unit.folder.display().to_string())
            )
        }
        Manager::Schtasks => {
            let task = Task { folder: unit.folder.display().to_string(), env: unit.env.clone(), args: unit.args.clone() };
            serde_json::to_string_pretty(&task).unwrap_or_default()
        }
    }
}

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(ToString::to_string).collect()
}

/// The commands that start the service after its file is written. `uid` is the user id on a system that has one.
pub fn install_commands(manager: Manager, unit: &Unit, file: Option<&Path>, uid: u32) -> Vec<Vec<String>> {
    match manager {
        Manager::Systemd => vec![argv(&["systemctl", "--user", "daemon-reload"]), vec!["systemctl".into(), "--user".into(), "enable".into(), "--now".into(), format!("{}.service", unit.name)], vec!["systemctl".into(), "--user".into(), "restart".into(), format!("{}.service", unit.name)]],
        Manager::Launchd => {
            let file = file.map(|f| f.display().to_string()).unwrap_or_default();
            vec![vec!["launchctl".into(), "bootout".into(), format!("gui/{uid}"), file.clone()], vec!["launchctl".into(), "bootstrap".into(), format!("gui/{uid}"), file]]
        }
        Manager::Schtasks => {
            // no shell reads this line, and Windows allows no quote in the name of a file
            let line = format!("\"{}\" {TASK} \"{}\"", unit.program.display(), file.map(|f| f.display().to_string()).unwrap_or_default());
            vec![vec!["schtasks".into(), "/Create".into(), "/F".into(), "/SC".into(), "ONLOGON".into(), "/TN".into(), unit.name.clone(), "/TR".into(), line], vec!["schtasks".into(), "/Run".into(), "/TN".into(), unit.name.clone()]]
        }
    }
}

/// The commands that stop the service before its file goes.
pub fn remove_commands(manager: Manager, unit: &Unit, file: Option<&Path>, uid: u32) -> Vec<Vec<String>> {
    match manager {
        Manager::Systemd => vec![vec!["systemctl".into(), "--user".into(), "disable".into(), "--now".into(), format!("{}.service", unit.name)]],
        Manager::Launchd => vec![vec!["launchctl".into(), "bootout".into(), format!("gui/{uid}"), file.map(|f| f.display().to_string()).unwrap_or_default()]],
        Manager::Schtasks => vec![vec!["schtasks".into(), "/End".into(), "/TN".into(), unit.name.clone()], vec!["schtasks".into(), "/Delete".into(), "/F".into(), "/TN".into(), unit.name.clone()]],
    }
}

/// The user id, on a system that has one.
pub fn user_id() -> u32 {
    #[cfg(unix)]
    {
        // SAFETY: getuid has no arguments and cannot fail.
        unsafe { libc::getuid() }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

/// How the commands are run: each one with its words; an error says why it failed.
pub type Run<'a> = &'a mut dyn FnMut(&[String]) -> Result<(), String>;

/// How a command is asked: what it printed, or why it failed.
pub type Ask<'a> = &'a mut dyn FnMut(&[String]) -> Result<String, String>;

/// The environment of a unit: the folder of the jobs and the node folder, the same ones the person's own commands use, so a service
/// and a command typed by hand see one key, one list of members and one database.
pub fn env_for(store: &crate::job::Store, node_dir: &Path) -> Vec<(String, String)> {
    vec![("AZCI_HOME".to_string(), store.root.display().to_string()), ("AZCI_NODE_HOME".to_string(), node_dir.display().to_string())]
}

/// Whether the unit is there: its file, or for a scheduled task the answer of `schtasks /Query`, because Windows keeps the task and the file only says what
/// it runs.
pub fn is_installed(manager: Manager, home: &Path, unit: &Unit, ask: Ask) -> bool {
    match manager {
        Manager::Schtasks => ask(&argv(&["schtasks", "/Query", "/TN", &unit.name])).is_ok(),
        Manager::Systemd | Manager::Launchd => unit_path(manager, home, unit).is_some_and(|file| file.is_file()),
    }
}

/// Writes the unit file and starts the service. A command that fails ends the install with what it said. Starting is tried again
/// after a `daemon-reload`, so a rerun updates a service that runs.
pub fn install(manager: Manager, home: &Path, unit: &Unit, run: Run) -> Result<Option<PathBuf>, String> {
    let file = unit_path(manager, home, unit);
    if let Some(file) = &file {
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        }
        std::fs::write(file, unit_text(manager, unit)).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    for (at, command) in install_commands(manager, unit, file.as_deref(), user_id()).iter().enumerate() {
        // launchctl bootout of an agent that is not there fails, and that is fine
        let tolerated = manager == Manager::Launchd && at == 0;
        if let Err(why) = run(command) {
            if !tolerated {
                return Err(format!("{}: {why}", command.join(" ")));
            }
        }
    }
    Ok(file)
}

/// Stops the service and removes its file. A service that was not running is no error; a scheduled task that cannot be deleted is.
pub fn remove(manager: Manager, home: &Path, unit: &Unit, run: Run) -> Result<(), String> {
    let file = unit_path(manager, home, unit);
    let commands = remove_commands(manager, unit, file.as_deref(), user_id());
    let last = commands.len().saturating_sub(1);
    let mut failed = None;
    for (at, command) in commands.iter().enumerate() {
        if let Err(why) = run(command) {
            if at == last {
                failed = Some(format!("{}: {why}", command.join(" ")));
            }
        }
    }
    if let Some(file) = &file {
        match std::fs::remove_file(file) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", file.display())),
        }
        if manager == Manager::Systemd {
            let _ = run(&argv(&["systemctl", "--user", "daemon-reload"]));
        }
    }
    match failed {
        Some(why) if manager == Manager::Schtasks => Err(why),
        _ => Ok(()),
    }
}

/// Runs a command for real, and says what it printed when it failed.
pub fn run_for_real(words: &[String]) -> Result<(), String> {
    ask_for_real(words).map(|_| ())
}

/// How long one command of a manager may take. `systemctl disable --now` waits until the service has ended, and systemd gives a service 90 seconds.
static LONGEST: Duration = Duration::from_secs(300);

/// Runs a command for real and returns what it printed; a failure says its first line.
pub fn ask_for_real(words: &[String]) -> Result<String, String> {
    let (program, args) = words.split_first().ok_or("an empty command")?;
    // `systemctl --user` finds the manager of the user by the variables of the desktop
    let ran = azlin_run_program::Run::new(Program::named(program), args, Env::ours(&[SYSTEM, DESKTOP]), Time::AtMost(LONGEST)).run().map_err(|why| why.to_string())?;
    if ran.went_well() {
        return Ok(ran.out.text().into_owned());
    }
    let said = if ran.err.bytes.is_empty() { ran.out.text() } else { ran.err.text() };
    Err(match (said.trim().lines().next(), ran.end) {
        (Some(line), End::Code(_)) => line.to_string(),
        (None, End::Code(code)) => format!("exit {code}"),
        (_, end) => format!("{program} {end}"),
    })
}

#[cfg(test)]
#[path = "service_test.rs"]
mod tests;
