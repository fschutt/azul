//! A private key held in memory only, given to the computer's own OpenSSH.
//!
//! OpenSSH wants a key file. The app keeps the key in the key store and in memory and writes no
//! such file. So each [`AgentSsh`] starts an `ssh-agent` of its own (`ssh-agent -D -a <socket>`,
//! the socket in a folder only the user can enter), hands it the key on the standard input of
//! `ssh-add -` (never an argument), and points every `ssh` and `scp` at the agent with the
//! environment variable `SSH_AUTH_SOCK`. `ssh` is given the PUBLIC half as its identity file
//! (`-i key.pub` with `IdentitiesOnly=yes`), so the agent signs and the private key never leaves
//! the agent. When the value is dropped the agent is stopped and its folder is removed.
//!
//! The only files this makes are the socket and the public key line, in a folder named
//! `azl-<random>` of the temporary folder with mode 0700. A computer without `ssh-agent` (Windows
//! has none that can do this) gets `azworkspace-ssh-agent-unavailable`; the app then uses the
//! transport of its own (`ssh_russh`), which takes the key in memory as well.

use std::{
    ffi::OsStr,
    fmt, fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use azlin_run_program::{self as run, Env, Program, Run, Running, Time, Zeroizing, SYSTEM};

use crate::{
    policy::{choose_kex, KexList, PeerRule},
    ssh::{run_program_env, Command, HostKey, KeyKind, OpenSsh, Output, Reached, SshTransport, Target},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The `ssh-agent` of one transport: its process, its socket and the public key line.
struct PrivateAgent {
    dir: PathBuf,
    socket: PathBuf,
    public_file: PathBuf,
    /// Dropping it ends the agent.
    _agent: Running,
}

impl Drop for PrivateAgent {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.socket);
        let _ = fs::remove_file(&self.public_file);
        let _ = fs::remove_dir(&self.dir);
    }
}

#[cfg(unix)]
fn make_private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(dir)
}

#[cfg(not(unix))]
fn make_private_dir(dir: &Path) -> std::io::Result<()> {
    fs::create_dir(dir)
}

impl PrivateAgent {
    fn start(parent: &Path, agent_program: &str, add_program: &str, key: &Secret) -> Outcome<PrivateAgent> {
        let unavailable = || Words::new("azworkspace-ssh-agent-unavailable");
        if !cfg!(unix) {
            return Err(unavailable());
        }
        let mut random = [0u8; 6];
        getrandom::getrandom(&mut random).map_err(|_| Words::new("azworkspace-ssh-random-failed"))?;
        let name: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let dir = parent.join(format!("azl-{name}"));
        make_private_dir(&dir).map_err(|_| unavailable())?;
        let socket = dir.join("agent");
        let words = [OsStr::new("-D"), OsStr::new("-a"), socket.as_os_str()];
        let because = "it holds the key as long as the transport is there";
        let started = Run::new(Program::named(agent_program), words, Env::ours(&[SYSTEM]), Time::NoLimit { because });
        let running = match started.out(run::Output::Dropped).err(run::Output::Dropped).start() {
            Ok(running) => running,
            Err(_) => {
                let _ = fs::remove_dir(&dir);
                return Err(unavailable());
            }
        };
        // from here on dropping the value stops the agent and removes the folder
        let agent = PrivateAgent { public_file: dir.join("key.pub"), dir, socket, _agent: running };
        let deadline = Instant::now() + Duration::from_secs(5);
        while !agent.socket.exists() {
            if Instant::now() >= deadline {
                return Err(unavailable());
            }
            thread::sleep(Duration::from_millis(20));
        }
        let env = [("SSH_AUTH_SOCK", agent.socket.as_path())];
        let added = run_program_env(add_program, &["-".to_string()], &env, key.expose().as_bytes(), Duration::from_secs(10), 64 * 1024);
        match added {
            Ok(Some(raw)) if raw.code == 0 => {}
            Ok(_) => return Err(Words::new("azworkspace-ssh-key-unusable")),
            Err(_) => return Err(unavailable()),
        }
        let listed = run_program_env(add_program, &["-L".to_string()], &env, &[], Duration::from_secs(10), 64 * 1024);
        let public = match listed {
            Ok(Some(raw)) if raw.code == 0 => String::from_utf8_lossy(&raw.stdout).lines().next().unwrap_or_default().trim().to_string(),
            _ => return Err(Words::new("azworkspace-ssh-key-unusable")),
        };
        if public.is_empty() {
            return Err(Words::new("azworkspace-ssh-key-unusable"));
        }
        // the public half is no secret: it names the key `ssh` asks the agent to sign with
        fs::write(&agent.public_file, format!("{public}\n")).map_err(|_| unavailable())?;
        Ok(agent)
    }
}

