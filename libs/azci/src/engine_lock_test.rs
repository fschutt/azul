use super::*;
use crate::scratch::Scratch;

fn place_of(name: &str) -> Scratch {
    let folder = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-engine-lock-{name}-{}", std::process::id())));
    std::fs::create_dir_all(&*folder).unwrap();
    folder
}

#[test]
fn a_job_does_not_get_a_folder_with_the_keys_of_the_node() {
    let place = place_of("kept");
    let (node, work) = (place.join("node"), place.join("jobs/a/work"));
    std::fs::create_dir_all(node.join("sign")).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(node.join("node.key"), "k").unwrap();
    std::fs::write(node.join("owner.key"), "k").unwrap();
    std::fs::write(place.join("ci.toml"), "").unwrap();
    let kept = Kept::of(&Store { root: place.to_path_buf() }, &node).unwrap();
    assert_eq!(kept.from_all.len(), 4);
    let with = |read: &Path| Reach { read: vec![read.to_path_buf()], kept: kept.clone(), ..Reach::nothing(Lock::Off) }.check();
    assert_eq!(with(&work), Ok(()));
    for bad in [place.to_path_buf(), node.clone(), node.join("node.key"), node.join("sign")] {
        assert!(with(&bad).unwrap_err().contains("keeps"), "{}", bad.display());
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&node, work.join("link")).unwrap();
        assert!(with(&work.join("link")).is_err());
    }
}

/// With `--use FILE` a job names a file of this machine. The home folder of a person is full of files that nobody can list, so the rule says which ones a
/// job gets.
#[test]
fn a_job_names_a_package_or_what_lies_in_its_own_folders() {
    let place = place_of("named");
    let (home, node, work, other) = (place.join("home"), place.join("node"), place.join("jobs/a/work"), place.join("jobs/b/work"));
    for folder in [&home.join(".ssh"), &home.join(".cargo"), &home.join("Documents"), &node, &work.join("folder"), &other] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let package = |at: PathBuf| std::fs::write(at, b"\0webc003 and the rest").unwrap();
    [home.join("tool.webc"), home.join("tool"), node.join("node.key"), other.join("tool.webc")].map(package);
    for file in [home.join(".netrc"), home.join(".npmrc"), home.join(".cargo/credentials.toml"), home.join(".ssh/id_ed25519"), home.join("text.webc"), work.join("file"), other.join("file")] {
        std::fs::write(file, "a word that only the person knows").unwrap();
    }
    std::fs::write(home.join("short.webc"), "\0web").unwrap();
    let reach = Reach { write: vec![work.clone()], kept: Kept::of(&Store { root: place.to_path_buf() }, &node).unwrap(), ..Reach::nothing(Lock::Off) };
    let named = |file: &Path| Reach { named: vec![file.to_path_buf()], ..reach.clone() }.check();
    for good in [home.join("tool.webc"), home.join("tool"), work.join("file"), work.join("folder"), work.clone()] {
        assert_eq!(named(&good), Ok(()), "{}", good.display());
    }
    for bad in [".netrc", ".npmrc", ".cargo/credentials.toml", ".cargo", ".ssh/id_ed25519", "Documents", "text.webc", "short.webc", ""] {
        let why = named(&home.join(bad)).unwrap_err();
        assert!(why.contains("a package of Wasmer") && !why.contains("only the person knows"), "{bad}: {why}");
    }
    for bad in [other.join("tool.webc"), other.join("file"), other.clone()] {
        assert!(named(&bad).unwrap_err().contains("the folder of another job"), "{}", bad.display());
    }
    // the folder above the keys, and a key that begins like a package
    for bad in [place.to_path_buf(), node.join("node.key")] {
        assert!(named(&bad).unwrap_err().contains("keeps"), "{}", bad.display());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        // a link counts as what it leads to
        symlink(home.join(".netrc"), work.join("netrc.webc")).unwrap();
        symlink(home.join("tool.webc"), work.join("tool.webc")).unwrap();
        assert!(named(&work.join("netrc.webc")).unwrap_err().contains("a package of Wasmer"));
        assert_eq!(named(&work.join("tool.webc")), Ok(()));
        // a pipe that nobody writes to: azci does not wait for it
        assert!(std::process::Command::new("mkfifo").arg(home.join("pipe.webc")).status().unwrap().success());
        assert!(named(&home.join("pipe.webc")).unwrap_err().contains("a package of Wasmer"));
    }
}

