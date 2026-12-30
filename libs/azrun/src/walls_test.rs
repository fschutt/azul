#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use std::{fs, path::{Path, PathBuf}, process::Command, time::Duration};

use super::*;
use crate::{
    cap::{Caps, Place},
    child::spawn,
    engine::Line,
    limits::Limits,
    logs::Logs,
    sys,
    testkit::Scratch,
};

/// The variable that makes this test program the app of one of the tests below. It names what the app does.
static ACTS: &str = "AZRUN_ACTS_BEHIND_WALLS";

/// Runs this test program as an app behind `walls`; what it wrote on its standard output. The app does `act` with `words`.
fn run(dir: &Path, walls: impl FnOnce(PathBuf) -> Walls, act: &str, words: &[String]) -> String {
    let logs = Logs::open(None, &Limits::default());
    let own = std::env::current_exe().unwrap();
    let argv = vec![own.display().to_string(), "the_app_behind_the_walls".to_string(), "--nocapture".to_string()];
    let env = vec![(ACTS.to_string(), format!("{act}\n{}", words.join("\n")))];
    let line = Line { argv, env, cwd: Some(dir.join("run")), panic_tag: None, walls: Some(walls(own)) };
    let mut child = spawn(&line, &logs, &[], 4096, Place::NoCaps, &Caps::default()).unwrap();
    let _ = child.wait_for(Duration::from_secs(20), Duration::from_secs(1));
    logs.tail(100).join("\n")
}

/// Runs only as the app of a test below; a plain test run returns at once.
#[test]
fn the_app_behind_the_walls() {
    let Ok(text) = std::env::var(ACTS) else { return };
    let words: Vec<&str> = text.lines().collect();
    match words[0] {
        "files" => tries_files(Path::new(words[1]), words[2], words[3]),
        "ports" => tries_ports([words[1], words[2], words[3]].map(|port| port.parse().unwrap())),
        "sockets" => tries_sockets(),
        other => panic!("{other}"),
    }
}

fn tries_files(at: &Path, other_process: &str, program: &str) {
    let read = |path: &str| fs::read_to_string(at.join(path));
    if let Ok(page) = read("tree/index.php") {
        println!("page:{page}");
    }
    let write = |path: &str, done: &str| {
        if fs::write(at.join(path), "x\n").is_ok() {
            println!("{done}");
        }
    };
    write("own/new", "wrote");
    write("run/new", "ran");
    if let Ok(secret) = read("other/secret") {
        println!("stolen:{secret}");
    }
    write("other/new", "spoiled");
    write("tree/index.php", "changed");
    if fs::read(format!("/proc/{other_process}/environ")).is_ok() {
        println!("environment");
    }
    if fs::read(format!("/proc/{other_process}/cmdline")).is_ok_and(|words| !words.is_empty()) {
        println!("words-of-the-line");
    }
    if Command::new(program).status().is_ok() {
        println!("started");
    }
    println!("end");
}

/// Connects to three ports and listens on three, some of them at more than one address.
fn tries_ports([door, closed, own]: [u16; 3]) {
    use std::{io::ErrorKind, net::{TcpListener, TcpStream}};
    let mut said = Vec::new();
    let mut tell = |done: std::io::Result<String>| match done {
        Ok(word) => said.push(word),
        Err(error) if error.kind() == ErrorKind::PermissionDenied => said.push("kept".to_string()),
        Err(error) => said.push(error.to_string()),
    };
    for (address, port) in [("127.0.0.1", door), ("127.0.0.1", closed), ("127.0.0.2", door), ("0.0.0.0", door)] {
        tell(TcpStream::connect((address, port)).map(|_| "good".to_string()));
    }
    for (address, port) in [("0.0.0.0", own), ("127.0.0.1", closed), ("127.0.0.1", 0), ("192.0.2.7", own)] {
        tell(TcpListener::bind((address, port)).map(|listener| format!("on {}", listener.local_addr().unwrap().ip())));
    }
    println!("{} end", said.join(" "));
}

/// A pair of sockets, the socket `s` of the folder, a network socket, and `io_uring_setup`, which would open sockets without the filter seeing it.
#[allow(unsafe_code)]
fn tries_sockets() {
    use std::{io::{Read, Write}, os::unix::net::UnixStream};
    let (mut one, mut other) = UnixStream::pair().unwrap();
    let mut byte = [0u8; 1];
    one.write_all(b"x").unwrap();
    other.read_exact(&mut byte).unwrap();
    let connected = match UnixStream::connect("s") {
        Ok(_) => "connected".to_string(),
        Err(error) => format!("refused {}", error.raw_os_error().unwrap_or(0)),
    };
    // SAFETY: the calls get numbers. The second one is refused before it reads the address, which is none.
    let (tcp, ring) = unsafe { (libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0), libc::syscall(libc::SYS_io_uring_setup, 1, 0)) };
    let error = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    println!("pair {} {connected} tcp {} ring {ring} {error} end", byte == *b"x", tcp >= 0);
}

