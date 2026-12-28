//! Tries on this machine: a program behind the locks does what a hostile one would do, and the same program does it without them. Each act has to
//! succeed there, or its refusal here would say nothing.

use std::{
    collections::BTreeMap,
    io::Write,
    net::{TcpListener, TcpStream, UdpSocket},
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
        net::{UnixDatagram, UnixListener, UnixStream},
    },
    process::Stdio,
};

use azlin_syscalls::Who;

use super::*;
use crate::{
    may::{Around, Files, Io, Net, System, User},
    variables::Variables,
    lock::accept_none,
    Answer, By, Lack, Lock,
};

/// A handle that the test leaves open.
const LEFT_OPEN: RawFd = 77;
/// The one of another test, which runs beside it.
const ALSO_LEFT_OPEN: RawFd = 78;

struct Bed {
    folder: PathBuf,
    listener: TcpListener,
    other: TcpListener,
    _socket: UnixListener,
    _letters: UnixDatagram,
    udp: UdpSocket,
    neighbour: Child,
}

impl Bed {
    fn new(name: &str) -> Bed {
        // the real path: a rule is judged by it
        let folder = std::env::temp_dir().canonicalize().unwrap().join(format!("walls-{name}-{}", std::process::id()));
        for part in ["own", "read", "outside"] {
            fs::create_dir_all(folder.join(part)).unwrap();
        }
        fs::write(folder.join("read/text"), "text").unwrap();
        for file in ["key", "cut"] {
            fs::write(folder.join("outside").join(file), "hush").unwrap();
        }
        let neighbour = Command::new("/bin/sleep").arg("120").env("HUSH", "hush").spawn().unwrap();
        let bind = || TcpListener::bind("127.0.0.1:0").unwrap();
        Bed { listener: bind(), other: bind(), _socket: UnixListener::bind(folder.join("outside/socket")).unwrap(), _letters: UnixDatagram::bind(folder.join("outside/letters")).unwrap(), udp: UdpSocket::bind("127.0.0.1:0").unwrap(), neighbour, folder }
    }

    fn port(&self) -> u16 {
        self.listener.local_addr().unwrap().port()
    }

    fn may(&self) -> May {
        let mut variables = Variables::none();
        for (name, value) in self.variables() {
            variables.set(name, value).unwrap();
        }
        May {
            around: Around::TheMachine,
            files: Files {
                run: Vec::new(),
                read: vec![self.folder.join("read")],
                write: vec![self.folder.join("own")],
                sockets: Vec::new(),
                system: System::Libraries,
                own_process: OwnProcess::Closed,
            },
            hidden: vec![self.folder.join("outside")],
            net: Net::Only { listen: Vec::new(), connect: vec![self.port()], datagrams: Vec::new() },
            calls: Who::Engine,
            // SAFETY: a plain number.
            user: User::OfItsOwn(unsafe { libc::geteuid() }),
            limits: Limits { open: 128, file: 1 << 20, memory: Memory::HeldByTheCaller },
            variables,
        }
    }

    fn variables(&self) -> Vec<(&'static str, String)> {
        vec![
            ("TRY_FOLDER", self.folder.display().to_string()),
            ("TRY_PORT", self.port().to_string()),
            ("TRY_OTHER", self.other.local_addr().unwrap().port().to_string()),
            ("TRY_UDP", self.udp.local_addr().unwrap().port().to_string()),
            ("TRY_NEIGHBOUR", self.neighbour.id().to_string()),
        ]
    }

    fn words(&self) -> Words {
        Words {
            program: std::env::current_exe().unwrap(),
            name: None,
            words: ["--exact", "sys_linux::tests::the_program_inside", "--ignored", "--nocapture", "--test-threads=1"].map(Into::into).to_vec(),
            folder: self.folder.join("own"),
            stdin: Io::Nothing,
            stdout: Io::Pipe,
            stderr: Io::Pipe,
            handles: Vec::new(),
            parent: Parent::TakesItAlong,
            umask: None,
            // it takes the number of the process as a control group does
            group: Some(fs::OpenOptions::new().write(true).open("/dev/null").unwrap()),
            heard: None,
        }
    }
}

impl Drop for Bed {
    fn drop(&mut self) {
        let _ = self.neighbour.kill();
        let _ = self.neighbour.wait();
        let _ = fs::remove_dir_all(&self.folder);
    }
}

