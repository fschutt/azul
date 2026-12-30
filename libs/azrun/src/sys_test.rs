use std::{fs, net::TcpStream, os::unix::net::UnixStream, thread};

use super::split;
use crate::testkit::Scratch;

/// The walls belong to the thread that builds them, so the thread of this test ends with them and the others go on.
#[test]
fn the_walls_of_the_kernel_stand_without_the_ones_of_the_engine() {
    let has = fs::read_to_string("/sys/kernel/security/lsm").unwrap_or_default().contains("landlock");
    let dir = Scratch::new("walls");
    let (tree, other) = (dir.path().join("tree"), dir.path().join("other"));
    fs::create_dir(&tree).unwrap();
    fs::write(tree.join("a.php"), "<?php").unwrap();
    fs::write(&other, "a secret of another site").unwrap();
    let socket = dir.path().join("s.sock");
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    UnixStream::connect(&socket).unwrap();
    let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = tcp.local_addr().unwrap().port();
    let program = azul_testroom::child();
    assert!(std::process::Command::new(&program).status().unwrap().success());
    let checked = {
        let (tree, other, dir) = (tree.clone(), other.clone(), dir.path().to_path_buf());
        thread::spawn(move || {
            let version = split::confine(&tree).unwrap();
            assert_eq!(version > 0, has, "version {version}");
            if version == 0 {
                return;
            }
            assert_eq!(fs::read_to_string(tree.join("a.php")).unwrap(), "<?php");
            assert_eq!(fs::read_dir(&tree).unwrap().count(), 1);
            assert!(fs::read_to_string(&other).is_err() && fs::read_to_string("/etc/passwd").is_err() && fs::read_dir(&dir).is_err());
            assert!(fs::write(tree.join("a.php"), "x").is_err() && fs::write(tree.join("b.php"), "x").is_err() && fs::write(dir.join("c"), "x").is_err());
            assert!(fs::remove_file(tree.join("a.php")).is_err() && fs::rename(tree.join("a.php"), tree.join("b.php")).is_err() && fs::create_dir(tree.join("d")).is_err());
            assert!(std::process::Command::new(&program).status().is_err());
            // The socket of the runner belongs to the same user, and Landlock does not look at a connection to it.
            assert_eq!(UnixStream::connect(&socket).unwrap_err().raw_os_error(), Some(97));
            if version >= 4 {
                assert!(TcpStream::connect(("127.0.0.1", port)).is_err() && std::net::TcpListener::bind("127.0.0.1:0").is_err());
            }
        })
        .join()
    };
    assert!(checked.is_ok());
    assert_eq!(fs::read_to_string(tree.join("a.php")).unwrap(), "<?php");
}

#[test]
fn a_process_with_threads_is_not_split() {
    let threads = crate::room::holds(std::process::id()).unwrap().threads;
    assert!(threads > 1);
    assert!(split::fork(threads).unwrap_err().to_string().contains("threads run"));
}
