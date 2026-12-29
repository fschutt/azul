//! The walls of an app on Windows: the container, the job object and the switches of `azlin-walls`. Each site has a container of its own, so the files of one
//! are closed to the others although all apps run as the user of the service.

use std::{
    io,
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
};

use azlin_sdt::{suite::Suite, text::hex};
use azlin_walls::{start, Answer, Around, Files, Io, Lack, Limits, May, Memory, Net, NotStarted, Offers, OwnProcess, Parent, Started, System, User, Variables, Who, Words};

use crate::{engine::Line, walls::Walls};

/// What Windows does not have, and what azrun says to it ([`crate::words::Kept::sentence`] names it to the owner).
fn accepts(lack: Lack) -> Answer {
    match lack {
        Lack::ListOfCalls | Lack::CommonContainer | Lack::LimitsOfFiles => Answer::Accept,
        Lack::CutsFiles
        | Lack::EveryPort
        | Lack::ListensAnywhere
        | Lack::EveryDatagram
        | Lack::OtherStreams
        | Lack::SendsThatConnect
        | Lack::SocketsOfOthers
        | Lack::SignalsToOthers
        | Lack::CommandLinesOfOthers
        | Lack::AttributesOfFiles
        | Lack::SharedUser
        | Lack::MemoryOfTheMachine => Answer::Refuse,
    }
}

/// The name of the container of a site: the same for all its versions and jobs, and for no other site.
fn container(run_dir: &Path) -> String {
    let site = run_dir.parent().unwrap_or(run_dir);
    format!("azrun.{}", &hex(&Suite::V1.digest(&[site.as_os_str().as_encoded_bytes()]))[..48])
}

/// The most memory of a process that has no number of its own: the one that compiles a runtime for all sites.
const MOST_MIB: u64 = 4096;

/// Starts `line` behind `walls`, with at most `memory_mib` of memory.
///
/// # Errors
///
/// The lock that is missing. No program runs then.
pub fn begin(line: &Line, walls: &Walls, memory_mib: Option<u64>, stdin: Io) -> io::Result<Started> {
    let invalid = |why: String| io::Error::new(io::ErrorKind::InvalidInput, why);
    let (program, words) = line.argv.split_first().ok_or_else(|| invalid("an empty command".to_string()))?;
    let folder = line.cwd.clone().ok_or_else(|| invalid("a process without a folder".to_string()))?;
    let mut variables = Variables::none();
    let temporary = folder.join("tmp").display().to_string();
    // the sockets of Windows are not there without the first one; the others keep the engine from asking for folders of a user
    let own = [("SystemRoot", std::env::var("SystemRoot").unwrap_or_default()), ("TEMP", temporary.clone()), ("TMP", temporary), ("WASMER_DIR", folder.display().to_string())];
    for (name, value) in own.iter().map(|(name, value)| (*name, value)).chain(line.env.iter().map(|(name, value)| (name.as_str(), value))) {
        variables.set(name, value).map_err(|why| invalid(format!("the variable {name}: {why:?}")))?;
    }
    let may = May {
        around: Around::TheMachine,
        files: Files { run: walls.run.clone(), read: walls.read.clone(), write: walls.write.clone(), sockets: Vec::new(), system: System::Libraries, own_process: OwnProcess::Closed },
        hidden: Vec::new(),
        net: Net::Closed,
        calls: Who::Engine,
        user: User::Container(container(&folder)),
        limits: Limits { open: 0, file: 0, memory: Memory::Most(memory_mib.unwrap_or(MOST_MIB) << 20) },
        variables,
    };
    let words = Words {
        program: PathBuf::from(program),
        name: None,
        words: words.iter().map(Into::into).collect(),
        folder,
        stdin,
        stdout: Io::Pipe,
        stderr: Io::Pipe,
        handles: Vec::new(),
        parent: Parent::TakesItAlong,
        umask: None,
        group: None,
        heard: None,
    };
    start(words, &may, Offers::ask(), accepts).map_err(|why| match why {
        NotStarted::Program(error) | NotStarted::System(error) => error,
        NotStarted::Refused(faults) => io::Error::other(format!("the walls of the app: {faults:?}")),
        NotStarted::NotAccepted(lacks) => io::Error::other(format!("the walls of the app: {lacks:?}")),
    })
}

