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
    let line = Line { argv: ["/bin/sh", "-c", script].map(str::to_string).to_vec(), env: vec![("PATH".to_string(), "/usr/bin:/bin".to_string())], cwd: Some(dir.join("run")), panic_tag: None, walls: Some(walls) };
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
    let script = format!("read a < {at}/tree/index.php && echo page:$a; echo x > {at}/own/new && echo wrote; echo x > {at}/run/new && echo ran; (read b < {at}/other/secret && echo stolen:$b) 2>/dev/null; (echo x > {at}/other/new && echo spoiled) 2>/dev/null; (echo x > {at}/tree/index.php && echo changed) 2>/dev/null; (read c < /proc/{sum}/environ && echo environment) 2>/dev/null; (/bin/true && echo started) 2>/dev/null; echo end");
    let said = run(dir, walls, &script);
    for wanted in ["page:the-page", "wrote", "ran", "end"] {
        assert!(said.contains(wanted), "{wanted}: {said}");
    }
    if version == 0 {
        leave_out(Needs::Landlock, "the kernel has none: what the walls keep is not looked at");
        return;
    }
    for never in ["stolen", "spoiled", "changed", "environment", "started"] {
        assert!(!said.contains(never), "{never}: {said}");
    }
    assert_eq!(fs::read_to_string(dir.join("tree/index.php")).unwrap(), "the-page\n");
    // The walls are the ones of the child: this process goes on without any.
    assert_eq!(fs::read_to_string(dir.join("other/secret")).unwrap(), "of-another-site");
    assert!(Command::new("/bin/true").status().unwrap().success());
}

#[test]
fn a_process_uses_the_ports_that_are_its_own() {
    if sys::landlock_version() < 4 {
        leave_out(Needs::Landlock, "the ports need its version 4");
        return;
    }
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
    let program = "import socket,sys\nfor kind, port in (('to', int(sys.argv[1])), ('to', int(sys.argv[2])), ('on', int(sys.argv[3])), ('on', 0)):\n    s = socket.socket()\n    try:\n        s.connect(('127.0.0.1', port)) if kind == 'to' else s.bind(('127.0.0.1', port)); print('good', end=' ')\n    except PermissionError: print('kept', end=' ')\nprint('end')";
    fs::write(dir.join("run/p.py"), program).unwrap();
    let said = run(dir, walls, &format!("exec {} -I -S p.py {} {} {free}", python.display(), ports[0], ports[1]));
    assert!(said.contains("good kept good kept end"), "{said}");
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

#[test]
fn an_app_folder_that_is_not_there_is_an_error_and_starts_nothing() {
    if sys::landlock_version() == 0 {
        assert!(sys::rules(&Walls::default()).unwrap().is_some(), "the filter of the calls stands without Landlock too");
        return;
    }
    let why = sys::rules(&Walls { read: vec!["/nonexistent/tree".into()], ..Walls::default() }).unwrap_err().to_string();
    assert!(why.contains("/nonexistent/tree") && why.contains("the walls of the app"), "{why}");
}

#[test]
fn the_word_for_the_state_is_the_one_of_the_kernel() {
    assert_eq!([0, 1, 3, 4, 7].map(Kept::of_landlock), [Kept::EngineOnly, Kept::Files, Kept::Files, Kept::FilesAndPorts, Kept::FilesAndPorts]);
    for kept in Kept::ALL {
        assert_eq!(Kept::of_word(kept.word()), Some(kept));
    }
    assert_eq!((Kept::of_word(""), Kept::of_word("files and more")), (None, None));
}
