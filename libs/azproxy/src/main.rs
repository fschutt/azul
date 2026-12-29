//! The program. The few things it reads from the computer (the folder of the owner's records, the folder of
//! the program, the time) are read here, once, and handed to the command line as values. It makes no
//! network call and asks for no secret store at start: the keychain is made here behind a gate that is open
//! (one command of the person is one explicit action), and no call reaches the keyring until a command needs the
//! owner's keys (`keychain::NEEDS_OWNER_KEYS`: `package`, `deploy`, `connect` and the others that sign).

use std::{
    ffi::OsString,
    io::{self, IsTerminal, Write},
};

use azproxy::{
    cli::{self, Env, Vars},
    clock,
    home::home_dir,
    keychain::Keychain,
    streams::standard_streams,
};

/// The program of a server (a static musl build) takes mimalloc: the allocator of musl has one lock for every thread, and under load
/// the threads of the proxy spent most of their time waiting for it (AZPN-15). Other builds keep the allocator of the system.
#[cfg(target_env = "musl")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn variable(name: &str) -> Option<String> {
    std::env::var_os(name).and_then(|value| value.into_string().ok())
}

/// At most `cap` bytes of the standard input (the token of `--token -`).
fn read_stdin(cap: usize) -> io::Result<Vec<u8>> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    io::stdin().take(cap as u64).read_to_end(&mut bytes)?;
    Ok(bytes)
}

azlin_system_dll::own_imports!();

fn main() {
    if let Err(error) = azlin_system_dll::system_folder_only() {
        let _ = writeln!(io::stderr(), "azproxy: Windows refused to take its libraries from its own folder only (error {error})");
        std::process::exit(1);
    }
    let args: Result<Vec<String>, OsString> = std::env::args_os().skip(1).map(OsString::into_string).collect();
    let Ok(args) = args else {
        let _ = writeln!(io::stderr(), "azproxy: the arguments must be UTF-8 text");
        std::process::exit(64);
    };
    #[cfg(feature = "server")]
    if let Some(code) = azproxy::serve_command::first(&args) {
        std::process::exit(code);
    }
    let config_home = variable("XDG_CONFIG_HOME");
    #[cfg(windows)]
    let config_home = config_home.or_else(|| variable("LOCALAPPDATA"));
    let env = Env {
        home: home_dir(variable("AZPROXY_HOME").as_deref(), config_home.as_deref(), variable("HOME").as_deref()),
        keychain: Keychain::of_this_build(&args),
        exe_dir: std::env::current_exe().ok().and_then(|exe| exe.parent().map(std::path::Path::to_path_buf)),
        ssh_dir: variable("HOME").or_else(|| variable("USERPROFILE")).map(|home| std::path::PathBuf::from(home).join(".ssh")),
        host_name: variable("HOSTNAME").or_else(|| variable("COMPUTERNAME")).or_else(|| std::fs::read_to_string("/etc/hostname").ok().map(|name| name.trim().to_string())).filter(|name| !name.is_empty()),
        vars: Vars::new(std::env::vars_os().filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?))).collect()),
        resolve: None,
        now: clock::now(),
        stdin: Some(cli::Input::new(read_stdin)),
        allow_classical_kex: false,
        heard: azproxy::outcome::Heard::default(),
        patience: azproxy::shows::Patience::default(),
        colour: io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none(),
        cloudflare_api: None,
        #[cfg(feature = "install")]
        ssh: None,
    };
    let (mut out, mut err) = standard_streams();
    let code = cli::run(&args, &env, &mut out, &mut err);
    let _ = out.flush();
    std::process::exit(code);
}
