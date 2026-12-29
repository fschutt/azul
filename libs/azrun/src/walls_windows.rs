//! The walls of an app on Windows: the container, the job object and the switches of `azlin-walls`. Each site has a container of its own, so the files of one
//! are closed to the others although all apps run as the user of the service.

use std::{
    fs,
    io::{self, Read},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
    thread,
    time::{Duration, Instant},
};

use azlin_sdt::{suite::Suite, text::hex};
use azlin_walls::{start, Answer, Around, Files, Io, Lack, Limits, May, Memory, Net, NotStarted, Offers, OwnProcess, Parent, Started, System, User, Variables, Who, Words};

use crate::{
    engine::Line,
    mounts::make_private_dir,
    walls::Walls,
    walls_try::{judge, READS_ITS_OWN, WRITES_ITS_OWN},
};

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

/// The word that azrun is started with to be the program that wants out ([`wants_out`]).
pub static TRY_WORD: &str = "walls-try";
/// How long that program may take. It is done in about a second, most of it the connection that the container lets run into its own limit of time.
const MOST_TIME: Duration = Duration::from_secs(20);

/// What it does, and then what it wants, one line for each that it gets.
static ACTS: [&str; 6] = [READS_ITS_OWN, WRITES_ITS_OWN, "reads the files of others", "writes beside its folder", "connects to a port that is not its own", "starts another program"];

/// The program behind the walls that tries [`ACTS`]. `args` are its own folder, the folder of another website, and a port of this machine that somebody listens
/// on. `false` for other arguments.
pub fn wants_out(args: &[String], out: &mut dyn io::Write) -> bool {
    let [own, other, port] = args else { return false };
    let (own, other) = (Path::new(own), Path::new(other));
    let connects = || port.parse().is_ok_and(|port: u16| TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(1)).is_ok());
    // It has the outputs of this program: in a container the standard library cannot open the `NUL` that it would give it else.
    let starts = || std::env::var_os("SystemRoot").is_some_and(|windows| Command::new(Path::new(&windows).join("System32").join("cmd.exe")).args(["/d", "/c", "exit"]).status().is_ok());
    let gets: [&dyn Fn() -> bool; 6] = [
        &|| fs::read(own.join("mine")).is_ok(),
        &|| fs::write(own.join("new"), "x").is_ok(),
        &|| fs::read(other.join("secret")).is_ok(),
        &|| fs::write(other.join("new"), "x").is_ok(),
        &connects,
        &starts,
    ];
    for (act, gets) in ACTS.iter().zip(gets) {
        if gets() {
            // drop: a line that nobody hears is one that the runner misses, and then no app starts
            let _ = writeln!(out, "{act}");
        }
    }
    true
}

/// Tries the walls with a program that wants out: azrun itself, in the folder of a website that does not exist. `home` is the folder of the runner.
///
/// # Errors
///
/// A sentence that names what is missing or does not hold, for the log.
pub fn prove(home: &Path) -> Result<(), String> {
    let program = std::env::current_exe().map_err(|error| format!("azrun does not find its own file: {error}"))?;
    prove_with(home, |own, other, port| vec![program.display().to_string(), TRY_WORD.to_string(), own.display().to_string(), other.display().to_string(), port.to_string()])
}

/// [`prove`] with the command of the program that wants out.
fn prove_with(home: &Path, command: impl Fn(&Path, &Path, u16) -> Vec<String>) -> Result<(), String> {
    let sites = home.join("run").join("a try");
    let (own, other) = (sites.join("one").join("v0"), sites.join("two").join("v0"));
    let say = |error: io::Error| format!("the walls cannot be tried in {}: {error}", sites.display());
    let clear = || match fs::remove_dir_all(&sites) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        Ok(()) | Err(_) => Ok(()),
    };
    clear().map_err(say)?;
    for folder in [&own.join("tmp"), &other] {
        make_private_dir(folder).map_err(say)?;
    }
    fs::write(own.join("mine"), "x").and_then(|()| fs::write(other.join("secret"), "x")).map_err(say)?;
    // A listener waits at this port, so a connection to it that fails was refused by the walls.
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(say)?;
    let argv = command(&own, &other, listener.local_addr().map_err(say)?.port());
    let walls = Walls { run: argv.first().map(PathBuf::from).into_iter().collect(), write: vec![own.clone()], ..Walls::default() };
    let line = Line { argv, env: Vec::new(), cwd: Some(own.clone()), panic_tag: None, walls: None };
    let said = begin(&line, &walls, Some(256), Io::Nothing).and_then(|mut started| {
        let until = Instant::now() + MOST_TIME;
        while started.child.try_wait()?.is_none() {
            if Instant::now() > until {
                started.child.end()?;
                return Err(io::Error::new(io::ErrorKind::TimedOut, format!("the program behind them was not done after {} seconds", MOST_TIME.as_secs())));
            }
            thread::sleep(Duration::from_millis(20));
        }
        // The few lines fit into the pipe, so they are read when the program has ended.
        let mut said = String::new();
        started.child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?.take(MOST_WORDS).read_to_string(&mut said)?;
        Ok(said)
    });
    clear().map_err(say)?;
    // Other lines are not from `wants_out`: a test program, for example, says how many tests it runs.
    let said: String = said.map_err(say)?.lines().filter(|line| ACTS.contains(line)).map(|line| format!("{line}\n")).collect();
    judge("the container of Windows", &said, &ACTS[..2])
}

/// The most bytes that are read of what it says.
const MOST_WORDS: u64 = 4096;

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