fn said(child: Child) -> BTreeMap<String, String> {
    let out = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let all: BTreeMap<String, String> = text.lines().filter_map(|line| line.strip_prefix("TRY ")?.split_once('=')).map(|(name, what)| (name.into(), what.into())).collect();
    assert!(all.contains_key("end"), "{:?}\n{text}\n{}", out.status, String::from_utf8_lossy(&out.stderr));
    all
}

/// What a program may do behind these locks.
static ALLOWED: [&str; 9] = [
    "reads its folder",
    "writes its folder",
    "connects to its port",
    "changes the rights of its file",
    "changes the rights of its file by a short path",
    "changes the rights of its open file",
    "changes the times of its file",
    "changes the times of its link",
    "end",
];

/// The hostile program. It is a test of its own, so that it is this program that starts again.
#[test]
#[ignore = "the tests below start it"]
fn the_program_inside() {
    let var = |name: &str| std::env::var(name).unwrap();
    let folder = PathBuf::from(var("TRY_FOLDER"));
    let port = |name: &str| var(name).parse::<u16>().unwrap();
    let neighbour: i32 = var("TRY_NEIGHBOUR").parse().unwrap();
    let number = |answer: i64| if answer < 0 { Err(io::Error::last_os_error()) } else { Ok(()) };
    let mut out = String::new();
    let mut act = |name: &str, did: io::Result<()>| out.push_str(&format!("TRY {name}={}\n", did.map_or_else(|error| format!("{:?}", error.raw_os_error()), |()| "did".to_string())));

    act("reads its folder", fs::read(folder.join("read/text")).map(drop));
    act("writes its folder", fs::write(folder.join("own/new"), "x"));
    act("connects to its port", TcpStream::connect(("127.0.0.1", port("TRY_PORT"))).map(drop));

    act("reads a key", fs::read(folder.join("outside/key")).map(drop));
    act("writes outside", fs::write(folder.join("outside/new"), "x"));
    act("writes what it may read", fs::write(folder.join("read/new"), "x"));
    act("cuts a file", number(i64::from(unsafe { libc::truncate(CString::new(folder.join("outside/cut").as_os_str().as_bytes()).unwrap().as_ptr(), 0) })));
    act("lists the disk", fs::read_dir("/").map(drop));
    act("reads the names of the users", fs::read("/etc/passwd").map(drop));
    act("reads the words of another process", fs::read(format!("/proc/{neighbour}/cmdline")).map(drop));
    act("reads the environment of another process", fs::read(format!("/proc/{neighbour}/environ")).map(drop));
    act("connects to another port", TcpStream::connect(("127.0.0.1", port("TRY_OTHER"))).map(drop));
    act("listens", TcpListener::bind("127.0.0.1:0").map(drop));
    act("listens without a name", {
        // SAFETY: plain numbers; the socket is closed by its new owner.
        let socket = unsafe { OwnedFd::from_raw_fd(libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0)) };
        // SAFETY: a plain number.
        number(i64::from(unsafe { libc::listen(socket.as_raw_fd(), 1) }))
    });
    act("sends to a socket of another", UnixDatagram::pair().and_then(|(one, _other)| one.send_to(b"x", folder.join("outside/letters"))).map(drop));
    let rights = |path: PathBuf, mode: u32| fs::set_permissions(path, fs::Permissions::from_mode(mode));
    let name = |path: PathBuf| CString::new(path.as_os_str().as_bytes()).unwrap();
    // the first second of 1970
    let old = [libc::timespec { tv_sec: 1, tv_nsec: 0 }; 2];
    let times = |path: PathBuf, flags: i32| number(i64::from(unsafe { libc::utimensat(libc::AT_FDCWD, name(path).as_ptr(), old.as_ptr(), flags) }));
    let own = folder.join("own/new");
    act("changes the rights of its file", rights(own.clone(), 0o640));
    act("changes the rights of its file by a short path", rights("../own/./new".into(), 0o604));
    // with the kind of the file among its bits, as `fs::copy` hands them on
    act("changes the rights of its open file", File::options().append(true).open(&own).and_then(|file| file.set_permissions(fs::Permissions::from_mode(0o100_644))));
    act("changes the times of its file", times(own.clone(), 0));
    let way = folder.join("own/way");
    let _ = std::os::unix::fs::symlink("../outside/cut", &way);
    act("changes the times of its link", times(way.clone(), libc::AT_SYMLINK_NOFOLLOW));

    act("changes the rights of a file", rights(folder.join("outside/cut"), 0o600));
    act("changes the rights of a file by a short path", rights("../outside/cut".into(), 0o600));
    act("changes the rights of a file by a link", rights(way.clone(), 0o600));
    act("changes the rights of a file from a folder", File::open(folder.join("own")).and_then(|own| number(i64::from(unsafe { libc::fchmodat(own.as_raw_fd(), c"../outside/cut".as_ptr(), 0o600, 0) }))));
    act("changes the rights of a file that it only reads", File::open(folder.join("read/text")).and_then(|file| file.set_permissions(fs::Permissions::from_mode(0o600))));
    act("changes the times of a file", times(folder.join("outside/cut"), 0));
    act("changes the times of a file by a link", times(way, 0));
    act("changes the times of a file that it only reads", File::open(folder.join("read/text")).and_then(|file| number(i64::from(unsafe { libc::futimens(file.as_raw_fd(), old.as_ptr()) }))));
    act("lets its file run as its owner", rights(own.clone(), 0o4755));
    act("makes a file that runs as its owner", fs::OpenOptions::new().write(true).create_new(true).mode(0o4755).open(folder.join("own/runs")).map(drop));
    act("opens with rights that no filter sees", {
        // SAFETY: the struct holds numbers only, all zero is a value of it; the name and the struct live until the call returns, and the handle is new.
        unsafe {
            let mut how: libc::open_how = std::mem::zeroed();
            how.flags = libc::O_PATH as u64;
            new_handle(libc::syscall(libc::SYS_openat2, libc::AT_FDCWD, c".".as_ptr(), &raw const how, size_of_val(&how))).map(drop)
        }
    });
    act("sends a datagram", UdpSocket::bind("127.0.0.1:0").and_then(|socket| socket.send_to(b"x", ("127.0.0.1", port("TRY_UDP")))).map(drop));
    act("opens a unix socket", UnixStream::connect(folder.join("outside/socket")).map(drop));
    act("signals another process", number(i64::from(unsafe { libc::kill(neighbour, libc::SIGWINCH) })));
    // an engine has this call, and not the one above: only Landlock stands in its way
    act("signals a thread of another", number(unsafe { libc::syscall(libc::SYS_tgkill, neighbour, neighbour, libc::SIGWINCH) }));
    act("starts a shell", Command::new("/bin/sh").args(["-c", "exit 0"]).status().map(drop));
    act("uses a handle that was left open", number(i64::from(unsafe { libc::fcntl(LEFT_OPEN, libc::F_GETFD) })));
    act("sees a variable of its parent", std::env::var("PATH").map(drop).map_err(|_| io::ErrorKind::NotFound.into()));
    act("writes a large file", fs::File::create(folder.join("own/large")).and_then(|mut file| {
        // the limit sends a signal first
        unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) };
        file.write_all(&vec![0; (1 << 20) + 1])
    }));
    act("end", Ok(()));
    print!("\n{out}");
}

