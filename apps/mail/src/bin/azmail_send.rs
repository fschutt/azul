//! Sends one mail through AzMail's send path (`azmail::send`), or retries the outbox, from the
//! command line: what `scripts/azmail_send_test.py` drives against `scripts/azmail_smtp_sink.py`.
//!
//! ```text
//! azmail-send --data <AzMail folder> --account <id> --from <addr> --to <addr> [--to ...]
//!     [--cc <addr>]... [--bcc <addr>]... [--subject <text>] [--text <text>] [--html <html>]
//!     [--attach <file>[=<mime type>]]... [--in-reply-to <id>] [--reference <id>]...
//!     [--smtp <host:port> | --direct | --submission] [--password-env <VAR>]
//!     [--direct-port <port>] [--tls required|off|implicit]
//!     [--ca <pem file>] [--helo <name>] [--ignore-policy]
//!     [--dkim-domain <d> --dkim-selector <s> --dkim-key <pem file>] [--save-settings]
//!     [--dkim-generate <pem file>] [--port25-probe <host:port>]...
//! azmail-send --data <dir> --account <id> --retry [--force] [route options as above]
//! ```
//!
//! `--dkim-generate` makes a new key the way the Sending page does (`azmail::dkim`), writes its
//! private half to the file (a test harness's stand-in for the keyring, mode 0600), signs with
//! it and prints the DNS record: `AZMAIL_DKIM_NAME <selector>._domainkey.<domain>` and
//! `AZMAIL_DKIM_VALUE v=DKIM1; k=rsa; p=...` (the domain: `--dkim-domain`, else the From
//! address's; the selector: `--dkim-selector`, else this month's). `--port25-probe` points the
//! port-25 probe at a test address instead of the big providers' exchangers.
//!
//! `--submission` signs in to the account's own outgoing server (`smtp` in its `account.json`,
//! with its user name and kind of secret); the secret comes from the environment variable
//! `--password-env` names (never from the command line, where `ps` would show it).
//!
//! Without route options the account's `sending.json` is used. Prints one line per mail:
//! `AZMAIL_SEND sent <message-id>`, `AZMAIL_SEND queued <reason>` or
//! `AZMAIL_SEND failed <reason>` (with `--retry`: `AZMAIL_SEND <id> <status> ...`). Exit code 0
//! when everything was sent, 2 when something is queued, 1 when something failed, 3 for a usage
//! error.

use std::path::PathBuf;

use azmail::send::{
    retry_outbox, send_mail, Attachment, DkimSettings, OutgoingMail, SendRoute, SendSettings,
    SendStatus, TlsPolicy,
};

fn usage(why: &str) -> ! {
    eprintln!("azmail-send: {why}");
    eprintln!(
        "usage: azmail-send --data <dir> --account <id> --from <addr> --to <addr> [--cc ..] \
         [--bcc ..] [--subject ..] [--text ..] [--html ..] [--attach file[=mime]] \
         [--in-reply-to id] [--reference id] [--smtp host:port | --direct | --submission] \
         [--password-env VAR] [--direct-port n] [--tls required|off|implicit] \
         [--ca pem] [--helo name] [--ignore-policy] \
         [--dkim-domain d --dkim-selector s --dkim-key pem] [--save-settings] | --retry [--force]"
    );
    std::process::exit(3);
}

