//! Nodes: other Linux machines, reached with the system's ssh. `node add` copies a static
//! AzCI there; `--node <name>` then runs the same command line on it. A node is a file
//! `<root>/nodes/<name>`. No sudo, no service on the node.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
};

use azlin_mesh_requests::MACHINE_NAME_MAX;
use azul_crypto::hash::HashRole;

use crate::{
    cache::{id_of, LONGEST_SOCKET_PATH, SSH_SOCKET_SUFFIX},
    github,
    clock::now_ms,
    host_key,
    job::{Spec, Status, Store},
    lost::{self, Health},
    profile::Back,
    program_source,
    runner, runtime,
    shell::quote,
    split::Outcome,
    ssh_kex::{self, Kex},
};

/// The letters of a hash in the name of a control socket (`cm-` and these).
const SOCKET_LETTERS: usize = 12;
/// The letters of a hash of the store root in the name of the short folder under the home of the user.
const FOLDER_LETTERS: usize = 8;

/// The home folder of the user, `None` when `HOME` is empty or missing.
fn user_home() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|home| !home.is_empty()).map(PathBuf::from)
}

/// Does the name of a control socket in `folder` fit a Unix socket, with the letters that ssh adds while it binds the socket?
fn socket_fits(folder: &Path) -> bool {
    folder.join(format!("cm-{}", "x".repeat(SOCKET_LETTERS))).as_os_str().len() + SSH_SOCKET_SUFFIX <= LONGEST_SOCKET_PATH
}

/// The folder for the control sockets of ssh, for the store at `root`: `<root>/ssh`. A root that is too deep for the name of a socket
/// gets a folder of 8 letters of a hash of the root under `<home>/.azlin/ssh`, so that one root keeps one folder. `Err` names why no
/// folder fits.
pub(crate) fn control_folder(root: &Path, home: Option<&Path>) -> Result<PathBuf, String> {
    let own = root.join("ssh");
    if socket_fits(&own) {
        return Ok(own);
    }
    let most = LONGEST_SOCKET_PATH - SSH_SOCKET_SUFFIX - "/cm-".len() - SOCKET_LETTERS;
    let Some(home) = home else {
        return Err(format!(
            "the folder {} is too long for the name of a socket (at most {most} bytes) and this user has no home folder for a shorter one",
            own.display()
        ));
    };
    let id = id_of(HashRole::Content, &[root.as_os_str().as_encoded_bytes()]);
    let hex = id.split_once('-').map_or(id.as_str(), |(_, hex)| hex);
    let short = home.join(".azlin").join("ssh").join(&hex[..hex.len().min(FOLDER_LETTERS)]);
    if socket_fits(&short) {
        Ok(short)
    } else {
        Err(format!(
            "the folders {} and {} are too long for the name of a socket (at most {most} bytes)",
            own.display(),
            short.display()
        ))
    }
}

/// The line that says the commands of a node cannot share a connection in this store, with the reason; `None` when a folder fits.
pub(crate) fn mux_off_line(root: &Path, home: Option<&Path>) -> Option<String> {
    control_folder(root, home).err().map(|why| format!("ssh mux off: {why}"))
}

/// Says once for a run, on stderr, that the commands of a node cannot share a connection.
pub(crate) fn say_mux_off(store: &Store) {
    if let Some(line) = mux_off_line(&store.root, user_home().as_deref()) {
        eprintln!("AzCI: {line}");
    }
}

/// Where `node add` puts AzCI on the node.
const THERE: &str = "\"$HOME\"/.local/bin/azci";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub name: String,
    /// `user@host`
    pub login: String,
    pub port: u16,
    pub key: PathBuf,
    /// The folder for the control sockets of ssh (`<root>/ssh`): the commands of one node share one connection. `None` for a node
    /// that was made without a store.
    pub control: Option<PathBuf>,
    /// The `known_hosts` of the store, when it holds a key for this host: ssh then takes that key and no other. `None`: nobody confirmed a
    /// key for the host here, and ssh keeps to the `known_hosts` of the user.
    pub pins: Option<PathBuf>,
    /// The key exchanges ssh offers the node: the post-quantum ones, and after them the classical default only for a node added with
    /// `--allow-classical-kex` (see [`crate::ssh_kex`]).
    pub kex: Kex,
}

/// `user@host[:port]`
pub fn parse_target(target: &str) -> Result<(String, u16), String> {
    let (login, port) = match target.rsplit_once(':') {
        Some((login, port)) => {
            let port = port.parse().map_err(|_| format!("{port:?} is not a port"))?;
            (login, port)
        }
        None => (target, 22),
    };
    let complete = login
        .split_once('@')
        .is_some_and(|(user, host)| !user.is_empty() && !host.is_empty());
    // a leading `-` would be read by ssh as an option
    if !complete || login.starts_with('-') || login.contains(char::is_whitespace) {
        return Err(format!("{target:?} is not user@host[:port]"));
    }
    Ok((login.to_string(), port))
}