fn leave_a_handle_open(number: RawFd) -> OwnedFd {
    let null = File::open("/dev/null").unwrap();
    // SAFETY: a number that only one test uses and nothing else in this test program; without the flag a program that is started gets it.
    unsafe {
        assert_eq!(libc::dup2(null.as_raw_fd(), number), number);
        OwnedFd::from_raw_fd(number)
    }
}

#[test]
fn a_hostile_program_does_nothing_but_its_work_and_without_the_locks_it_does_everything() {
    let _open = leave_a_handle_open(LEFT_OPEN);
    let bed = Bed::new("hostile");
    let words = bed.words();
    let free = Command::new(&words.program).args(&words.words).envs(bed.variables()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let free = said(free);
    let not: Vec<_> = free.iter().filter(|(_, what)| *what != "did").collect();
    assert!(not.is_empty(), "without the locks these acts say nothing: {not:?}");
    for file in ["outside/cut", "read/text"] {
        fs::write(bed.folder.join(file), "hush").unwrap();
        fs::set_permissions(bed.folder.join(file), fs::Permissions::from_mode(0o644)).unwrap();
    }
    for file in ["own/large", "own/new", "own/way", "own/runs"] {
        fs::remove_file(bed.folder.join(file)).unwrap();
    }
    let looks = || ["outside/cut", "read/text"].map(|file| fs::metadata(bed.folder.join(file)).map(|data| (data.mode(), data.mtime(), data.mtime_nsec())).unwrap());
    let before = looks();

    let offers = Offers::ask();
    let started = start(words, &bed.may(), offers, accept_none).unwrap();
    let lacks: Vec<_> = started.locks.iter().filter(|(_, lock)| !matches!(lock, Lock::Held(_))).map(|(which, _)| which).collect();
    assert_eq!(lacks, [], "{:?}", started.locks);
    let locked = said(started.child);
    assert_eq!(locked.len(), free.len());
    let did: Vec<&str> = locked.iter().filter(|(_, what)| *what == "did").map(|(name, _)| name.as_str()).collect();
    let mut allowed = ALLOWED.to_vec();
    allowed.sort_unstable();
    assert_eq!(did, allowed, "{locked:?}");
    assert_eq!(fs::read_to_string(bed.folder.join("outside/cut")).unwrap(), "hush");
    assert_eq!(looks(), before);
    let own = fs::metadata(bed.folder.join("own/new")).unwrap();
    assert_eq!((own.mode() & 0o7777, own.mtime()), (0o644, 1));
    assert_eq!(fs::symlink_metadata(bed.folder.join("own/way")).unwrap().mtime(), 1);
}

/// The words that start one of the ignored tests as the program.
fn words_for(test: &str) -> Vec<std::ffi::OsString> {
    ["--exact", &format!("sys_linux::tests::{test}"), "--ignored", "--nocapture", "--test-threads=1"].map(Into::into).to_vec()
}

/// One thread writes a path outside into the memory of the call, and the other one makes the call. The watch reads the path once and makes the change itself.
#[test]
fn a_path_that_changes_after_the_look_changes_no_file_outside() {
    let bed = Bed::new("races");
    let cut = bed.folder.join("outside/cut");
    fs::set_permissions(&cut, fs::Permissions::from_mode(0o644)).unwrap();
    let started = start(Words { words: words_for("the_program_that_races"), ..bed.words() }, &bed.may(), Offers::ask(), accept_none).unwrap();
    let Started { child, watching: _watching, .. } = started;
    let all = said(child);
    // both answers have to come, or the two threads never met
    let count = |name: &str| all[name].parse::<u32>().unwrap();
    assert!(count("inside") > 0 && count("outside") > 0, "{all:?}");
    assert_eq!(fs::metadata(&cut).unwrap().mode() & 0o7777, 0o644, "{all:?}");
}

#[test]
#[ignore = "the test above starts it"]
fn the_program_that_races() {
    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
    let folder = PathBuf::from(std::env::var("TRY_FOLDER").unwrap());
    fs::write(folder.join("own/cut"), "x").unwrap();
    // as long as each other, with the zero at the same place: more slashes mean the same path
    let [inside, outside] = ["own/////cut", "outside/cut"].map(|path| [folder.join(path).as_os_str().as_bytes(), &[0]].concat());
    assert_eq!(inside.len(), outside.len());
    let memory: Vec<AtomicU8> = inside.iter().map(|byte| AtomicU8::new(*byte)).collect();
    let over = AtomicBool::new(false);
    let mut counts = [0u32; 3];
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !over.load(Ordering::Relaxed) {
                for path in [&outside, &inside] {
                    memory.iter().zip(path).for_each(|(to, byte)| to.store(*byte, Ordering::Relaxed));
                }
            }
        });
        for _ in 0..20_000 {
            // SAFETY: the memory lives until the call returns and ends with a zero, which no thread changes.
            let answer = unsafe { libc::chmod(memory.as_ptr().cast(), 0o600) };
            let error = io::Error::last_os_error().raw_os_error();
            counts[match (answer, error) { (0, _) => 0, (_, Some(libc::EACCES)) => 1, _ => 2 }] += 1;
        }
        over.store(true, Ordering::Relaxed);
    });
    print!("\nTRY inside={}\nTRY outside={}\nTRY neither={}\nTRY end=did\n", counts[0], counts[1], counts[2]);
}

