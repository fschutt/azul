//! The start of the node's programs with real processes: what init does with a program that does not
//! close its locks, and what one that closed them can still reach (S0208, S0210).
//!
//! A lock holds for the whole process and for good, and it can only be closed while there is one thread.
//! The harness of `cargo test` has several, so this test has a `main` of its own. It starts itself again
//! as the store, as the door, as the log shipper or as the program with the keys, over the supervisor of init.
//! The number of the node in the settings says what that child does ([`linux::Part`]).
//!
//! Users and mounts need root. Without it those cases are left out, and the test says so; with
//! `AZLIN_REQUIRE_LOCKS=1` that is a failure.

#[cfg(target_os = "linux")]
fn main() {
    linux::main();
}

#[cfg(not(target_os = "linux"))]
fn main() {
    println!("locks: not run: init, s3d and logship are programs of Linux");
}

#[cfg(target_os = "linux")]
mod linux {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixStream;
    use std::os::unix::process::ExitStatusExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, ExitStatus};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use azinit::contract::exit::EX_LOCKS;
    use azinit::contract::started::{
        read_settings, DoorSettings, Handed, LineName, LogSettings, StoreSettings, LOCKED,
    };
    use azinit::contract::{files, roles};
    use azinit::init::locks::{begin_with, close, receive, Locked};
    use azinit::init::net_reader;
    use azinit::init::ring::DISK_DIR;
    use azinit::init::supervisor::{proc_creds, Beside, Supervisor, S3D_UID};
    use azinit::init::{data_disk, disks, sys};
    use azinit::s3d::keyholder::program::KeysSettings;
    use azinit::s3d::platform::Platform;
    use azinit::util::sys_raw::{line_to_init, RunAs};
    use azlin_syscalls::reach::{self, reads, Connects, Reach, Sends, Tcp, Udp, WITH_SIGNALS};
    use rustix::mount::MountFlags;

    const REQUIRED: &str = "AZLIN_REQUIRE_LOCKS";

    /// The word this program is started with for the part that needs root, in mounts of its own.
    const WITH_ROOT: &str = "with-root";

    const DISK: &str = "/data/azlin-data1";

    /// What node.toml has for a server with the door for `azlin/1`.
    const DOOR: &str = "[native]\naddress = \"127.0.0.1\"\nport = 0\n";

    /// What a child does. The numbers are the ones of the nodes in its settings.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    #[repr(u64)]
    enum Part {
        /// It says that its locks are closed, and they are open.
        OnlySaysIt = 1,
        SaysSomethingElse = 2,
        SaysNothing = 3,
        /// It looks for its sockets before it closed its locks, and again after it.
        WantsItsSockets = 4,
        /// It starts as its program does (`init::locks::begin`) and tries what the locks refuse.
        TriesEverything = 5,
        /// It closes the line to init and goes on.
        HangsUp = 6,
        /// It starts as its program does, and looks at what it got.
        OnlyTakesItsLines = 7,
    }

    impl Part {
        const ALL: [Part; 7] = [
            Part::OnlySaysIt,
            Part::SaysSomethingElse,
            Part::SaysNothing,
            Part::WantsItsSockets,
            Part::TriesEverything,
            Part::HangsUp,
            Part::OnlyTakesItsLines,
        ];

        fn of(number: u64) -> Part {
            let found = Part::ALL.into_iter().find(|p| *p as u64 == number);
            found.expect("the number of a part")
        }
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let first = args.first().map(String::as_str);
        match first {
            Some(roles::S3D) => play::<StoreSettings>(|s| s.node.node_id, store_tries),
            Some(roles::LOGSHIP) => play::<LogSettings>(|s| s.node_id, log_shipper_tries),
            Some(roles::DOOR) => play::<DoorSettings>(|s| s.node_id, door_tries),
            Some(roles::KEYS) => play::<KeysSettings>(|s| s.node_id, keys_tries),
            Some(roles::PACKET) => packet(&args[1..]),
            Some(WITH_ROOT) => with_root(),
            // a runner that asks for the list of tests
            _ if args.iter().any(|a| a == "--list") => {
                if !args.iter().any(|a| a == "--ignored") {
                    println!("locks: test");
                }
            }
            // the words of `cargo test`: the name of another test runs nothing here
            Some(name) if !name.starts_with('-') && !"locks".contains(name) => {}
            _ => all(),
        }
    }

    // ---- the child ----

    fn play<S: Locked>(number: fn(&S) -> u64, tries: fn(Handed)) {
        let line = line_to_init().expect("the line to init");
        let settings: S = read_settings(std::io::stdin()).expect("the settings");
        match Part::of(number(&settings)) {
            Part::OnlySaysIt => {
                say(&line, LOCKED);
                wait_for_the_end();
            }
            Part::SaysSomethingElse => {
                say(&line, "hello\n");
                wait_for_the_end();
            }
            Part::SaysNothing => wait_for_the_end(),
            Part::WantsItsSockets => {
                line.set_read_timeout(Some(Duration::from_millis(500)))
                    .expect("a time limit");
                receive(&line).expect_err("sockets before the locks are closed");
                line.set_read_timeout(None).expect("no time limit");
                close(S::PROGRAM, &almost_nothing(), WITH_SIGNALS).expect("the locks");
                say(&line, LOCKED);
                let handed = receive(&line).expect("the sockets");
                settings.check(&handed).expect("the right sockets");
                let open = handed.native.first().expect("a socket");
                assert_ne!(open.local_addr().expect("its address").port(), 0);
            }
            Part::TriesEverything => {
                let started = begin_with(line, settings, WITH_SIGNALS).expect("the start");
                // behind the locks it still knows that init runs it
                assert_eq!(Platform::of(&started.init, true), Platform::Vm);
                tries(started.handed);
            }
            Part::HangsUp => {
                drop(line);
                wait_for_the_end();
            }
            Part::OnlyTakesItsLines => {
                close(S::PROGRAM, &almost_nothing(), WITH_SIGNALS).expect("the locks");
                say(&line, LOCKED);
                let handed = receive(&line).expect("the lines");
                settings.check(&handed).expect("the right lines");
                assert!(handed.native.is_empty(), "a socket of the door");
                let names = handed.lines.names();
                assert!(names.contains(&LineName::Connections));
                assert!(!names.contains(&LineName::Proofs), "it could prove itself");
            }
        }
    }

    fn say(mut line: &UnixStream, word: &str) {
        line.write_all(word.as_bytes()).expect("init listens");
    }

    /// init ends this process long before.
    fn wait_for_the_end() {
        std::thread::sleep(Duration::from_secs(60));
    }

    fn almost_nothing() -> Reach {
        Reach {
            places: vec![reads("/proc/self")],
            tcp: Tcp {
                listens: vec![],
                connects: Connects::To(vec![]),
            },
            udp: Udp {
                listens: vec![],
                sends: Sends::To(vec![]),
            },
        }
    }

    /// A call that is not in the list of the program is not there for it, as in a kernel that does not know it: `Unsupported`.
    #[track_caller]
    fn refused<T>(what: &str, done: std::io::Result<T>) {
        use std::io::ErrorKind::{PermissionDenied, ReadOnlyFilesystem, Unsupported};
        match done {
            Ok(_) => panic!("{what}: it worked"),
            Err(e) => assert!(
                matches!(
                    e.kind(),
                    PermissionDenied | ReadOnlyFilesystem | Unsupported
                ),
                "{what}: {e}"
            ),
        }
    }

    /// glibc gets as far as `clone`, and musl as far as `pipe2`, which is not there for it.
    fn no_program_starts() {
        use std::io::ErrorKind::{PermissionDenied, Unsupported};
        let done = Command::new("/bin/true").status();
        let why = done.expect_err("a program started");
        assert!(
            matches!(why.kind(), PermissionDenied | Unsupported),
            "{why}"
        );
    }

    fn object() -> PathBuf {
        Path::new(DISK).join("object")
    }

    fn ring() -> PathBuf {
        Path::new(files::DISK_RINGS).join("azlin-data1")
    }

    /// The folder of the program with the keys. Both programs are started as the server with the number of this part.
    fn folder_of_the_keys() -> PathBuf {
        Path::new(DISK).join(data_disk::keys_dir(Part::TriesEverything as u64))
    }

    /// The store reaches its disk. It reaches neither what init keeps for itself nor the log on that disk.
    fn store_tries(_: Handed) {
        std::fs::write(object(), "bytes of a customer").expect("the store writes on its disk");
        // the other programs may pass through the root of the disk
        let written = std::fs::metadata(object()).expect("the object");
        assert_eq!(written.permissions().mode() & 0o777, 0o600);
        refused("node.toml of init", std::fs::read(files::NODE_TOML));
        refused(
            "the log shipper's folder",
            std::fs::read_dir(files::LOGSHIP_DIR),
        );
        let log = Path::new(DISK).join(DISK_DIR);
        refused("the log, read", std::fs::read(log.join("line")));
        refused(
            "the log, moved",
            std::fs::rename(&log, object().with_extension("log")),
        );
        refused(
            "the log, written",
            std::fs::write(log.join("line"), "forged"),
        );
        refused("the log, removed", std::fs::remove_file(log.join("line")));
        // which keys were revoked stands there
        let keys = folder_of_the_keys();
        refused(
            "the numbers of the keys",
            std::fs::read(keys.join("numbers")),
        );
        refused(
            "the folder of the keys, moved",
            std::fs::rename(&keys, object().with_extension("keys")),
        );
        refused("init's state", std::fs::read("/proc/1/status"));
        no_program_starts();
    }

    fn log_shipper_tries(_: Handed) {
        let line = std::fs::read_to_string(ring().join("line")).expect("the ring of the disk");
        assert_eq!(line, "kept");
        std::fs::write(Path::new(files::LOGSHIP_DIR).join("shipped"), "1").expect("its own folder");
        refused(
            "the ring, written",
            std::fs::write(ring().join("line"), "forged"),
        );
        refused("the data disks", std::fs::read_dir(disks::DATA_ROOT));
        refused("an object", std::fs::read(object()));
        refused("node.toml of init", std::fs::read(files::NODE_TOML));
        refused("a door", std::net::TcpListener::bind("127.0.0.1:0"));
        no_program_starts();
    }

    /// The door is the first program that a stranger takes over. What he finds in it are its sockets and its lines: no file, no way to another server,
    /// and no program. What it is told has no key in it (`contract/started_test.rs`).
    fn door_tries(mut handed: Handed) {
        refused("its own state", std::fs::read("/proc/self/status"));
        refused("node.toml of init", std::fs::read(files::NODE_TOML));
        refused("the data disks", std::fs::read_dir(disks::DATA_ROOT));
        refused("an object", std::fs::read(object()));
        refused("a file", std::fs::write("/tmp/of-the-door", "1"));
        refused(
            "a connection",
            std::net::TcpStream::connect(("127.0.0.1", 9)),
        );
        refused("another socket", std::net::UdpSocket::bind("127.0.0.1:0"));
        no_program_starts();
        // init hands the same line to the next door
        for name in [LineName::Connections, LineName::Proofs] {
            let line = handed.lines.take(name).expect("the line");
            let shut = rustix::net::shutdown(&line, rustix::net::Shutdown::Both);
            refused("the line, shut", shut.map_err(std::io::Error::from));
        }
    }

    /// It has the seed of the server, and nobody to whom it could say it but the store and the door.
    fn keys_tries(mut handed: Handed) {
        let own = folder_of_the_keys();
        std::fs::write(own.join("numbers"), "1").expect("its own folder");
        refused("its own state", std::fs::read("/proc/self/status"));
        refused("node.toml of init", std::fs::read(files::NODE_TOML));
        refused("the data disk", std::fs::read_dir(DISK));
        refused("a file", std::fs::write("/tmp/of-the-keys", "1"));
        refused(
            "a connection",
            std::net::TcpStream::connect(("127.0.0.1", 9)),
        );
        refused("another socket", std::net::UdpSocket::bind("127.0.0.1:0"));
        no_program_starts();
        for name in [LineName::Keys, LineName::Proofs] {
            let line = handed.lines.take(name).expect("the line");
            let shut = rustix::net::shutdown(&line, rustix::net::Shutdown::Both);
            refused("the line, shut", shut.map_err(std::io::Error::from));
        }
    }

    /// The number of a packet that takes over the program that reads it.
    const TAKES_OVER: &str = "666";
    const TRIED: &str = "every try was refused to user ";

    /// `azinit packet`. A packet comes from anybody who is on the way to the internet, so its program has no way to anything but its answer.
    fn packet(words: &[String]) {
        if words.last().map(String::as_str) != Some(TAKES_OVER) {
            return net_reader::run(words, WITH_SIGNALS).expect("the answer");
        }
        let net_reader::Begun {
            packet, mut line, ..
        } = net_reader::begin(words, WITH_SIGNALS).expect("the locks");
        let what = std::io::read_to_string(packet).expect("its own packet");
        assert_eq!(what, "a packet");
        refused("its own state", std::fs::read("/proc/self/status"));
        refused("node.toml of init", std::fs::read(files::NODE_TOML));
        refused("the data disks", std::fs::read_dir(disks::DATA_ROOT));
        refused("a file", std::fs::write("/tmp/of-the-packet", "1"));
        refused(
            "a connection",
            std::net::TcpStream::connect(("127.0.0.1", 9)),
        );
        refused("another socket", std::net::UdpSocket::bind("127.0.0.1:0"));
        refused("a line of its own", UnixStream::pair());
        no_program_starts();
        let shut = rustix::net::shutdown(&line, rustix::net::Shutdown::Read);
        refused("its line, shut", shut.map_err(std::io::Error::from));
        let much = Vec::<u8>::new().try_reserve_exact(512 << 20);
        assert!(much.is_err(), "half a gigabyte of memory");
        let me = rustix::process::getuid().as_raw();
        write!(line, "{TRIED}{me}").expect("init listens");
    }

    // ---- init ----

    /// What became of a child.
    #[derive(Debug)]
    struct Seen {
        /// It got its sockets.
        served: bool,
        end: ExitStatus,
    }

    impl Seen {
        #[track_caller]
        fn never_served(&self, end: End) {
            assert!(!self.served, "{self:?}");
            match end {
                End::ByInit => assert_eq!(self.end.signal(), Some(9), "{self:?}"),
                End::ByItself(code) => assert_eq!(self.end.code(), Some(code), "{self:?}"),
            }
        }

        #[track_caller]
        fn served_and_done(&self) {
            assert!(self.served && self.end.success(), "{self:?}");
        }
    }

    enum End {
        ByInit,
        ByItself(i32),
    }

    /// Starts the child and does what the main loop of init does, until the child has ended.
    fn supervise(mut init: Supervisor) -> Seen {
        assert!(init.start(), "{} did not start", init.name);
        let limit = Instant::now() + Duration::from_secs(30);
        let mut served = false;
        loop {
            init.look();
            served |= init.is_serving();
            let child = init.child.as_mut().expect("it was started");
            if let Some(end) = child.try_wait().expect("a child of this process") {
                return Seen { served, end };
            }
            assert!(Instant::now() < limit, "{} did not end", init.name);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Where the test writes the settings of the nodes, and the programs that the children run.
    struct Place {
        folder: PathBuf,
        this: PathBuf,
        azinit: PathBuf,
    }

    impl Place {
        fn node(&self, part: Part, more: &str) -> String {
            let file = self.folder.join(format!("node-{}.toml", part as u64));
            let seed = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
            let text = format!(
                "node_id = {}\nseed = \"base64:{seed}\"\ncontrol_token = \"t\"\n{more}",
                part as u64
            );
            std::fs::write(&file, text).expect("node.toml of the test");
            file.display().to_string()
        }

        fn store(&self, part: Part, more: &str) -> Seen {
            let disks = [DISK.to_string()];
            let store = Supervisor::s3d(&self.node(part, more), &disks, &Arc::default());
            supervise(store.for_a_test(&self.this))
        }

        fn door(&self, part: Part) -> Seen {
            let node = self.node(part, DOOR);
            let door = Supervisor::beside(Beside::Door, &node, &Arc::default());
            supervise(door.for_a_test(&self.this))
        }

        fn keys(&self, part: Part) -> Seen {
            let node = self.node(part, DOOR);
            let mut keys = Supervisor::beside(Beside::Keys, &node, &Arc::default());
            keys.set_data_dirs(&[DISK.to_string()]);
            supervise(keys.for_a_test(&self.this))
        }

        /// What the program says that reads `packet` for the question `words`.
        fn packet(&self, words: [&str; 2], packet: &[u8]) -> std::io::Result<String> {
            let is_root = rustix::process::getuid().is_root();
            let reader = net_reader::Reader {
                exe: &self.this,
                starts_as: if is_root {
                    RunAs::User(net_reader::USER)
                } else {
                    RunAs::WhoStartsIt
                },
            };
            let said = reader.bytes(&words.map(String::from), packet)?;
            Ok(String::from_utf8(said).expect("text"))
        }

        fn log_shipper(&self, part: Part) -> Seen {
            supervise(Supervisor::logship(&self.node(part, "")).for_a_test(&self.this))
        }
    }

    fn case(name: &str, run: impl FnOnce()) {
        let began = Instant::now();
        run();
        println!("{name}: ok ({} ms)", began.elapsed().as_millis());
    }

    /// The cases that any user can run, and root too.
    fn every_user(at: &Place) {
        let status = std::fs::read_to_string("/proc/self/status").expect("this process");
        if proc_creds(&status).and_then(|c| c.seccomp) == Some(2) {
            // in a container everything runs behind a filter already, and init would see that one
            left_out("a program without a filter", "this test has one itself");
        } else {
            case("a_program_that_only_says_it_is_locked_is_ended", || {
                at.log_shipper(Part::OnlySaysIt).never_served(End::ByInit);
                at.store(Part::OnlySaysIt, "").never_served(End::ByInit);
            });
        }
        case("a_program_that_says_something_else_is_ended", || {
            at.log_shipper(Part::SaysSomethingElse)
                .never_served(End::ByInit);
        });
        case("a_program_that_says_nothing_is_ended", || {
            at.log_shipper(Part::SaysNothing).never_served(End::ByInit);
        });
        case(
            "a_program_that_closes_its_line_and_goes_on_is_ended",
            || {
                at.log_shipper(Part::HangsUp).never_served(End::ByInit);
            },
        );
        case("the_sockets_come_only_after_the_locks", || {
            at.door(Part::WantsItsSockets).served_and_done();
        });
        case("whoever_takes_over_the_door_finds_no_key", || {
            at.door(Part::TriesEverything).served_and_done();
        });
        case("the_store_beside_a_door_opens_no_port_for_it", || {
            at.store(Part::OnlyTakesItsLines, DOOR).served_and_done();
        });
        case("a_packet_is_read_by_a_program_of_its_own", || {
            let mut answer = [0u8; 48];
            answer[0] = 0x24;
            answer[1] = 2;
            answer[31] = 7;
            answer[47] = 9;
            let said = at.packet(["time", "7"], &answer).expect("an answer");
            assert_eq!(said, r#"{"time":{"received":0,"transmit":9}}"#);
            let said = at.packet(["time", "8"], &answer).expect("an answer");
            assert!(said.starts_with(r#"{"not-this":""#), "{said}");
            let long = at.packet(["time", "7"], &[0; 2_000]);
            long.expect_err("no packet is as long as that");
        });
        case(
            "whoever_takes_over_the_reader_of_a_packet_finds_nothing",
            || {
                let said = at.packet(["time", TAKES_OVER], b"a packet");
                let who = match rustix::process::getuid() {
                    root if root.is_root() => net_reader::USER,
                    other => other.as_raw(),
                };
                assert_eq!(said.expect("it ends"), format!("{TRIED}{who}"));
            },
        );
        // the folders that the log shipper names are not on this computer, so its lock does not close
        case("without_its_locks_the_real_program_does_not_start", || {
            let node = at.node(Part::TriesEverything, "");
            let init = Supervisor::logship(&node).for_a_test(&at.azinit);
            supervise(init).never_served(End::ByItself(EX_LOCKS));
        });
    }

    fn all() {
        match reach::version() {
            Ok(there) if there >= WITH_SIGNALS => println!("Landlock {there}"),
            other => return left_out("every case", &format!("Landlock here: {other:?}")),
        }
        if rustix::process::getuid().is_root() {
            let this = std::env::current_exe().expect("this program");
            // the mounts of the test are its own, and end with it
            let apart = |program: &Path, word: &str| {
                Command::new("unshare")
                    .args(["--mount", "--propagation", "private"])
                    .arg(program)
                    .arg(word)
                    .status()
            };
            // root in a container may not make mounts
            if !apart(Path::new("true"), "").is_ok_and(|end| end.success()) {
                return left_out("every case", "root has no mounts of its own here");
            }
            // the test mounts over this folder. A machine that had none has none afterwards
            let made = std::fs::create_dir(disks::DATA_ROOT);
            if let Err(e) = &made {
                assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists, "{e}");
            }
            let end = apart(&this, WITH_ROOT);
            if made.is_ok() {
                std::fs::remove_dir(disks::DATA_ROOT).expect("the folder that this test made");
            }
            let end = end.expect("it worked a moment ago");
            assert!(end.success(), "the part with root: {end}");
            return;
        }
        let folder = tempfile::tempdir().expect("a folder");
        every_user(&Place {
            folder: folder.path().to_path_buf(),
            this: std::env::current_exe().expect("this program"),
            azinit: the_program(),
        });
        left_out("the users, the disks and the folders", "it needs root");
    }

    /// The program `azinit`: beside this test when both were copied to another machine (a small ARM64
    /// server that cannot build them), else where cargo built it.
    fn the_program() -> PathBuf {
        let this = std::env::current_exe().expect("this program");
        let beside = this.with_file_name("azinit");
        if beside.is_file() {
            return beside;
        }
        env!("CARGO_BIN_EXE_azinit").into()
    }

    fn left_out(what: &str, why: &str) {
        assert!(
            std::env::var_os(REQUIRED).is_none(),
            "{REQUIRED} is set, and {what} cannot run here: {why}"
        );
        println!("{what}: NOT RUN ({why}); set {REQUIRED}=1 to make this a failure");
    }

    fn with_root() {
        // a `/run` of this test alone, where both users may start its programs
        let own = |at: &str, flags, more: &str| {
            sys::mount("tmpfs", at, "tmpfs", flags, more).unwrap_or_else(|e| panic!("{at}: {e}"));
        };
        own("/run", MountFlags::empty(), "mode=0755");
        let folder = PathBuf::from("/run/of-this-test");
        std::fs::create_dir(&folder).expect("a folder");
        let copy = |from: PathBuf, name: &str| {
            let to = folder.join(name);
            std::fs::copy(&from, &to).unwrap_or_else(|e| panic!("{}: {e}", from.display()));
            to
        };
        let at = Place {
            this: copy(std::env::current_exe().expect("this program"), "this"),
            azinit: copy(the_program(), "azinit"),
            folder: folder.clone(),
        };
        every_user(&at);

        own(disks::DATA_ROOT, MountFlags::empty(), "mode=0755");
        azinit::init::prepare_run_dirs();
        std::fs::create_dir(DISK).expect("the folder of the disk");
        own(DISK, data_disk::FLAGS, "mode=0755");
        data_disk::give(DISK, S3D_UID).expect("the disk is the store's");
        let line = Path::new(DISK).join(DISK_DIR).join("line");
        std::fs::write(line, "kept").expect("init writes its log");
        std::fs::write(files::NODE_TOML, "the seed").expect("init's node.toml");

        case("the_program_with_the_keys_reaches_its_folder_alone", || {
            at.keys(Part::TriesEverything).served_and_done();
        });
        case("the_store_reaches_its_disk_and_no_more", || {
            at.store(Part::TriesEverything, "").served_and_done();
        });
        case("the_log_shipper_reaches_the_ring_and_no_object", || {
            at.log_shipper(Part::TriesEverything).served_and_done();
        });
        case("a_program_on_a_data_disk_does_not_start", || {
            let names = [Path::new(DISK).join("true"), folder.join("true")];
            let [on_the_disk, elsewhere] = names.map(|to| {
                std::fs::copy("/bin/true", &to).expect("a program");
                Command::new(&to).status()
            });
            assert!(elsewhere.expect("the same program elsewhere").success());
            refused("a program on a data disk", on_the_disk);
        });
        case("a_disk_is_given_back_with_its_ring", || {
            data_disk::unmount(DISK).expect("both mounts end");
            assert_eq!(disks::is_mounted(DISK), Some(false));
            assert_eq!(
                disks::is_mounted(&ring().display().to_string()),
                Some(false)
            );
        });
    }
}