/// What starts the reference of a key kept in an app's key store (read into memory by an `SshTransport`, never a file).
pub const STORE_PREFIX: &str = "store:";
/// The longest name of a key in a key store.
pub const STORE_NAME_MAX: usize = 200;

/// The name of the key in the key store that `key` refers to; `None` for a key file.
pub fn store_name(key: &Path) -> Option<&str> {
    key.to_str()?.strip_prefix(STORE_PREFIX)
}

/// Whether `name` can name a key of the key store: letters, digits, `.`, `_` and `-`, at most [`STORE_NAME_MAX`].
pub fn valid_store_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= STORE_NAME_MAX
        && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// A path as a value of `ssh -o NAME=VALUE`: ssh splits it at white space and reads `%` as the start of a token, so white space and quotes are
/// written in double quotes and a `%` twice.
fn path_option(path: &Path) -> String {
    let text = path.display().to_string().replace('%', "%%");
    if text.chars().any(|c| c.is_whitespace() || c == '"' || c == '\'') {
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        text
    }
}

/// How the `known_hosts` of the store names the host of `login` at `port`.
pub(crate) fn pinned_name(login: &str, port: u16) -> String {
    let host = login.rsplit_once('@').map_or(login, |(_, host)| host);
    if port == 22 { host.to_string() } else { format!("[{host}]:{port}") }
}

/// The `known_hosts` of the store at `root` when it has a line for the host of `login` at `port` (a key that a person confirmed, see
/// `install::trust_host` and `host_key`). A file that is there and cannot be read counts as one: ssh then refuses, instead of taking a new key.
pub(crate) fn pins_for(root: &Path, login: &str, port: u16) -> Option<PathBuf> {
    let file = root.join("known_hosts");
    let name = pinned_name(login, port);
    match fs::read(&file) {
        Ok(bytes) => String::from_utf8_lossy(&bytes)
            .lines()
            .any(|line| names_host(line, &name))
            .then_some(file),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(_) => Some(file),
    }
}

/// Whether a line of `known_hosts` is one of the host `name`. A line starts with its hosts, or with a mark (`@revoked`) and then its hosts.
pub(crate) fn names_host(line: &str, name: &str) -> bool {
    line.split_whitespace().take(2).any(|word| word.split(',').any(|h| h.eq_ignore_ascii_case(name)))
}

/// The name for a machine that is added now: letters, digits, `. _ -`, and no longer than the names of the network, so that one name
/// can be given in both. A machine that was added before under a longer name keeps it.
pub fn new_name(name: &str) -> Result<(), String> {
    if !valid_name(name) {
        return Err(format!("{name:?} cannot be a node name: use letters, digits, . _ -"));
    }
    if name.len() > MACHINE_NAME_MAX {
        return Err(format!("{name:?} has {} characters: a node name has at most {MACHINE_NAME_MAX}", name.len()));
    }
    Ok(())
}

pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['.', '-'])
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

impl Node {
    pub fn to_text(&self) -> String {
        let kex = if self.kex.allow_classical { "kex=classical\n" } else { "" };
        format!("login={}\nport={}\nkey={}\n{kex}", self.login, self.port, self.key.display())
    }

    pub fn parse(name: &str, text: &str) -> Option<Node> {
        let value = |key: &str| crate::fsio::field(text, key);
        // the file of a node is read as `node add` wrote it: a login that `node add` would refuse (a leading `-` is an option
        // for ssh, such as -oProxyCommand=...) makes the file damaged
        let (login, _) = parse_target(value("login")?).ok()?;
        let key = PathBuf::from(value("key")?);
        if let Some(store_key) = store_name(&key) {
            if !valid_store_name(store_key) {
                return None;
            }
        }
        Some(Node {
            name: name.to_string(),
            login,
            port: value("port")?.parse().ok()?,
            key,
            control: None,
            pins: None,
            kex: Kex { allow_classical: value("kex") == Some("classical"), known: None },
        })
    }

    pub fn load(store: &Store, name: &str) -> Result<Node, String> {
        let unknown = || format!("there is no node {name:?}, see `azci list`");
        if !valid_name(name) {
            return Err(unknown());
        }
        let text = fs::read_to_string(store.root.join("nodes").join(name)).map_err(|_| unknown())?;
        let node = Node::parse(name, &text).ok_or_else(|| format!("the file of node {name:?} is damaged"))?;
        let kex = Kex::of_this_computer(node.kex.allow_classical)?;
        let pins = pins_for(&store.root, &node.login, node.port);
        Ok(Node { control: control_folder(&store.root, user_home().as_deref()).ok(), pins, kex, ..node })
    }

    /// The `-o` words that make the commands of one node share a connection; none when the name of the socket does not fit.
    pub(crate) fn mux_options(&self, folder: &Path) -> Vec<String> {
        match self.control_path(folder) {
            Some(path) => vec!["ControlMaster=auto".to_string(), format!("ControlPath={}", path.display()), "ControlPersist=60".to_string()],
            None => Vec::new(),
        }
    }

