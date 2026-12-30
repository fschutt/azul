//! `azworkspace-signer`: the signing service of Azlin Workspace for Domain Connect.
//!
//! ```text
//! azworkspace-signer keygen --out FILE [--bits 3072] [--key-name _dcpubkeyv1]
//! azworkspace-signer dns    --key FILE [--key-name _dcpubkeyv1]
//! azworkspace-signer serve  --key FILE[=NAME] [--key FILE=NAME ...] [--listen 127.0.0.1:8787]
//!                           [--per-minute 30] [--client-header NAME] [--plain-http-behind-proxy]
//! azworkspace-signer dev    [--listen 127.0.0.1:0] [--bits 2048] [--test-key one|two]
//! ```
//!
//! `keygen` makes a key (3072 bits unless said, 2048 to 4096 allowed) and prints the TXT records
//! for DNS. It refuses to overwrite a file. `serve` signs for real users: the key file must not be
//! readable by others, a published test key is refused, and the service listens on the loopback
//! unless `--plain-http-behind-proxy` says that a TLS terminator in front takes the outside. `dev`
//! is the service of the local stack: a throw-away key, the loopback only.

use std::{
    fs,
    io::Write,
    net::{SocketAddr, TcpListener},
    process::ExitCode,
    sync::Arc,
    thread,
};

use azworkspace_signer::{
    dnskey,
    http::{Server, ServerConfig},
    rs256::{Algorithm, PrivateKey, DEFAULT_BITS},
    service::{valid_key_name, KeyEntry, Mode, SignerService, DEFAULT_KEY_NAME},
    throwaway,
};

/// The most bytes of a key file.
const MAX_KEY_FILE: u64 = 16 * 1024;
const HELP: &str = "usage:
  azworkspace-signer keygen --out FILE [--bits 3072] [--key-name _dcpubkeyv1]
  azworkspace-signer dns    --key FILE [--key-name _dcpubkeyv1]
  azworkspace-signer serve  --key FILE[=NAME] [--key FILE=NAME ...] [--listen 127.0.0.1:8787]
                            [--per-minute 30] [--client-header NAME] [--plain-http-behind-proxy]
  azworkspace-signer dev    [--listen 127.0.0.1:0] [--bits 2048] [--test-key one|two]";

#[derive(Default)]
struct Options {
    keys: Vec<String>,
    out: Option<String>,
    bits: Option<usize>,
    key_name: Option<String>,
    listen: Option<String>,
    per_minute: Option<u32>,
    client_header: Option<String>,
    behind_proxy: bool,
    test_key: Option<String>,
}

fn parse_options(args: &[String]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut iter = args.iter();
    while let Some(flag) = iter.next() {
        let mut value = |name: &str| iter.next().cloned().ok_or_else(|| format!("{name} needs a value"));
        match flag.as_str() {
            "--key" => options.keys.push(value("--key")?),
            "--out" => options.out = Some(value("--out")?),
            "--bits" => options.bits = Some(value("--bits")?.parse().map_err(|_| "--bits needs a number".to_string())?),
            "--key-name" => options.key_name = Some(value("--key-name")?),
            "--listen" => options.listen = Some(value("--listen")?),
            "--per-minute" => {
                let n: u32 = value("--per-minute")?.parse().map_err(|_| "--per-minute needs a number".to_string())?;
                if !(1..=10_000).contains(&n) {
                    return Err(format!("--per-minute {n} is not allowed: from 1 to 10000"));
                }
                options.per_minute = Some(n);
            }
            "--client-header" => options.client_header = Some(value("--client-header")?),
            "--test-key" => options.test_key = Some(value("--test-key")?),
            "--plain-http-behind-proxy" => options.behind_proxy = true,
            other => return Err(format!("unknown option {other}\n{HELP}")),
        }
    }
    Ok(options)
}

fn read_key_file(path: &str) -> Result<PrivateKey, String> {
    let meta = fs::metadata(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    if meta.len() > MAX_KEY_FILE {
        return Err(format!("{path} is longer than any key ({} bytes)", meta.len()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = meta.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Err(format!("{path} can be read by other users (mode {mode:o}): make it private first (chmod 600)"));
        }
    }
    let text = fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    PrivateKey::from_text(&text).map_err(|e| format!("{path}: {e}"))
}

fn write_new_private_file(path: &str, text: &str) -> Result<(), String> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|e| format!("cannot create {path}: {e} (an existing file is never overwritten)"))?;
    file.write_all(text.as_bytes()).map_err(|e| format!("cannot write {path}: {e}"))
}

fn key_name(options: &Options) -> Result<String, String> {
    let name = options.key_name.clone().unwrap_or_else(|| DEFAULT_KEY_NAME.to_string());
    if valid_key_name(&name) {
        Ok(name)
    } else {
        Err(format!("{name:?} is not a key name: it is _dcpubkey and up to 24 lower-case letters and digits"))
    }
}

fn print_records(name: &str, key: &PrivateKey) -> Result<(), String> {
    let records = dnskey::records(&key.public(), Algorithm::RsaSha256).map_err(|e| e.to_string())?;
    println!("DNS: {} TXT records named {name} under the syncPubKeyDomain of the templates (azlin.io):", records.len());
    for record in records {
        println!("{name} TXT {record}");
    }
    Ok(())
}

