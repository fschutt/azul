//! One GNU make jobserver for the whole host: a named FIFO in the node's AzCI folder that holds one byte for each token.
//!
//! Cargo and rustc read `CARGO_MAKEFLAGS` (`--jobserver-auth=fifo:PATH`, cargo 1.76 and later, the `jobserver` crate 0.1.27 and
//! later) and take their tokens from it instead of making a pool of their own. Every job of the host draws from this one pool,
//! so a token that one job gives back is taken by the next rustc of any job: the cores stay busy while one job links or waits.
//! Each process that holds the jobserver keeps one implicit token of its own, so a pool of `T` tokens runs about `T` plus the
//! number of jobs at once ([`tokens_for`] counts them).
//!
//! The native lane gives the variables to the step ([`HostJobserver::step_env`]). A guest cannot open a host FIFO: the WASIX
//! targets have no cross-process jobserver in the `jobserver` crate, so the engine takes a token at the spawn of a guest process
//! (`AZCI_JOBSERVER`, [`HostJobserver::engine_env`]) and gives it back when the process ends (DESIGN.md, hook H2).
//!
//! The pool is resized while jobs run ([`HostJobserver::resize`]): it grows by writing bytes and shrinks by reading idle ones
//! back. Tokens a client holds cannot be taken; they come back as the client gives them up and the next resize takes them. A
//! process that is killed while it holds tokens loses them; [`HostJobserver::refill`] puts the pool back to its size when no job
//! runs. The value owns the FIFO and removes it when dropped.

use std::{
    fs::File,
    io,
    path::{Path, PathBuf},
};

/// The bytes of the pool: what GNU make writes.
const TOKEN: u8 = b'+';
/// The most tokens a pool holds; a pipe buffer holds 64 KiB on Linux and 16 KiB or more on macOS.
pub const MOST_TOKENS: u32 = 4096;

/// The tokens of the pool for `cores` logical cores at `cap_milli` thousandths of them while `running` jobs each hold their
/// implicit token.
pub fn tokens_for(cores: u32, cap_milli: u32, running: u32) -> u32 {
    let pool = (u64::from(cores) * u64::from(cap_milli) + 500) / 1000;
    u32::try_from(pool).unwrap_or(u32::MAX).saturating_sub(running).min(MOST_TOKENS)
}

/// The text of `--jobserver-auth` for a FIFO.
pub fn auth_of(path: &Path) -> String {
    format!("fifo:{}", path.display())
}

/// The host's pool.
#[derive(Debug)]
pub struct HostJobserver {
    path: PathBuf,
    /// Opened for reading and writing, without blocking: the FIFO stays open while the value lives, and a read of an empty
    /// FIFO ends at once.
    fifo: File,
    /// The tokens this value put in the pool and has not taken back: idle in the FIFO or held by a client.
    in_pool: u32,
}

impl HostJobserver {
    /// Makes the FIFO `jobserver.fifo` in `dir` (mode 0600; a FIFO left by an earlier run is replaced) and puts `tokens` in it.
    #[cfg(unix)]
    pub fn create(dir: &Path, tokens: u32) -> io::Result<HostJobserver> {
        use std::{ffi::CString, fs::OpenOptions, os::unix::ffi::OsStrExt, os::unix::fs::OpenOptionsExt};
        let path = dir.join("jobserver.fifo");
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let name = CString::new(path.as_os_str().as_bytes()).map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "a NUL in the path"))?;
        // SAFETY: `name` is a valid C string that lives for the call.
        if unsafe { libc::mkfifo(name.as_ptr(), 0o600) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let fifo = OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK).open(&path)?;
        let mut server = HostJobserver { path, fifo, in_pool: 0 };
        server.resize(tokens)?;
        Ok(server)
    }

    #[cfg(not(unix))]
    pub fn create(_dir: &Path, _tokens: u32) -> io::Result<HostJobserver> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "the host jobserver needs a FIFO, which this system has not"))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The variables of a native step: cargo reads `CARGO_MAKEFLAGS`, make and the `cc` crate read `MAKEFLAGS`.
    pub fn step_env(&self) -> [(String, String); 2] {
        let flags = format!("-j --jobserver-auth={}", auth_of(&self.path));
        [("CARGO_MAKEFLAGS".to_string(), flags.clone()), ("MAKEFLAGS".to_string(), flags)]
    }

    /// The variable of the engine: the patched Wasmer takes a token of this pool for each process a guest spawns.
    pub fn engine_env(&self) -> (String, String) {
        ("AZCI_JOBSERVER".to_string(), auth_of(&self.path))
    }

    /// The tokens this value put in the pool and has not taken back.
    pub fn in_pool(&self) -> u32 {
        self.in_pool
    }

    /// The tokens that lie idle in the FIFO now.
    #[cfg(unix)]
    pub fn idle(&self) -> io::Result<u32> {
        use std::os::unix::io::AsRawFd;
        let mut bytes: libc::c_int = 0;
        // SAFETY: FIONREAD writes one c_int to the pointer, which points at `bytes`.
        if unsafe { libc::ioctl(self.fifo.as_raw_fd(), libc::FIONREAD, &mut bytes as *mut libc::c_int) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(u32::try_from(bytes.max(0)).unwrap_or(u32::MAX))
    }

    #[cfg(not(unix))]
    pub fn idle(&self) -> io::Result<u32> {
        Ok(0)
    }

    /// The tokens clients hold now: the pool less what lies idle.
    pub fn out(&self) -> io::Result<u32> {
        Ok(self.in_pool.saturating_sub(self.idle()?))
    }

    /// Takes up to `wanted` idle tokens out of the FIFO; the answer is how many it took.
    fn take(&mut self, wanted: u32) -> io::Result<u32> {
        use std::io::Read;
        let mut taken = 0u32;
        let mut buffer = [0u8; 256];
        while taken < wanted {
            let chunk = (wanted - taken).min(buffer.len() as u32) as usize;
            match (&self.fifo).read(&mut buffer[..chunk]) {
                Ok(0) => break,
                Ok(n) => taken += n as u32,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(taken)
    }

    fn put(&mut self, count: u32) -> io::Result<()> {
        use std::io::Write;
        let bytes = vec![TOKEN; count as usize];
        (&self.fifo).write_all(&bytes)
    }

    /// Brings the pool towards `target` tokens (at most [`MOST_TOKENS`]): writes the ones that are missing, or takes back the idle
    /// ones that are too many. The answer is the size of the pool after the call; it stays above `target` while clients hold the
    /// tokens that would have to go.
    pub fn resize(&mut self, target: u32) -> io::Result<u32> {
        let target = target.min(MOST_TOKENS);
        if target > self.in_pool {
            self.put(target - self.in_pool)?;
            self.in_pool = target;
        } else if target < self.in_pool {
            let taken = self.take(self.in_pool - target)?;
            self.in_pool -= taken;
        }
        Ok(self.in_pool)
    }

    /// When no job runs: empties the FIFO and puts `target` tokens in it, so that tokens lost with a killed process come back and
    /// bytes a stray writer added go away.
    pub fn refill(&mut self, target: u32) -> io::Result<u32> {
        while self.take(MOST_TOKENS)? > 0 {}
        self.in_pool = 0;
        self.resize(target)
    }
}

impl Drop for HostJobserver {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
#[path = "sched_jobserver_test.rs"]
mod tests;