    /// The control socket of ssh for this node: a short name in `folder` (`ssh` binds a socket to the path, and `%C` is 40 letters
    /// long, which a deep folder does not leave room for). `None` when even the short name does not fit: the commands then each make
    /// their own connection, slower and the same.
    pub(crate) fn control_path(&self, folder: &Path) -> Option<PathBuf> {
        // a connection that was opened before the key of the host was pinned is not shared with the commands after it
        let pinned = if self.pins.is_some() { "\0pinned" } else { "" };
        let who = format!("{}\0{}\0{}{pinned}", self.login, self.port, self.key.display());
        let id = id_of(HashRole::Content, &[who.as_bytes()]);
        let hex = id.split_once('-').map_or(id.as_str(), |(_, hex)| hex);
        let path = folder.join(format!("cm-{}", &hex[..hex.len().min(SOCKET_LETTERS)]));
        (path.as_os_str().len() + SSH_SOCKET_SUFFIX <= LONGEST_SOCKET_PATH).then_some(path)
    }

    /// Refuses a node whose key lives in an app's key store (`store:NAME`) before the CLI invokes system `ssh`.
    pub(crate) fn check_cli_key(&self) -> Result<(), String> {
        if store_name(&self.key).is_some() {
            return Err(format!(
                "the key of node {:?} is kept in the key store of AzWorkspace ({}), and this command reads a key from a file. Use AzWorkspace for this node, or add it again with --key FILE",
                self.name,
                self.key.display()
            ));
        }
        Ok(())
    }

    /// The `-o` words that say which host key ssh takes: with a pin in the store only that one, else one that the user's own file has.
    /// With both, ssh refuses a machine that shows another key.
    fn host_key_options(&self) -> Vec<String> {
        match &self.pins {
            Some(file) => vec![
                "StrictHostKeyChecking=yes".to_string(),
                format!("UserKnownHostsFile={}", path_option(file)),
                format!("GlobalKnownHostsFile={}", if cfg!(windows) { "NUL" } else { "/dev/null" }),
                // the line is found by the name it was written with, whatever HostName or HostKeyAlias of the user's own config make of the host
                format!("HostKeyAlias={}", pinned_name(&self.login, self.port)),
            ],
            None => vec!["StrictHostKeyChecking=yes".to_string()],
        }
    }

    /// `ssh ... user@host <script>`
    pub(crate) fn ssh(&self, script: &str) -> Command {
        self.ssh_with(&[], script)
    }

    /// The same, with more `-o` options.
    fn ssh_with(&self, more: &[String], script: &str) -> Command {
        let mut ssh = Command::new("ssh");
        ssh.arg("-i")
            .arg(&self.key)
            .arg("-p")
            .arg(self.port.to_string());
        for option in [
            "IdentitiesOnly=yes",
            "BatchMode=yes",
            "ConnectTimeout=15",
            "ServerAliveInterval=30",
        ] {
            ssh.args(["-o", option]);
        }
        for option in self.host_key_options() {
            ssh.args(["-o", &option]);
        }
        for option in more {
            ssh.args(["-o", option]);
        }
        if let Some(option) = self.kex.ssh_option() {
            ssh.args(["-o", &option]);
        }
        // the commands of one node share one connection for a minute (a login costs half a second when the node is idle and
        // seconds when it is busy), unless the caller brought its own control socket
        if !more.iter().any(|o| o.starts_with("ControlPath=")) {
            if let Some(folder) = self.control.as_deref().filter(|folder| crate::private::make_folder(folder).is_ok()) {
                for option in self.mux_options(folder) {
                    ssh.args(["-o", &option]);
                }
            }
        }
        // `--` ends the options: the login is the host, whatever it starts with
        ssh.arg("--").arg(&self.login).arg(script);
        ssh
    }

    /// AzCI on the node with these arguments.
    pub fn azci(&self, args: &[String]) -> Command {
        self.azci_with(&[], args)
    }

    /// AzCI on the node, with more ssh options (the cache keeps one connection open).
    pub fn azci_with(&self, options: &[String], args: &[String]) -> Command {
        let words: String = args.iter().map(|a| format!(" {}", quote(a))).collect();
        self.ssh_with(options, &format!("{THERE}{words}"))
    }
}

/// Runs AzCI on the node, its output going here; the result is its exit code.
pub fn forward(node: &Node, args: &[String]) -> Result<u8, String> {
    node.check_cli_key()?;
    let status = node
        .azci(args)
        .stdin(Stdio::null())
        .status()
        .map_err(|e| format!("ssh: {e}"))?;
    Ok(status.code().and_then(|c| u8::try_from(c).ok()).unwrap_or(1))
}

/// Like `forward`, with what the node says going to stderr, so that stdout of `install --ssh --json` is one line.
fn forward_to_stderr(node: &Node, args: &[String]) -> Result<u8, String> {
    node.check_cli_key()?;
    let status = node
        .azci(args)
        .stdin(Stdio::null())
        .stdout(Stdio::from(std::io::stderr()))
        .status()
        .map_err(|e| format!("ssh: {e}"))?;
    Ok(status.code().and_then(|c| u8::try_from(c).ok()).unwrap_or(1))
}