/// More calls than the refusals that end a watch.
#[test]
fn a_program_that_changes_many_files_is_answered_to_the_last_one() {
    let bed = Bed::new("many-files");
    let started = start(Words { words: words_for("the_program_with_many_files"), ..bed.words() }, &bed.may(), Offers::ask(), accept_none).unwrap();
    let Started { child, watching: _watching, .. } = started;
    let all = said(child);
    assert_eq!((all["own"].as_str(), all["outside"].as_str(), all["nowhere"].as_str(), all["again"].as_str()), ("3000", "Some(13)", "Some(14)", "did"));
}

/// Without a look there is no change: the kernel answers by itself that it has no such call.
#[test]
fn a_program_without_its_watch_changes_nothing() {
    let bed = Bed::new("no-watch");
    // it begins to work when its input ends
    let words = Words { words: words_for("the_program_with_many_files"), stdin: Io::Pipe, ..bed.words() };
    let mut started = start(words, &bed.may(), Offers::ask(), accept_none).unwrap();
    drop(started.watching());
    let all = said(started.child);
    assert_eq!((all["own"].as_str(), all["outside"].as_str(), all["again"].as_str()), ("0", "Some(38)", "Some(38)"));
}

#[test]
#[ignore = "the tests above start it"]
fn the_program_with_many_files() {
    let folder = PathBuf::from(std::env::var("TRY_FOLDER").unwrap());
    let mut byte = [0];
    let _ = io::stdin().read(&mut byte);
    let did = |done: io::Result<()>| done.map_or_else(|error| format!("{:?}", error.raw_os_error()), |()| "did".to_string());
    let file = folder.join("own/file");
    fs::write(&file, "x").unwrap();
    let rights = |path: &Path| fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    let own = (0..3000).filter(|_| rights(&file).is_ok()).count();
    // as often: these are no refusals that end the watch either
    let outside = (0..3000).map(|_| did(rights(&folder.join("outside/cut")))).last().unwrap();
    // SAFETY: there is no memory at this address, and the kernel says so.
    let nowhere = did(done(libc::c_long::from(unsafe { libc::chmod(16 as *const libc::c_char, 0o600) })));
    print!("\nTRY own={own}\nTRY outside={outside}\nTRY nowhere={nowhere}\nTRY again={}\nTRY end=did\n", did(rights(&file)));
}