fn keygen(options: &Options) -> Result<(), String> {
    let out = options.out.as_deref().ok_or("keygen needs --out FILE")?;
    let name = key_name(options)?;
    let key = PrivateKey::generate(options.bits.unwrap_or(DEFAULT_BITS)).map_err(|e| e.to_string())?;
    write_new_private_file(out, &key.to_base64().map_err(|e| e.to_string())?)?;
    println!("key of {} bits written to {out} (mode 600, the base64 of the PKCS#8 bytes). Back it up once, encrypted. Never put it in git.", key.bits());
    print_records(&name, &key)
}

fn dns(options: &Options) -> Result<(), String> {
    let path = options.keys.first().ok_or("dns needs --key FILE")?;
    let path = path.split_once('=').map_or(path.as_str(), |(file, _)| file);
    print_records(&key_name(options)?, &read_key_file(path)?)
}

fn listen_address(options: &Options, default: &str) -> Result<SocketAddr, String> {
    let text = options.listen.as_deref().unwrap_or(default);
    text.parse::<SocketAddr>().map_err(|_| format!("--listen {text:?} is not an address like 127.0.0.1:8787"))
}

fn run_server(service: Arc<SignerService>, address: SocketAddr, client_header: Option<String>, dev: bool) -> Result<(), String> {
    let listener = TcpListener::bind(address).map_err(|e| format!("cannot listen on {address}: {e}"))?;
    let config = ServerConfig { client_header, ..ServerConfig::default() };
    let server = Server::start(listener, service.clone(), config).map_err(|e| format!("cannot start the server: {e}"))?;
    for (name, algorithm, bits) in service.keys() {
        println!("key {name}: {}, {bits} bits", algorithm.wire_id());
    }
    if dev {
        for (name, records) in service.dns_records().map_err(|e| e.to_string())? {
            for record in records {
                println!("{name} TXT {record}");
            }
        }
        println!("LISTEN http://{}/domainconnect/sign", server.address());
    } else {
        println!("listening on http://{} (plain http: a TLS terminator in front takes the outside)", server.address());
    }
    let _ = std::io::stdout().flush();
    // The server runs in its own threads; this one waits until the process is stopped.
    loop {
        thread::park();
    }
}

fn serve(options: &Options) -> Result<(), String> {
    if options.keys.is_empty() {
        return Err("serve needs at least one --key FILE".to_string());
    }
    let address = listen_address(options, "127.0.0.1:8787")?;
    if !address.ip().is_loopback() && !options.behind_proxy {
        return Err(format!("{address} is not the loopback and this service speaks plain http: say --plain-http-behind-proxy when a TLS terminator is in front, or listen on 127.0.0.1"));
    }
    if options.client_header.is_some() && !options.behind_proxy {
        return Err("--client-header is for a proxy in front, which writes that header: say --plain-http-behind-proxy too. Without a proxy each client would choose the name it is counted by".to_string());
    }
    let mut entries = Vec::new();
    for (index, spec) in options.keys.iter().enumerate() {
        let (path, name) = match spec.split_once('=') {
            Some((path, name)) => (path, name.to_string()),
            None if index == 0 => (spec.as_str(), options.key_name.clone().unwrap_or_else(|| DEFAULT_KEY_NAME.to_string())),
            None => return Err(format!("the key {spec} needs a name: --key FILE=_dcpubkeyv2")),
        };
        entries.push(KeyEntry { name, algorithm: Algorithm::RsaSha256, private: read_key_file(path)? });
    }
    let service = SignerService::new(entries, options.per_minute.unwrap_or(30), Mode::Production).map_err(|e| e.to_string())?;
    run_server(Arc::new(service), address, options.client_header.clone(), false)
}

fn dev(options: &Options) -> Result<(), String> {
    let address = listen_address(options, "127.0.0.1:0")?;
    if !address.ip().is_loopback() {
        return Err("the dev service listens on the loopback only".to_string());
    }
    let key = match options.test_key.as_deref() {
        Some("one") => throwaway::key_one(),
        Some("two") => throwaway::key_two(),
        Some(other) => return Err(format!("--test-key {other:?}: one or two")),
        None => PrivateKey::generate(options.bits.unwrap_or(2048)).map_err(|e| e.to_string())?,
    };
    let entry = KeyEntry { name: key_name(options)?, algorithm: Algorithm::RsaSha256, private: key };
    let service = SignerService::new(vec![entry], options.per_minute.unwrap_or(1000), Mode::Dev).map_err(|e| e.to_string())?;
    run_server(Arc::new(service), address, None, true)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((command, rest)) = args.split_first() else {
        eprintln!("{HELP}");
        return ExitCode::from(2);
    };
    let result = parse_options(rest).and_then(|options| match command.as_str() {
        "keygen" => keygen(&options),
        "dns" => dns(&options),
        "serve" => serve(&options),
        "dev" => dev(&options),
        "--help" | "-h" | "help" => {
            println!("{HELP}");
            Ok(())
        }
        other => Err(format!("unknown command {other}\n{HELP}")),
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("azworkspace-signer: {message}");
            ExitCode::from(2)
        }
    }
}