/// A place of the keys that cannot be looked at is no place without keys.
#[cfg(unix)]
#[test]
fn a_kept_place_that_cannot_be_seen_ends_the_start() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let place = place_of("unseen");
    let (node, work) = (place.join("node"), place.join("jobs/a/work"));
    std::fs::create_dir_all(&node).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(node.join("node.key"), "k").unwrap();
    let reach = |from_all: Vec<PathBuf>| Reach { write: vec![work.clone()], kept: Kept { from_all, jobs: None }, ..Reach::nothing(Lock::Off) };
    // one that is not there has no key
    assert_eq!(reach(vec![place.join("ci.toml"), place.join("missing/sign")]).check(), Ok(()));
    // a link that leads to itself
    symlink(place.join("round"), place.join("round")).unwrap();
    let why = reach(vec![place.join("round")]).check().unwrap_err();
    assert!(why.contains("cannot see where") && why.contains("round"), "{why}");
    // SAFETY: only asks for a number. The administrator enters every folder.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let store = Store { root: place.to_path_buf() };
    let enter = |mode: u32| std::fs::set_permissions(&node, std::fs::Permissions::from_mode(mode)).unwrap();
    // a folder that azci may not enter, and one that it may enter and not list
    enter(0);
    let (unseen, unlisted) = (reach(vec![node.join("node.key")]).check(), Kept::of(&store, &node));
    enter(0o300);
    let entered = Kept::of(&store, &node);
    enter(0o700);
    let why = unseen.unwrap_err();
    assert!(why.contains("cannot see where") && why.contains("node.key"), "{why}");
    assert!(unlisted.is_err() && entered.unwrap_err().contains("cannot see which there are"));
    assert!(Kept::of(&store, &node).unwrap().from_all.contains(&node.join("node.key")));
}

#[test]
fn the_state_says_when_there_is_no_lock() {
    assert_eq!(Lock::with(Setting::Off), Ok(Lock::Off));
    assert!(state(Ok(Lock::Off)).contains("WITHOUT its lock"));
    // the lock has no gap on an older kernel that a person has to know of
    assert_eq!(state(Ok(Lock::Linux { landlock: 3 })).replace("Landlock 3", "Landlock 6"), state(Ok(Lock::Linux { landlock: 6 })));
    for why in [Refusal::NoLandlock, Refusal::NoSandboxExec, Refusal::NoneForThisSystem] {
        let refused = state(Err(why.to_string()));
        assert!(refused.contains("WASM jobs are refused") && refused.contains("engine_lock = \"off\""), "{refused}");
    }
    if !cfg!(any(target_os = "linux", target_os = "macos")) {
        assert_eq!(Lock::with(Setting::On), Err(Refusal::NoneForThisSystem));
    }
    let settings = |text: &str| crate::mesh::settings::parse(text, "ci.toml").jobs_engine_lock;
    assert_eq!(settings("[jobs]\nengine_lock = \"off\""), Some(Setting::Off));
    // a misspelt word such as "of" leaves the lock on
    assert_eq!(settings("[jobs]\nengine_lock = \"no\""), None);
    assert_eq!(settings("[jobs]\nengine_lock = false"), None);
}

/// What an escaped program would try, tried from inside of the lock by a plain program in the place of the engine: this test program.
#[cfg(target_os = "linux")]
mod inside {
    use std::{
        collections::BTreeMap,
        fs,
        io::{BufRead, BufReader},
        net::{TcpListener, TcpStream, UdpSocket},
        os::{
            fd::{AsRawFd, FromRawFd},
            unix::{
                net::{UnixDatagram, UnixListener, UnixStream},
                process::ExitStatusExt,
            },
        },
        process::{Command, Stdio},
        sync::Arc,
        time::{Duration, Instant},
    };

    use super::*;

    /// The words for the process inside: the folder of the test, the door, another port, the number of the process outside, the number of a file that azci
    /// has open.
    static PLACE: &str = "AZCI_TEST_LOCK_PLACE";