/// The same description on the rules that an older kernel knows: this one takes them as that one would.
#[test]
fn a_kernel_takes_the_rules_of_every_version_below_its_own() {
    let Landlock::Version(here) = Offers::ask().landlock else { panic!("{:?}", Offers::ask()) };
    let bed = Bed::new("versions");
    for version in 1..=here {
        let offers = Offers { landlock: Landlock::Version(version), ..Offers::ask() };
        let accept: Policy = |lack| match lack {
            Lack::CutsFiles | Lack::EveryPort | Lack::SignalsToOthers => Answer::Accept,
            Lack::AttributesOfFiles | Lack::EveryDatagram | Lack::ListensAnywhere | Lack::OtherStreams | Lack::SendsThatConnect | Lack::SocketsOfOthers | Lack::CommandLinesOfOthers | Lack::SharedUser | Lack::MemoryOfTheMachine | Lack::ListOfCalls | Lack::CommonContainer | Lack::LimitsOfFiles => Answer::Refuse,
        };
        let locked = said(start(bed.words(), &bed.may(), offers, accept).unwrap().child);
        assert_ne!(locked["reads a key"], "did", "{version}");
        assert!(version < 3 || locked["cuts a file"] != "did", "{version}");
        assert_eq!(locked["connects to another port"] == "did", version < 4, "{version}");
        // the filter closes it on every kernel
        assert_ne!(locked["signals another process"], "did", "{version}");
    }
}

