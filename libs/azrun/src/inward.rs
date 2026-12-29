//! The connections of the runner into its apps, and those of the apps to its doors.
//!
//! On Linux and a Mac they are ports of the loopback. An app on Windows is in a container that reaches no network, not even the one of its own machine
//! ([`crate::walls_windows`]). There a port is a unix socket with the number as its name, in a folder that only the version of the app and the runner open.
//! The engine makes 127.0.0.1 out of it (`--net-loopback=FOLDER`), so the program of the app sees ports as everywhere.

#[cfg(unix)]
mod system {
    use std::{
        io,
        net::{Ipv4Addr, TcpListener, TcpStream},
        path::Path,
        time::Duration,
    };

    /// A port of the loopback needs no preparation, so this holds nothing. On Windows it is the folder with the sockets.
    #[derive(Debug)]
    pub struct Inward;

    impl Inward {
        /// # Errors
        ///
        /// None on this system.
        pub fn open(_run_dir: &Path) -> io::Result<Inward> {
            Ok(Inward)
        }
    }

    /// A door that apps connect to.
    #[derive(Debug)]
    pub struct Listener(TcpListener);

    impl Listener {
        /// # Errors
        ///
        /// The one of the system.
        pub fn bind(port: u16, _run_dir: &Path) -> io::Result<Listener> {
            TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map(Listener)
        }

        /// # Errors
        ///
        /// The one of the system.
        pub fn accept(&self) -> io::Result<TcpStream> {
            self.0.accept().map(|(stream, _)| stream)
        }
    }

    /// Connects to a door, so that whoever waits in [`Listener::accept`] looks up.
    pub fn wake(port: u16, _run_dir: &Path) {
        // drop: a door that is gone waits for nobody
        let _ = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(1));
    }
}

#[cfg(windows)]
mod system {
    use std::{
        fs::{self, File, OpenOptions},
        io,
        net::TcpStream,
        os::windows::fs::OpenOptionsExt,
        path::{Path, PathBuf},
    };

    use azlin_sdt::{suite::Suite, text::hex};

    use crate::{
        mounts::make_private_dir,
        os::net::{UnixListener, UnixStream},
    };

    /// The folder with the ports of a version: with a short name, because the path of a socket has at most 107 bytes. `run_dir` is `HOME/run/SITE/VERSION`.
    #[must_use]
    pub fn folder(run_dir: &Path) -> PathBuf {
        let home = run_dir.ancestors().nth(3).unwrap_or(run_dir);
        home.join("s").join(&hex(&Suite::V1.digest(&[run_dir.as_os_str().as_encoded_bytes()]))[..16])
    }

    /// The folder, for as long as this lives.
    #[derive(Debug)]
    pub struct Inward {
        folder: PathBuf,
        /// A file in it that nobody can take away while it is open: a folder that is not empty cannot be turned into a link to another one.
        stays: Option<File>,
    }

    impl Inward {
        /// Makes the folder anew.
        ///
        /// # Errors
        ///
        /// The one of the system.
        pub fn open(run_dir: &Path) -> io::Result<Inward> {
            let folder = folder(run_dir);
            match fs::remove_dir_all(&folder) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                Ok(()) | Err(_) => {}
            }
            make_private_dir(&folder)?;
            let stays = OpenOptions::new().write(true).create_new(true).share_mode(0).open(folder.join("stays"))?;
            Ok(Inward { folder, stays: Some(stays) })
        }
    }

    impl Drop for Inward {
        fn drop(&mut self) {
            self.stays = None;
            // drop: what stays is taken away before the next start of this version
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    /// A door that apps connect to.
    #[derive(Debug)]
    pub struct Listener(UnixListener);

    impl Listener {
        /// # Errors
        ///
        /// The one of the system.
        pub fn bind(port: u16, run_dir: &Path) -> io::Result<Listener> {
            UnixListener::bind(folder(run_dir).join(port.to_string())).map(Listener)
        }

        /// # Errors
        ///
        /// The one of the system.
        pub fn accept(&self) -> io::Result<TcpStream> {
            self.0.accept().map(|(stream, _)| stream.into_tcp())
        }
    }

    /// Connects to the port of a version. A program that listens on IPv6 only has a name of its own there.
    ///
    /// The app may write into the folder. So a link in the place of its socket is not followed, and a connection that arrives at this runner is closed: else
    /// an app could have its visitors talk to the socket that the runner takes its orders from.
    ///
    /// # Errors
    ///
    /// The one of the system; [`io::ErrorKind::ConnectionRefused`] when nobody listens there.
    pub fn call(port: u16, folder: &Path) -> io::Result<TcpStream> {
        call_not(std::process::id(), port, folder)
    }

    /// [`call`], where `own` is the process that no connection may arrive at.
    pub(super) fn call_not(own: u32, port: u16, folder: &Path) -> io::Result<TcpStream> {
        for name in [port.to_string(), format!("{port}.6")] {
            let path = folder.join(name);
            let Ok(about) = fs::symlink_metadata(&path) else { continue };
            if about.file_type().is_symlink() {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            let stream = UnixStream::connect(&path)?;
            if stream.peer_process()? == own {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            return Ok(stream.into_tcp());
        }
        Err(io::ErrorKind::ConnectionRefused.into())
    }

    /// Connects to a door, so that whoever waits in [`Listener::accept`] looks up.
    pub fn wake(port: u16, run_dir: &Path) {
        // drop: a door that is gone waits for nobody
        let _ = UnixStream::connect(folder(run_dir).join(port.to_string()));
    }
}

pub use system::*;

#[cfg(all(test, windows))]
#[path = "inward_test.rs"]
mod tests;