/// Writes a private key file only its owner can read.
fn write_private(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    std::fs::write(path, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut data: Option<PathBuf> = None;
    let mut account: Option<String> = None;
    let mut mail = OutgoingMail::default();
    let mut route: Option<SendRoute> = None;
    let mut tls: Option<TlsPolicy> = None;
    let mut ca: Option<PathBuf> = None;
    let mut helo: Option<String> = None;
    let mut direct_port: Option<u16> = None;
    let mut ignore_policy = false;
    let mut dkim = DkimSettings::default();
    let mut dkim_generate: Option<PathBuf> = None;
    let mut port25_probe: Vec<String> = Vec::new();
    let mut password_env: Option<String> = None;
    let mut retry = false;
    let mut force = false;
    let mut save = false;

    while let Some(arg) = args.next() {
        let mut value = |name: &str| -> String {
            args.next()
                .unwrap_or_else(|| usage(&format!("{name} needs a value")))
        };
        match arg.as_str() {
            "--data" => data = Some(PathBuf::from(value("--data"))),
            "--account" => account = Some(value("--account")),
            "--from" => mail.from = value("--from"),
            "--to" => mail.to.push(value("--to")),
            "--cc" => mail.cc.push(value("--cc")),
            "--bcc" => mail.bcc.push(value("--bcc")),
            "--subject" => mail.subject = value("--subject"),
            "--text" => mail.text_body = value("--text"),
            "--html" => mail.html_body = Some(value("--html")),
            "--in-reply-to" => mail.in_reply_to = Some(value("--in-reply-to")),
            "--reference" => mail.references.push(value("--reference")),
            "--attach" => {
                let spec = value("--attach");
                let (path, mime) = match spec.rsplit_once('=') {
                    Some((path, mime)) if mime.contains('/') => {
                        (path.to_string(), mime.to_string())
                    }
                    _ => (spec.clone(), "application/octet-stream".to_string()),
                };
                let bytes = std::fs::read(&path)
                    .unwrap_or_else(|e| usage(&format!("cannot read {path}: {e}")));
                let file_name = std::path::Path::new(&path)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "attachment".to_string());
                mail.attachments.push(Attachment {
                    file_name,
                    mime_type: mime,
                    bytes,
                });
            }
            "--smtp" => {
                let spec = value("--smtp");
                let Some((host, port)) = spec.rsplit_once(':') else {
                    usage("--smtp wants host:port");
                };
                let port: u16 = port
                    .parse()
                    .unwrap_or_else(|_| usage("--smtp wants a port number"));
                route = Some(SendRoute::Smtp {
                    host: host
                        .trim_start_matches('[')
                        .trim_end_matches(']')
                        .to_string(),
                    port,
                });
            }
            "--direct" => route = Some(SendRoute::Direct),
            "--submission" => route = Some(SendRoute::Submission),
            "--password-env" => password_env = Some(value("--password-env")),
            "--direct-port" => {
                direct_port = Some(
                    value("--direct-port")
                        .parse()
                        .unwrap_or_else(|_| usage("--direct-port wants a port number")),
                )
            }
            "--tls" => {
                tls = Some(match value("--tls").as_str() {
                    "required" => TlsPolicy::Required,
                    "off" => TlsPolicy::Off,
                    "implicit" => TlsPolicy::Implicit,
                    "opportunistic" => usage(
                        "--tls opportunistic is gone: TLS is required unless --tls off says \
                         the server speaks none",
                    ),
                    other => usage(&format!("--tls {other}: required, off or implicit")),
                })
            }
            "--ca" => ca = Some(PathBuf::from(value("--ca"))),
            "--helo" => helo = Some(value("--helo")),
            "--ignore-policy" => ignore_policy = true,
            "--dkim-domain" => dkim.domain = value("--dkim-domain"),
            "--dkim-selector" => dkim.selector = value("--dkim-selector"),
            "--dkim-key" => dkim.key_file = Some(PathBuf::from(value("--dkim-key"))),
            "--dkim-generate" => dkim_generate = Some(PathBuf::from(value("--dkim-generate"))),
            "--port25-probe" => port25_probe.push(value("--port25-probe")),
            "--retry" => retry = true,
            "--force" => force = true,
            "--save-settings" => save = true,
            "-h" | "--help" => usage("help"),
            other => usage(&format!("unknown argument {other}")),
        }
    }

    // The folder is a drive of its own (no data tree's manifest): this tool writes to the
    // folder the test harness names.
    let data = azmail::store::DriveFolder::outside(data.unwrap_or_else(|| usage("--data is missing")));
    let account = account.unwrap_or_else(|| usage("--account is missing"));
    let mut settings = SendSettings::load(&data, &account);
    if let Some(route) = route {
        settings.route = route;
    }
    if let Some(tls) = tls {
        settings.tls = tls;
    }
    if let Some(ca) = ca {
        settings.extra_ca_file = Some(ca);
    }
    if let Some(helo) = helo {
        settings.helo_name = helo;
    }
    if let Some(port) = direct_port {
        settings.direct_port = port;
    }
    if ignore_policy {
        settings.ignore_policy = true;
    }
    if !port25_probe.is_empty() {
        settings.port25_probe = port25_probe;
    }
    if let Some(var) = password_env {
        match std::env::var(&var) {
            Ok(secret) if !secret.is_empty() => {
                settings.sign_in = Some(azmail::account::Secret::new(secret))
            }
            _ => usage(&format!("the environment variable {var} holds no password")),
        }
    }
    if let Some(path) = dkim_generate {
        let pair = azmail::dkim::generate_key().unwrap_or_else(|e| usage(&e));
        write_private(&path, pair.private_pem.expose())
            .unwrap_or_else(|e| usage(&format!("cannot write {}: {e}", path.display())));
        if dkim.domain.is_empty() {
            dkim.domain =
                azmail::account::email_domain(&micromail::message::address_spec(&mail.from))
                    .unwrap_or_default();
        }
        if dkim.selector.is_empty() {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            dkim.selector = azmail::dkim::default_selector(now);
        }
        println!(
            "AZMAIL_DKIM_NAME {}",
            azmail::dkim::record_name(&dkim.selector, &dkim.domain)
        );
        println!(
            "AZMAIL_DKIM_VALUE {}",
            azmail::dkim::record_value(&pair.public_key)
        );
        dkim.key_file = Some(path);
        dkim.public_key = pair.public_key;
    }
    if !dkim.domain.is_empty() || dkim.key_file.is_some() {
        if dkim.selector.is_empty() {
            dkim.selector = "azmail".to_string();
        }
        settings.dkim = Some(dkim);
    }
    if save {
        match settings.save(&data, &account) {
            Ok(path) => println!("AZMAIL_SETTINGS_SAVED {}", path.display()),
            Err(e) => {
                eprintln!("azmail-send: cannot save the settings: {e}");
                std::process::exit(1);
            }
        }
    }

    let statuses: Vec<(Option<String>, SendStatus)> = if retry {
        retry_outbox(&data, &account, &settings, force)
            .into_iter()
            .map(|(id, status)| (Some(id), status))
            .collect()
    } else {
        if mail.from.is_empty() || (mail.to.is_empty() && mail.cc.is_empty() && mail.bcc.is_empty())
        {
            usage("--from and at least one --to, --cc or --bcc are needed");
        }
        vec![(None, send_mail(&data, &account, &settings, &mail))]
    };

    let mut code = 0;
    for (id, status) in statuses {
        let prefix = match id {
            Some(id) => format!("AZMAIL_SEND {id}"),
            None => "AZMAIL_SEND".to_string(),
        };
        match status {
            SendStatus::Sent { message_id } => println!("{prefix} sent {message_id}"),
            SendStatus::Queued { reason } => {
                println!("{prefix} queued {reason}");
                if code == 0 {
                    code = 2;
                }
            }
            SendStatus::Undelivered(delivery) => {
                println!("{prefix} failed {}", delivery.text());
                code = 1;
            }
            SendStatus::Failed { reason } => {
                println!("{prefix} failed {reason}");
                code = 1;
            }
        }
    }
    std::process::exit(code);
}