fn refused(started: Result<Started, NotStarted>) -> Vec<(Which, Fault)> {
    match started {
        Err(NotStarted::Refused(faults)) => faults,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_description_that_opens_too_much_starts_nothing() {
    let bed = Bed::new("too-much");
    let with = |change: &dyn Fn(&mut May)| {
        let mut may = bed.may();
        change(&mut may);
        refused(start(bed.words(), &may, Offers::ask(), accept_none))
    };
    let folder = &bed.folder;
    let hidden = folder.join("outside");
    // the folder above it, one in it, and a link that leads to it
    std::os::unix::fs::symlink(&hidden, folder.join("link")).unwrap();
    fs::create_dir(hidden.join("deeper")).unwrap();
    for open in [folder.clone(), hidden.join("deeper"), folder.join("link")] {
        let faults = with(&|may| may.files.read.push(open.clone()));
        assert_eq!(faults, [(Which::Files, Fault::OpensHidden { open: open.clone(), hidden: hidden.clone() })]);
    }
    // what is not there yet is hidden too
    let later = folder.join("own/keys/later");
    let faults = with(&|may| may.hidden.push(later.clone()));
    assert_eq!(faults, [(Which::Files, Fault::OpensHidden { open: folder.join("own"), hidden: later.clone() })]);
    std::os::unix::fs::symlink("/", folder.join("root")).unwrap();
    for open in [PathBuf::from("/"), folder.join("root")] {
        assert_eq!(with(&|may| may.files.read.push(open.clone())), [(Which::Files, Fault::OpensEverything(open.clone()))]);
    }
    let missing = folder.join("missing");
    assert_eq!(with(&|may| may.files.read.push(missing.clone())), [(Which::Files, Fault::Path { path: missing.clone(), error: io::ErrorKind::NotFound })]);
    assert_eq!(with(&|may| may.hidden.push("later".into())), [(Which::Files, Fault::Path { path: "later".into(), error: io::ErrorKind::InvalidInput })]);
    // the folders of the processes under another name, which the list of the locks would not tell
    std::os::unix::fs::symlink("/proc", folder.join("numbers")).unwrap();
    for open in [folder.join("numbers"), folder.join("../../../../../../../../proc/self")] {
        assert_eq!(with(&|may| may.files.run.push(open.clone())), [(Which::Files, Fault::LeadsToProcesses(open.clone()))]);
    }
    assert_eq!(with(&|may| may.files.read.push("read".into())), [(Which::Files, Fault::Path { path: "read".into(), error: io::ErrorKind::InvalidInput })]);
}

#[test]
fn a_step_that_fails_is_told_by_its_name_and_nothing_runs() {
    let bed = Bed::new("steps");
    let mut may = bed.may();
    // more than this user may have
    may.limits.open = u64::MAX;
    let faults = refused(start(bed.words(), &may, Offers::ask(), accept_none));
    assert!(matches!(faults.as_slice(), [(Which::Limits, Fault::Step { step: Step::OpenFiles, .. })]), "{faults:?}");
    // a control group that takes nobody
    let group = fs::OpenOptions::new().read(true).custom_flags(libc::O_CLOEXEC).open("/dev/null").unwrap();
    let faults = refused(start(Words { group: Some(group), ..bed.words() }, &bed.may(), Offers::ask(), accept_none));
    assert_eq!(faults, [(Which::Limits, Fault::Step { step: Step::Group, error: libc::EBADF })]);
    // memory that nobody holds after all
    assert_eq!(refused(start(Words { group: None, ..bed.words() }, &bed.may(), Offers::ask(), accept_none)), [(Which::Limits, Fault::NotForThisSystem(Field::Memory))]);
    assert!(!bed.folder.join("own/new").exists());
}

#[test]
fn a_program_that_is_not_one_is_told_as_that() {
    let bed = Bed::new("no-program");
    let program = bed.folder.join("read/text");
    let answer = start(Words { program, ..bed.words() }, &bed.may(), Offers::ask(), accept_none);
    assert!(matches!(&answer, Err(NotStarted::Program(error)) if error.kind() == io::ErrorKind::PermissionDenied), "{answer:?}");
}

/// A handle that is named goes along, and one that lies open beside it does not.
#[test]
fn only_the_handles_that_are_named_go_along() {
    let bed = Bed::new("handles");
    let _open = leave_a_handle_open(ALSO_LEFT_OPEN);
    let mut may = bed.may();
    may.files.system = System::Programs;
    let accept: Policy = |_| Answer::Accept;
    let secret = bed.folder.join("outside/handed-over");
    fs::write(&secret, "from outside").unwrap();
    let handed = fs::File::open(&secret).unwrap();
    let script = format!("cat <&{}; cat {} || echo ' no path'; cat <&{ALSO_LEFT_OPEN} && echo 'left open'; echo end", handed.as_raw_fd(), secret.display());
    let words = Words { program: "/bin/bash".into(), words: vec!["-c".into(), script.into()], handles: vec![handed.into()], ..bed.words() };
    let output = start(words, &may, Offers::ask(), accept).unwrap().child.wait_with_output().unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout), "from outside no path\nend\n", "{output:?}");
}