/// Tries at the start of the runner whether the walls stand: a program of Windows ends well behind them, in a folder of its own.
///
/// # Errors
///
/// Why not, for the log.
pub fn prove(home: &Path) -> Result<(), String> {
    let folder = home.join("run").join("a try").join("v0");
    let told = |error: io::Error| format!("the walls of an app do not stand on this machine: {error}");
    crate::mounts::make_private_dir(&folder.join("tmp")).map_err(told)?;
    let program = std::env::current_exe().map_err(told)?;
    let line = Line { argv: vec![program.display().to_string(), "help".to_string()], env: Vec::new(), cwd: Some(folder.clone()), panic_tag: None, walls: None };
    let walls = Walls { run: vec![program], write: vec![folder.clone()], ..Walls::default() };
    let status = begin(&line, &walls, Some(256), Io::Nothing).and_then(|mut started| started.child.wait()).map_err(told)?;
    // drop: an empty folder that stays is made anew at the next start
    let _ = std::fs::remove_dir_all(folder.parent().unwrap_or(&folder));
    if status.success() { Ok(()) } else { Err(format!("the walls of an app do not stand on this machine: a program behind them ended with {status}")) }
}

/// A process of the runner: behind walls, or a plain one.
#[derive(Debug)]
pub struct Child {
    pub stdin: Option<std::fs::File>,
    pub stdout: Option<std::fs::File>,
    pub stderr: Option<std::fs::File>,
    runs: Runs,
}

#[derive(Debug)]
enum Runs {
    Plain(std::process::Child),
    Walled(azlin_walls::Child),
}

impl From<Started> for Child {
    fn from(started: Started) -> Child {
        let mut child = started.child;
        Child { stdin: child.stdin.take(), stdout: child.stdout.take(), stderr: child.stderr.take(), runs: Runs::Walled(child) }
    }
}

impl Child {
    /// # Errors
    ///
    /// The one of the system.
    pub fn plain(command: &mut Command) -> io::Result<Child> {
        use std::os::windows::io::OwnedHandle;
        let mut child = command.spawn()?;
        let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        Ok(Child { stdin: stdin.map(|one| OwnedHandle::from(one).into()), stdout: stdout.map(|one| OwnedHandle::from(one).into()), stderr: stderr.map(|one| OwnedHandle::from(one).into()), runs: Runs::Plain(child) })
    }

    #[must_use]
    pub fn id(&self) -> u32 {
        match &self.runs {
            Runs::Plain(child) => child.id(),
            Runs::Walled(child) => child.id(),
        }
    }

    /// # Errors
    ///
    /// The one of the system.
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        match &mut self.runs {
            Runs::Plain(child) => child.try_wait(),
            Runs::Walled(child) => child.try_wait(),
        }
    }

    /// # Errors
    ///
    /// The one of the system.
    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        self.stdin = None;
        match &mut self.runs {
            Runs::Plain(child) => child.wait(),
            Runs::Walled(child) => child.wait(),
        }
    }

    /// Ends it at once. Windows has no word that asks a program without a window to end by itself.
    pub fn end(&self) {
        // drop: a process that has ended already is what was asked for
        let _ = match &self.runs {
            Runs::Plain(child) => azlin_walls::Process::of(child.id()).map(|process| process.end(azlin_walls::process::What::TheProcess)).map(drop),
            Runs::Walled(child) => child.end(),
        };
    }

    /// The memory limit of a process behind walls, to look at and to change.
    #[must_use]
    pub fn job(&self) -> Option<azlin_walls::Job> {
        match &self.runs {
            Runs::Plain(_) => None,
            Runs::Walled(child) => child.job().ok(),
        }
    }
}

#[cfg(test)]
#[path = "walls_windows_test.rs"]
mod tests;