/// The computer's OpenSSH with a key that lives in memory only: see the module.
pub struct AgentSsh {
    /// The programs `ssh`, `scp` and `ssh-keyscan` and the caps.
    pub ssh: OpenSsh,
    /// The key exchanges offered; `None`: the client's own list.
    pub kex: Option<KexList>,
    agent: PrivateAgent,
}

impl fmt::Debug for AgentSsh {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentSsh").field("ssh", &self.ssh).field("kex", &self.kex).finish_non_exhaustive()
    }
}

impl AgentSsh {
    /// A transport for one server with the post-quantum rule of [`choose_kex`]. `rule` is the
    /// server's exception, if it has one.
    ///
    /// # Errors
    ///
    /// `azworkspace-ssh-no-client`, `azworkspace-ssh-local-no-pq-kex` (see [`choose_kex`]),
    /// `azworkspace-ssh-agent-unavailable`, or `azworkspace-ssh-key-unusable` when the agent
    /// refuses the key.
    pub fn new(ssh: OpenSsh, rule: Option<&PeerRule>, now: u64, key: &Secret) -> Outcome<AgentSsh> {
        let local = ssh.supported_kex()?;
        let kex = choose_kex(&local, rule, now)?;
        AgentSsh::start(ssh, Some(kex), key, "ssh-agent", "ssh-add")
    }

    /// A transport with the named programs for the agent and for `ssh-add`, and the given key
    /// exchange list (`None`: the client's own). For tools that choose their own programs.
    ///
    /// # Errors
    ///
    /// `azworkspace-ssh-agent-unavailable`, or `azworkspace-ssh-key-unusable`.
    pub fn start(ssh: OpenSsh, kex: Option<KexList>, key: &Secret, agent_program: &str, add_program: &str) -> Outcome<AgentSsh> {
        AgentSsh::start_in(&std::env::temp_dir(), ssh, kex, key, agent_program, add_program)
    }

    /// As [`AgentSsh::start`], with the folder of the agent made inside `parent` (the temporary
    /// folder for [`AgentSsh::start`]). A test that counts the folders gives itself a parent.
    ///
    /// # Errors
    ///
    /// `azworkspace-ssh-agent-unavailable`, or `azworkspace-ssh-key-unusable`.
    pub fn start_in(parent: &Path, ssh: OpenSsh, kex: Option<KexList>, key: &Secret, agent_program: &str, add_program: &str) -> Outcome<AgentSsh> {
        let agent = PrivateAgent::start(parent, agent_program, add_program, key)?;
        Ok(AgentSsh { ssh, kex, agent })
    }

    /// The socket of the agent (a path in a private folder; never the key).
    #[must_use]
    pub fn socket(&self) -> &Path {
        &self.agent.socket
    }

    /// The target with the public key file of the agent as its identity.
    fn target_for(&self, target: &Target) -> Target {
        Target { key_path: self.agent.public_file.clone(), ..target.clone() }
    }
}

impl SshTransport for AgentSsh {
    fn scan_host_key(&self, host: &str, port: u16) -> Outcome<HostKey> {
        self.ssh.scan_host_key(host, port)
    }

    fn scan_host_keys(&self, host: &str, port: u16) -> Outcome<Vec<HostKey>> {
        self.ssh.scan_host_keys(host, port)
    }

    fn scan_host_keys_of(&self, host: &str, port: u16, kinds: &[KeyKind]) -> Outcome<Vec<HostKey>> {
        self.ssh.scan_host_keys_of(host, port, kinds)
    }

    fn run(&self, target: &Target, script: &str, timeout: Duration) -> Outcome<Output> {
        self.ssh.run_with(&self.target_for(target), script, timeout, self.kex.as_ref(), &[("SSH_AUTH_SOCK", self.agent.socket.as_path())])
    }

    fn start(&self, target: &Target, command: Command, input: Zeroizing<Vec<u8>>, timeout: Duration) -> Reached<Words> {
        self.ssh.start_with(&self.target_for(target), command, &input, timeout, self.kex.as_ref(), &[("SSH_AUTH_SOCK", self.agent.socket.as_path())])
    }

    fn copy_file(&self, target: &Target, local: &Path, remote: &str, timeout: Duration) -> Outcome<()> {
        self.ssh.copy_with(&self.target_for(target), local, remote, timeout, self.kex.as_ref(), &[("SSH_AUTH_SOCK", self.agent.socket.as_path())])
    }
}