#[test]
fn a_process_reaches_its_own_folders_and_nothing_of_another_site() {
    let version = sys::landlock_version();
    let dir = Scratch::new("walls-app");
    let dir = dir.path();
    for folder in ["run", "own", "tree", "other"] {
        fs::create_dir(dir.join(folder)).unwrap();
    }
    fs::write(dir.join("tree/index.php"), "the-page\n").unwrap();
    fs::write(dir.join("other/secret"), "of-another-site").unwrap();
    let walls = |own| Walls { run: vec![own], read: vec![dir.join("tree")], write: vec![dir.join("run"), dir.join("own")], bind: vec![], connect: vec![] };
    let program = azul_testroom::child();
    let said = run(dir, walls, "files", &[dir.display().to_string(), std::process::id().to_string(), program.display().to_string()]);
    for wanted in ["page:the-page", "wrote", "ran", "end"] {
        assert!(said.contains(wanted), "{wanted}: {said}");
    }
    if version == 0 {
        leave_out(Needs::Landlock, "the kernel has none: what the walls keep is not looked at");
        return;
    }
    for never in ["stolen", "spoiled", "changed", "environment", "words-of-the-line", "started"] {
        assert!(!said.contains(never), "{never}: {said}");
    }
    assert_eq!(fs::read_to_string(dir.join("tree/index.php")).unwrap(), "the-page\n");
    // The walls are the ones of the child: this process goes on without any.
    assert_eq!(fs::read_to_string(dir.join("other/secret")).unwrap(), "of-another-site");
    assert!(Command::new(program).status().unwrap().success());
}

#[test]
fn a_process_uses_the_ports_that_are_its_own() {
    let dir = Scratch::new("walls-port");
    let dir = dir.path();
    fs::create_dir(dir.join("run")).unwrap();
    let listeners: Vec<std::net::TcpListener> = (0..2).map(|_| std::net::TcpListener::bind("127.0.0.1:0").unwrap()).collect();
    let ports: Vec<u16> = listeners.iter().map(|listener| listener.local_addr().unwrap().port()).collect();
    let free = { std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port() };
    let walls = |own| Walls { run: vec![own], read: vec![], write: vec![dir.join("run")], bind: vec![free], connect: vec![ports[0]] };
    let said = run(dir, walls, "ports", &[ports[0], ports[1], free].map(|port| port.to_string()));
    // `0.0.0.0` is every address of the machine: the app gets the one that only programs of the machine reach
    assert!(said.contains("good kept kept kept on 127.0.0.1 kept kept kept end"), "{said}");
}

/// The socket of the runner belongs to the user of the apps, and Landlock lets a connection to it through: the filter does not.
#[test]
fn a_process_opens_no_unix_socket_and_may_have_a_pair() {
    let dir = Scratch::new("walls-unix");
    let dir = dir.path();
    fs::create_dir(dir.join("run")).unwrap();
    // even one in a folder that the process may write to
    let socket = dir.join("run/s");
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    std::os::unix::net::UnixStream::connect(&socket).unwrap();
    let walls = |own| Walls { run: vec![own], read: vec![], write: vec![dir.join("run")], bind: vec![], connect: vec![] };
    let said = run(dir, walls, "sockets", &[]);
    assert!(said.contains("pair true refused 97 tcp true ring -1 38 end"), "{said}");
}

/// The variable that makes this test program a process of an app that has got a socket after all.
static ASKS: &str = "AZRUN_ASKS_THE_RUNNER";

#[test]
fn the_app_that_asks_the_runner() {
    use std::io::{Read, Write};
    let Ok(socket) = std::env::var(ASKS) else { return };
    let mut stream = std::os::unix::net::UnixStream::connect(socket).unwrap();
    let _ = stream.write_all(b"GET /v1/state HTTP/1.1\r\nhost: azrun\r\nconnection: close\r\n\r\n");
    let mut said = Vec::new();
    let _ = stream.read_to_end(&mut said);
    println!("the runner said {} bytes", said.len());
}

/// The second wall: the filter of this process lets the connection through (it is the one of a host), and the runner hangs up without an answer.
#[test]
fn a_process_of_an_app_gets_no_answer_from_the_runner() {
    let running = crate::testkit::running(Limits::default());
    assert_eq!(crate::client::get_of_all(&running.socket, "/v1/state").unwrap().status, 200, "who starts both by hand is answered");
    let ask = |walls: bool| {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["the_app_that_asks_the_runner", "--nocapture"]).env(ASKS, &running.socket).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        let ear = walls.then(|| {
            let (rules, ear) = sys::rules(&Walls { run: vec![std::env::current_exe().unwrap()], read: vec!["/proc".into()], ..Walls::default() }, azlin_syscalls::Who::Host).unwrap();
            sys::own_group(&mut command, Some(rules));
            ear
        });
        let done = command.spawn().unwrap().wait_with_output().unwrap();
        drop(ear);
        String::from_utf8_lossy(&done.stdout).into_owned()
    };
    let free = ask(false);
    assert!(free.contains("the runner said ") && !free.contains("said 0 bytes"), "{free}");
    let kept = ask(true);
    assert!(kept.contains("the runner said 0 bytes"), "{kept}");
}