/// The variables of a job as they go over stdin: `NAME\0value\0...`, the form of the secrets. YAML can write a zero byte into a value (`"a\0B\0c"`), and it would
/// be the end of the value and the begin of another variable: no environment holds one, so it is an error.
pub(crate) fn pack_variables(variables: &[(String, String)]) -> Result<Vec<u8>, String> {
    let mut packed = Vec::new();
    for (name, value) in variables {
        if name.contains('\0') || value.contains('\0') {
            return Err(format!("the variable {name:?} holds a zero byte"));
        }
        for part in [name.as_str(), value.as_str()] {
            packed.extend_from_slice(part.as_bytes());
            packed.push(0);
        }
    }
    Ok(packed)
}

/// The variables that [`pack_variables`] packed; an error names what is wrong with the bytes.
pub(crate) fn unpack_variables(packed: &[u8]) -> Result<Vec<(String, String)>, String> {
    let damaged = || "the variables of the job arrived cut".to_string();
    if !packed.is_empty() && !packed.ends_with(&[0]) {
        return Err(damaged());
    }
    let text = std::str::from_utf8(packed).map_err(|_| damaged())?;
    let mut parts = text.split_terminator('\0');
    let mut variables = Vec::new();
    while let Some(name) = parts.next() {
        let value = parts.next().ok_or_else(damaged)?;
        if name.is_empty() || name.contains('=') || name.contains(char::is_control) {
            return Err(format!("{name:?} is outside the names of variables (letters, digits, underscore)"));
        }
        variables.push((name.to_string(), value.to_string()));
    }
    Ok(variables)
}

/// The arguments of `__receive` on the node: the values of the job (variables, secrets) stay out of them and go over stdin.
pub(crate) fn receive_args(spec: &Spec, secret_bytes: usize, variable_bytes: usize) -> Vec<String> {
    let mut args = vec![
        "__receive".to_string(),
        "--engine".to_string(),
        spec.engine.name().to_string(),
    ];
    if let Some(mb) = spec.memory_mb {
        args.extend(["--memory-mb".to_string(), mb.to_string()]);
    }
    for used in &spec.tools {
        args.extend(["--tool-file".to_string(), used.to_text()]);
    }
    if secret_bytes > 0 {
        args.extend(["--secret-bytes".to_string(), secret_bytes.to_string()]);
    }
    if variable_bytes > 0 {
        args.extend(["--var-bytes".to_string(), variable_bytes.to_string()]);
    }
    if spec.outputs {
        args.push("--outputs".to_string());
    }
    args.extend(["--".to_string(), crate::tool_use::handed_command(&spec.command)]);
    args
}

/// The error of a send that the node ended with a failure. A job with variables names `--var-bytes`, the argument of `__receive` that
/// protocol 3 added: a node that reports a lower protocol fails on it.
pub(crate) fn start_failure(node: &str, ended: &dyn std::fmt::Display, variable_bytes: usize) -> String {
    let base = format!("node {node} did not start the job: azci on the node ended with {ended}");
    if variable_bytes > 0 {
        format!("{base}; the job has variables, which go to the node with --var-bytes (protocol 3)")
    } else {
        base
    }
}

