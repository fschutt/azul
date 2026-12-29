//! How a start ends, what becomes of the password after another program had the port, and what waits when the bridge is
//! turned off. Nothing here serves (that ends the process) and nothing touches the login items of the computer.

use azul_storage::testing::TempDir;

use super::*;
use crate::secrets::FileKeyring;

/// A bridge that is set up in a folder of its own, with four free ports; its options serve an empty drive in memory.
fn set_up_bridge(dir: &TempDir) -> (Options, BridgeConfig, String) {
    let secrets = FileKeyring(azcloud_kit::secrets::FileSecrets::new(StateDir::open(&dir.0).unwrap().secrets().path().to_path_buf()));
    let free: Vec<std::net::TcpListener> = (0..4).map(|_| net::bind_loopback(0).unwrap()).collect();
    let ports: Vec<u16> = free.iter().map(|one| one.local_addr().unwrap().port()).collect();
    let options = Options {
        command: String::from("serve"),
        state_dir: Some(dir.0.clone()),
        address: Some(String::from("ada@example.org")),
        keyring: Some(String::from("file")),
        memory: true,
        imap_port: Some(ports[0]),
        smtp_port: Some(ports[1]),
        dav_port: Some(ports[2]),
        pim_port: Some(ports[3]),
        ..Options::default()
    };
    let (password, config) = configure(&options, &dir.0, &secrets, KeyringChoice::File).unwrap();
    (options, config, password.unwrap())
}

fn password_now(options: &Options) -> String {
    open_state(options).unwrap().secrets.get(PASSWORD_ENTRY).unwrap().unwrap()
}

/// Another program listens on the port of the mail: the start ends as that, says so for the window, and the password that a
/// mail program may have sent there works no more once the bridge starts.
#[test]
fn a_taken_port_is_an_end_of_its_own_and_the_next_start_has_a_new_password() {
    let dir = TempDir::new("bridge-port-taken");
    let (options, config, before) = set_up_bridge(&dir);
    let stranger = net::bind_loopback(config.smtp_port).unwrap();
    let taken = Failed::PortTaken { server: Server::Smtp, port: config.smtp_port };
    assert_eq!(serve(&options), Err(taken.clone()));
    let last = LastStart { end: taken.into(), password: PasswordNote::Exposed, new_ports: Vec::new() };
    assert_eq!(LastLook::at(&dir.0), LastLook::Was(last));
    assert_eq!(password_now(&options), before, "while the stranger listens a new one would go to him too");
    let line: Vec<String> = ["--state-dir", &dir.0.display().to_string(), "--keyring", "file", "serve", "--memory", "--smtp-port", &config.smtp_port.to_string()].map(String::from).to_vec();
    assert_eq!(main_of(&line, &[]), PORT_TAKEN);
    drop(stranger);

    let instance = single::claim_to_serve(&dir.0).unwrap();
    let mut note = LastLook::at(&dir.0).password();
    let mut ports = Ports::default();
    let ready = prepare(&options, &dir.0, &config, &instance, &mut ports, &mut note);
    assert!(ready.is_ok(), "{:?}", ready.err());
    assert_eq!(note, PasswordNote::Renewed);
    let renewed = password_now(&options);
    assert_ne!(renewed, before);
    // and it stays that one: a start after it makes no third
    let mut again = Ports::default();
    drop(ports);
    assert!(prepare(&options, &dir.0, &config, &instance, &mut again, &mut note).is_ok());
    assert_eq!((password_now(&options), note), (renewed, PasswordNote::Renewed));
}

/// While one port is taken the others are held, so nobody else gets them meanwhile.
#[test]
fn the_free_ports_are_held_while_another_one_is_taken() {
    let dir = TempDir::new("bridge-ports");
    let (_, config, _) = set_up_bridge(&dir);
    let wanted = [config.imap_port, config.smtp_port, config.dav_port, config.pim_port];
    let stranger = net::bind_loopback(config.imap_port).unwrap();
    let mut ports = Ports::default();
    assert_eq!(ports.take(wanted), Err(Failed::PortTaken { server: Server::Imap, port: config.imap_port }));
    for port in &wanted[1..] {
        assert!(net::bind_loopback(*port).is_err_and(|e| is_taken(&e)), "{port} is held");
    }
    drop(stranger);
    assert_eq!(ports.take(wanted), Ok(()));
    assert_eq!([0, 1, 2, 3].map(|at| ports.number(at)), wanted);
}

