//! `azinit disk` and `azinit format` with real processes: what they answer, and what a disk can still do that took its program over.
//!
//! Such a program closes its locks on itself, for good, and only while it has one thread. So this test has a `main` of its own and starts itself again as the
//! program. The disk is a file. What is in its first bytes says what the child does ([`linux::play`]): that is how a real disk would do it as well.
//!
//! The change of the user needs root, and the format needs the `mkfs.xfs` of the image (`AZLIN_MKFS_XFS`). Without them those cases are left out, and the test
//! says so; with `AZLIN_REQUIRE_LOCKS=1` that is a failure.

#[cfg(target_os = "linux")]
fn main() {
    linux::main();
}

#[cfg(not(target_os = "linux"))]
fn main() {
    println!("disks: not run: the programs that touch a disk are programs of Linux");
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        fs::File,
        io::{self, Read as _, Seek as _, Write as _},
        os::{
            fd::{AsFd as _, OwnedFd},
            unix::{
                fs::{MetadataExt as _, PermissionsExt as _},
                net::UnixStream,
            },
        },
        path::{Path, PathBuf},
        process::{Command, Stdio},
        sync::atomic::{AtomicBool, Ordering},
        time::{Duration, Instant},
    };

    use azinit::{
        contract::roles,
        init::{
            disk_program::{
                ask::Asked,
                mkfs::{self, become_mkfs},
                read::{self, Begun},
                Holds, Question, Start, Volume, USER,
            },
            supervisor::{proc_creds, ProcCreds},
        },
        s3d::smart::Speaks,
        util::sys_raw::{begin_with, line_to_init, RunAs},
    };
    use azlin_proto::node_toml::labels::{DataLabel, DiskName};
    use azlin_syscalls::reach::{self, WITH_SIGNALS};
    use rustix::process::{waitpid, WaitOptions};

    const REQUIRED: &str = "AZLIN_REQUIRE_LOCKS";
    const MKFS: &str = "AZLIN_MKFS_XFS";

    const MB: usize = 1 << 20;
    const START: Question = Question::Start;

    /// The first bytes of a disk that took its program over, and what the program does then.
    const TRIES: &[u8] = b"tries what the locks refuse";
    const OTHER: &[u8] = b"says something else";
    const LONG: &[u8] = b"says a label that is too long";
    const FLOOD: &[u8] = b"says more than an answer";
    const SILENT: &[u8] = b"says nothing and stays";
    const STAYS: &[u8] = b"says it and stays";
    const ENDS: &[u8] = b"says it and ends at once";
    const WAITS: &[u8] = b"waits behind its locks";
    const DONE: &[u8] = b"every try was refused";

    /// The word for a child that closes the locks of a format and tries things instead of becoming `mkfs.xfs`.
    const FORMAT_TRIES: &str = "format-tries";

    pub fn main() {
        let words: Vec<String> = std::env::args().skip(1).collect();
        match words.first().map(String::as_str) {
            Some(roles::DISK) => play(&words[1..]),
            Some(roles::FORMAT) => format(&words[1..]),
            Some(FORMAT_TRIES) => format_tries(&words[1..]),
            // a runner that asks for the list of tests
            _ if words.iter().any(|w| w == "--list") => {
                if !words.iter().any(|w| w == "--ignored") {
                    println!("disks: test");
                }
            }
            // the words of `cargo test`: the name of another test runs nothing here
            Some(name) if !name.starts_with('-') && !"disks".contains(name) => {}
            _ => all(),
        }
    }

    // ---- the child ----

    fn play(words: &[String]) {
        let disk = io::stdin().as_fd().try_clone_to_owned();
        let mut disk = File::from(disk.expect("the disk"));
        let mut first = [0u8; 32];
        disk.read_exact(&mut first).expect("the first bytes");
        disk.rewind().expect("back to the start");
        let is = |word: &[u8]| first.starts_with(word);
        let line = || line_to_init().expect("the line to init");
        let say = |bytes: &[u8]| line().write_all(bytes).expect("init listens");
        if is(TRIES) {
            tries(read::begin(words, WITH_SIGNALS).expect("the locks"));
        } else if is(WAITS) {
            let mut begun = read::begin(words, WITH_SIGNALS).expect("the locks");
            begun.line.write_all(DONE).expect("init listens");
            stay();
        } else if is(OTHER) {
            say(br#"{"read":{"xfs":null,"fat":null,"holds":"nothing","format":"sda"}}"#);
        } else if is(LONG) {
            say(br#"{"read":{"xfs":null,"fat":"azlin-data1/../../run","holds":"something"}}"#);
        } else if is(FLOOD) {
            // init closes its end when it has heard enough
            let mut line = line();
            while line.write_all(&[b' '; 4096]).is_ok() {}
        } else if is(SILENT) {
            let _line = line();
            stay();
        } else if is(ENDS) {
            say(br#""unreadable""#);
        } else if is(STAYS) {
            say(br#""unreadable""#);
            stay();
        } else {
            read::run(words, WITH_SIGNALS).expect("the answer");
        }
    }

    /// init ends this process long before.
    fn stay() {
        std::thread::sleep(Duration::from_secs(120));
    }

    /// What a disk would do with the program that reads it.
    fn tries(begun: Begun) {
        let Begun {
            question,
            mut disk,
            mut line,
        } = begun;
        assert_eq!(question, START);
        let mut first = [0u8; 5];
        disk.read_exact(&mut first).expect("its own disk reads");
        assert!(TRIES.starts_with(&first));
        let refused = |what: &str, worked: bool| assert!(!worked, "{what}: it worked");
        refused("another disk", File::open("/dev/sda").is_ok());
        refused(
            "a file of the machine",
            File::open("/proc/self/status").is_ok(),
        );
        refused(
            "a new file",
            File::create("/tmp/azinit-disk-was-here").is_ok(),
        );
        refused("a folder", std::fs::read_dir("/dev").is_ok());
        refused("a program", Command::new("/bin/true").status().is_ok());
        refused(
            "a socket of this machine",
            UnixStream::connect("/run/x").is_ok(),
        );
        refused(
            "the network",
            std::net::TcpStream::connect("127.0.0.1:9").is_ok(),
        );
        refused("a door", std::net::UdpSocket::bind("127.0.0.1:0").is_ok());
        refused("to write on its disk", disk.write_all(b"XFSB").is_ok());
        refused(
            "half a gigabyte of memory",
            Vec::<u8>::new().try_reserve_exact(512 * MB).is_ok(),
        );
        line.write_all(DONE).expect("init listens");
    }

    fn format(words: &[String]) {
        let [program, folder, disk, label] = words else {
            panic!("{words:?}");
        };
        let failed = become_mkfs(
            Path::new(program),
            Path::new(folder),
            &DiskName::parse(disk).expect("the name of a disk"),
            &DataLabel::parse(label).expect("a label"),
            WITH_SIGNALS,
        );
        // it only comes back when it did not start
        eprintln!("{:#}", failed.expect_err("it became the program"));
        std::process::exit(1);
    }

    /// What a disk would do with the `mkfs.xfs` that formats it. The words: the folder, the name of the disk in it. The child says at the end who it is.
    fn format_tries(words: &[String]) {
        let [folder, disk] = words else {
            panic!("{words:?}");
        };
        let folder = Path::new(folder);
        let this = std::env::current_exe().expect("this program");
        mkfs::close(&this, &folder.join(disk), WITH_SIGNALS).expect("the locks");
        let refused = |what: &str, worked: bool| assert!(!worked, "{what}: it worked");
        let other = folder.join("other");
        let everybody = std::fs::Permissions::from_mode(0o666);
        refused(
            "the mode of another file",
            std::fs::set_permissions(&other, everybody).is_ok(),
        );
        refused(
            "another disk",
            File::options().write(true).open(&other).is_ok(),
        );
        refused("a new file", File::create(folder.join("new")).is_ok());
        refused("a second process", Command::new(&this).spawn().is_ok());
        // what it needs
        let mut disk = File::options()
            .read(true)
            .write(true)
            .open(folder.join(disk))
            .expect("its disk opens");
        disk.write_all(b"XFSB").expect("its disk takes a write");
        let seven = std::thread::spawn(|| 7).join();
        assert_eq!(seven.expect("a second thread"), 7);
        let place = std::fs::read_to_string("/proc/self/oom_score_adj");
        assert_eq!(place.expect("its place when memory runs out").trim(), "900");
        print!(
            "{}",
            std::fs::read_to_string("/proc/self/status").expect("its state")
        );
    }

    // ---- init ----

    /// Where the test keeps its disks, and the program that the children run.
    struct Place {
        folder: PathBuf,
        this: PathBuf,
        starts_as: RunAs,
    }

    impl Place {
        /// A disk of four megabytes that begins with `first`, open to read as init opens one.
        fn disk(&self, first: &[u8]) -> File {
            let path = self.folder.join("sdz");
            let mut disk = File::create(&path).expect("a file for the disk");
            disk.set_len(4 * MB as u64).expect("its size");
            disk.write_all(first).expect("its first bytes");
            File::open(&path).expect("the disk opens")
        }

        fn asked(&self) -> Asked<'_> {
            Asked {
                exe: &self.this,
                starts_as: self.starts_as,
            }
        }

        fn says(&self, first: &[u8]) -> Result<Start, String> {
            self.asked()
                .start_of(self.disk(first))
                .map_err(|why| why.to_string())
        }
    }

    fn superblock(label: &str) -> Vec<u8> {
        let mut sector = vec![0u8; 512];
        sector[..4].copy_from_slice(b"XFSB");
        sector[108..108 + label.len()].copy_from_slice(label.as_bytes());
        sector
    }

    fn case(name: &str, run: impl FnOnce()) {
        let began = Instant::now();
        run();
        println!("{name}: ok ({} ms)", began.elapsed().as_millis());
    }

    fn cases(at: &Place) {
        case("a_disk_is_read_by_the_program", || {
            let wanted = Start::Read {
                xfs: Some(Volume {
                    label: "azlin-data3".into(),
                    id: [0; 16],
                }),
                fat: None,
                holds: Holds::Something,
            };
            assert_eq!(at.says(&superblock("azlin-data3")), Ok(wanted));
            let blank = Start::Read {
                xfs: None,
                fat: None,
                holds: Holds::Nothing,
            };
            assert_eq!(at.says(&[]), Ok(blank));
        });
        case("a_disk_that_took_its_program_over_reaches_nothing", || {
            let said = at
                .asked()
                .said(at.disk(TRIES), START, Duration::from_secs(60));
            let said = said.expect("it ends");
            assert_eq!(said, DONE, "{}", String::from_utf8_lossy(&said));
        });
        case("what_is_no_answer_is_not_taken_for_one", || {
            for first in [OTHER, LONG, FLOOD] {
                let said = at.says(first);
                assert!(
                    said.is_err(),
                    "{}: {said:?}",
                    String::from_utf8_lossy(first)
                );
            }
        });
        case("a_program_that_stays_is_ended", || {
            let since = Instant::now();
            let short = Duration::from_millis(500);
            let late = at.asked().said(at.disk(SILENT), START, short);
            assert_eq!(late.expect_err("no answer").kind(), io::ErrorKind::TimedOut);
            // its answer counts, and it does not stay behind
            assert_eq!(at.says(STAYS), Ok(Start::Unreadable));
            assert!(since.elapsed() < Duration::from_secs(60));
        });
        case("a_program_that_is_gone_already_was_heard", || {
            /// Ends the loop below also when a check fails.
            struct Over<'a>(&'a AtomicBool);
            impl Drop for Over<'_> {
                fn drop(&mut self) {
                    self.0.store(true, Ordering::SeqCst);
                }
            }
            let over = AtomicBool::new(false);
            std::thread::scope(|scope| {
                // init's main loop, which takes the exit of every child as soon as there is one
                scope.spawn(|| {
                    while !over.load(Ordering::SeqCst) {
                        // drop: no child has ended, or there is none
                        let _ = waitpid(None, WaitOptions::NOHANG);
                    }
                });
                let _over = Over(&over);
                for _ in 0..100 {
                    assert_eq!(at.says(ENDS), Ok(Start::Unreadable));
                }
            });
        });
        case("a_format_that_a_disk_took_over_reaches_nothing", || {
            a_format_that_a_disk_took_over_reaches_nothing(at);
        });
    }

    /// It has its disk and one right of root, and it may change no other file, not even its mode.
    fn a_format_that_a_disk_took_over_reaches_nothing(at: &Place) {
        /// `CAP_SYS_ADMIN` in linux/capability.h.
        const BLOCK_SIZE: u64 = 1 << 21;
        let closed = std::fs::Permissions::from_mode(0o600);
        for name in ["sdx", "other"] {
            let path = at.folder.join(name);
            std::fs::write(&path, [0; 512]).expect("a file");
            std::fs::set_permissions(&path, closed.clone()).expect("its mode");
        }
        let child = Command::new(&at.this)
            .arg(FORMAT_TRIES)
            .arg(&at.folder)
            .arg("sdx")
            .stdin(Stdio::null())
            .stderr(Stdio::inherit())
            .output()
            .expect("it starts");
        assert!(child.status.success(), "{}", child.status);
        let said = String::from_utf8_lossy(&child.stdout);
        let is = proc_creds(&said).expect("the form of the kernel");
        assert_eq!((is.no_new_privs, is.seccomp), (Some(true), Some(2)));
        let i_am_root = at.starts_as != RunAs::WhoStartsIt;
        let keeps = if i_am_root { BLOCK_SIZE } else { 0 };
        // the last of the three is what `mkfs.xfs` begins with
        assert_eq!(
            (is.cap_prm, is.cap_eff, is.cap_amb.unwrap_or(0)),
            (keeps, keeps, keeps)
        );
        let state = |name: &str| {
            let is = std::fs::metadata(at.folder.join(name)).expect("the file is there");
            (is.uid(), is.gid(), is.mode() & 0o7777)
        };
        assert_eq!(state("other").2, 0o600);
        assert!(!at.folder.join("new").exists());
        if i_am_root {
            assert_eq!(
                (is.uids, is.gids),
                (vec![mkfs::USER; 4], vec![mkfs::USER; 4])
            );
            assert_eq!(is.groups, [0u32; 0]);
            assert_eq!(state("sdx"), (mkfs::USER, mkfs::USER, 0o600));
            mkfs::back_to_root(&at.folder.join("sdx")).expect("root takes it back");
            assert_eq!(state("sdx"), (0, 0, 0o600));
        }
    }

    /// What the kernel says of the program when its locks are closed.
    fn rights(at: &Place, starts_as: RunAs, question: Question) -> ProcCreds {
        let (mut line, theirs) = UnixStream::pair().expect("a line");
        let mut command = Command::new(&at.this);
        command
            .args([roles::DISK, question.word()])
            .stdin(OwnedFd::from(at.disk(WAITS)))
            .stdout(Stdio::null());
        begin_with(&mut command, starts_as, theirs.into());
        let mut child = command.spawn().expect("it starts");
        drop(command);
        let mut word = [0u8; DONE.len()];
        let said = line.read_exact(&mut word);
        let status = std::fs::read_to_string(format!("/proc/{}/status", child.id()));
        child.kill().expect("a child of this process");
        child.wait().expect("it is over");
        said.expect("its locks are closed");
        proc_creds(&status.expect("its state")).expect("the form of the kernel")
    }

    /// One bit of root's rights stays, and only for a question to the firmware.
    fn only_one_right_stays(at: &Place) {
        /// `CAP_SYS_RAWIO` in linux/capability.h.
        const COMMANDS: u64 = 1 << 17;
        let firmware = Question::Health(Speaks::Ata);
        for (starts_as, question, root) in [
            (at.starts_as, START, 0),
            (RunAs::WhoStartsIt, START, 0),
            (RunAs::WhoStartsIt, firmware, COMMANDS),
        ] {
            let is = rights(at, starts_as, question);
            assert_eq!(
                (is.no_new_privs, is.seccomp),
                (Some(true), Some(2)),
                "{is:?}"
            );
            let i_am_root = at.starts_as != RunAs::WhoStartsIt;
            let keeps = if i_am_root { root } else { 0 };
            assert_eq!(
                (is.cap_prm, is.cap_eff),
                (keeps, keeps),
                "{question:?}: {is:?}"
            );
            assert_eq!(is.cap_amb.unwrap_or(0), 0, "{is:?}");
            if i_am_root {
                assert_eq!((is.uids, is.gids), (vec![USER; 4], vec![USER; 4]));
                assert_eq!(is.groups, [0u32; 0]);
            }
        }
    }

    /// The real `mkfs.xfs` behind its locks, on a file. It refuses a disk that has something on it, because nobody gives it `-f`.
    fn a_disk_is_formatted(at: &Place, mkfs: &str) {
        let disk = at.folder.join("sdy");
        File::create(&disk)
            .and_then(|file| file.set_len(512 * MB as u64))
            .expect("a file for the disk");
        let format = |label: &str| {
            Command::new(&at.this)
                .args([roles::FORMAT, mkfs])
                .arg(&at.folder)
                .args(["sdy", label])
                .env_clear()
                .stdin(Stdio::null())
                .status()
                .expect("it starts")
        };
        let label = || {
            let disk = File::open(&disk).expect("the disk opens");
            match at.asked().start_of(disk) {
                Ok(Start::Read { xfs, holds, .. }) => (xfs.map(|v| v.label), holds),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(label(), (None, Holds::Nothing));
        assert!(format("azlin-data3").success());
        let formatted = (Some("azlin-data3".to_string()), Holds::Something);
        assert_eq!(label(), formatted);
        assert!(!format("azlin-data4").success(), "it formatted it again");
        assert_eq!(label(), formatted);
    }

    fn left_out(what: &str, why: &str) {
        assert!(
            std::env::var_os(REQUIRED).is_none(),
            "{REQUIRED} is set, and {what} cannot run here: {why}"
        );
        println!("{what}: NOT RUN ({why}); set {REQUIRED}=1 to make this a failure");
    }

    fn all() {
        match reach::version() {
            Ok(there) if there >= WITH_SIGNALS => println!("Landlock {there}"),
            other => return left_out("every case", &format!("Landlock here: {other:?}")),
        }
        let folder = tempfile::tempdir().expect("a folder");
        let this = std::env::current_exe().expect("this program");
        let at = if rustix::process::geteuid().is_root() {
            // the user of the program has to be able to start it, wherever cargo built it
            let open = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(folder.path(), open).expect("the folder of the test");
            let copy = folder.path().join("this");
            std::fs::copy(&this, &copy).expect("a copy of this program");
            Place {
                folder: folder.path().to_path_buf(),
                this: copy,
                starts_as: RunAs::User(USER),
            }
        } else {
            left_out("the change of the user", "it needs root");
            Place {
                folder: folder.path().to_path_buf(),
                this,
                starts_as: RunAs::WhoStartsIt,
            }
        };
        cases(&at);
        case("only_one_right_stays", || only_one_right_stays(&at));
        match std::env::var(MKFS) {
            Ok(mkfs) => case("a_disk_is_formatted", || a_disk_is_formatted(&at, &mkfs)),
            Err(_) => left_out("the format", &format!("{MKFS} names no mkfs.xfs")),
        }
    }
}
