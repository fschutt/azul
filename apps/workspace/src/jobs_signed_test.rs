//! The jobs of Updates with a signed release: the engine the app ships, azul's HTTP client and a server on this computer. The keys are
//! thrown away with the test; the root is named in the config, which only a test build reads.

use std::{
    collections::BTreeMap,
    io::{Read as _, Write as _},
    net::TcpListener,
    path::{Path, PathBuf},
};

use azul_app_release::{
    bundle::{Bundle, Signed},
    keys::{KeyStatement, DOMAIN},
    list::Rollout,
    pins::RootPin,
    sign::{list_of, Asset, Plan},
    text::hex,
};
use azul_crypto::{
    registry::SUITE_STRONG_1024,
    rng::OsRng,
    sig::{sig_keygen, sign, SigningKeys, VerifyKeys},
    Policy,
};
use azul_storage::testing::TempDir;

use super::*;
use crate::model::{Os, Places};

type Pair = (VerifyKeys, SigningKeys);

fn pair() -> Pair {
    sig_keygen(SUITE_STRONG_1024, &mut OsRng).unwrap()
}

fn signed(keys: &Pair, text: String) -> Signed {
    let set = sign(&Policy::strongest(), &keys.1, DOMAIN, text.as_bytes(), &mut OsRng).unwrap();
    Signed { signature: hex(&set.to_bytes()), text }
}

/// Serves the files of `folder` on this computer until the test ends; the address.
fn serve(folder: PathBuf) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let (mut head, mut byte) = (Vec::new(), [0u8; 1]);
            while !head.ends_with(b"\r\n\r\n") && head.len() < 16_384 && matches!(stream.read(&mut byte), Ok(1)) {
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head).into_owned();
            let path = head.split(' ').nth(1).unwrap_or("/").trim_start_matches('/').to_string();
            let (status, body) = match std::fs::read(folder.join(path)) {
                Ok(body) => ("200 OK", body),
                Err(_) => ("404 Not Found", Vec::new()),
            };
            let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = stream.write_all(&body);
        }
    });
    address
}

/// Publishes AzWriter `version` in `web`: a package as the release page has it, and the list signed by `key`.
fn publish(web: &Path, root: &Pair, named: &Pair, key: &Pair, version: &str) {
    std::fs::create_dir_all(web).unwrap();
    let column = match azul_app_release::platform().as_str() {
        "linux-x86_64" => "linux",
        "linux-aarch64" => "linux-arm64",
        "macos-aarch64" => "macos-arm64",
        "macos-x86_64" => "macos-intel",
        _ => "windows",
    };
    let name = format!("AzWriter-{version}.tar.gz");
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    let mut header = tar::Header::new_gnu();
    let program = format!("program {version}");
    header.set_mode(0o755);
    header.set_size(program.len() as u64);
    tar.append_data(&mut header, "AzWriter-program", program.as_bytes()).unwrap();
    std::fs::write(web.join(&name), tar.into_inner().unwrap().finish().unwrap()).unwrap();
    let now = unix_now();
    let plan = Plan {
        channel: "stable".into(),
        version: version.into(),
        tag: version.into(),
        issued: now,
        days: 400,
        rollout: Rollout::Everyone,
        safe_from: BTreeMap::new(),
        notes: BTreeMap::new(),
        folders: BTreeMap::from([("azwriter".to_string(), "docs".to_string())]),
    };
    let list = list_of(web, &[Asset { name, app: "AzWriter".into(), column: column.into() }], &plan, None, &[]).unwrap();
    let statement = KeyStatement { number: 1, issued: now, until: now + 86_400, root: root.0.clone(), key: named.0.clone() };
    let bundle = Bundle::new(Vec::new(), signed(root, statement.text()), signed(key, list.text()));
    std::fs::write(web.join("stable.json"), bundle.to_bytes()).unwrap();
}

/// Runs `job` as the worker does, with the engine the app ships.
fn done(job: Job, fetching: &Fetching) -> Vec<Progress> {
    let mut steps = Vec::new();
    run(&AzulEngine::default(), job, fetching, &mut |step| steps.push(step));
    steps
}

