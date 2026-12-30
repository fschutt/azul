#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use std::{fs, path::Path, process::Command, time::Duration};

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

/// Runs `script` as an app whose engine is the shell, behind `walls`; what it wrote on its standard output.
fn run(dir: &Path, walls: Walls, script: &str) -> String {
    let logs = Logs::open(None, &Limits::default());
    let line = Line { user: crate::users::SiteUser::Runner, argv: ["/bin/sh", "-c", script].map(str::to_string).to_vec(), env: vec![("PATH".to_string(), "/usr/bin:/bin".to_string())], cwd: Some(dir.join("run")), panic_tag: None, walls: Some(walls) };
    let mut child = spawn(&line, &logs, &[], 4096, Place::NoCaps, &Caps::default()).unwrap();
    let _ = child.wait_for(Duration::from_secs(20), Duration::from_secs(1));
    logs.tail(100).join("\n")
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
    let shell = fs::canonicalize("/bin/sh").unwrap();
    let walls = Walls { run: vec![shell], read: vec![dir.join("tree")], write: vec![dir.join("run"), dir.join("own")], bind: vec![], connect: vec![] };
    let (at, sum) = (dir.display(), std::process::id());
    let script = format!("read a < {at}/tree/index.php && echo page:$a; echo x > {at}/own/new && echo wrote; echo x > {at}/run/new && echo ran; (read b < {at}/other/secret && echo stolen:$b) 2>/dev/null; (echo x > {at}/other/new && echo spoiled) 2>/dev/null; (echo x > {at}/tree/index.php && echo changed) 2>/dev/null; (read c < /proc/{sum}/environ && echo environment) 2>/dev/null; (read d < /proc/{sum}/cmdline; [ -n \"$d\" ] && echo words-of-the-line) 2>/dev/null; (/bin/true && echo started) 2>/dev/null; echo end");
    let said = run(dir, walls, &script);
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
    assert!(Command::new("/bin/true").status().unwrap().success());
}

#[test]
fn a_process_uses_the_ports_that_are_its_own() {
    if !Path::new("/usr/bin/python3").exists() {
        leave_out(Needs::Python, "/usr/bin/python3");
        return;
    }
    let dir = Scratch::new("walls-port");
    let dir = dir.path();
    fs::create_dir(dir.join("run")).unwrap();
    let listeners: Vec<std::net::TcpListener> = (0..2).map(|_| std::net::TcpListener::bind("127.0.0.1:0").unwrap()).collect();
    let ports: Vec<u16> = listeners.iter().map(|listener| listener.local_addr().unwrap().port()).collect();
    let free = { std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port() };
    let python = fs::canonicalize("/usr/bin/python3").unwrap();
    let shell = fs::canonicalize("/bin/sh").unwrap();
    let walls = Walls { run: vec![shell, python.clone()], read: vec!["/usr".into()], write: vec![dir.join("run")], bind: vec![free], connect: vec![ports[0]] };
    let program = "import socket, sys\ndoor, closed, own = sys.argv[1:]\nfor kind, at, port in (('to', '127.0.0.1', door), ('to', '127.0.0.1', closed), ('to', '127.0.0.2', door), ('to', '0.0.0.0', door), ('on', '0.0.0.0', own), ('on', '127.0.0.1', closed), ('on', '127.0.0.1', '0'), ('on', '192.0.2.7', own)):\n    s = socket.socket()\n    try:\n        if kind == 'to': s.connect((at, int(port))); print('good', end=' ')\n        else: s.bind((at, int(port))); s.listen(); print('on', s.getsockname()[0], end=' ')\n    except PermissionError: print('kept', end=' ')\nprint('end')";
    fs::write(dir.join("run/p.py"), program).unwrap();
    let said = run(dir, walls, &format!("exec {} -I -S p.py {} {} {free}", python.display(), ports[0], ports[1]));
    // `0.0.0.0` is every address of the machine: the app gets the one that only programs of the machine reach
    assert!(said.contains("good kept kept kept on 127.0.0.1 kept kept kept end"), "{said}");
}

/// The socket of the runner belongs to the user of the apps, and Landlock lets a connection to it through: the filter does not.
#[test]
fn a_process_opens_no_unix_socket_and_may_have_a_pair() {
    if !Path::new("/usr/bin/python3").exists() {
        leave_out(Needs::Python, "/usr/bin/python3");
        return;
    }
    let dir = Scratch::new("walls-unix");
    let dir = dir.path();
    fs::create_dir(dir.join("run")).unwrap();
    // even one in a folder that the process may write to
    let socket = dir.join("run/s");
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    std::os::unix::net::UnixStream::connect(&socket).unwrap();
    let python = fs::canonicalize("/usr/bin/python3").unwrap();
    let walls = Walls { run: vec![fs::canonicalize("/bin/sh").unwrap(), python.clone()], read: vec!["/usr".into()], write: vec![dir.join("run")], bind: vec![], connect: vec![] };
    let program = "import ctypes, socket\na, b = socket.socketpair(); a.send(b'x'); print('pair', b.recv(1) == b'x', end=' ')\ntry:\n    s = socket.socket(socket.AF_UNIX); s.connect('s'); print('connected', end=' ')\nexcept OSError as e: print('refused', e.errno, end=' ')\nsocket.socket().close(); print('tcp', end=' ')\nc = ctypes.CDLL(None, use_errno=True); print('ring', c.syscall(425, 1, 0), ctypes.get_errno(), 'end')";
    fs::write(dir.join("run/p.py"), program).unwrap();
    let said = run(dir, walls, &format!("exec {} -I -S p.py", python.display()));
    assert!(said.contains("pair True refused 97 tcp ring -1 38 end"), "{said}");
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
    assert_eq!(crate::client::get(&running.socket, "/v1/state").unwrap().status, 200, "who starts both by hand is answered");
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
    let line = Line { user: crate::users::SiteUser::Runner, argv, env: vec![(TRIES.to_string(), "1".to_string())], cwd: Some(dir.join("run")), panic_tag: None, walls: Some(walls) };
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
