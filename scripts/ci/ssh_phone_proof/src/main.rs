//! ssh_phone_proof --host H [--port 22] --user U --key FILE --fingerprint SHA256:... --kex a,b [--script FILE]
//!
//! Connects with russh, offers only the key exchanges named by `--kex` (a list from configuration, never
//! compiled in), checks the host key against the pinned fingerprint BEFORE it signs in, signs in with an
//! ed25519 key file, runs `sh -s` with the script on its standard input and prints what it answered.
//! Exit codes: 0 the command ended 0; 10 the host key did not match; 11 the key exchange failed;
//! 12 the authentication failed; 13 anything else; the command's own code otherwise.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use russh::keys::{load_secret_key, HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::{client, kex, ChannelMsg, Disconnect, Preferred};

struct Pinned {
    wanted: String,
    seen: Arc<std::sync::Mutex<String>>,
}

impl client::Handler for Pinned {
    type Error = russh::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let fingerprint = key.public_key().fingerprint(HashAlg::Sha256).to_string();
        if let Ok(mut seen) = self.seen.lock() {
            *seen = fingerprint.clone();
        }
        Ok(fingerprint == self.wanted)
    }
}

fn arg(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

/// The name as a `kex::Name` the client may offer: only names russh knows.
fn kex_name(name: &str) -> Option<kex::Name> {
    let all = [
        kex::MLKEM768X25519_SHA256,
        kex::SNTRUP761X25519_SHA512,
        kex::SNTRUP761X25519_SHA512_OPENSSH,
        kex::CURVE25519,
        kex::CURVE25519_PRE_RFC_8731,
    ];
    all.into_iter().find(|n| n.as_ref() == name)
}

async fn run() -> i32 {
    let (Some(host), Some(user), Some(key), Some(wanted)) = (arg("--host"), arg("--user"), arg("--key"), arg("--fingerprint")) else {
        eprintln!("usage: ssh_phone_proof --host H [--port P] --user U --key FILE --fingerprint SHA256:... --kex a,b [--script FILE]");
        return 2;
    };
    let port: u16 = arg("--port").and_then(|p| p.parse().ok()).unwrap_or(22);
    let offered: Vec<kex::Name> = arg("--kex").unwrap_or_default().split(',').filter_map(|n| kex_name(n.trim())).collect();
    if offered.is_empty() {
        eprintln!("no key exchange named");
        return 2;
    }
    let script = arg("--script").and_then(|p| std::fs::read(p).ok()).unwrap_or_else(|| b"echo AZ-PROOF-OK\nuname -a\n".to_vec());
    let Ok(secret) = load_secret_key(&key, None) else {
        eprintln!("the key file cannot be read");
        return 13;
    };
    let seen = Arc::new(std::sync::Mutex::new(String::new()));
    let config = client::Config {
        inactivity_timeout: Some(Duration::from_secs(20)),
        preferred: Preferred { kex: Cow::Owned(offered), ..Preferred::default() },
        ..client::Config::default()
    };
    let handler = Pinned { wanted: wanted.clone(), seen: seen.clone() };
    let mut session = match client::connect(Arc::new(config), (host.as_str(), port), handler).await {
        Ok(session) => session,
        Err(error) => {
            let seen = seen.lock().map(|s| s.clone()).unwrap_or_default();
            if !seen.is_empty() && seen != wanted {
                eprintln!("host key does not match: saw {seen}, wanted {wanted}");
                return 10;
            }
            eprintln!("connect failed: {error} (host key seen: {seen:?})");
            return 11;
        }
    };
    println!("host-key-ok {wanted}");
    let signed = session.authenticate_publickey(user, PrivateKeyWithHashAlg::new(Arc::new(secret), None)).await;
    match signed {
        Ok(result) if result.success() => {}
        Ok(_) => {
            eprintln!("authentication refused");
            return 12;
        }
        Err(error) => {
            eprintln!("authentication failed: {error}");
            return 12;
        }
    }
    let Ok(mut channel) = session.channel_open_session().await else { return 13 };
    if channel.exec(true, "sh -s").await.is_err() {
        return 13;
    }
    if channel.data(&script[..]).await.is_err() || channel.eof().await.is_err() {
        return 13;
    }
    let mut code = None;
    while let Some(message) = channel.wait().await {
        match message {
            ChannelMsg::Data { data } => print!("{}", String::from_utf8_lossy(&data)),
            ChannelMsg::ExtendedData { data, .. } => eprint!("{}", String::from_utf8_lossy(&data)),
            ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
            _ => {}
        }
    }
    let _ = session.disconnect(Disconnect::ByApplication, "", "en").await;
    code.map_or(13, |c| i32::try_from(c).unwrap_or(13))
}

fn main() {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
    std::process::exit(runtime.block_on(run()));
}