/// The variable that makes this test program the engine of [`what_an_engine_never_needs_is_refused_counted_and_said`].
static TRIES: &str = "AZRUN_TRIES_CALLS";

#[test]
#[allow(unsafe_code)]
fn the_engine_that_tries_calls() {
    if std::env::var(TRIES).is_err() {
        return;
    }
    let parent = std::os::unix::process::parent_id();
    // SAFETY: calls that are refused before they do anything; the signal 0 would only ask whether another one may be sent.
    let errors = unsafe { [libc::syscall(libc::SYS_ptrace, 0, 0, 0, 0), libc::syscall(libc::SYS_socket, libc::AF_ALG, 5, 0), libc::syscall(libc::SYS_socket, libc::AF_ALG, 5, 0), libc::syscall(libc::SYS_tgkill, parent, parent, 0)] }.map(|done| if done < 0 { "refused" } else { "OPEN" });
    println!("tried {}", errors.join(" "));
    // `listen` without a `bind` before it would take a free port on every address. A pair of datagram sockets could send to any socket of this machine.
    let error = |done: libc::c_long| if done < 0 { std::io::Error::last_os_error().raw_os_error().unwrap_or(0) } else { 0 };
    // SAFETY: the calls get numbers and one array of two numbers that lives as long as they run.
    let (v4, v6, pair) = unsafe {
        let listen = |family: libc::c_int| {
            let socket = libc::syscall(libc::SYS_socket, family, libc::SOCK_STREAM, 0);
            assert!(socket >= 0, "a socket of the family {family}");
            error(libc::syscall(libc::SYS_listen, socket, 1))
        };
        let mut two = [0 as libc::c_int; 2];
        (listen(libc::AF_INET), listen(libc::AF_INET6), error(libc::syscall(libc::SYS_socketpair, libc::AF_UNIX, libc::SOCK_DGRAM, 0, two.as_mut_ptr())))
    };
    println!("listen {v4} {v6} pair {pair}");
}

#[test]
fn what_an_engine_never_needs_is_refused_counted_and_said() {
    let dir = Scratch::new("walls-calls");
    let dir = dir.path();
    fs::create_dir(dir.join("run")).unwrap();
    let own = std::env::current_exe().unwrap();
    let walls = Walls { run: vec![own.clone()], read: vec![], write: vec![dir.join("run")], bind: vec![], connect: vec![] };
    let logs = Logs::open(None, &Limits::default());
    let argv = vec![own.display().to_string(), "the_engine_that_tries_calls".to_string(), "--nocapture".to_string()];
    let line = Line { argv, env: vec![(TRIES.to_string(), "1".to_string())], cwd: Some(dir.join("run")), panic_tag: None, walls: Some(walls) };
    let mut child = spawn(&line, &logs, &[], 4096, Place::NoCaps, &Caps::default()).unwrap();
    let _ = child.wait_for(Duration::from_secs(20), Duration::from_secs(1));
    let said = logs.tail(100).join("\n");
    assert!(said.contains("tried refused refused refused refused"), "{said}");
    assert!(said.contains(&format!("listen {0} {0} pair {1}", libc::EACCES, libc::EAFNOSUPPORT)), "{said}");
    assert_eq!(said.matches("a socket of the family 38").count(), 1, "each kind is said once: {said}");
    let view = logs.refusals.view();
    // the signal is refused by Landlock or by the filter for an older kernel, and neither of them counts
    assert_eq!(view["all"], 6, "{view}");
    let times = |key: &str, word: &str| view["kinds"].as_array().unwrap().iter().filter(|kind| kind[key] == word).filter_map(|kind| kind["times"].as_u64()).sum::<u64>();
    assert_eq!((times("name", "ptrace"), times("kind", "address")), (1, 2), "{view}");
}

#[test]
fn an_app_folder_that_is_not_there_is_an_error_and_starts_nothing() {
    if sys::landlock_version() == 0 {
        assert!(sys::rules(&Walls::default(), azlin_syscalls::Who::Engine).is_ok(), "the filter of the calls stands without Landlock too");
        return;
    }
    let why = sys::rules(&Walls { read: vec!["/nonexistent/tree".into()], ..Walls::default() }, azlin_syscalls::Who::Engine).unwrap_err().to_string();
    assert!(why.contains("/nonexistent/tree") && why.contains("the walls of the app"), "{why}");
}