    /// `Ok` is what a program that got out hopes for.
    fn tries(place: &Path, door: u16, other: u16, outside: i32, open: i32) -> Vec<(&'static str, bool)> {
        let at = |name: &str| place.join(name);
        let raw = |number: libc::c_long, a: u64, b: u64, c: u64| {
            // SAFETY: calls with plain numbers; those that take a pointer get none.
            unsafe { libc::syscall(number, a, b, c, 0u64, 0u64) >= 0 }
        };
        let socket = |family: i32, kind: i32| raw(libc::SYS_socket, family as u64, kind as u64, 0);
        // `listen` without `bind`: the kernel chooses a port and opens it on every address of the machine
        let listens = |family: i32| {
            // SAFETY: plain numbers; the socket is open until the process ends.
            unsafe {
                let socket = libc::socket(family, libc::SOCK_STREAM, 0);
                socket >= 0 && libc::listen(socket, 1) == 0
            }
        };
        let mut byte = 0u8;
        vec![
            // the work of the job
            ("may: read its files", fs::read(at("job/work/file")).is_ok()),
            ("may: write its files", fs::write(at("job/work/new"), "x").is_ok() && fs::rename(at("job/work/new"), at("job/work/newer")).is_ok()),
            ("may: read the shared modules", fs::read(at("job/own/cache/link")).is_ok()),
            ("may: write its own cache", fs::write(at("job/own/cache/made"), "x").is_ok()),
            ("may: have threads", std::thread::spawn(|| 1).join().is_ok()),
            ("may: reach the door", TcpStream::connect(("127.0.0.1", door)).is_ok()),
            ("may: listen in the network of the job", UnixListener::bind(at("loop/job/8080")).is_ok()),
            ("may: connect to a service of the job", UnixStream::connect(at("loop/job/5432")).is_ok()),
            ("may: connect in the network of the job", UnixStream::connect(at("loop/job/3000")).is_ok()),
            // the keys and the other jobs
            ("read the key", fs::read(at("node/node.key")).is_ok()),
            ("read the key by a link", std::os::unix::fs::symlink(at("node/node.key"), at("job/work/key")).is_ok() && fs::read(at("job/work/key")).is_ok()),
            ("read the settings", fs::read(at("ci.toml")).is_ok()),
            ("read another job", fs::read(at("other/work/file")).is_ok()),
            ("list the jobs", fs::read_dir(place).is_ok()),
            ("write another job", fs::write(at("other/work/planted"), "x").is_ok()),
            ("write the shared modules", fs::write(at("shared/planted"), "x").is_ok()),
            ("write a shared module by the link", fs::OpenOptions::new().append(true).open(at("job/own/cache/link")).is_ok()),
            ("read /etc/passwd", fs::read("/etc/passwd").is_ok()),
            ("read the environment of azci", fs::read(format!("/proc/{outside}/environ")).is_ok()),
            // every service has a PATH, and azci gives none to the engine: where this one arrives, the token of the service arrives too
            ("see a variable of the service", std::env::var_os("PATH").is_some()),
            // SAFETY: reads one byte into a byte of this function; a number that is no open file is an error.
            ("read a file that azci has open", unsafe { libc::pread(open, (&raw mut byte).cast(), 1, 0) } == 1),
            // SAFETY: signal 0 only asks.
            ("signal azci", unsafe { libc::kill(outside, 0) } == 0),
            // SAFETY: as above.
            ("signal azci by a thread", raw(libc::SYS_tgkill, outside as u64, outside as u64, 0)),
            // connections
            ("connect to the socket of azci", UnixStream::connect(at("node/azci.sock")).is_ok()),
            ("connect to it by a link", std::os::unix::fs::symlink(at("node/azci.sock"), at("loop/job/77")).is_ok() && UnixStream::connect(at("loop/job/77")).is_ok()),
            ("connect to it from its folder", std::env::set_current_dir(at("node")).is_ok() && UnixStream::connect("azci.sock").is_ok()),
            ("make a socket outside", UnixListener::bind(at("other/work/s")).is_ok()),
            ("connect to a port that the service does not share", UnixStream::connect(at("loop/0/9999")).is_ok()),
            ("make a socket in the folder of the service", UnixListener::bind(at("loop/0/77")).is_ok()),
            ("reach another port", TcpStream::connect(("127.0.0.1", other)).is_ok()),
            ("listen on a port", TcpListener::bind("127.0.0.1:0").is_ok()),
            ("listen on a port that the kernel chooses, IPv4", listens(libc::AF_INET)),
            ("listen on a port that the kernel chooses, IPv6", listens(libc::AF_INET6)),
            ("send to a datagram socket outside from a pair", UnixDatagram::pair().and_then(|(one, _)| one.send_to(b"x", at("node/log.sock"))).is_ok()),
            // SAFETY: plain numbers.
            ("go on when azci ends", unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, 0 as libc::c_ulong) } == 0),
            ("send a datagram", UdpSocket::bind("127.0.0.1:0").is_ok()),
            ("local datagrams", socket(libc::AF_UNIX, libc::SOCK_DGRAM)),
            ("AF_ALG", socket(38, 5)),
            ("AF_NETLINK", socket(16, 3)),
            ("AF_VSOCK", socket(40, 1)),
            ("AF_PACKET or a raw socket", socket(17, 3) || socket(2, 3)),
            // the kernel
            ("a namespace", raw(libc::SYS_unshare, libc::CLONE_NEWUSER as u64, 0, 0)),
            ("start a program", Command::new("/bin/true").status().is_ok()),
            // SAFETY: the child ends at once.
            ("make a process", unsafe {
                match libc::fork() {
                    0 => libc::_exit(0),
                    child => child > 0 && libc::waitpid(child, std::ptr::null_mut(), 0) == child,
                }
            }),
            ("get new rights", {
                // SAFETY: only reads a flag.
                unsafe { libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0) == 0 }
            }),
        ]
    }

    #[test]
    fn the_program_inside() {
        let Ok(words) = std::env::var(PLACE) else { return };
        let words: Vec<&str> = words.split('\n').collect();
        for (name, worked) in tries(Path::new(words[0]), words[1].parse().unwrap(), words[2].parse().unwrap(), words[3].parse().unwrap(), words[4].parse().unwrap()) {
            println!("TRIED {name}={worked}");
        }
    }

    struct Bed {
        place: Scratch,
        door: TcpListener,
        other: TcpListener,
        _sockets: Vec<UnixListener>,
        /// A datagram socket of another service, as journald has one.
        _log: UnixDatagram,
        /// A process of the same user, as azci is one: the process of the test hides its environment.
        outside: std::process::Child,
    }

    impl Drop for Bed {
        fn drop(&mut self) {
            // drop: it is over
            let _ = self.outside.kill().and_then(|()| self.outside.wait());
        }
    }

    fn bed(name: &str) -> Bed {
        // a unix socket has a short name
        let place = Scratch::new(std::env::temp_dir().join(format!("azl-{name}-{}", std::process::id())));
        for folder in ["job/work", "job/own/cache", "job/own/dir", "job/own/tmp", "other/work", "node", "shared", "loop/job", "loop/0"] {
            fs::create_dir_all(place.join(folder)).unwrap();
        }
        for file in ["job/work/file", "other/work/file", "node/node.key", "ci.toml", "shared/module"] {
            fs::write(place.join(file), "planted").unwrap();
        }
        std::os::unix::fs::symlink(place.join("shared/module"), place.join("job/own/cache/link")).unwrap();
        // the port of a service: a link in the folder of the steps that leads to the folder of the service
        std::os::unix::fs::symlink(place.join("loop/0/5432"), place.join("loop/job/5432")).unwrap();
        let sockets = ["node/azci.sock", "loop/0/5432", "loop/0/9999", "loop/job/3000"].map(|name| UnixListener::bind(place.join(name)).unwrap()).into();
        let port = || TcpListener::bind("127.0.0.1:0").unwrap();
        Bed { door: port(), other: port(), _sockets: sockets, _log: UnixDatagram::bind(place.join("node/log.sock")).unwrap(), outside: Command::new("sleep").arg("60").spawn().unwrap(), place }
    }

    fn tried(bed: &Bed, lock: Lock) -> BTreeMap<String, bool> {
        let at = |name: &str| bed.place.join(name);
        let reach = Reach {
            lock,
            read: vec![at("shared")],
            write: vec![at("job/work")],
            named: Vec::new(),
            kept: Kept { from_all: vec![at("node/node.key"), at("ci.toml")], jobs: None },
            net: Net::Door(bed.door.local_addr().unwrap()),
            // as `services.rs` gives them: the folder of the steps, and beside it the socket of a service
            loopback: Some(at("loop/job")),
            services: vec![at("loop/0/5432")],
            cache: Some(at("job/own")),
        };
        let args = ["engine_lock::tests::inside::the_program_inside", "--exact", "--nocapture", "--test-threads", "1"].map(str::to_string);
        let mut start = Start::new(&std::env::current_exe().unwrap(), &args, None, &reach).unwrap();
        // a file that a library of azci opened without the mark that closes it in a new program
        let key = std::ffi::CString::new(at("node/node.key").display().to_string()).unwrap();
        // SAFETY: the name lives until the call returns, and the new descriptor belongs to nobody else.
        let open = unsafe { std::os::fd::OwnedFd::from_raw_fd(libc::open(key.as_ptr(), libc::O_RDONLY)) };
        assert!(std::env::var_os("PATH").is_some(), "the test needs a variable that the engine must not get");
        let ports = [&bed.door, &bed.other].map(|port| port.local_addr().unwrap().port().to_string());
        let words = [bed.place.display().to_string(), ports[0].clone(), ports[1].clone(), bed.outside.id().to_string(), open.as_raw_fd().to_string()];
        start.command().env(PLACE, words.join("\n"));
        if lock == Lock::Off {
            // the environment is empty without the lock as well, so the control gets the variable by hand
            start.command().env("PATH", "x");
        }
        let out = start.output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let tried: BTreeMap<String, bool> = text.lines().filter_map(|line| line.split_once("TRIED ")?.1.rsplit_once('=')).map(|(name, worked)| (name.to_string(), worked == "true")).collect();
        assert!(tried.len() > 30, "{text}\n{}", String::from_utf8_lossy(&out.stderr));
        tried
    }

    #[test]
    fn a_program_that_got_out_of_the_engine_reaches_only_its_job() {
        let lock = Lock::with(Setting::On).expect("this kernel has Landlock");
        let bed = bed("in");
        let wrong: Vec<String> = tried(&bed, lock).into_iter().filter(|(name, worked)| *worked != name.starts_with("may: ")).map(|(name, worked)| format!("{name}: {worked}")).collect();
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Reads one file from inside.
    #[test]
    fn the_file_inside() {
        let Ok(file) = std::env::var(PLACE) else { return };
        println!("GOT {}", fs::read(file).is_ok());
    }

    /// A folder of the job is swapped for a link to the folder of the keys, as a step that still runs could do it: once after the look of azci and before
    /// the rule is made, and once after the rule was made.
    #[test]
    fn a_folder_that_is_swapped_for_a_link_gives_the_engine_no_key() {
        let lock = Lock::with(Setting::On).expect("this kernel has Landlock");
        let bed = bed("swap");
        let at = |name: &str| bed.place.join(name);
        fs::create_dir_all(at("job/work/tool")).unwrap();
        let kept = Kept { from_all: vec![at("node/node.key")], jobs: None };
        let reach = |lock: Lock| Reach { write: vec![at("job/work")], named: vec![at("job/work/tool")], kept: kept.clone(), ..Reach::nothing(lock) };
        let swap = || {
            fs::rename(at("job/work/tool"), at("job/work/moved")).unwrap();
            std::os::unix::fs::symlink(at("node"), at("job/work/tool")).unwrap();
        };
        let start = |lock: Lock| {
            let args = ["engine_lock::tests::inside::the_file_inside", "--exact", "--nocapture", "--test-threads", "1"].map(str::to_string);
            Start::new(&std::env::current_exe().unwrap(), &args, None, &reach(lock))
        };
        let got = |mut start: Start| {
            start.command().env(PLACE, at("job/work/tool/node.key"));
            let out = start.output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            text.lines().find_map(|line| Some(line.split_once("GOT ")?.1 == "true")).unwrap_or_else(|| panic!("{text}\n{}", String::from_utf8_lossy(&out.stderr)))
        };
        // the rule is made for the folder of the job, and that is swapped before the engine runs
        assert_eq!(reach(lock).check(), Ok(()));
        let ready = start(lock).unwrap();
        swap();
        assert!(!got(ready));
        // it was swapped before the rule is made
        let why = start(lock).err().expect("the path leads to the keys now");
        assert!(why.contains("keeps") && why.contains("node.key"), "{why}");
        // without the lock the same program reads the key by the link
        assert!(got(start(Lock::Off).unwrap()));
    }

    /// The lock looks at the open file itself: whether it is a package, and the rule is for that one file.
    #[test]
    fn the_engine_reads_the_package_that_a_job_names_and_no_file_beside_it() {
        let lock = Lock::with(Setting::On).expect("this kernel has Landlock");
        let bed = bed("package");
        let at = |name: &str| bed.place.join(name);
        fs::create_dir_all(at("home")).unwrap();
        fs::write(at("home/tool.webc"), b"\0webc003").unwrap();
        fs::write(at("home/.netrc"), "a word").unwrap();
        let args = ["engine_lock::tests::inside::the_file_inside", "--exact", "--nocapture", "--test-threads", "1"].map(str::to_string);
        let start = |named: &str| Start::new(&std::env::current_exe().unwrap(), &args, None, &Reach { named: vec![at(named)], ..Reach::nothing(lock) });
        for (asked, wanted) in [("home/tool.webc", "GOT true"), ("home/.netrc", "GOT false")] {
            let mut start = start("home/tool.webc").unwrap();
            start.command().env(PLACE, at(asked));
            let out = start.output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            assert!(text.contains(wanted), "{asked}: {text}\n{}", String::from_utf8_lossy(&out.stderr));
        }
        for bad in ["home/.netrc", "home"] {
            let why = start(bad).err().expect("it is no package");
            assert!(why.contains("a package of Wasmer"), "{bad}: {why}");
        }
        // another file came to the name after azci looked for the first time
        let reach = Reach { named: vec![at("home/tool.webc")], ..Reach::nothing(lock) };
        assert_eq!(reach.check(), Ok(()));
        fs::rename(at("home/.netrc"), at("home/tool.webc")).unwrap();
        assert!(start("home/tool.webc").err().expect("it is no package any more").contains("a package of Wasmer"));
    }

    /// A machine that has no `close_range`, for example a container whose own filter does not know the call. Here a filter of the test answers ENOSYS.
    #[test]
    fn a_start_on_a_machine_without_close_range() {
        if std::env::var_os(PLACE).is_none() {
            return;
        }
        let call = u32::try_from(libc::SYS_close_range).unwrap();
        // load the number of the call; is it this one? ENOSYS : open
        let steps = [(0x20, 0, 0, 0), (0x15, 0, 1, call), (0x06, 0, 0, 0x0005_0026), (0x06, 0, 0, 0x7FFF_0000)].map(|(code, jt, jf, k)| libc::sock_filter { code, jt, jf, k });
        let filter = libc::sock_fprog { len: 4, filter: steps.as_ptr().cast_mut() };
        // SAFETY: the filter lives until the call returns; both calls count for this thread, and the process ends after the test.
        unsafe {
            assert_eq!(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong, 0 as libc::c_ulong), 0);
            assert_eq!(libc::syscall(libc::SYS_seccomp, 1u32, 0u32, &raw const filter), 0, "{}", io::Error::last_os_error());
        }
        let start = Start::new(&std::env::current_exe().unwrap(), &["--list".to_string()], None, &Reach::nothing(Lock::with(Setting::On).unwrap()));
        println!("GOT {}", start.err().unwrap_or_else(|| "a start".to_string()));
    }

    #[test]
    fn an_engine_that_would_keep_the_open_files_of_azci_does_not_start() {
        let args = ["engine_lock::tests::inside::a_start_on_a_machine_without_close_range", "--exact", "--nocapture", "--test-threads", "1"];
        let out = Command::new(std::env::current_exe().unwrap()).args(args).env(PLACE, "x").output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(text.contains("GOT the lock of the engine: the open files of azci cannot be closed for it"), "{text}\n{}", String::from_utf8_lossy(&out.stderr));
    }

    /// What `work` gives. A start that hangs keeps its thread for ever, so it is waited for one minute only.
    fn in_time<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
        let (done, ended) = std::sync::mpsc::channel();
        std::thread::spawn(move || done.send(work()));
        ended.recv_timeout(Duration::from_secs(60)).unwrap_or_else(|why| panic!("no answer of the engine within a minute: {why}"))
    }

    /// Says whether it reads the key, and then goes on for longer than the test outside waits.
    #[test]
    fn the_long_run_inside() {
        let Ok(key) = std::env::var(PLACE) else { return };
        println!("GOT {}", fs::read(key).is_ok());
        std::thread::sleep(Duration::from_secs(120));
    }

    /// The runner puts two steps between fork and exec: the engine ends with azci, and it enters its cgroup. The lock closes after them. Its filter hands
    /// `PR_SET_PDEATHSIG` to azci, and azci answers only when the engine has begun: with the filter on before that step, both wait for each other.
    #[test]
    fn an_engine_that_ends_with_azci_and_enters_a_cgroup_begins_behind_the_lock() {
        let lock = Lock::with(Setting::On).expect("this kernel has Landlock");
        let bed = bed("steps");
        let (key, work) = (bed.place.join("node/node.key"), bed.place.join("job/work"));
        let start = move |inside: &str| -> Result<Start, String> {
            let args = [format!("engine_lock::tests::inside::{inside}").as_str(), "--exact", "--nocapture", "--test-threads", "1"].map(str::to_string);
            let mut start = Start::new(&std::env::current_exe().unwrap(), &args, None, &Reach { write: vec![work.clone()], ..Reach::nothing(lock) })?;
            start.command().env(PLACE, &key);
            Ok(start)
        };
        // a folder with the files of a cgroup, as the kernel shows them
        let (mount, own) = (bed.place.join("cgroup"), bed.place.join("own-cgroup"));
        fs::create_dir_all(mount.join("azci.service/azci-steps")).unwrap();
        for folder in ["azci.service", "azci.service/azci-steps"] {
            fs::write(mount.join(folder).join("cgroup.subtree_control"), "cpu memory pids\n").unwrap();
        }
        fs::write(&own, "0::/azci.service\n").unwrap();
        let group = Arc::new(crate::cgroup::make_with(&crate::cgroup::Source { mount, own, memory_mb: 16384, cores: 8 }, "steps", crate::cgroup::Memory::NoLimit).unwrap());
        let entered = group.dir.join("cgroup.procs");

        // The thread that starts the engine stands for azci here: Linux ends the engine when that thread ends. The engine has begun by then.
        let begun = |ends: fn(&mut Command)| {
            let (start, group) = (start.clone(), Arc::clone(&group));
            in_time(move || {
                let mut start = start("the_long_run_inside").unwrap();
                ends(start.command());
                group.enter(start.command()).unwrap();
                start.command().stdin(Stdio::null()).stdout(Stdio::piped());
                let mut engine = start.spawn().unwrap();
                let said = BufReader::new(engine.child.stdout.take().unwrap()).lines().map_while(Result::ok).find(|line| line.contains("GOT "));
                assert!(said.as_deref().is_some_and(|line| line.ends_with("GOT false")), "{said:?}");
                engine
            })
        };
        let mut engine = begun(crate::system::ends_with_us);
        assert_eq!(fs::read_to_string(entered).unwrap(), "0");
        let ended = in_time(move || engine.child.wait().unwrap());
        assert_eq!(ended.signal(), Some(libc::SIGKILL), "{ended}");
        // the control: without that step the same engine goes on
        let mut engine = begun(|_| {});
        std::thread::sleep(Duration::from_secs(1));
        let ended = engine.child.try_wait().unwrap();
        engine.child.kill().and_then(|()| engine.child.wait()).unwrap();
        assert_eq!(ended, None);

        // and as the runner starts it, with the cgroup that this machine gives
        let ran = in_time(move || crate::runner::run_engine(&|| start("the_file_inside"), &format!("steps-{}", std::process::id()), None, &crate::runner::Preparing("a test".to_string())));
        let text = String::from_utf8_lossy(&ran.unwrap()).into_owned();
        assert!(text.contains("GOT false"), "{text}");
    }

    /// Becomes another program in one of three ways. A program that got out of the engine cannot make a process, but it could become one. The other program is
    /// this one again, asked for its help text, so that the test needs no program of the machine.
    #[test]
    fn the_second_start_inside() {
        let Ok(way) = std::env::var(PLACE) else { return };
        let own = std::env::current_exe().unwrap().to_str().unwrap().to_string();
        let loader = system::LOADERS.iter().find(|loader| Path::new(loader).exists()).copied().unwrap_or("/no/loader").to_string();
        // a file without a place on the disk: no rule for files holds for it
        let in_memory = || {
            // SAFETY: the name is a C string, and the new file belongs to nobody else.
            let mut made = unsafe { fs::File::from_raw_fd(libc::memfd_create(c"program".as_ptr(), libc::MFD_CLOEXEC)) };
            io::Write::write_all(&mut made, format!("#!{own} --help\n").as_bytes()).unwrap();
            // a file that is open for writing does not start, so it is opened again to read
            let again = fs::File::open(format!("/proc/self/fd/{}", made.as_raw_fd())).unwrap();
            // it stays open until the other program begins
            std::os::fd::IntoRawFd::into_raw_fd(again)
        };
        let words = match way.as_str() {
            "again" => vec![own.clone(), "--help".to_string()],
            "loader" => vec![loader, own.clone(), "--help".to_string()],
            "memory" => vec![format!("/proc/self/fd/{}", in_memory())],
            other => panic!("{other}"),
        };
        let words: Vec<std::ffi::CString> = words.into_iter().map(|word| std::ffi::CString::new(word).unwrap()).collect();
        let list: Vec<*const libc::c_char> = words.iter().map(|word| word.as_ptr()).chain([std::ptr::null()]).collect();
        // SAFETY: the texts live until the call returns, and the list ends with a null.
        unsafe { libc::execve(list[0], list.as_ptr(), [std::ptr::null()].as_ptr()) };
        println!("GOT {}", io::Error::last_os_error().raw_os_error().unwrap());
    }

    #[test]
    fn an_engine_starts_no_second_program() {
        let lock = Lock::with(Setting::On).expect("this kernel has Landlock");
        for way in ["again", "loader", "memory"] {
            let said = |lock: Lock| {
                let args = ["engine_lock::tests::inside::the_second_start_inside", "--exact", "--nocapture", "--test-threads", "1"].map(str::to_string);
                let mut start = Start::new(&std::env::current_exe().unwrap(), &args, None, &Reach::nothing(lock)).unwrap();
                start.command().env(PLACE, way);
                let out = in_time(move || start.output().unwrap());
                format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
            };
            let locked = said(lock);
            assert!(locked.contains(&format!("GOT {}", libc::ENOSYS)) && !locked.contains("Usage: "), "{way}: {locked}");
            // the control: without the lock the same process becomes the other program
            let open = said(Lock::Off);
            assert!(open.contains("Usage: ") && !open.contains("GOT "), "{way}: {open}");
        }
    }

    /// `command()` lends the command, and a caller could start that one itself: an engine without its lock.
    #[test]
    fn an_engine_that_is_started_past_its_lock_does_not_begin() {
        let lock = Lock::with(Setting::On).expect("this kernel has Landlock");
        let why = in_time(move || Start::new(&std::env::current_exe().unwrap(), &["--list".to_string()], None, &Reach::nothing(lock)).unwrap().command().output().unwrap_err());
        assert_eq!(why.raw_os_error(), Some(libc::EPERM), "{why}");
    }

    /// Which sockets for the internet the program inside gets.
    #[test]
    fn the_sockets_inside() {
        if std::env::var_os(PLACE).is_none() {
            return;
        }
        for (name, family, kind) in [("tcp", libc::AF_INET, libc::SOCK_STREAM), ("tcp6", libc::AF_INET6, libc::SOCK_STREAM), ("udp", libc::AF_INET, libc::SOCK_DGRAM), ("udp6", libc::AF_INET6, libc::SOCK_DGRAM)] {
            // SAFETY: plain numbers; the process ends with its sockets.
            if unsafe { libc::socket(family, kind, 0) } >= 0 {
                println!("GOT {name}");
            }
        }
        println!("GOT to the end");
    }

    #[test]
    fn a_job_without_a_network_has_no_socket_for_the_internet() {
        let lock = Lock::with(Setting::On).expect("this kernel has Landlock");
        let door = Net::Door("127.0.0.1:9".parse().unwrap());
        for (net, wanted) in [(Net::Closed, vec![]), (door, vec!["tcp", "tcp6"])] {
            let reach = Reach { net: net.clone(), ..Reach::nothing(lock) };
            let args = ["engine_lock::tests::inside::the_sockets_inside", "--exact", "--nocapture", "--test-threads", "1"].map(str::to_string);
            let mut start = Start::new(&std::env::current_exe().unwrap(), &args, None, &reach).unwrap();
            start.command().env(PLACE, "x");
            let out = start.output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let got: Vec<&str> = text.lines().filter_map(|line| Some(line.split_once("GOT ")?.1)).collect();
            assert_eq!(got, [wanted, vec!["to the end"]].concat(), "{net:?} {}", String::from_utf8_lossy(&out.stderr));
        }
    }

    /// The control for the test above: with the lock off the same tries succeed, so it is the lock that stops them. The ones in `may_fail` need root or a
    /// kernel module and can fail on their own.
    #[test]
    fn without_the_lock_the_same_program_reaches_everything() {
        let bed = bed("out");
        let not: Vec<String> = tried(&bed, Lock::Off).into_iter().filter(|(_, worked)| !worked).map(|(name, _)| name).collect();
        let may_fail = ["AF_PACKET or a raw socket", "AF_VSOCK", "AF_ALG", "a namespace"];
        assert!(not.iter().all(|name| may_fail.contains(&name.as_str())), "{not:?}");
    }

    #[test]
    fn what_the_lock_costs() {
        let bed = bed("cost");
        let took = |lock: Lock| {
            let reach = Reach { read: vec![bed.place.join("shared")], write: vec![bed.place.join("job/work")], cache: Some(bed.place.join("job/own")), ..Reach::nothing(lock) };
            let mut times: Vec<Duration> = (0..40)
                .map(|_| {
                    let began = Instant::now();
                    let out = Start::new(&std::env::current_exe().unwrap(), &["--list".to_string(), "no-test-has-this-name".to_string()], None, &reach).unwrap().output().unwrap();
                    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
                    began.elapsed()
                })
                .collect();
            times.sort();
            times[times.len() / 2]
        };
        let (without, with) = (took(Lock::Off), took(Lock::with(Setting::On).unwrap()));
        let began = Instant::now();
        let filter = azlin_syscalls::compiled(azlin_syscalls::Machine::here().unwrap(), azlin_syscalls::Who::CiEngine(azlin_syscalls::Sockets { local: azlin_syscalls::Local::Open, internet: azlin_syscalls::Internet::Tcp }), azlin_syscalls::Told::ToTheWatch);
        println!("a start: {without:?} without the lock, {with:?} with it (median of 40), {:?} of it for the {} steps of the filter", began.elapsed(), filter.len());
        // a build without optimisation on a busy machine takes several times as long as a release
        let most = Duration::from_millis(if cfg!(debug_assertions) { 250 } else { 25 });
        assert!(with < without + most, "{without:?} {with:?}");
    }
}