fn writer(fetching: &Fetching) -> Installed {
    let apps = model::installed(&AzulEngine::default(), &fetching.places, &fetching.updates);
    apps.into_iter().find(|a| a.entry.key == "azwriter").expect("AzWriter is installed")
}

fn program(fetching: &Fetching) -> String {
    std::fs::read_to_string(&writer(fetching).registration.binary).unwrap()
}

/// A computer whose Azlin folder is below `dir`. It believes `root`, and asks `address` for updates.
fn computer(dir: &Path, address: &str, root: &Pair) -> Fetching {
    let azlin_dir = dir.join(".azlin");
    let config = serde_json::json!({"updates": {
        "manifest_url": format!("{address}/{{channel}}.json"),
        "root_public_key": RootPin::of(1, &root.0).to_string(),
    }});
    std::fs::create_dir_all(&azlin_dir).unwrap();
    std::fs::write(azlin_dir.join("config.json"), config.to_string()).unwrap();
    let (shared, problem) = AzlinConfig::load(&azlin_dir.join("config.json"));
    assert_eq!(problem, None);
    Fetching {
        places: Places {
            config: azlin_dir.join("config.json"),
            install_dir: azlin_dir.join("apps"),
            azlin_dir,
            home: dir.to_path_buf(),
            data_home: dir.join(".local/share"),
            start_menu: dir.join("Start Menu"),
            os: Os::Linux,
        },
        updates: shared.updates,
        keys: &[],
        floors: &[],
        cohort: 99,
    }
}

#[test]
fn a_signed_release_is_installed_updated_and_taken_back_and_a_forged_one_is_refused() {
    let dir = TempDir::new("jobs-signed");
    let web = dir.path().join("web");
    let (root, key, stranger) = (pair(), pair(), pair());
    let address = serve(web.clone());
    let f = computer(dir.path(), &address, &root);
    let entry = model::entry("azwriter").unwrap();

    publish(&web, &root, &key, &key, "1.0.0");
    let steps = done(Job::Install { apps: vec![entry], channel: Channel::Stable, autoupdate: true, install_dir: None }, &f);
    assert!(steps.iter().any(|s| matches!(s, Progress::Installed { result: Ok(r), .. } if r.version == "1.0.0")), "{steps:?}");
    assert_eq!(program(&f), "program 1.0.0");

    // Check stages the newer one, Update puts it in place and keeps the one before.
    publish(&web, &root, &key, &key, "1.1.0");
    let steps = done(Job::Check { apps: vec![writer(&f)] }, &f);
    assert!(steps.iter().any(|s| matches!(s, Progress::Checked { status: Status::Staged(r), .. } if r.version == "1.1.0")), "{steps:?}");
    let steps = done(Job::Update { apps: vec![(writer(&f), None)] }, &f);
    assert!(steps.iter().any(|s| matches!(s, Progress::Updated { result: Ok(r), .. } if r.version == "1.1.0")), "{steps:?}");
    assert_eq!((program(&f).as_str(), writer(&f).previous.as_deref()), ("program 1.1.0", Some("1.0.0")));

    let steps = done(Job::Revert { entry }, &f);
    assert!(steps.iter().any(|s| matches!(s, Progress::Reverted { result: Ok((from, r)), hole: Hole::NoneKnown, .. } if from == "1.1.0" && r.version == "1.0.0")), "{steps:?}");
    assert_eq!((program(&f).as_str(), writer(&f).previous), ("program 1.0.0", None));

    // A newer release that somebody else signed: the row says why, and nothing changes.
    publish(&web, &root, &key, &stranger, "6.6.6");
    let refused = |step: &Progress| matches!(step, Progress::Checked { status: Status::Failed(why), .. } if why.starts_with("kit-update-refused-unsigned"));
    let steps = done(Job::Check { apps: vec![writer(&f)] }, &f);
    assert!(steps.iter().any(refused), "{steps:?}");
    let steps = done(Job::Update { apps: vec![(writer(&f), None)] }, &f);
    assert!(steps.iter().any(|s| matches!(s, Progress::Updated { result: Err(_), .. })), "{steps:?}");
    assert_eq!(program(&f), "program 1.0.0");
    // The window says it in words.
    let _words = crate::l10n::in_english();
    let said = steps.into_iter().map(Progress::said).any(|s| matches!(s, Progress::Updated { result: Err(why), .. } if why == "The updates are not signed by Azlin. Nothing was installed."));
    assert!(said);

    let steps = done(Job::Uninstall { entry }, &f);
    assert!(steps.iter().any(|s| matches!(s, Progress::Uninstalled { result: Ok(()), .. })), "{steps:?}");
    assert!(!f.places.app("azwriter").install.join("current").exists());
}

