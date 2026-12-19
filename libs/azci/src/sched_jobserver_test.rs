//! The pool of the host in a FIFO of the build folder, with a client that takes and gives tokens as cargo does.

use super::*;

#[test]
fn the_pool_counts_the_implicit_token_of_each_job() {
    assert_eq!(tokens_for(8, 1000, 0), 8);
    assert_eq!(tokens_for(8, 1000, 3), 5);
    assert_eq!(tokens_for(8, 1500, 2), 10);
    assert_eq!(tokens_for(8, 1250, 0), 10);
    // more jobs than the cap: no token, each job runs on its own one
    assert_eq!(tokens_for(4, 1000, 6), 0);
    assert_eq!(tokens_for(u32::MAX, 8000, 0), MOST_TOKENS);
}

#[test]
fn the_auth_text_names_the_fifo() {
    assert_eq!(auth_of(Path::new("/var/azci/sched/jobserver.fifo")), "fifo:/var/azci/sched/jobserver.fifo");
}

#[cfg(unix)]
mod fifo {
    use std::{
        fs::{self, OpenOptions},
        io::{Read, Write},
        os::unix::fs::{FileTypeExt, OpenOptionsExt, PermissionsExt},
    };

    use super::*;
    use crate::scratch::Scratch;

    fn folder(name: &str) -> Scratch {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-sched-js-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        Scratch::new(folder)
    }

    /// A client as cargo opens it: the path of `--jobserver-auth=fifo:PATH`, for reading and writing.
    fn client(server: &HostJobserver) -> File {
        OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK).open(server.path()).unwrap()
    }

    #[test]
    fn a_fifo_of_mode_0600_is_made_with_the_tokens_in_it() {
        let dir = folder("make");
        let server = HostJobserver::create(&dir, 5).unwrap();
        let meta = fs::metadata(server.path()).unwrap();
        assert!(meta.file_type().is_fifo());
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert_eq!(server.in_pool(), 5);
        assert_eq!(server.idle().unwrap(), 5);
        let env = server.step_env();
        assert_eq!(env[0].0, "CARGO_MAKEFLAGS");
        assert_eq!(env[0].1, format!("-j --jobserver-auth=fifo:{}", server.path().display()));
        assert_eq!(server.engine_env().0, "AZCI_JOBSERVER");
    }

    #[test]
    fn a_token_a_client_takes_is_out_until_it_comes_back() {
        let dir = folder("client");
        let server = HostJobserver::create(&dir, 4).unwrap();
        let mut cargo = client(&server);
        let mut token = [0u8; 1];
        cargo.read_exact(&mut token).unwrap();
        assert_eq!(token[0], b'+');
        assert_eq!(server.out().unwrap(), 1);
        cargo.write_all(&token).unwrap();
        assert_eq!(server.out().unwrap(), 0);
        assert_eq!(server.idle().unwrap(), 4);
    }

    #[test]
    fn the_pool_shrinks_by_the_idle_tokens_and_later_by_the_rest() {
        let dir = folder("shrink");
        let mut server = HostJobserver::create(&dir, 6).unwrap();
        let mut cargo = client(&server);
        let mut held = [0u8; 4];
        cargo.read_exact(&mut held).unwrap();
        // two lie idle: only those go now
        assert_eq!(server.resize(1).unwrap(), 4);
        cargo.write_all(&held).unwrap();
        // the four came back: three of them go
        assert_eq!(server.resize(1).unwrap(), 1);
        assert_eq!(server.idle().unwrap(), 1);
        assert_eq!(server.resize(3).unwrap(), 3);
        assert_eq!(server.idle().unwrap(), 3);
    }

    #[test]
    fn a_refill_brings_back_tokens_a_killed_client_lost() {
        let dir = folder("refill");
        let mut server = HostJobserver::create(&dir, 3).unwrap();
        {
            let mut lost = client(&server);
            let mut token = [0u8; 2];
            lost.read_exact(&mut token).unwrap();
        }
        assert_eq!(server.idle().unwrap(), 1);
        assert_eq!(server.refill(3).unwrap(), 3);
        assert_eq!(server.idle().unwrap(), 3);
        assert_eq!(server.out().unwrap(), 0);
    }

    #[test]
    fn a_stale_fifo_is_replaced_and_the_fifo_goes_with_the_value() {
        let dir = folder("stale");
        fs::write(dir.join("jobserver.fifo"), "left over").unwrap();
        let server = HostJobserver::create(&dir, 1).unwrap();
        let path = server.path().to_path_buf();
        assert!(fs::metadata(&path).unwrap().file_type().is_fifo());
        drop(server);
        assert!(!path.exists());
    }
}