/// A bridge that a login started waits with its ports held; it can be told to end, and says that it sends nothing.
#[test]
fn a_waiting_bridge_can_be_told_to_end() {
    let dir = TempDir::new("bridge-waits");
    let started = std::time::Instant::now();
    assert!(matches!(wait(&dir.0, "ada@example.org", Duration::from_millis(100)), Wait::Over));
    std::fs::write(dir.0.join("stop"), b"").unwrap();
    assert!(matches!(wait(&dir.0, "ada@example.org", Duration::from_secs(600)), Wait::Told));
    assert!(started.elapsed() < Duration::from_secs(60));
}

/// Mail that waits is counted, also when its entry cannot be read; "Turn off" asks then, and the bridge stays as it is.
#[test]
fn turning_off_asks_while_mail_waits() {
    let dir = TempDir::new("bridge-off-asks");
    let (options, config, _) = set_up_bridge(&dir);
    assert_eq!(waiting(&options), Ok(Waiting::default()));
    // a server that does not answer: the mail is taken and waits
    let silent = net::bind_loopback(0).unwrap().local_addr().unwrap().port();
    let settings = azmail_core::send::SendSettings {
        route: azmail_core::send::SendRoute::Smtp { host: String::from("127.0.0.1"), port: silent },
        tls: azmail_core::send::TlsPolicy::Off,
        ..Default::default()
    };
    let spool = azmail_core::store::DriveFolder::outside(dir.0.join(config::SPOOL_DIR));
    let mail = azmail_core::send::PreparedMail {
        from: config.address.clone(),
        recipients: vec![String::from("ben@example.net")],
        bytes: b"From: Ada <ada@example.org>\r\nTo: ben@example.net\r\nSubject: Hi\r\n\r\nHello.\r\n".to_vec(),
    };
    let sent = azmail_core::send::send_prepared(&spool, &config.account, &settings, &mail);
    assert_eq!((sent.delivered, sent.pending), (0, 1));
    let left = waiting(&options).unwrap();
    assert_eq!(left.mails, 1);
    assert!(!left.why.is_empty(), "the server's silence is said");
    // an entry nobody can read may be a mail that did not go
    std::fs::write(azmail_core::send::outbox_dir(&spool, &config.account).path().join("x.json"), b"{").unwrap();
    assert_eq!(waiting(&options).unwrap().mails, 2);
    let instance = single::claim_to_serve(&dir.0).unwrap();
    assert!(matches!(turn_off(&options, OffWith::NoMail), Ok(Off::MailWaits(left)) if left.mails == 2));
    assert_eq!(single::take_stop(&dir.0), Ok(Asked::Nothing), "nobody told it to end");
    drop(instance);
}

/// The settings are damaged: "Turn off" and "Remove" still ask about the mail that waits, and "Set up" takes it along.
#[test]
fn settings_that_cannot_be_read_lose_no_mail_and_stop_nobody() {
    let dir = TempDir::new("bridge-damaged");
    let (options, _, before) = set_up_bridge(&dir);
    let spool = dir.0.join(config::SPOOL_DIR);
    let outbox = |account: &str| spool.join(account).join(azmail_core::send::OUTBOX_DIR);
    // AzMail's name of the account, which only the settings knew
    std::fs::create_dir_all(outbox("a7")).unwrap();
    std::fs::create_dir_all(outbox("ada@example.org")).unwrap();
    std::fs::write(outbox("a7").join("1.json"), b"{}").unwrap();
    std::fs::write(outbox("a7").join("1.eml"), b"Subject: Hi\r\n\r\n").unwrap();
    std::fs::write(dir.0.join(config::CONFIG_FILE), b"{\"format\": ").unwrap();
    assert!(matches!(turn_off(&options, OffWith::NoMail), Ok(Off::MailWaits(left)) if left.mails == 1));

    let secrets = open_state(&options).unwrap().secrets;
    let (password, config) = configure(&options, &dir.0, &*secrets, KeyringChoice::File).unwrap();
    assert_eq!((password, password_now(&options)), (None, before), "the other programs keep their password");
    assert_eq!(BridgeConfig::load(&dir.0).unwrap(), Some(config));
    assert_eq!(std::fs::read(dir.0.join("bridge.json.unreadable")).unwrap(), b"{\"format\": ");
    assert!(outbox("ada@example.org").join("1.eml").is_file() && !outbox("a7").join("1.json").exists());
    assert_eq!(waiting(&options).unwrap().mails, 1);
}