/// The folder and the channel of the wizard could not be written: the apps were installed all the same, and the updates went elsewhere.
#[test]
fn nothing_is_installed_when_the_choices_cannot_be_written() {
    let dir = TempDir::new("jobs-choices");
    std::fs::write(dir.path().join("a-file"), "x").unwrap();
    let azlin_dir = dir.path().join("a-file");
    let f = Fetching {
        places: Places {
            config: azlin_dir.join("config.json"),
            install_dir: dir.path().join("apps"),
            azlin_dir,
            home: dir.path().to_path_buf(),
            data_home: dir.path().join(".local/share"),
            start_menu: dir.path().join("Start Menu"),
            os: Os::Linux,
        },
        updates: Default::default(),
        keys: &[],
        floors: &[],
        cohort: 99,
    };
    let apps = vec![model::entry("azwriter").unwrap(), model::entry("azmail").unwrap()];
    let steps = done(Job::Install { apps, channel: Channel::Stable, autoupdate: true, install_dir: None }, &f);
    let failed = steps.iter().filter(|s| matches!(s, Progress::Installed { result: Err(why), .. } if why.contains("config.json"))).count();
    assert_eq!((failed, steps.len()), (2, 4), "{steps:?}");
    assert!(!dir.path().join("apps").exists());
}

#[test]
fn a_version_that_did_not_open_is_named_and_stays_on_offer_after_the_person_went_back() {
    let dir = TempDir::new("jobs-did-not-open");
    let web = dir.path().join("web");
    let (root, key) = (pair(), pair());
    let f = computer(dir.path(), &serve(web.clone()), &root);
    let entry = model::entry("azwriter").unwrap();
    publish(&web, &root, &key, &key, "1.0.0");
    done(Job::Install { apps: vec![entry], channel: Channel::Stable, autoupdate: true, install_dir: None }, &f);
    publish(&web, &root, &key, &key, "1.1.0");
    done(Job::Update { apps: vec![(writer(&f), None)] }, &f);
    assert_eq!(program(&f), "program 1.1.0");
    let named = || {
        let steps = done(Job::Requests, &f);
        let [Progress::DidNotOpen { apps }] = steps.as_slice() else { panic!("{steps:?}") };
        apps.iter().map(|(key, line)| format!("{key} {} {}", line.version, line.back)).collect::<Vec<_>>()
    };
    assert!(named().is_empty(), "nobody has started it");

    let paths = f.places.app("azwriter");
    let _due = opened::started(&paths, "1.1.0", unix_now() - 61);
    assert_eq!(named(), ["azwriter 1.1.0 1.0.0"]);
    assert_eq!(program(&f), "program 1.1.0", "it is only said");

    let steps = done(Job::GoBack { entry }, &f);
    assert!(steps.iter().any(|s| matches!(s, Progress::WentBack { result: Ok((left, r)), .. } if left == "1.1.0" && r.version == "1.0.0")), "{steps:?}");
    assert_eq!(program(&f), "program 1.0.0");
    assert!(named().is_empty());
    // Read again as the next AzWorkspace does.
    let (shared, _) = AzlinConfig::load(&f.places.config);
    let f = Fetching { updates: shared.updates, ..f.clone() };
    let steps = done(Job::Check { apps: vec![writer(&f)] }, &f);
    assert!(steps.iter().any(|s| matches!(s, Progress::Checked { status: Status::Staged(r), .. } if r.version == "1.1.0")), "{steps:?}");

    let _due = opened::started(&paths, "1.0.0", unix_now());
    std::fs::write(opened::file(&paths), "{}").unwrap();
    let steps = done(Job::Uninstall { entry }, &f);
    assert!(steps.iter().any(|s| matches!(s, Progress::Uninstalled { result: Ok(()), .. })), "{steps:?}");
    assert!(!opened::file(&paths).exists(), "an uninstall takes the record along");
}