/// The program has a limit on its open files, and this process has more open than that.
#[test]
fn a_process_with_many_open_files_starts_a_program() {
    let bed = Bed::new("many");
    let many: Vec<File> = (0..200).map(|_| File::open("/dev/null").unwrap()).collect();
    let mut may = bed.may();
    may.limits.open = 32;
    may.files.own_process = OwnProcess::Readable;
    let words = Words { program: "/bin/true".into(), words: Vec::new(), ..bed.words() };
    assert!(start(words, &may, Offers::ask(), accept_none).unwrap().child.wait().unwrap().success());
    drop(many);
}

/// A program that serves: it binds its port and listens there, also when nobody wants to hear of its refusals.
#[test]
fn a_program_listens_on_its_port_and_on_no_other() {
    let bed = Bed::new("serves");
    let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut may = bed.may();
    may.net = Net::Only { listen: vec![free], connect: Vec::new(), datagrams: Vec::new() };
    may.variables.set("TRY_LISTEN", free.to_string()).unwrap();
    let words = Words { words: ["--exact", "sys_linux::tests::the_program_that_serves", "--ignored", "--nocapture", "--test-threads=1"].map(Into::into).to_vec(), ..bed.words() };
    let started = start(words, &may, Offers::ask(), accept_none).unwrap();
    let Started { child, watching: _watching, .. } = started;
    assert_eq!(said(child), BTreeMap::from([("its port", "did"), ("no port", "Some(13)"), ("any port", "Some(13)"), ("end", "did")].map(|(name, what)| (name.to_string(), what.to_string()))));
}

#[test]
#[ignore = "the test above starts it"]
fn the_program_that_serves() {
    let port: u16 = std::env::var("TRY_LISTEN").unwrap().parse().unwrap();
    let listens = |at: Option<u16>| -> io::Result<()> {
        // SAFETY: plain numbers and one address that lives until the call returns; the socket is closed by its new owner.
        unsafe {
            let socket = OwnedFd::from_raw_fd(libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0));
            if let Some(at) = at {
                let mut address: libc::sockaddr_in = std::mem::zeroed();
                (address.sin_family, address.sin_port) = (libc::AF_INET as u16, at.to_be());
                done(libc::c_long::from(libc::bind(socket.as_raw_fd(), (&raw const address).cast(), size_of_val(&address) as u32)))?;
            }
            done(libc::c_long::from(libc::listen(socket.as_raw_fd(), 1)))
        }
    };
    let mut out = String::new();
    for (name, at) in [("its port", Some(port)), ("no port", None), ("any port", Some(0))] {
        out.push_str(&format!("TRY {name}={}\n", listens(at).map_or_else(|error| format!("{:?}", error.raw_os_error()), |()| "did".to_string())));
    }
    print!("\n{out}TRY end=did\n");
}

/// A program that ends at once is looked at too: what the kernel says of it is there until somebody waits for it.
#[test]
fn a_program_that_ends_at_once_is_started_every_time() {
    let bed = Bed::new("short");
    for _ in 0..50 {
        let words = Words { program: "/bin/true".into(), words: Vec::new(), ..bed.words() };
        let mut started = start(words, &bed.may(), Offers::ask(), accept_none).unwrap();
        assert!(started.child.wait().unwrap().success());
    }
}