/// The receiver refused the mail, and the drive does not answer: the bridge that ends now is the only one that knows.
#[test]
fn a_report_that_waits_for_the_drive_is_mail_that_waits() {
    let dir = TempDir::new("bridge-report-waits");
    let (options, config, _) = set_up_bridge(&dir);
    let reports = dir.0.join(config::SPOOL_DIR).join(&config.account).join(REPORTS_DIR);
    std::fs::create_dir_all(&reports).unwrap();
    std::fs::write(reports.join("000000000001-10.eml"), b"Subject: Undelivered mail: Hi\r\n\r\n").unwrap();
    assert!(matches!(turn_off(&options, OffWith::NoMail), Ok(Off::MailWaits(left)) if left.mails == 1));
}

/// A bridge that is set up again while another program has its port gets a new port, and that is not silent: a mail program
/// may have sent the password there, so the next start makes a new one, and both ports are written down for the window.
#[test]
fn setting_up_again_beside_a_stranger_names_the_new_port_and_renews_the_password() {
    let dir = TempDir::new("bridge-port-changed");
    let (options, config, before) = set_up_bridge(&dir);
    let again = Options { imap_port: None, smtp_port: None, dav_port: None, pim_port: None, ..options.clone() };
    let secrets = open_state(&options).unwrap().secrets;
    let stranger = net::bind_loopback(config.imap_port).unwrap();
    let (password, changed) = configure(&again, &dir.0, &*secrets, KeyringChoice::File).unwrap();
    assert_eq!(password, None);
    assert_ne!(changed.imap_port, config.imap_port);
    let first = NewPort { server: Server::Imap, before: config.imap_port, now: changed.imap_port };
    let last = LastLook::at(&dir.0);
    assert_eq!((last.password(), last.new_ports()), (PasswordNote::Exposed, &[first][..]));

    // A second change keeps the port that the mail programs have.
    let other = net::bind_loopback(changed.imap_port).unwrap();
    let (_, second) = configure(&again, &dir.0, &*secrets, KeyringChoice::File).unwrap();
    let both = NewPort { now: second.imap_port, ..first };
    assert_eq!(LastLook::at(&dir.0).new_ports(), [both]);
    drop((stranger, other));

    let instance = single::claim_to_serve(&dir.0).unwrap();
    let mut note = LastLook::at(&dir.0).password();
    let ready = prepare(&again, &dir.0, &second, &instance, &mut Ports::default(), &mut note);
    assert!(ready.is_ok(), "{:?}", ready.err());
    assert_ne!(password_now(&options), before);
    LastStart::write(&dir.0, StartEnd::Serves, note).unwrap();
    assert_eq!(LastLook::at(&dir.0).new_ports(), [both], "named until the person has the password");
    azcloud_kit::bridge::password_is_known(&dir.0).unwrap();
    assert!(LastLook::at(&dir.0).new_ports().is_empty());
}

/// One whose ports are free keeps them and its password.
#[test]
fn setting_up_again_changes_nothing_when_the_ports_are_free() {
    let dir = TempDir::new("bridge-ports-kept");
    let (options, config, before) = set_up_bridge(&dir);
    let secrets = open_state(&options).unwrap().secrets;
    let again = Options { imap_port: None, smtp_port: None, dav_port: None, pim_port: None, ..options.clone() };
    let (_, same) = configure(&again, &dir.0, &*secrets, KeyringChoice::File).unwrap();
    assert_eq!((same.imap_port, same.smtp_port), (config.imap_port, config.smtp_port));
    assert_eq!((LastLook::at(&dir.0), password_now(&options)), (LastLook::Never, before));
}