/// Sends `files` of the folder `from` to the node as a tar stream and starts a job with
/// them. `secrets` are the job's, packed, and its variables go the same way: both go over ssh's
/// stdin, in front of the files, so that the command line of the node stays clear of every value. The result is the job's
/// code on the node.
pub fn send(
    node: &Node,
    spec: &Spec,
    secrets: &[u8],
    from: &Path,
    files: &[String],
) -> Result<String, String> {
    node.check_cli_key()?;
    let variables = pack_variables(&spec.variables)?;
    let args = receive_args(spec, secrets.len(), variables.len());

    let mut tar = Command::new("tar")
        .arg("-C")
        .arg(from)
        .args(tar_create_flags())
        .args(["--no-xattrs", "--null", "-T", "-", "-cf", "-"])
        // macOS: no `._` files
        .env("COPYFILE_DISABLE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("tar: {e}"))?;
    let mut stream = tar.stdout.take().ok_or("tar has no output")?;
    let mut ssh = node
        .azci(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("ssh: {e}"))?;
    let mut names = tar.stdin.take().ok_or("tar has no input")?;
    let listed: String = files.iter().map(|f| format!("{f}\0")).collect();
    // in its own thread: tar writes while it still reads names
    let naming = thread::spawn(move || names.write_all(listed.as_bytes()));
    let mut there = ssh.stdin.take().ok_or("ssh has no input")?;
    let sent = there
        .write_all(secrets)
        .and_then(|()| there.write_all(&variables))
        .and_then(|()| io::copy(&mut stream, &mut there));
    drop(there);
    // tar must not wait on a stream nobody reads
    drop(stream);
    let out = ssh.wait_with_output().map_err(|e| format!("ssh: {e}"))?;
    let packed = tar.wait().map_err(|e| format!("tar: {e}"))?;
    let named = naming.join().is_ok_and(|written| written.is_ok());
    if !out.status.success() {
        return Err(start_failure(&node.name, &out.status, variables.len()));
    }
    if !named || sent.is_err() || !packed.success() {
        let part = if !named {
            "the list of names could not be written to tar".to_string()
        } else if let Err(e) = &sent {
            format!("the stream to the node broke: {e}")
        } else {
            format!("tar ended with {packed}")
        };
        return Err(format!("sending the checkout to node {} failed: {part}", node.name));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Waits for a job on the node. An error means the node did not answer.
pub fn wait_for(node: &Node, job: &str) -> Result<Outcome, String> {
    node.check_cli_key()?;
    let answer = output(
        node.azci(&["__wait".to_string(), job.to_string()])
            .stdin(Stdio::null()),
    )?;
    parse_ended(job, &answer).ok_or_else(|| format!("node {} gave no result", node.name))
}

/// The line `__wait` prints: `azci-step <passed> <milliseconds> <how it ended>`, with tabs.
pub fn parse_ended(job: &str, answer: &str) -> Option<Outcome> {
    let line = answer.lines().find_map(|l| l.strip_prefix("azci-step\t"))?;
    let mut parts = line.splitn(3, '\t');
    Some(Outcome {
        job: job.parse().ok(),
        passed: parts.next()? == "true",
        millis: parts.next()?.parse().ok()?,
        ending: parts.next()?.to_string(),
    })
}

/// An answer from a node that may be gone: what ssh complains about is not shown.
pub(crate) fn ask(command: &mut Command) -> Option<String> {
    let out = command.stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// What the node says about itself, `None` when it does not answer.
pub fn health(node: &Node) -> Option<Health> {
    node.check_cli_key().ok()?;
    ask(&mut node.ssh(lost::ASK)).map(|text| Health::parse(&text))
}

/// What the node says about its cores, memory, system and tools (`AzCI __facts`).
pub fn facts(node: &Node) -> Option<String> {
    node.check_cli_key().ok()?;
    ask(&mut node.azci(&["__facts".to_string()]))
}

/// The state of a job on the node.
pub fn job_status(node: &Node, job: &str) -> Option<Status> {
    node.check_cli_key().ok()?;
    let answer = ask(&mut node.azci(&["__state".to_string(), job.to_string()]))?;
    Status::parse(answer.trim())
}

pub fn cancel(node: &Node, job: &str) {
    if node.check_cli_key().is_err() {
        return;
    }
    let _ = ask(&mut node.azci(&["cancel".to_string(), job.to_string()]));
}

/// Keeps why a node was lost, for `node ls`.
pub fn note_lost(store: &Store, name: &str, why: &str) {
    let folder = store.root.join("node-status");
    let why = crate::textfmt::one_line(why, 300);
    let _ = fs::create_dir_all(&folder)
        .and_then(|()| fs::write(folder.join(name), format!("{}\t{why}\n", now_ms())));
}

/// `lost 4 min ago: unreachable`, when the node was ever lost.
pub fn last_lost(store: &Store, name: &str) -> Option<String> {
    let text = fs::read_to_string(store.root.join("node-status").join(name)).ok()?;
    let (when, why) = text.trim_end().split_once('\t')?;
    Some(format!("lost {}: {why}", crate::clock::ago(now_ms().saturating_sub(when.parse().ok()?) / 1000)))
}

/// Copies what a job on the node wrote into the folder `to`.
pub fn fetch_outputs(node: &Node, job: &str, to: &Path, back: &Back) -> Result<(), String> {
    node.check_cli_key()?;
    let mut ssh = node
        .azci(&["__outputs".to_string(), job.to_string(), back.to_text()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("ssh: {e}"))?;
    let mut stream = ssh.stdout.take().ok_or("ssh gives the files on a pipe that is missing")?;
    // the files land in the folder of the user: they come out with the umask of the user
    let mask = crate::private::user_umask(std::env::var(crate::private::UMASK_VARIABLE).ok().as_deref(), 0o077);
    let unpacked = crate::safe_tar::unpack_results(&mut stream, to, mask);
    // what the packer wrote after the last entry is read, so that ssh ends its own way
    let _ = std::io::copy(&mut std::io::Read::take(&mut stream, 16 << 20), &mut std::io::sink());
    drop(stream);
    let sent = ssh.wait().map_err(|e| format!("ssh: {e}"))?;
    match unpacked {
        Ok(done) if sent.success() => {
            if done.of_git > 0 {
                crate::say(&format!("job {job}: {}", crate::step_place::git_left_out(done.of_git)));
            }
            Ok(())
        }
        Ok(_) => Err(format!("what job {job} wrote did not arrive from node {}", node.name)),
        Err(why) => Err(format!("what job {job} wrote from node {} is refused: {why}", node.name)),
    }
}

/// Starts a job on the node with the git checkout we are in.
pub fn run(node: &Node, spec: &Spec, secrets: &[u8]) -> Result<String, String> {
    let checkout = runner::checkout_root()?;
    let mut spec = spec.clone();
    github::add(&mut spec.variables, &checkout);
    send(node, &spec, secrets, &checkout, &runner::checkout_files(&checkout)?)
}

/// Copies one file of a job on the node to this machine.
pub fn get(node: &Node, args: &[String]) -> Result<PathBuf, String> {
    node.check_cli_key()?;
    let (Some(job), Some(path)) = (args.first(), args.get(1)) else {
        return Err("usage: azci get --node <name> <job> <path> [dest]".to_string());
    };
    let mut to = PathBuf::from(args.get(2).map_or(".", String::as_str));
    if to.is_dir() {
        to.push(Path::new(path).file_name().ok_or("the file has no name")?);
    }
    let part = PathBuf::from(format!("{}.part", to.display()));
    let file = fs::File::create(&part).map_err(|e| format!("{}: {e}", part.display()))?;
    let remote = ["get", job, path, "-"].map(str::to_string);
    let done = node
        .azci(&remote)
        .stdin(Stdio::null())
        .stdout(file)
        .status()
        .is_ok_and(|s| s.success());
    if !done {
        let _ = fs::remove_file(&part);
        return Err(format!("{path} could not be copied from node {}", node.name));
    }
    fs::rename(&part, &to).map_err(|e| format!("{}: {e}", to.display()))?;
    Ok(to)
}

fn output(command: &mut Command) -> Result<String, String> {
    let out = command
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("ssh: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!("ssh failed ({})", out.status))
    }
}

/// The first connection to a node: `uname -sm`, on a connection of its own with the debug lines of ssh, which say the key exchange
/// it used. A node added with `--allow-classical-kex` that used a classical exchange says so in one line; a node that offers no
/// post-quantum exchange is a sentence with what it offers.
fn first_contact(node: &Node) -> Result<String, String> {
    node.check_cli_key()?;
    let out = node
        .ssh_with(&["ControlPath=none".to_string(), "LogLevel=DEBUG1".to_string()], "uname -sm")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("ssh: {e}"))?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        let mut why = ssh_kex::failure(&node.login, &stderr);
        if let (Some(pins), true) = (&node.pins, stderr.contains("Host key verification failed")) {
            why.push_str(&format!(
                "\nThe key that was confirmed for this machine is in {0}. When the machine was set up again, take the old one out: ssh-keygen -f '{0}' -R '[{1}]:{2}'",
                pins.display(),
                node.login.rsplit('@').next().unwrap_or_default(),
                node.port
            ));
        }
        return Err(why);
    }
    if let Some(line) = ssh_kex::classical_line(&node.name, ssh_kex::negotiated(&stderr).as_deref()) {
        eprintln!("AzCI: {line}");
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The system and the processor of a machine from `uname -sm`: Linux, or a Mac, on x86-64 or aarch64.
pub(crate) fn machine_of(uname: &str) -> Result<(&'static str, &'static str), String> {
    match uname.split_whitespace().collect::<Vec<_>>()[..] {
        ["Linux", "x86_64" | "amd64"] => Ok(("linux", "x86_64")),
        ["Linux", "aarch64" | "arm64"] => Ok(("linux", "aarch64")),
        ["Darwin", "arm64" | "aarch64"] => Ok(("macos", "aarch64")),
        ["Darwin", "x86_64"] => Ok(("macos", "x86_64")),
        _ => Err(format!("a node must be Linux or a Mac on x86_64 or aarch64, not {uname:?}")),
    }
}

/// What a tar that packs files for another machine leaves out: the BSD file flags of macOS, which a GNU tar there answers with one
/// warning for each file.
pub(crate) fn tar_create_flags() -> &'static [&'static str] {
    if cfg!(target_os = "macos") {
        &["--no-fflags"]
    } else {
        &[]
    }
}

/// The name of the program for a system: a static musl binary on Linux, a binary of Apple's target on a Mac.
pub(crate) fn program_name(os: &str, cpu: &str) -> String {
    match os {
        "macos" => format!("azci-{cpu}-apple-darwin"),
        _ => format!("azci-{cpu}-unknown-linux-musl"),
    }
}

/// The program for the node's system and CPU, checked against the release key: the file `named`, else the one next to this program or in
/// `<root>/binaries`, else the one of the newest release.
pub(crate) fn program_for(store: &Store, named: Option<&Path>, os: &str, cpu: &str) -> Result<crate::update::Program, String> {
    if let Some(file) = named {
        let program = program_source::checked(file, os, cpu)?;
        crate::update_record::check(&program)?;
        return Ok(program);
    }
    let beside = std::env::current_exe().ok().and_then(|me| Some(me.parent()?.to_path_buf()));
    program_source::program(&program_source::Source::of_this_computer(&store.root), beside.as_deref(), os, cpu)
}

fn add(store: &Store, args: &[String]) -> Result<(), String> {
    add_node(store, args).map(|_| ())
}

/// The key a person logs in with when none is named: the first of the usual names in the folder of ssh below `home`.
pub(crate) fn usual_key(home: &Path) -> Result<PathBuf, String> {
    ["id_ed25519", "id_ecdsa", "id_rsa"]
        .iter()
        .map(|name| home.join(".ssh").join(name))
        .find(|path| path.is_file())
        .ok_or_else(|| "no id_ed25519, id_ecdsa or id_rsa in the folder .ssh of the person; name a key with --key FILE".to_string())
}

/// What `azci node add` and `azci install --ssh` were told.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AddArgs {
    /// `USER@HOST[:PORT]`; with `by_name` the name that the machine announced.
    pub target: String,
    /// The file of the key; without one, [`usual_key`].
    pub key: Option<String>,
    pub name: Option<String>,
    pub binary: Option<PathBuf>,
    /// The fingerprint of the host key that ssh must see.
    pub host_key: Option<String>,
    pub allow_classical: bool,
    pub by_name: bool,
}

impl AddArgs {
    pub(crate) fn parse(args: &[String]) -> Result<AddArgs, String> {
        const USAGE: &str = "usage: azci node add USER@HOST [--key FILE] (`azci node --help` lists the forms)";
        let mut target = None;
        let mut told = AddArgs::default();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--key" => told.key = Some(args.next().ok_or(USAGE)?.clone()),
                "--name" => told.name = Some(args.next().ok_or(USAGE)?.clone()),
                "--binary" => told.binary = Some(PathBuf::from(args.next().ok_or(USAGE)?)),
                "--host-key" => told.host_key = Some(args.next().ok_or(USAGE)?.clone()),
                ssh_kex::FLAG => told.allow_classical = true,
                    "--lan" => told.by_name = true,
                _ if target.is_none() => target = Some(arg.clone()),
                _ => return Err(USAGE.to_string()),
            }
        }
        Ok(AddArgs { target: target.ok_or(USAGE)?, ..told })
    }
}

/// The file of a node has one line for each value, so a line break in the path of the key would be a second value, such as `kex=classical`.
pub(crate) fn key_path_fits(key: &Path) -> Result<(), String> {
    if key.to_string_lossy().contains(char::is_control) {
        return Err(format!("the path of the key {key:?} has a control character: give the file another name"));
    }
    Ok(())
}

/// Installs AzCI on the machine, runs a smoke job there and keeps the node; says nothing about it on stdout.
pub fn add_node(store: &Store, args: &[String]) -> Result<Node, String> {
    let told = AddArgs::parse(args)?;
    let (login, port) = parse_target(&told.target)?;
    // by the name a machine announced: its address and its port
    let (login, port, found) = crate::lan::target(&login, port, told.by_name, told.host_key.as_deref(), store)?;
    let given = &match told.key {
        Some(key) => key,
        None => {
            let home = crate::nodehome::home_folder().ok_or("the folder of the person is unknown; name the key with --key FILE")?;
            usual_key(&home)?.to_string_lossy().into_owned()
        }
    };
    if store_name(Path::new(given)).is_some() {
        return Err(format!(
            "the key {given:?} is kept in the key store of AzWorkspace, and this command reads a key from a file. Use AzWorkspace for this node, or give --key FILE"
        ));
    }
    let key = std::path::absolute(given).map_err(|e| crate::fsio::io_error(std::path::Path::new(given), &e))?;
    if !key.is_file() {
        return Err(format!("there is no key file {}", key.display()));
    }
    key_path_fits(&key)?;
    let name = told
        .name
        .or(found)
        .unwrap_or_else(|| login.split('@').nth(1).unwrap_or("node").to_string());
    new_name(&name)?;
    let kex = Kex::of_this_computer(told.allow_classical)?;
    // the key that the person read there is the one ssh takes, before it connects
    match &told.host_key {
        Some(fingerprint) => host_key::confirm(&store.root, &login, port, fingerprint)?,
        None => host_key::first_contact(&store.root, &login, port)?,
    }
    let pins = pins_for(&store.root, &login, port);
    let node = Node { name, login, port, key, control: control_folder(&store.root, user_home().as_deref()).ok(), pins, kex };

    eprintln!("[1/4] asking {} what it is", node.login);
    let system = first_contact(&node)?;
    let (os, cpu) = machine_of(&system)?;
    let program = program_for(store, told.binary.as_deref(), os, cpu)?;

    // a machine that is added again, or by a second owner, keeps an azci that is newer than the release
    let there = facts(&node).map(|text| crate::update::parse_reported(&text).azci).unwrap_or_default();
    let kept = if let Some(why) = program_source::stays(&there, &program.file) {
        eprintln!("[2/4] the program stays: {why}");
        false
    } else {
        eprintln!("[2/4] copying {} to ~/.local/bin/azci ({os} {cpu})", program.file.display());
        // written beside it, checked and renamed: a running AzCI can be replaced, and a copy that was cut off never is the program
        crate::update::place(&node, &program)?
    };
    let undo = |why: String| if kept { crate::update::put_back(&node, why) } else { why };

    eprintln!("[3/4] Wasmer on the node");
    // from the tool store of this machine; else the node fetches one itself
    let wasmer = || -> Result<(), String> {
        if !runtime::give(&node, store, os, cpu)? && forward_to_stderr(&node, &["__setup".to_string()])? != 0 {
            return Err("the start of Wasmer failed on the node".to_string());
        }
        Ok(())
    };
    wasmer().map_err(undo)?;

    eprintln!("[4/4] a smoke job");
    smoke(&node).map_err(undo)?;
    crate::update::prove(&node);
    let said = facts(&node);
    eprintln!("{}", kvm_line(&node.name, said.as_deref()));
    if let Some(line) = said.as_deref().and_then(|text| crate::plan::parse_facts(&node.name, text)).and_then(|report| crate::processor::emulates_line(&report.emulators)) {
        eprintln!("{}: {line}", node.name);
    }

    let nodes = store.root.join("nodes");
    fs::create_dir_all(&nodes).map_err(|e| crate::fsio::io_error(&nodes, &e))?;
    fs::write(nodes.join(&node.name), node.to_text()).map_err(|e| crate::fsio::io_error(&nodes.join(&node.name), &e))?;
    Ok(node)
}

/// The line that closes a join: what the node answered about /dev/kvm, from the probe that ran on the node.
pub(crate) fn kvm_line(name: &str, facts: Option<&str>) -> String {
    match facts.and_then(|text| crate::plan::parse_facts(name, text)) {
        Some(report) => format!("/dev/kvm on {name}: {}", report.kvm_answer()),
        None => format!("/dev/kvm on {name}: the node gave no answer to azci __facts"),
    }
}

/// The smoke job of an install and of an update, as a script for the node: it hands a file to the azci there and reads it back from the log.
pub(crate) fn smoke_script() -> String {
    format!(
        "set -eu\n\
         SMOKE=$(mktemp -d /tmp/azci-smoke.XXXXXX)\n\
         trap 'rm -rf \"$SMOKE\"' EXIT\n\
         printf 'hello from AzCI\\n' > \"$SMOKE/hello.txt\"\n\
         JOB=$(tar -C \"$SMOKE\" -cf - hello.txt | {THERE} __receive --engine wasmer:cranelift --own-base -- 'cat hello.txt')\n\
         {THERE} wait \"$JOB\" >&2\n\
         LOG=$({THERE} logs \"$JOB\")\n\
         printf '%s\\n' \"$LOG\"\n\
         case \"$LOG\" in\n\
           *'hello from AzCI'*) ;;\n\
           *) echo 'AZ-ERROR=smoke' >&2; exit 44 ;;\n\
         esac\n"
    )
}

/// A job that prints a line, on the node: the program there starts, takes a job from its own bash and coreutils and answers.
pub(crate) fn smoke(node: &Node) -> Result<(), String> {
    let script = format!("sh -c {}", crate::shell::quote(&smoke_script()));
    let out = node.ssh(&script).stdin(Stdio::null()).output().map_err(|e| format!("ssh: {e}"))?;
    let log = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() || !log.contains("hello from AzCI") {
        return Err(format!("the smoke job failed; its log:\n{log}{}", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(())
}

/// The names of the nodes, sorted.
pub fn names(store: &Store) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(store.root.join("nodes"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

fn list(store: &Store) {
    let names = names(store);
    if names.is_empty() {
        crate::say("no nodes yet");
    }
    let seen = crate::update::load_seen(store).unwrap_or_default();
    let ignores = crate::update::load_ignores(store).unwrap_or_default();
    let (reference, now) = (crate::update::build(), now_ms());
    for name in names {
        if let Ok(node) = Node::load(store, &name) {
            let lost = last_lost(store, &name).map_or(String::new(), |l| format!("  {l}"));
            let version = crate::update::status_word(&seen, &ignores, &name, &reference, now);
            crate::say(&format!("{name:<16}  {}:{}  {version}{lost}", node.login, node.port));
        }
    }
}

/// The line that names the help of `azci node`; the verbs are listed there.
const NODE_USAGE: &str = "usage: azci node VERB (`azci node --help` lists the verbs)";

/// `azci node ...`
pub fn command(store: &Store, args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("add") => add(store, &args[1..]),
        Some("ls") => {
            list(store);
            Ok(())
        }
        Some("update") => crate::update::update_command(store, &args[1..]),
        Some("ignore-version") => crate::update::ignore_command(store, &args[1..]),
        Some("discover") => crate::lan::discover(store, &args[1..]),
        Some("announce") => crate::lan::announce(store, &args[1..]),
        _ => Err(NODE_USAGE.to_string()),
    }
}

#[cfg(test)]
#[path = "node_test.rs"]
mod tests;