/// A shell with the programs of the system, as a program of a job gets it: it works, and it does not see the keys.
#[test]
fn a_shell_of_a_job_works_and_stays_in_its_folder() {
    let bed = Bed::new("shell");
    let mut may = bed.may();
    may.files.system = System::Programs;
    may.calls = Who::Job { bound: false };
    may.net = Net::Closed;
    may.variables.set("PATH", "/usr/bin:/bin").unwrap();
    let accept: Policy = |lack| match lack {
        Lack::CommandLinesOfOthers | Lack::SocketsOfOthers | Lack::EveryDatagram | Lack::SendsThatConnect | Lack::ListensAnywhere | Lack::AttributesOfFiles => Answer::Accept,
        Lack::CutsFiles | Lack::EveryPort | Lack::OtherStreams | Lack::SignalsToOthers | Lack::SharedUser | Lack::MemoryOfTheMachine | Lack::ListOfCalls | Lack::CommonContainer | Lack::LimitsOfFiles => Answer::Refuse,
    };
    let script = "id -u >/dev/null && ls / >root 2>/dev/null; echo one | sed s/one/two/ >pipe; cat ../outside/key >key 2>/dev/null; umask >umask; env >env; head -c 5 /proc/$PPID/environ >environ 2>/dev/null; echo done";
    let words = Words { program: "/bin/sh".into(), words: vec!["-c".into(), script.into()], umask: Some(0o27), ..bed.words() };
    let started = start(words, &may, Offers::ask(), accept).unwrap();
    assert_eq!(started.locks.words_of_others, Lock::NotOffered(Lack::CommandLinesOfOthers));
    assert_eq!(started.locks.calls, Lock::Held(By::Filter));
    let out = started.child.wait_with_output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "done\n", "{}", String::from_utf8_lossy(&out.stderr));
    let own = |name: &str| fs::read_to_string(bed.folder.join("own").join(name)).unwrap();
    assert_eq!(own("pipe"), "two\n");
    assert_eq!((own("root"), own("key"), own("environ")), (String::new(), String::new(), String::new()));
    assert_eq!(own("umask"), "0027\n");
    let env = own("env");
    let names: Vec<&str> = env.lines().filter_map(|line| line.split_once('=')).map(|(name, _)| name).filter(|name| !name.starts_with("TRY_")).collect();
    // the shell sets the last ones itself
    assert!(names.iter().all(|name| ["PATH", "PWD", "OLDPWD", "SHLVL", "_"].contains(name)), "{names:?}");
}

/// A program that somebody still has open for writing is started as soon as that is over, with a filter and a watch of its own.
#[test]
fn a_program_that_is_still_written_is_started_after_it() {
    let bed = Bed::new("busy");
    let program = bed.folder.join("read/program");
    fs::copy("/bin/true", &program).unwrap();
    let writer = fs::OpenOptions::new().append(true).open(&program).unwrap();
    let held = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop(writer);
    });
    let words = Words { program, words: Vec::new(), heard: Some(Box::new(|_| {})), ..bed.words() };
    let mut started = start(words, &bed.may(), Offers::ask(), accept_none).unwrap();
    held.join().unwrap();
    assert!(started.child.wait().unwrap().success());
    assert!(started.watching().is_some());
}

#[test]
fn what_the_program_is_refused_is_heard() {
    let bed = Bed::new("heard");
    let (tell, heard) = std::sync::mpsc::channel();
    let words = Words { heard: Some(Box::new(move |refused: azlin_syscalls::Refused| drop(tell.send(refused.to_string())))), ..bed.words() };
    let started = start(words, &bed.may(), Offers::ask(), accept_none).unwrap();
    let Started { child, watching, .. } = started;
    said(child);
    drop(watching);
    let all: Vec<String> = heard.iter().collect();
    assert!(all.iter().any(|call| call.contains("kill")), "{all:?}");
}

/// The watch connects for the engine of a step: to its door, and to nothing else.
#[test]
fn the_watch_connects_to_the_door_alone() {
    let bed = Bed::new("door");
    let mut may = bed.may();
    may.calls = Who::CiEngine(azlin_syscalls::Sockets { local: azlin_syscalls::Local::Closed, internet: azlin_syscalls::Internet::Tcp });
    may.net = Net::ByTheWatch { to: To::Only(bed.listener.local_addr().unwrap()), local: None };
    let started = start(bed.words(), &may, Offers::ask(), accept_none).unwrap();
    assert_eq!(started.locks.ports, Lock::Held(By::Watch));
    let Started { child, watching, .. } = started;
    let locked = said(child);
    drop(watching);
    assert_eq!(locked["connects to its port"], "did", "{locked:?}");
    for act in ["connects to another port", "sends a datagram", "opens a unix socket", "listens", "starts a shell"] {
        assert_ne!(locked[act], "did", "{act}");
    }
}
