use azlin_sdt::{BridgeKey, OwnerKeys, Suite};
use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    fixtures::{container, put, small_site, Keyset, SITE},
    localserve,
    serve_command::serve_file,
};
#[cfg(feature = "install")]
use crate::scripted::{output, Scripted};

/// A server that left a network still has what its sites gave it. Each secret is named once, for the app and for the functions, and a site whose file
/// cannot be read is named instead of being passed over.
#[cfg(feature = "install")]
#[test]
fn the_secrets_that_a_server_takes_with_it_are_named_for_every_kind_of_site() {
    let dir = TempDir::new("azproxy");
    let home = Home::new(dir.path().join("home"));
    let keys = crate::fixtures::keyset();
    let remember = |host: &str| folders::write(&home, &folders::Binding { host: host.to_string(), network: "main".to_string(), folder: folders::normal(dir.path()), staging: folders::Staging::New }).unwrap();
    let keep = |host: &str, bytes: &[u8]| {
        remember(host);
        put(home.build_file(host).parent().unwrap(), &format!("{host}.sdt"), bytes, 1_800_000_000);
    };
    let site = |hosts: &str, kind: &str, rest: &str| {
        let text = format!("format = 2\nmin_azproxy = \"{}\"\n\n[site]\nname = \"T\"\nhosts = [{hosts}]\nkind = \"{kind}\"\n{rest}", crate::fixtures::PROGRAM);
        crate::fixtures::container_with(&keys, &text, SITE, 1, &[("index.html", b"x")]).0
    };
    let pay = "[[site.web.server_functions]]\nname = \"pay\"\ncode = \"files/pay.wasm::pay\"\nenv = { PAY_KEY = \"${secret:PAY_KEY}\", LINK_KEY = \"${secret:APP_KEY}\" }\n";
    let run = format!("[run]\nruntime = {{ tool = \"php\", version = \"8.3.38\", sha256 = \"sha256-{}\" }}\ncommand = [\"php\"]\nsecrets = [\"APP_KEY\"]\n\n[run.env]\nAPP_KEY = \"${{secret:APP_KEY}}\"\n", "f2".repeat(32));
    keep("app.test", &site("\"app.test\"", "wasix", &format!("{pay}{run}")));
    keep("files.test", &site("\"files.test\", \"www.files.test\"", "static", &pay.replace(", LINK_KEY = \"${secret:APP_KEY}\"", "")));
    remember("www.files.test");
    keep("broken.test", b"no sdt file");
    remember("gone.test");

    let text = secrets_left(&home, "main", "one");
    let lines: Vec<(&str, &str)> = text.lines().map(|line| line.split_once("--network main").map_or((line, ""), |(order, why)| (order, why))).collect();
    let set = |host: &str, name: &str| format!("Next: azproxy set --site {host} --secret {name} ");
    let of_the_app: Vec<&str> = lines.iter().filter(|(_, why)| why.contains("one knows the secret the app had")).map(|(order, _)| *order).collect();
    assert_eq!(of_the_app, [set("app.test", "APP_KEY")], "a name that the app and a function have is said once: {text}");
    let from_elsewhere: Vec<&str> = lines.iter().filter(|(_, why)| why.contains("make a new one at the service")).map(|(order, _)| *order).collect();
    assert_eq!(from_elsewhere, [set("app.test", "PAY_KEY"), set("files.test", "PAY_KEY"), set("www.files.test", "PAY_KEY")], "{text}");
    for host in ["broken.test", "gone.test"] {
        assert!(lines.iter().any(|(order, _)| order.starts_with(&format!("{host}: its file cannot be read here (")) && order.contains("one may know its secrets")), "{host}: {text}");
    }
    assert_eq!(lines.len(), 6, "{text}");

    // One that is damaged, and more than are listed: neither is passed over.
    std::fs::write(home.folder_file("a.damaged.test"), "azproxy-folder 1\nnetwork main\n").unwrap();
    let had = 5;
    (had..=folders::MOST).for_each(|number| remember(&format!("n{number}.test")));
    let text = secrets_left(&home, "main", "one");
    assert!(text.lines().any(|line| line.starts_with("One site cannot be read here and may be one of main (") && line.contains("a.damaged.test") && line.contains("one may know its secrets")), "{text}");
    assert!(text.ends_with("And 2 more sites that are not listed here. one may know the secrets of the ones of main: set new ones.\n"), "{text}");
}

fn words(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_string).collect()
}

fn env(dir: &TempDir) -> Env {
    Env { home: Some(dir.path().join("home")), keychain: Keychain::files(), exe_dir: Some(dir.path().to_path_buf()), ssh_dir: None, #[cfg(feature = "install")] ssh: None, host_name: None, vars: Vars::default(), resolve: None, now: 1_800_000_000, stdin: None, allow_classical_kex: false, heard: Default::default(), patience: crate::shows::Patience { soon: std::time::Duration::from_millis(40), ready: std::time::Duration::from_millis(400), pause: std::time::Duration::from_millis(5) }, cloudflare_api: None, colour: false }
}

fn go(env: &Env, line: &str) -> (i32, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(&words(line), env, &mut out, &mut err);
    (code, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
}

/// A folder made from the static template, with the host written into its azproxy.json.
fn static_site(env: &Env, dir: &TempDir, host: &str) -> PathBuf {
    let site = dir.path().join("site");
    let (code, _, err) = go(env, &format!("template init static {}", site.display()));
    assert_eq!(code, 0, "{err}");
    let file = site.join("azproxy.json");
    let text = std::fs::read_to_string(&file).unwrap().replace("site.example.org", host);
    std::fs::write(&file, text).unwrap();
    site
}

/// Writes `key` with `value` as the last key of the `azproxy.json` of `site`.
fn with_key(site: &Path, key: &str, value: &str) {
    let file = site.join("azproxy.json");
    let text = std::fs::read_to_string(&file).unwrap();
    let body = text.trim_end().strip_suffix('}').unwrap().trim_end();
    std::fs::write(&file, format!("{body},\n  \"{key}\": {value}\n}}\n")).unwrap();
}

/// The file of the first form (sealed to a key of a proxy, readable by the owner key of this computer): what `package` made before the
/// zip form. The migration of `package OLD.sdt NEW.sdt` reads such a file; the proxy does not take it.
fn old_file(env: &Env, site: &Path, out: &Path, version: u64) {
    let home = Home::new(env.home.clone().unwrap());
    let bridge = BridgeKey::generate(Suite::DEFAULT, &mut OsRng).unwrap();
    let owner = home.owner_keys(true).unwrap();
    let request = azlin_sdt::package::Request { folder: site, out, proxies: vec![bridge.slot_public()], epoch: 0, site_id: [0x5a; 16], version: Some(version), name: None, fallback_name: "web", allow: Vec::new(), block_log2: None, now: env.now, generator: "azproxy 0.1.0" };
    azlin_sdt::package::package(&request, &owner.keys, &azlin_sdt::Limits::default(), &mut OsRng).unwrap();
}

/// The zip form of `site` at `version`, made by `azproxy package`.
fn zip_file(env: &Env, site: &Path, out: &Path, version: u64) {
    let (code, _, err) = go(env, &format!("package {} {} --version {version}", site.display(), out.display()));
    assert_eq!(code, 0, "{err}");
}

/// A proxy on this computer (a state folder with its key, taking records of the control key of this computer) and a folder of the
/// static template for `pages.test`.
fn local_proxy(dir: &TempDir, env: &Env) -> (PathBuf, PathBuf) {
    let root = dir.path().join("lib");
    go(env, &format!("keygen --root {}", root.display()));
    let (code, key, err) = go(env, "control-key");
    assert_eq!(code, 0, "{err}");
    let key_file = dir.path().join("owner-control.pub");
    std::fs::write(&key_file, key).unwrap();
    let (code, _, err) = go(env, &format!("trust {} --root {}", key_file.display(), root.display()));
    assert_eq!(code, 0, "{err}");
    (root, static_site(env, dir, "pages.test"))
}

#[test]
fn no_arguments_help_and_version_print_the_text_and_succeed() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (code, out, _) = go(&env, "");
    assert_eq!(code, 0);
    assert!(out.starts_with("azproxy ") && out.contains("The first run, in this order:") && out.contains("The seven verbs:") && out.contains("azproxy help all"), "{out}");
    assert_eq!(go(&env, "help").1, out);
    assert_eq!(go(&env, "--help").1, out);
    let (code, all, _) = go(&env, "help all");
    assert_eq!(code, 0);
    assert!(all.contains("Every verb:") && all.contains("In this version:") && all.contains("  accept       "), "{all}");
    assert!(go(&env, "help install").1.starts_with("azproxy install (USER@HOST[:PORT] | --server NAME) [--key FILE]"));
    assert_eq!(go(&env, "install --help").1, go(&env, "help install").1);
    assert!(go(&env, "help limits").1.contains("header-bytes"));
    assert_eq!(go(&env, "version").1, format!("azproxy {}\n", env!("CARGO_PKG_VERSION")));
    assert_eq!(go(&env, "--version").1, go(&env, "version").1);
}

#[test]
fn a_wrong_command_or_flag_is_a_usage_failure_with_one_line_on_the_error_output() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    for line in ["nope", "help nope", "serve --nope", "probe", "probe --port x", "connect", "connect place.txt", "connect place.txt --proxy a --root /x", "serve --port 0", "serve --bind localhost", "serve --limit nonsense", "serve --limit connections=0"] {
        let (code, out, err) = go(&env, line);
        assert_eq!(code, 64, "{line}: {err}");
        assert!(out.is_empty() && err.starts_with("azproxy: ") && err.lines().count() == 1, "{line}: {out:?} {err:?}");
    }
}

#[test]
fn keygen_print_unit_and_status_work_on_a_state_folder() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let root = dir.path().join("lib");
    let (code, out, _) = go(&env, &format!("keygen --root {}", root.display()));
    assert_eq!(code, 0);
    assert!(out.starts_with("BRIDGE_PUBLIC=") && out.ends_with("AZ-STATE=changed\n"), "{out}");
    assert!(go(&env, &format!("keygen --root {}", root.display())).1.ends_with("AZ-STATE=unchanged\n"));
    let (_, unit, _) = go(&env, &format!("print-unit --root {}", root.display()));
    assert!(unit.contains(&format!("ReadWritePaths={}\n", root.display())), "{unit}");
    let (code, status, _) = go(&env, &format!("status --root {}", root.display()));
    assert_eq!(code, 0);
    assert!(status.contains("none yet: run azproxy follow LINK --site HOST") && status.contains("sites         0 (at most 16"), "{status}");
}

#[test]
fn connect_then_sync_takes_the_file_at_the_place_and_says_so_and_a_refused_file_is_exit_2() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let root = dir.path().join("lib");
    let drive = dir.path().join("drive");
    std::fs::create_dir_all(&drive).unwrap();
    go(&env, &format!("keygen --root {}", root.display()));
    let place = dir.path().join("place.txt");
    std::fs::write(&place, format!("azproxy-place 1\nfolder {}\nobject pages/site.sdt\nfollow latest\n", drive.display())).unwrap();
    let (code, _, err) = go(&env, &format!("connect {} --root {}", place.display(), root.display()));
    assert_eq!(code, 64, "a site is made only when it is named: {err}");
    assert!(err.contains("--site HOST") && !root.join("sites").exists(), "{err}");
    // The files of this test are signed by a key of the test and not by the owner key of this computer, which a connect pins by default.
    let (code, out, err) = go(&env, &format!("connect {} --root {} --site pages.test --no-pin", place.display(), root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("connected") && out.contains("pages/site.sdt on a folder") && root.join("sites").join("pages.test").join("place.txt").is_file() && out.lines().last().unwrap().starts_with("Next: azproxy serve --root "), "{out}");

    let (code, out, _) = go(&env, &format!("sync --root {}", root.display()));
    assert_eq!((code, out.as_str()), (0, "waiting: version 0: the place has no file yet\n"));

    let keys = crate::fixtures::keyset();
    let (bytes, _) = container(&keys, SITE, 2, &small_site());
    put(&drive, "pages/site.sdt", &bytes, 1_700_000_100);
    let (code, out, _) = go(&env, &format!("sync --root {}", root.display()));
    assert_eq!((code, out.as_str()), (0, "serving: version 2: version 2 is live (4 files)\n"));
    let (_, status, _) = go(&env, &format!("status --root {}", root.display()));
    assert!(status.contains("state         serving, version 2") && status.contains("versions      1 on disk"), "{status}");

    let (bytes, _) = container(&keys, SITE, 1, &small_site());
    put(&drive, "pages/site.sdt", &bytes, 1_700_000_200);
    let (code, out, _) = go(&env, &format!("sync --root {}", root.display()));
    assert_eq!(code, 2, "{out}");
    assert!(out.starts_with("refused: version 2: ") && out.contains("older"), "{out}");
}

#[test]
fn package_moves_the_owner_key_into_the_keyring_in_two_commands_and_says_each_on_the_error_output() {
    let dir = TempDir::new("azproxy-cli");
    let files = env(&dir);
    let home = Home::new(files.home.clone().unwrap());
    let site = static_site(&files, &dir, "pages.test");
    let file = dir.path().join("site.sdt");
    let package = |env: &Env, version: u32| go(env, &format!("package {} {} --version {version}", site.display(), file.display()));

    // the first version of the program: the key is a file
    let (code, _, err) = package(&files, 1);
    assert_eq!((code, err.as_str()), (0, ""));
    let signer = home.owner_keys(false).unwrap().publisher();
    assert!(home.owner_key_file().is_file());

    // a computer with a keyring: the first command that needs the key puts it there and says so, a later one removes the file
    let memory = Arc::new(azul_storage::keyring::MemoryKeyring::new());
    let kept = Arc::new(crate::keychain::tests::OfTheSystem(memory.clone()));
    let keyring = Env { keychain: Keychain::in_keyring(kept), ..files.clone() };
    let (code, out, err) = package(&keyring, 2);
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("packaged "), "{out}");
    assert!(err.starts_with("azproxy: the owner key is in the keyring") && err.contains("owner.key") && err.contains("io.azlin.azproxy") && err.lines().count() == 1, "{err}");
    assert!(home.owner_key_file().is_file());
    assert_eq!(memory.names(), ["owner-key"]);
    crate::keychain::tests::time_passes(&home.owner_key_file());
    let (code, _, err) = package(&keyring, 3);
    assert!(code == 0 && err.contains("is removed") && err.lines().count() == 1, "{err}");
    assert!(!home.owner_key_file().exists());
    let (code, _, err) = package(&keyring, 4);
    assert_eq!((code, err.as_str()), (0, ""), "the move is told once");
    assert_eq!(home_of(&keyring).unwrap().owner_keys(false).unwrap().publisher(), signer, "the same owner as before the move");

    // a command that does not need the key leaves the keyring alone: the list and the version
    let counting = Arc::new(azul_storage::keyring::CountingKeyring::new());
    let quiet = Env { keychain: Keychain::in_keyring(counting.clone()), ..files };
    for line in ["list", "version", "help package"] {
        go(&quiet, line);
    }
    assert_eq!(counting.operations(), 0);
}

#[test]
fn a_file_is_taken_by_connect_and_sync_and_the_proxy_is_tied_to_the_owner_key_of_this_computer() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let home = Home::new(env.home.clone().unwrap());
    let root = dir.path().join("lib");
    go(&env, &format!("keygen --root {}", root.display()));
    let site = static_site(&env, &dir, "pages.test");
    let drive = dir.path().join("drive");
    std::fs::create_dir_all(&drive).unwrap();
    let place = dir.path().join("place.txt");
    std::fs::write(&place, format!("azproxy-place 1\nfolder {}\nobject site.sdt\nfollow latest\n", drive.display())).unwrap();
    // a connect that names no site is refused before the owner key is made
    assert_eq!(go(&env, &format!("connect {} --root {}", place.display(), root.display())).0, 64);
    assert!(!home.owner_key_file().exists());

    zip_file(&env, &site, &drive.join("site.sdt"), 7);
    let (code, _, err) = go(&env, &format!("connect {} --root {} --site pages.test", place.display(), root.display()));
    assert_eq!(code, 0, "{err}");
    let publisher = azlin_sdt::text::hex(&home.owner_keys(false).unwrap().publisher());
    let kept = std::fs::read_to_string(root.join("sites").join("pages.test").join("place.txt")).unwrap();
    assert!(kept.contains(&format!("publisher {publisher}")), "the owner key is pinned by default: {kept}");
    let (code, out, _) = go(&env, &format!("sync --root {}", root.display()));
    assert_eq!((code, out.as_str()), (0, "serving: version 7: version 7 is live (4 files)\n"));

    // a file that another key signed is refused by the proxy that is tied to the owner key
    let other = crate::fixtures::keyset();
    let (bytes, _) = container(&other, SITE, 8, &small_site());
    put(&drive, "site.sdt", &bytes, 1_700_000_300);
    let (code, out, _) = go(&env, &format!("sync --root {}", root.display()));
    assert_eq!(code, 2, "{out}");
    assert!(out.starts_with("refused: version 7: "), "{out}");
}

#[test]
fn package_makes_the_zip_form_of_a_folder_and_says_what_it_made() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let home = Home::new(env.home.clone().unwrap());
    let site = static_site(&env, &dir, "pages.test");
    let file = dir.path().join("site.sdt");
    let (code, out, err) = go(&env, &format!("package {} {} --version 7", site.display(), file.display()));
    assert_eq!(code, 0, "{err}");
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[0].starts_with(&format!("packaged {}: 4 files, 0 variants, ", site.display())) && lines[0].contains(", version 7, root "), "{out}");
    let pk = "a link to this page ends with #pk=";
    assert!(lines[1].starts_with(pk) && lines[1].len() == pk.len() + 64, "{out}");
    assert!(lines.iter().any(|line| line.starts_with("compressed copies: 0 smaller, ")), "{out}");
    assert_eq!(*lines.last().unwrap(), format!("Next: azproxy deploy {}", file.display()));
    assert_eq!(&std::fs::read(&file).unwrap()[..2], b"PK", "the file is a zip");
    let built: Vec<u64> = builds::read(&home, "pages.test").unwrap().iter().map(|build| build.version).collect();
    assert_eq!(built, [7], "the build is in the list of the host");

    // a number that is not above the highest build is refused; no number counts on from the list
    let (code, _, err) = go(&env, &format!("package {} {} --version 7", site.display(), file.display()));
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("version 7 is the highest build of pages.test"), "{err}");
    let (code, out, err) = go(&env, &format!("package {} {}", site.display(), file.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains(", version 8, root "), "{out}");

    // a file that looks like a secret is refused until it is named
    std::fs::write(site.join(".env"), b"X=1").unwrap();
    let (code, _, err) = go(&env, &format!("package {} {}", site.display(), file.display()));
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("looks like a secret"), "{err}");
    // One word names what a library may bring, and no .env.
    std::fs::create_dir_all(site.join("lib")).unwrap();
    std::fs::write(site.join("lib/test.pem"), format!("-----BEGIN PRIVATE KEY-----\n{}\n", "MI1e".repeat(16))).unwrap();
    let (code, _, err) = go(&env, &format!("package {} {} --allow-found", site.display(), file.display()));
    assert!(code == 2 && err.contains(".env looks like a secret"), "{err}");
    let (code, _, err) = go(&env, &format!("package {} {} --allow .env --allow-found", site.display(), file.display()));
    assert!(code == 0 && err.contains("names lib/test.pem (it matches *.pem)"), "{err}");
    let (code, _, err) = go(&env, &format!("package {} {} --allow .env", site.display(), file.display()));
    assert_eq!(code, 0, "{err}");
    assert!(builds::read(&home, "pages.test").unwrap().iter().any(|build| build.version == 9));

    // Who wants to know gets a line for each file, and only then. The template says that no name holds a hash.
    let settings = site.join("azproxy.json");
    let text = std::fs::read_to_string(&settings).unwrap();
    assert!(text.contains("\"hashed_names\": \"off\""), "{text}");
    std::fs::write(&settings, text.replace("\"hashed_names\": \"off\"", "\"hashed_names\": \"detect\"")).unwrap();
    std::fs::write(site.join("app-0a1b2c3d4e5f.js"), "let a = 1;\n".repeat(400)).unwrap();
    let (code, out, err) = go(&env, &format!("package {} {} --allow .env --files", site.display(), file.display()));
    let script = out.lines().find(|line| line.contains("  /app-0a1b2c3d4e5f.js  ")).unwrap_or_else(|| panic!("{code} {out} {err}"));
    let numbers: Vec<u64> = script.split_whitespace().take(2).map(|word| word.parse().unwrap()).collect();
    assert!(numbers[0] == 4400 && numbers[1] < 440 && script.ends_with("kept for a year: the file has a hash of hexadecimal digits in its name"), "{script}");
    let (code, out, err) = go(&env, &format!("package {} {} --allow .env", site.display(), file.display()));
    assert!(code == 0 && !out.contains("/app-0a1b2c3d4e5f.js"), "{out} {err}");

    // What is made smaller is written into the file of the folder and holds for the next build.
    let settings = || std::fs::read_to_string(site.join("azproxy.json")).unwrap();
    let (code, _, err) = go(&env, &format!("package {} {} --allow .env --optimize texts,copies", site.display(), file.display()));
    assert!(code == 0 && settings().contains("\"pictures\": false"), "{err}");
    let (code, _, err) = go(&env, &format!("package {} {} --allow .env --optimize all", site.display(), file.display()));
    assert!(code == 0 && !settings().contains("\"pictures\""), "{err}");
    let (code, _, err) = go(&env, &format!("package {} {} --optimize photos", site.display(), file.display()));
    assert!(code == 64 && err.contains("\"photos\" is not known here"), "{err}");

    for line in ["package", "package x", "package x y --version many", "package x y --proxy web", "package x y --site pages.test", "package x y z"] {
        assert_eq!(go(&env, line).0, 64, "{line}");
    }
    let (code, _, err) = go(&env, &format!("package {} {}", dir.path().join("nothing-here").display(), file.display()));
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("is not a folder that can be read"), "{err}");
}

#[test]
fn package_of_a_folder_without_a_site_file_detects_the_site() {
    let dir = TempDir::new("azproxy-cli-repo");
    let env = env(&dir);
    let repo = dir.path().join("old-site");
    std::fs::create_dir_all(repo.join("css")).unwrap();
    std::fs::write(repo.join("index.php"), "<? echo $db->query('SELECT 1'); ?>\n").unwrap();
    std::fs::write(repo.join("css/site.css"), "a{}").unwrap();
    assert_eq!(go(&env, &format!("package {}", repo.display())).0, 64, "a repository needs --site");
    let (code, out, err) = go(&env, &format!("package {} --site old.example.test --dry-run", repo.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("Detected: PHP files without a framework"), "{out}");
    assert!(repo.join(".azproxy/report.txt").is_file() && repo.join(".azproxy/build/azproxy.json").is_file());
    assert!(Home::new(env.home.clone().unwrap()).dir().join("sqlkeys/old.example.test.key").is_file());
    let file = dir.path().join("old.sdt");
    let (code, out, err) = go(&env, &format!("package {} {} --site old.example.test", repo.display(), file.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("packaged ") && file.is_file(), "{out}");
}

#[test]
fn a_project_without_a_site_file_is_packaged_and_deployed_with_the_file_that_its_framework_gets() {
    let dir = TempDir::new("azproxy-cli-project");
    let env = env(&dir);
    let (root, _) = local_proxy(&dir, &env);
    let blog = dir.path().join("blog");
    std::fs::create_dir_all(blog.join("public")).unwrap();
    std::fs::write(blog.join("hugo.toml"), "title = 'Blog'\n").unwrap();
    let shown = blog.display().to_string();
    // Not built, no host, a flag of a PHP site: nothing is written.
    let to = format!("--root {}", root.display());
    let (code, _, err) = go(&env, &format!("deploy {shown} --site blog.test {to}"));
    assert!(code == 2 && err.contains("Build the site first (hugo build --gc --minify)"), "{err}");
    std::fs::write(blog.join("public/index.html"), "<p>").unwrap();
    std::fs::write(blog.join("public/_redirects"), "/a /b 301\n").unwrap();
    let file = dir.path().join("blog.sdt");
    for (line, code, word) in [
        (format!("deploy {shown} {to}"), 64, "--site HOST"),
        (format!("package {shown}"), 64, "FILE.sdt"),
        (format!("package {shown} {} --site blog.test --dry-run", file.display()), 64, "--dry-run goes with the folder of a PHP site"),
        (format!("package {shown} {} --site blog.test --site b.test", file.display()), 64, "name one host"),
        (format!("deploy --framework hugo {to}"), 64, "--framework goes with the folder of a project"),
    ] {
        let (is, _, err) = go(&env, &line);
        assert!(is == code && err.contains(word), "{line}: {err}");
    }
    assert!(!blog.join("azproxy.json").exists());
    let (code, out, err) = go(&env, &format!("deploy {shown} --site blog.test {to}"));
    assert_eq!(code, 0, "{out}{err}");
    assert!(err.contains("azproxy.json is new: Hugo, the pages are in public"), "{err}");
    // The next one reads the file, and so does package, which takes the host that is in it and no other.
    let written = std::fs::read(blog.join("azproxy.json")).unwrap();
    for host in ["other.test", "blog.test --site b.test"] {
        let (code, _, err) = go(&env, &format!("package {shown} {} --site {host}", file.display()));
        assert!(code == 64 && err.contains("site.hosts") && !file.exists(), "{host}: {err}");
    }
    let (code, _, err) = go(&env, &format!("deploy {shown} --site other.test {to}"));
    assert!(code == 64 && err.contains("other.test is not one of the hosts"), "{err}");
    let (code, _, err) = go(&env, &format!("package {shown} {} --site blog.test", file.display()));
    assert!(code == 0 && file.is_file(), "the same command a second time: {err}");
    assert_eq!(std::fs::read(blog.join("azproxy.json")).unwrap(), written);
    let (code, _, err) = go(&env, &format!("package {shown} {}", file.display()));
    assert!(code == 0 && file.is_file() && !err.contains("is new"), "{err}");
    // A site that still has the example address of its template takes one.
    let written = std::fs::read_to_string(blog.join("azproxy.json")).unwrap();
    std::fs::write(blog.join("azproxy.json"), written.replace("blog.test", "blog.example.org")).unwrap();
    let (code, _, err) = go(&env, &format!("package {shown} {} --site blog.test --site b.test", file.display()));
    assert!(code == 64 && std::fs::read_to_string(blog.join("azproxy.json")).unwrap().contains("blog.example.org"), "{err}");
    let (code, _, err) = go(&env, &format!("package {shown} {} --site blog.test", file.display()));
    assert!(code == 0 && err.contains("blog.test now") && std::fs::read_to_string(blog.join("azproxy.json")).unwrap().contains("blog.test"), "{err}");
}

#[test]
fn package_of_a_folder_with_only_an_sdt_toml_writes_azproxy_json_once_and_says_so() {
    let dir = TempDir::new("azproxy-cli-old");
    let env = env(&dir);
    let site = dir.path().join("site");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(site.join("index.html"), "x").unwrap();
    std::fs::write(site.join("sdt.toml"), "# mine\nformat = 2\n[site]\nname = \"Old\"\nhosts = [\"old.test\"]\nkind = \"static\"\n").unwrap();
    let file = dir.path().join("old.sdt");
    let line = format!("package {} {}", site.display(), file.display());
    let (code, out, err) = go(&env, &line);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("packaged ") && err.contains(&format!("azproxy: {} is new: it says what sdt.toml says", site.join("azproxy.json").display())), "{err}");
    assert!(std::fs::read_to_string(site.join("azproxy.json")).unwrap().contains("\"hosts\": [\"old.test\"]"));
    assert!(std::fs::read_to_string(site.join("sdt.toml")).unwrap().starts_with("# mine\n"));
    let (code, _, err) = go(&env, &line);
    assert_eq!(code, 0, "{err}");
    assert!(!err.contains("is new") && err.contains("azproxy: warning: ") && err.contains("sdt.toml is not read"), "{err}");
}

#[test]
fn package_with_valid_days_signs_an_end_into_the_file_and_without_it_names_none() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let site = static_site(&env, &dir, "pages.test");
    let (file, other) = (dir.path().join("site.sdt"), dir.path().join("plain.sdt"));
    let end_of = |path: &std::path::Path| crate::fixtures::open(std::fs::read(path).unwrap(), &crate::fixtures::keyset()).file.meta.generated.unwrap().valid_until;
    let (code, _, err) = go(&env, &format!("package {} {} --valid-days 30", site.display(), file.display()));
    assert_eq!(code, 0, "{err}");
    assert_eq!(end_of(&file), Some(env.now + 30 * 86_400), "the end is a number of days from the time of the build");
    let (code, _, err) = go(&env, &format!("package {} {}", site.display(), other.display()));
    assert_eq!(code, 0, "{err}");
    assert_eq!(end_of(&other), None);
    for bad in ["0", "367", "x", "-1", "1.5"] {
        let (code, _, err) = go(&env, &format!("package {} {} --valid-days {bad}", site.display(), dir.path().join("late.sdt").display()));
        assert_eq!(code, 64, "{bad}: {err}");
        assert!(err.contains("--valid-days is a number of days from 1 to 366"), "{err}");
    }
    assert!(!dir.path().join("late.sdt").exists());
    let (code, _, err) = go(&env, &format!("package {} {} --valid-days 366", site.display(), dir.path().join("year.sdt").display()));
    assert_eq!(code, 0, "{err}");
    assert_eq!(end_of(&dir.path().join("year.sdt")), Some(env.now + 366 * 86_400));
}

#[test]
fn a_file_of_the_old_form_becomes_the_zip_form_with_the_next_version() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let root = dir.path().join("lib");
    go(&env, &format!("keygen --root {}", root.display()));
    let bridge = Store::new(&root).bridge_key().unwrap();
    let home = Home::new(env.home.clone().unwrap());
    let record = crate::home::ProxyRecord { name: "web".to_string(), login: "u@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: bridge.slot_public(), link: crate::fixtures::link(1), version: "v".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System };
    home.save_record(&record).unwrap();
    let site = dir.path().join("site");
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(site.join("index.html"), b"<h1>hello</h1>").unwrap();
    let old = dir.path().join("old.sdt");
    old_file(&env, &site, &old, 5);
    let new = dir.path().join("new.sdt");

    let (code, _, err) = go(&env, &format!("package {} {}", old.display(), new.display()));
    assert_eq!(code, 64, "{err}");
    assert!(err.contains("--site HOST") && !new.exists(), "{err}");
    assert_eq!(go(&env, &format!("package {} {} --site pages.test --allow .env", old.display(), new.display())).0, 64);
    assert_eq!(go(&env, &format!("package {} {} --site Not_A_Host", old.display(), new.display())).0, 64);

    let (code, out, err) = go(&env, &format!("package {} {} --site pages.test", old.display(), new.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with(&format!("packaged {}: 1 file, 0 variants, ", old.display())) && out.lines().next().unwrap().contains(", version 6, root "), "the old file is version 5: {out}");
    assert_eq!(out.lines().last().unwrap(), format!("Next: azproxy deploy {}", new.display()));
    assert_eq!(&std::fs::read(&new).unwrap()[..2], b"PK");
    assert_eq!(builds::read(&home, "pages.test").unwrap().iter().map(|build| build.version).collect::<Vec<_>>(), [6]);
    let (code, _, err) = go(&env, &format!("package {} {} --site pages.test --version 6", old.display(), new.display()));
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("version 6 is the highest build of pages.test"), "{err}");
    assert_eq!(go(&env, &format!("package {} {} --site pages.test --version 40", old.display(), new.display())).0, 0);
}

#[test]
fn template_list_prints_a_line_for_each_template_and_init_writes_the_folder_and_keeps_what_is_there() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (code, out, err) = go(&env, "template list");
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(out.lines().count(), azlin_sdt::templates::TEMPLATES.len() + 1, "a line for each, and what to type next: {out}");
    assert!(out.lines().any(|line| line.starts_with("static ") && line.contains(" static ")), "{out}");
    assert!(out.lines().any(|line| line.starts_with("wordpress  php ") && line.ends_with("(azproxy install --runner)")), "{out}");
    assert!(out.lines().last().unwrap().starts_with("Next: azproxy template init NAME"));

    let target = dir.path().join("docs");
    let (code, out, err) = go(&env, &format!("template init static {}", target.display()));
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.lines().filter(|line| line.starts_with("wrote ")).count(), 4, "{out}");
    assert!(out.lines().last().unwrap().starts_with("Next: ") && out.contains("azproxy package"), "{out}");
    assert!(target.join("azproxy.json").is_file() && target.join("assets").join("site.css").is_file());
    assert!(std::fs::read_to_string(target.join("azproxy.json")).unwrap().contains("\"hosts\": [\"docs.example.org\"]"));

    std::fs::write(target.join("index.html"), b"mine").unwrap();
    let (code, out, err) = go(&env, &format!("template init static {}", target.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains(&format!("kept {} (it is there already)", target.join("index.html").display())), "{out}");
    assert_eq!(out.lines().filter(|line| line.starts_with("wrote ")).count(), 0, "{out}");
    assert_eq!(std::fs::read(target.join("index.html")).unwrap(), b"mine");

    let file = dir.path().join("a-file");
    std::fs::write(&file, b"x").unwrap();
    let (code, _, err) = go(&env, &format!("template init static {}", file.display()));
    assert_eq!(code, 2, "{err}");
    let (code, out, _) = go(&env, "template schema");
    assert_eq!((code, out.as_str()), (0, azlin_sdt::siteschema::text_of_schema().as_str()));
    for line in ["template", "template init", "template init nope", "template list extra", "template wat", "template init static a b"] {
        assert_eq!(go(&env, line).0, 64, "{line}");
    }
}

#[test]
fn a_publisher_that_is_not_a_key_is_refused_before_anything_is_written_and_no_pin_ties_the_proxy_to_no_key() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let place = dir.path().join("place.txt");
    std::fs::write(&place, "azproxy-place 1\nfolder /srv\nobject a.sdt\nfollow latest\n").unwrap();
    let root = dir.path().join("lib");
    assert_eq!(go(&env, &format!("connect {} --root {} --publisher abc", place.display(), root.display())).0, 64);
    assert!(!root.exists());
    assert_eq!(go(&env, &format!("connect {} --root {} --no-pin --publisher {}", place.display(), root.display(), "ab".repeat(32))).0, 64);
    let (code, _, err) = go(&env, &format!("connect {} --root {} --no-pin --site pages.test", place.display(), root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("no key is pinned"), "{err}");
    let kept = std::fs::read_to_string(root.join("sites").join("pages.test").join("place.txt")).unwrap();
    assert!(!kept.contains("publisher "), "{kept}");
    assert!(!Home::new(env.home.clone().unwrap()).owner_key_file().exists(), "a connect with --no-pin makes no key");
    let (code, _, err) = go(&env, &format!("connect {} --root {} --publisher {} --site other.test", place.display(), root.display(), "ab".repeat(32)));
    assert_eq!(code, 0, "{err}");
    let kept = std::fs::read_to_string(root.join("sites").join("other.test").join("place.txt")).unwrap();
    assert!(kept.contains(&format!("publisher {}", "ab".repeat(32))), "{kept}");
}

#[test]
fn follow_ties_a_proxy_to_a_link_and_sync_takes_the_file_the_link_serves() {
    use crate::link_sim::{HttpSim, LinkSim};
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let root = dir.path().join("lib");
    go(&env, &format!("keygen --root {}", root.display()));
    let sim = LinkSim::new();
    let server = HttpSim::start(&sim);
    let bridge = Store::new(&root).bridge_key().unwrap();
    let keys = Keyset { owner: OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap(), bridge };
    let link = format!("{}#pk={}", server.link("abcdefghijkl"), azlin_sdt::text::hex(&keys.owner.publisher()));
    let (code, out, err) = go(&env, &format!("follow {link} --root {} --site pages.test", root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("connected") && out.contains("(a public link), publisher ") && out.lines().last().unwrap().starts_with("Next: azproxy serve --root "), "{out}");
    let (code, out, _) = go(&env, &format!("sync --root {} --limit link-private=1", root.display()));
    assert_eq!(code, 0);
    assert!(out.starts_with("waiting: version 0: the link answered 404"), "{out}");
    let (bytes, _) = container(&keys, SITE, 1, &small_site());
    sim.put("abcdefghijkl", &bytes);
    let (code, out, _) = go(&env, &format!("sync --root {} --limit link-private=1", root.display()));
    assert_eq!((code, out.as_str()), (0, "serving: version 1: version 1 is live (4 files)\n"));
    let (code, out, _) = go(&env, &format!("sync --root {} --limit link-private=1", root.display()));
    assert_eq!((code, out.starts_with("serving: version 1: ")), (0, true), "{out}");
    assert_eq!(sim.seen().last().unwrap().status, 304, "the second look is one small request");
    let (_, status, _) = go(&env, &format!("status --root {}", root.display()));
    assert!(status.contains("state         serving, version 1"), "{status}");
}

#[test]
fn deploy_takes_a_public_link_as_follow_does_and_names_its_own_verb_when_it_refuses() {
    use crate::link_sim::{HttpSim, LinkSim};
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let root = dir.path().join("lib");
    go(&env, &format!("keygen --root {}", root.display()));
    let sim = LinkSim::new();
    let server = HttpSim::start(&sim);
    let bridge = Store::new(&root).bridge_key().unwrap();
    let keys = Keyset { owner: OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap(), bridge };
    let link = format!("{}#pk={}", server.link("abcdefghijkl"), azlin_sdt::text::hex(&keys.owner.publisher()));
    let (code, out, err) = go(&env, &format!("deploy {link} --root {} --site pages.test", root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("connected") && out.contains("(a public link), publisher ") && out.lines().last().unwrap().starts_with("Next: azproxy serve --root "), "{out}");
    let (bytes, _) = container(&keys, SITE, 1, &small_site());
    sim.put("abcdefghijkl", &bytes);
    let (code, out, _) = go(&env, &format!("sync --root {} --limit link-private=1", root.display()));
    assert_eq!((code, out.as_str()), (0, "serving: version 1: version 1 is live (4 files)\n"), "the link that deploy tied is the one sync follows");
    let key = "ab".repeat(32);
    for (line, wanted) in [
        (format!("deploy https://drive.azlin.io/l/abcdefghijkl#pk={key}"), "deploy: say which proxy"),
        (format!("deploy https://drive.azlin.io/l/abcdefghijkl#pk={key} --proxy a --root b"), "deploy: give --proxy or --root, not both"),
        (format!("deploy https://drive.azlin.io/l/abcdefghijkl#pk={key} --network main --root b"), "deploy: give --proxy, --network or --root, only one of them"),
        (format!("deploy https://drive.azlin.io/l/abcdefghijkl#pk={key} --network main"), "deploy: with --network, name the site"),
        (format!("deploy http://example.org/l/abcdefghijkl#pk={key} --root {}", root.display()), "deploy: "),
    ] {
        let (code, out, err) = go(&env, &line);
        assert_eq!(code, 64, "{line}: {err}");
        assert!(out.is_empty() && err.contains(wanted), "{line}: {err:?}");
    }
}

#[test]
fn follow_needs_the_whole_link_and_one_way_to_say_which_proxy() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let key = "ab".repeat(32);
    let root = dir.path().join("lib");
    for line in [
        "follow".to_string(),
        "follow https://drive.azlin.io/l/abcdefghijkl --root x".to_string(),
        format!("follow https://drive.azlin.io/l/abcdefghijkl#pk={key}"),
        format!("follow https://drive.azlin.io/l/abcdefghijkl#pk={key} --proxy a --root b"),
        format!("follow http://example.org/l/abcdefghijkl#pk={key} --root {}", root.display()),
        format!("follow https://drive.azlin.io/l/abcdefghijkl#pk=abc --root {}", root.display()),
    ] {
        let (code, out, err) = go(&env, &line);
        assert_eq!(code, 64, "{line}: {err}");
        assert!(out.is_empty() && err.starts_with("azproxy: ") && err.lines().count() == 1, "{line}: {out:?} {err:?}");
    }
    assert!(!root.exists(), "nothing was written for a link that was refused");
}

#[test]
fn accept_puts_a_file_in_front_of_a_proxy_and_a_refused_file_is_exit_2() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let root = dir.path().join("lib");
    go(&env, &format!("keygen --root {}", root.display()));
    let site = static_site(&env, &dir, "pages.test");
    // The older file is packaged first: a build number must rise on the computer that packages (sdt-pack-version).
    let older = dir.path().join("older.sdt");
    zip_file(&env, &site, &older, 3);
    let file = dir.path().join("site.sdt");
    zip_file(&env, &site, &file, 7);
    let (code, out, err) = go(&env, &format!("accept {} --root {} --site pages.test", file.display(), root.display()));
    assert_eq!((code, out.as_str()), (0, "accepted: version 7 is in place (4 files); azproxy does not run for it here, and gives it to visitors when it starts\n"), "{err}");
    let (code, out, _) = go(&env, &format!("accept {} --root {}", file.display(), root.display()));
    assert_eq!((code, out.as_str()), (0, "accepted: version 7 is the live version already\n"));
    let (_, status, _) = go(&env, &format!("status --root {}", root.display()));
    assert!(status.contains("state         serving, version 7") && status.contains("put in place by push"), "{status}");

    let (code, out, err) = go(&env, &format!("accept {} --root {}", older.display(), root.display()));
    assert_eq!(code, 2, "{out}");
    assert!(out.is_empty() && err.contains("older") && err.contains("refuse-older"), "{err}");
    let (code, out, _) = go(&env, &format!("accept {} --root {} --limit refuse-older=0", older.display(), root.display()));
    assert_eq!((code, out.as_str()), (0, "accepted: version 3 is in place (4 files); azproxy does not run for it here, and gives it to visitors when it starts\n"));

    // a file of the first form is refused with the command that makes the zip form of it
    let plain = dir.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::write(plain.join("index.html"), b"x").unwrap();
    let old = dir.path().join("old.sdt");
    old_file(&env, &plain, &old, 2);
    let (code, _, err) = go(&env, &format!("accept {} --root {}", old.display(), root.display()));
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("azproxy package OLD.sdt NEW.sdt --site HOST"), "{err}");

    for line in ["push x --root y", "accept", "accept x --limit nonsense"] {
        assert_eq!(go(&env, line).0, 64, "{line}");
    }
}

#[test]
fn accept_staged_sets_the_mode_first_and_the_first_file_is_kept_back() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let root = dir.path().join("lib");
    go(&env, &format!("keygen --root {}", root.display()));
    let site = static_site(&env, &dir, "pages.test");
    let file = dir.path().join("site.sdt");
    zip_file(&env, &site, &file, 1);
    let (code, out, err) = go(&env, &format!("accept {} --root {} --site pages.test --staged", file.display(), root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("accepted: version 1 is kept, not live (4 files)"), "{out}");
    let (_, shown, _) = go(&env, &format!("site show pages.test --root {}", root.display()));
    assert!(shown.contains("  mode       staged\n"), "{shown}");
}

#[test]
fn two_sites_in_one_state_folder_are_told_apart_by_the_site_flag() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let root = dir.path().join("lib");
    go(&env, &format!("keygen --root {}", root.display()));
    let drive = dir.path().join("drive");
    std::fs::create_dir_all(&drive).unwrap();
    let place = dir.path().join("place.txt");
    std::fs::write(&place, format!("azproxy-place 1\nfolder {}\nobject pages/site.sdt\nfollow latest\n", drive.display())).unwrap();
    for host in ["a.test", "b.test"] {
        let (code, _, err) = go(&env, &format!("connect {} --root {} --site {host}", place.display(), root.display()));
        assert_eq!(code, 0, "{host}: {err}");
    }
    let (code, _, err) = go(&env, &format!("sync --root {}", root.display()));
    assert_eq!(code, 64, "{err}");
    assert!(err.contains("2 sites (a.test, b.test)") && err.contains("--site HOST"), "{err}");
    let (code, out, _) = go(&env, &format!("sync --root {} --site b.test", root.display()));
    assert_eq!((code, out.as_str()), (0, "waiting: version 0: the place has no file yet\n"));
    let (code, _, err) = go(&env, &format!("sync --root {} --site c.test", root.display()));
    assert_eq!(code, 64, "{err}");
    assert!(err.contains("no site c.test") && err.contains("it has: a.test, b.test"), "{err}");
    let (code, status, _) = go(&env, &format!("status --root {}", root.display()));
    assert_eq!(code, 0);
    assert!(status.contains("site          a.test") && status.contains("site          b.test") && status.contains("sites         2 (at most 16"), "{status}");
    let (_, one, _) = go(&env, &format!("status --root {} --site a.test", root.display()));
    assert!(one.contains("site          a.test") && !one.contains("site          b.test"), "{one}");
    assert_eq!(go(&env, &format!("status --root {} --site c.test", root.display())).0, 64);
    // The setting that caps the sites is the same one everywhere.
    let (code, _, err) = go(&env, &format!("accept x.sdt --root {} --site c.test --limit sites=2", root.display()));
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("sites-full") || err.contains("setting sites"), "{err}");
    assert!(!root.join("sites").join("c.test").exists());
}

#[test]
fn the_help_of_the_new_commands_is_there() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    assert!(go(&env, "help follow").1.starts_with("azproxy follow LINK (--proxy NAME | --network NAME | --root DIR)"));
    assert!(go(&env, "help deploy").1.starts_with("azproxy deploy [FOLDER | FILE.sdt | LINK]"));
    assert!(go(&env, "accept --help").1.starts_with("azproxy accept FILE"));
    let overview = go(&env, "help").1;
    assert!(overview.contains("azproxy deploy my-site --site HOST --acme --accept-terms"), "{overview}");
    assert!(go(&env, "help follow").1.contains("See also: azproxy deploy LINK --proxy NAME does the same"));
    assert!(go(&env, "help deploy").1.contains("LINK is the whole link of a public page"));
}

#[test]
fn list_says_there_is_nothing_or_one_line_for_each_proxy() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (code, out, _) = go(&env, "list");
    assert_eq!(code, 0);
    assert!(out.starts_with("no proxies yet"), "{out}");
    let home = Home::new(env.home.clone().unwrap());
    home.save_record(&crate::home::ProxyRecord { name: "web".to_string(), login: "u@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![1; 32], link: crate::fixtures::link(1), version: "v".to_string(), object: Some("a.sdt".to_string()), drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }).unwrap();
    let (_, out, _) = go(&env, "list");
    assert_eq!(out, "web              u@example.org:22  http://example.org:8080/  follows a.sdt\nNext: azproxy status\n");
    assert_eq!(go(&Env { home: None, ..env.clone() }, "list").0, 78);
}

#[test]
fn the_settings_file_is_read_and_a_flag_overrides_it() {
    let dir = TempDir::new("azproxy-cli");
    let file = dir.path().join("azproxy.conf");
    std::fs::write(&file, "azproxy-config 1\nroot /srv/azproxy\nbind 127.0.0.1\nport 9000\npoll 60\n").unwrap();
    let parsed = args::parse(help::find("serve").unwrap(), &words(&format!("--config {} --port 9100 --limit connections=5", file.display()))).unwrap();
    let (config, store) = resolve(&parsed).unwrap();
    assert_eq!((config.port, config.bind.as_str(), config.poll_seconds, store.root().to_str()), (9100, "127.0.0.1", 60, Some("/srv/azproxy")));
    let limits = limits_of(&parsed, &config).unwrap();
    assert_eq!((limits.poll_seconds, limits.connections), (60, 5));
    let missing = args::parse(help::find("serve").unwrap(), &words("--config /nonexistent/azproxy.conf")).unwrap();
    assert_eq!(resolve(&missing).err().unwrap().exit, 2);
}

#[cfg(feature = "install")]
#[test]
fn install_needs_its_server_and_a_key_and_status_of_an_unknown_proxy_says_what_to_run() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    assert_eq!(go(&env, "install --key k").0, 64);
    // The key is looked for in the ssh folder of the person: this computer has none here, so the sentence says to give one.
    let (code, _, err) = go(&env, "install --ssh root@example.org");
    assert_eq!(code, 2);
    assert!(err.contains("give one with --key FILE"), "{err}");
    // The server is the word after the command, and --ssh says the same: both get as far as the key.
    assert_eq!(go(&env, "install root@example.org"), (code, String::new(), err));
    assert_eq!(go(&env, "install root@example.org --ssh root@example.org --key k").0, 64, "the server is named once");
    assert!(go(&env, "install").2.contains("azproxy install USER@HOST"));
    let (code, _, err) = go(&env, "status --proxy nope");
    assert_eq!(code, 2);
    assert!(err.contains("azproxy install USER@HOST"), "{err}");
}

#[cfg(not(feature = "install"))]
#[test]
fn a_build_without_the_ssh_part_says_so_for_every_command_that_needs_it() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    for line in ["install --ssh root@example.org --key k", "connect place.txt --proxy web", "follow http://127.0.0.1:1/l/abcdefghijkl#pk=0000000000000000000000000000000000000000000000000000000000000000 --proxy web", "deploy site.sdt --proxy web", "status --proxy web", "cert example.test --acme --proxy web --dns-hook ./hook.sh --acme-directory https://127.0.0.1:1/dir"] {
        let (code, _, err) = go(&env, line);
        assert_eq!(code, 2, "{line}");
        assert!(err.contains("no ssh part"), "{err}");
    }
}

mod cert {
    use super::*;
    use crate::{certs, pki};

    fn files(dir: &TempDir, pki: &pki::Pki) -> (std::path::PathBuf, std::path::PathBuf) {
        let cert = dir.path().join("fullchain.pem");
        let key = dir.path().join("privkey.pem");
        std::fs::write(&cert, &pki.chain_pem).unwrap();
        azdrive_cli::tools::perm::write_file(&key, &pki.key_pem, 0o600, true).unwrap();
        (cert, key)
    }

    #[test]
    fn a_certificate_is_put_in_place_in_a_state_folder_on_this_computer() {
        let dir = TempDir::new("azproxy-cli");
        let env = env(&dir);
        let pki = pki::make(&["example.test"], pki::LONG, 1);
        let (cert, key) = files(&dir, &pki);
        let root = dir.path().join("lib");
        let (code, out, err) = go(&env, &format!("cert --root {} --cert {} --key {} --site example.test", root.display(), cert.display(), key.display()));
        assert_eq!(code, 0, "{err}");
        assert!(out.starts_with("certificate for example.test: "), "{out}");
        assert!(out.lines().last().unwrap().starts_with("Next: azproxy status --root "), "{out}");
        let written = std::fs::read(Store::new(&root).site("example.test").unwrap().bundle_file()).unwrap();
        assert_eq!(written, certs::join_bundle(&pki.chain_pem, &pki.key_pem));
    }

    #[test]
    fn a_certificate_for_another_host_is_refused_for_the_site_and_without_a_site_nothing_is_put_anywhere() {
        let dir = TempDir::new("azproxy-cli");
        let env = env(&dir);
        let pki = pki::make(&["example.test"], pki::LONG, 1);
        let (cert, key) = files(&dir, &pki);
        let root = dir.path().join("lib");
        let (code, _, err) = go(&env, &format!("cert --root {} --cert {} --key {} --site other.test", root.display(), cert.display(), key.display()));
        assert_eq!(code, 65, "{err}");
        assert!(err.contains("the certificate is for example.test and not for other.test"), "{err}");
        assert!(!root.exists(), "no folder was made for the site that was refused");
        let (code, _, err) = go(&env, &format!("cert --root {} --cert {} --key {}", root.display(), cert.display(), key.display()));
        assert_eq!(code, 64, "{err}");
        assert!(err.contains("--site HOST") && !root.exists(), "{err}");
        let (code, _, err) = go(&env, &format!("cert --root {} --cert {} --key {} --site Example.Test", root.display(), cert.display(), key.display()));
        assert_eq!(code, 64, "{err}");
        assert!(!root.exists());
    }

    #[test]
    fn a_file_that_holds_both_needs_no_key_flag() {
        let dir = TempDir::new("azproxy-cli");
        let env = env(&dir);
        let pki = pki::make(&["example.test"], pki::LONG, 1);
        let both = dir.path().join("both.pem");
        azdrive_cli::tools::perm::write_file(&both, &certs::join_bundle(&pki.chain_pem, &pki.key_pem), 0o600, true).unwrap();
        let (code, _, err) = go(&env, &format!("cert --root {} --cert {} --site example.test", dir.path().join("lib").display(), both.display()));
        assert_eq!(code, 0, "{err}");
    }

    #[test]
    fn a_certificate_without_a_key_a_pair_that_does_not_match_and_a_key_open_to_others_are_refused_before_anything_is_written() {
        let dir = TempDir::new("azproxy-cli");
        let env = env(&dir);
        let pki = pki::make_with(&["example.test"], pki::LONG, 1, 2);
        let other = pki::make_with(&["example.test"], pki::LONG, 1, 9);
        let (cert, key) = files(&dir, &pki);
        let root = dir.path().join("lib");
        let (code, _, err) = go(&env, &format!("cert --root {} --cert {}", root.display(), cert.display()));
        assert_eq!(code, 64, "{err}");
        assert!(err.contains("--key FILE"), "{err}");
        let wrong = dir.path().join("wrong.pem");
        azdrive_cli::tools::perm::write_file(&wrong, &other.key_pem, 0o600, true).unwrap();
        let (code, _, err) = go(&env, &format!("cert --root {} --cert {} --key {}", root.display(), cert.display(), wrong.display()));
        assert_eq!(code, 65, "{err}");
        assert!(err.contains("not the key of the certificate"), "{err}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
            let (code, _, err) = go(&env, &format!("cert --root {} --cert {} --key {}", root.display(), cert.display(), key.display()));
            assert_eq!(code, 78, "{err}");
            assert!(err.contains("private key") || err.contains("readable"), "{err}");
        }
        assert!(!root.exists(), "nothing was written, not even a folder");
    }

    #[test]
    fn the_flags_of_cert_are_checked() {
        let dir = TempDir::new("azproxy-cli");
        let env = env(&dir);
        for line in ["cert", "cert --cert x", "cert --proxy a --root /x --cert y", "cert --root /x --cert /nonexistent --key /nonexistent"] {
            let code = go(&env, line).0;
            assert!(code == 64 || code == 2, "{line}: {code}");
        }
        assert_eq!(go(&env, "cert --proxy nope --cert /nonexistent").0, 2);
    }

    #[test]
    fn a_certificate_that_has_run_out_is_refused() {
        let dir = TempDir::new("azproxy-cli");
        let env = env(&dir);
        let old = pki::make(&["example.test"], (1_577_836_800, 1_580_515_200), 1);
        let (cert, key) = files(&dir, &old);
        let (code, _, err) = go(&env, &format!("cert --root {} --cert {} --key {} --site example.test", dir.path().join("lib").display(), cert.display(), key.display()));
        assert_eq!(code, 65);
        assert!(err.contains("ran out"), "{err}");
    }
}

mod cert_acme {
    use super::*;
    use crate::{
        acme,
        acme_site::Settings,
        config::{Config, Https},
        home::Home,
        tls::Policy,
    };

    #[test]
    fn the_flags_for_a_certificate_authority_are_refused_without_acme_and_nothing_is_written() {
        let dir = TempDir::new("azproxy-cli");
        let env = env(&dir);
        let root = dir.path().join("lib");
        for flag in ["--name b.test", "--staging", "--accept-terms", "--new-account", "--renew", "--email me@example.test", "--wait 5", "--acme-directory https://ca.test/dir", "--dns-hook ./hook", "--dns-hook-env TOKEN", "--dns-wait 5", "--dns-01 cloudflare", "--token -"] {
            let (code, out, err) = go(&env, &format!("cert --root {} --cert /nonexistent --key /nonexistent {flag}", root.display()));
            let name = flag.split(' ').next().unwrap();
            assert_eq!(code, 64, "{flag}: {err}");
            assert!(out.is_empty() && err.contains(&format!("cert: {name} goes with --acme")) && err.lines().count() == 1, "{flag}: {out:?} {err:?}");
        }
        assert!(!root.exists() && !dir.path().join("home").exists(), "nothing was made");
    }

    #[test]
    fn a_certificate_file_goes_to_one_server_to_a_network_or_to_a_folder_and_to_one_of_them_only() {
        let dir = TempDir::new("azproxy-cli");
        let env = env(&dir);
        for line in ["--proxy web --network main", "--network main --root /x", "--proxy web --root /x"] {
            let (code, out, err) = go(&env, &format!("cert --cert /nonexistent --key /nonexistent {line}"));
            assert_eq!(code, 64, "{line}: {err}");
            assert!(out.is_empty() && err.contains("--proxy, --network or --root, only one of them"), "{line}: {err}");
        }
        // A network that is not there is refused before the files with the key are read.
        let (code, out, err) = go(&env, "cert --cert /nonexistent --key /nonexistent --network main");
        assert_ne!(code, 0);
        assert!(out.is_empty() && err.contains("main") && !err.contains("/nonexistent"), "{err}");
    }

    #[test]
    fn a_command_for_a_certificate_authority_that_does_not_say_what_it_is_for_is_refused_before_any_server_is_asked() {
        let dir = TempDir::new("azproxy-cli");
        let env = env(&dir);
        let root = dir.path().join("lib");
        let root = root.display();
        for (line, says) in [
            (format!("cert example.test --acme --root {root} --cert c"), "not both"),
            (format!("cert example.test --acme --root {root} --key k"), "not both"),
            ("cert --acme --network main".to_string(), "say the host"),
            ("cert example.test --acme".to_string(), "there is no server yet"),
            ("cert example.test --acme --proxy a --network b".to_string(), "only one of them"),
            (format!("cert example.test --acme --root {root} --network b"), "only one of them"),
            ("cert example.test --acme --network main --site other.test".to_string(), "the host is example.test and --site says other.test"),
            ("cert example.test --acme --network main --dns-wait 5".to_string(), "--dns-wait goes with --dns-hook"),
            ("cert example.test --acme --network main --dns-hook-env TOKEN".to_string(), "--dns-hook-env goes with --dns-hook"),
            ("cert example.test --acme --network main --dns-01 cloudflare --dns-hook-env TOKEN".to_string(), "--dns-hook-env goes with --dns-hook"),
            ("cert example.test --acme --network main --token -".to_string(), "--token goes with --dns-01 cloudflare"),
            ("cert example.test --acme --network main --dns-hook ./hook.sh --dns-01 cloudflare".to_string(), "give --dns-hook or --dns-01, not both"),
            ("cert example.test --acme --network main --dns-01 route53 --token -".to_string(), "--dns-01 takes cloudflare, not route53"),
            ("cert example.test --acme --network main --dns-hook hook.sh".to_string(), "not looked up in PATH"),
            ("cert example.test --acme --network main --dns-hook ./hook.sh --dns-hook-env AZPROXY_NO_SUCH_VARIABLE_7".to_string(), "no variable AZPROXY_NO_SUCH_VARIABLE_7"),
            ("cert example.test --acme --network main --wait 0".to_string(), "--wait is from 1 to"),
            ("cert example.test --acme --network main --wait 901".to_string(), "--wait is from 1 to"),
            ("cert example.test --acme --network main --wait soon".to_string(), "--wait is from 1 to"),
        ] {
            let (code, out, err) = go(&env, &line);
            assert_eq!(code, 64, "{line}: {err}");
            assert!(out.is_empty() && err.starts_with("azproxy: ") && err.contains(says), "{line}: {out:?} {err:?}");
        }
        for (line, says) in [
            ("cert example.test --acme --network main --dns-01 cloudflare", "--dns-01 cloudflare needs the token of the zone"),
            ("cert example.test --acme --network main --dns-01 cloudflare --token -", "no standard input to read"),
        ] {
            let (code, out, err) = go(&env, line);
            assert_eq!(code, 64, "{line}: {err}");
            assert!(out.is_empty() && err.contains(says), "{line}: {out:?} {err:?}");
        }
        assert!(!dir.path().join("home").join("acme").exists(), "no account key was made");
    }

    /// The address of the authority answers nothing: a command that asked it first would fail with other words.
    #[cfg(feature = "install")]
    #[test]
    fn no_certificate_is_asked_for_when_there_is_no_server_to_put_it_on() {
        let dir = TempDir::new("azproxy-cli");
        let env = env(&dir);
        for (target, says) in [("--proxy nope", "there is no proxy \"nope\""), ("--network nope", "there is no network \"nope\"")] {
            let (code, out, err) = go(&env, &format!("cert example.test --acme {target} --dns-hook ./hook.sh --accept-terms --acme-directory https://127.0.0.1:1/dir"));
            assert_eq!(code, 2, "{target}: {err}");
            assert!(out.is_empty() && err.contains(says), "{target}: {out:?} {err:?}");
        }
        assert!(!dir.path().join("home").join("acme").exists(), "no account key was made");
    }

    #[test]
    fn acme_off_takes_a_host_and_says_what_it_needs() {
        let dir = TempDir::new("azproxy-cli");
        let env = env(&dir);
        let root = dir.path().join("lib");
        for (line, says) in [
            ("acme", "azproxy acme off HOST"),
            ("acme off", "azproxy acme off HOST"),
            ("acme on example.test --network main", "azproxy acme off HOST"),
            ("acme off example.test", "acme off: there is no server yet"),
            ("acme off Example.Test --network main", "is not a host name"),
        ] {
            let (code, out, err) = go(&env, line);
            assert!(code == 64 && out.is_empty() && err.contains(says), "{line}: {code} {err}");
        }
        let site = Store::new(&root).ensure_site("example.test").unwrap();
        std::fs::write(site.acme_file(), Settings { directory: acme::LETS_ENCRYPT.to_string(), contact: None, terms: None, way: crate::acme_site::Way::Http, names: Vec::new() }.to_text()).unwrap();
        let (code, out, err) = go(&env, &format!("acme off example.test --root {}", root.display()));
        assert!(code == 0 && out.contains("example.test is off ACME; certificate none: the self-signed pair answers"), "{out}{err}");
        assert!(!site.acme_file().exists());
    }

    #[test]
    fn the_host_is_the_word_after_cert_or_the_flag_site_and_not_both_when_they_differ() {
        let dir = TempDir::new("azproxy-cli");
        let env = env(&dir);
        // The same host twice is one host: the command goes on to the next check (here: no servers).
        let (code, _, err) = go(&env, "cert example.test --acme --site example.test");
        assert_eq!(code, 64);
        assert!(err.contains("there is no server yet"), "{err}");
        let (code, _, err) = go(&env, "cert --acme --site example.test");
        assert_eq!(code, 64);
        assert!(err.contains("there is no server yet"), "the flag alone is the host too: {err}");
    }

    fn config_with_https(dir: &TempDir, redirect_port: Option<u16>) -> std::path::PathBuf {
        let config = Config { root: dir.path().join("lib"), https: Some(Https { bind: "0.0.0.0".to_string(), port: 443, redirect_port, policy: Policy::Hybrid }), ..Config::default() };
        let path = dir.path().join("azproxy.conf");
        std::fs::write(&path, config.to_text()).unwrap();
        path
    }

    fn account(dir: &TempDir, directory: &str) -> (std::path::PathBuf, String) {
        let home = Home::new(dir.path().join("keys"));
        let (key, _) = acme::account_key(&home, "main", directory, &mut OsRng, false).unwrap();
        (acme::account_file(&home, "main", directory).unwrap(), acme::thumbprint(&key))
    }

    fn settings_file(dir: &TempDir, directory: &str) -> std::path::PathBuf {
        let path = dir.path().join("acme.txt");
        std::fs::write(&path, Settings { directory: directory.to_string(), contact: None, terms: None, way: crate::acme_site::Way::Http, names: Vec::new() }.to_text()).unwrap();
        path
    }

    #[test]
    fn acme_check_prints_what_this_server_would_answer_and_writes_nothing() {
        let dir = TempDir::new("azproxy-cli");
        let env = env(&dir);
        let (key, thumbprint) = account(&dir, acme::LETS_ENCRYPT_STAGING);
        let settings = settings_file(&dir, acme::LETS_ENCRYPT_STAGING);
        let config = config_with_https(&dir, Some(80));
        let line = format!("acme-check --config {} --site example.test --key-file {} --settings-file {}", config.display(), key.display(), settings.display());
        let (code, out, err) = go(&env, &line);
        assert_eq!(code, 0, "{err}");
        assert_eq!(out, format!("AZ-ACME-THUMBPRINT={thumbprint}\nAZ-ACME-HTTPS=on\nAZ-ACME-REDIRECT=80\nAZ-ACME-DIRECTORY=acme-staging-v02.api.letsencrypt.org\nAZ-ACME-ORDER=changed\n"));
        assert!(!dir.path().join("lib").exists(), "the state folder was not made: nothing is written");
        let without = config_with_https(&dir, None);
        let (_, out, _) = go(&env, &line.replace(&config.display().to_string(), &without.display().to_string()));
        assert!(out.contains("AZ-ACME-HTTPS=on\nAZ-ACME-REDIRECT=none\n"), "{out}");
        let plain = dir.path().join("plain.conf");
        std::fs::write(&plain, Config::default().to_text()).unwrap();
        let (_, out, _) = go(&env, &line.replace(&config.display().to_string(), &plain.display().to_string()));
        assert!(out.contains("AZ-ACME-HTTPS=off\nAZ-ACME-REDIRECT=none\n"), "{out}");
    }

    #[test]
    fn acme_check_says_whether_the_site_has_the_certificate_that_the_settings_ask_for() {
        let dir = TempDir::new("azproxy-cli");
        let env = env(&dir);
        let (key, _) = account(&dir, acme::LETS_ENCRYPT_STAGING);
        let settings = settings_file(&dir, acme::LETS_ENCRYPT_STAGING);
        let config = config_with_https(&dir, Some(80));
        let order = || {
            let (code, out, err) = go(&env, &format!("acme-check --config {} --site example.test --key-file {} --settings-file {}", config.display(), key.display(), settings.display()));
            assert_eq!(code, 0, "{err}");
            out.lines().find_map(|line| line.strip_prefix("AZ-ACME-ORDER=")).unwrap().to_string()
        };
        assert_eq!(order(), "changed");
        let site = Store::new(dir.path().join("lib")).ensure_site("example.test").unwrap();
        std::fs::copy(&settings, site.acme_file()).unwrap();
        assert_eq!(order(), "again", "no certificate yet");
        let pki = crate::pki::make(&["example.test"], crate::pki::LONG, 1);
        std::fs::create_dir_all(site.tls_dir()).unwrap();
        std::fs::write(site.bundle_file(), crate::certs::join_bundle(&pki.chain_pem, &pki.key_pem)).unwrap();
        assert_eq!(order(), "no", "each run of the same command would order again otherwise");
        std::fs::write(&settings, std::fs::read_to_string(&settings).unwrap().replace("http-01", "dns-01")).unwrap();
        assert_eq!(order(), "changed");
    }

    #[cfg(feature = "install")]
    #[test]
    fn the_command_for_a_certificate_names_the_staging_service_when_the_only_account_is_there() {
        let dir = TempDir::new("azproxy-cli");
        let home = crate::home::Home::new(dir.path().join("home"));
        let command = || super::bring_words(&home, "main", "a.test").unwrap().join(" ");
        assert_eq!(command(), "a.test --acme --network main --accept-terms");
        let account = |directory: &str| {
            let file = acme::account_file(&home, "main", directory).unwrap();
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
        };
        account(acme::LETS_ENCRYPT_STAGING);
        assert_eq!(command(), "a.test --acme --network main --accept-terms --staging");
        account(acme::LETS_ENCRYPT);
        assert_eq!(command(), "a.test --acme --network main --accept-terms");
    }

    #[cfg(feature = "install")]
    #[test]
    fn the_certificates_of_the_sites_that_were_brought_are_ordered_one_after_the_other_and_a_failure_is_the_status() {
        let orders = [("a.test".to_string(), "fra1".to_string()), ("b.test".to_string(), "fra1".to_string()), ("c.test".to_string(), "fra1".to_string())];
        let asked = std::cell::RefCell::new(Vec::new());
        let order = |host: &str, from: &str, quiet: &mut dyn std::io::Write, _: &mut dyn std::io::Write| {
            asked.borrow_mut().push(format!("{host} {from}"));
            let _ = writeln!(quiet, "what the command said about {host}");
            if host == "b.test" { Err(azdrive_cli::tools::exit::Failure::new(75, "acme", "the server new1 has no token")) } else { Ok(format!("{host}: done")) }
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let status = super::bring_certificates(&orders, "new1", &order, &mut out, &mut err).unwrap();
        assert_eq!((status, asked.into_inner().as_slice()), (End::NotKnown, ["a.test fra1".to_string(), "b.test fra1".to_string(), "c.test fra1".to_string()].as_slice()));
        assert_eq!(String::from_utf8(out).unwrap(), "a.test: done\nb.test: its certificate was not brought to new1: the server new1 has no token\nc.test: done\n");
        assert_eq!(String::from_utf8(err).unwrap(), "what the command said about b.test\n", "the words of a command that worked are not shown");
    }

    #[test]
    fn acme_check_refuses_a_key_that_others_can_read_a_host_that_is_none_and_settings_that_are_not_settings() {
        let dir = TempDir::new("azproxy-cli");
        let env = env(&dir);
        let (key, _) = account(&dir, acme::LETS_ENCRYPT_STAGING);
        let settings = settings_file(&dir, acme::LETS_ENCRYPT_STAGING);
        let config = config_with_https(&dir, Some(80));
        let good = format!("acme-check --config {} --site example.test --key-file {} --settings-file {}", config.display(), key.display(), settings.display());
        assert_eq!(go(&env, &good).0, 0);
        for (line, code) in [
            (good.replace("--site example.test", "--site Example.Test"), 64),
            (good.replace("--site example.test", ""), 64),
            (good.replace(&format!("--key-file {}", key.display()), ""), 64),
            (good.replace(&format!("--settings-file {}", settings.display()), ""), 64),
        ] {
            let (found, out, err) = go(&env, &line);
            assert_eq!(found, code, "{line}: {err}");
            assert!(out.is_empty() && err.starts_with("azproxy: "), "{line}: {out:?} {err:?}");
        }
        let named = dir.path().join("named.txt");
        std::fs::write(&named, format!("{}names b.test\n", std::fs::read_to_string(&settings).unwrap())).unwrap();
        let (code, out, err) = go(&env, &good.replace(&settings.display().to_string(), &named.display().to_string()));
        assert!(code == 2 && out.is_empty() && err.contains("this server has no site b.test"), "{code} {out:?} {err:?}");
        let broken = dir.path().join("broken.txt");
        std::fs::write(&broken, "not settings\n").unwrap();
        let (code, out, err) = go(&env, &good.replace(&settings.display().to_string(), &broken.display().to_string()));
        assert!(code != 0 && out.is_empty() && err.starts_with("azproxy: "), "{code} {out:?} {err:?}");
        let words = dir.path().join("words.key");
        azdrive_cli::tools::perm::write_file(&words, b"-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n", 0o600, true).unwrap();
        let (code, out, err) = go(&env, &good.replace(&key.display().to_string(), &words.display().to_string()));
        assert!(code != 0 && out.is_empty() && !err.contains("AAAA"), "{code} {out:?} {err:?}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
            let (code, out, err) = go(&env, &good);
            assert!(code != 0 && out.is_empty() && err.starts_with("azproxy: "), "a key that others can read is not used: {code} {out:?} {err:?}");
        }
    }

    #[test]
    fn the_line_for_a_server_that_still_holds_the_key_names_the_command_that_makes_a_new_account() {
        let line = acme_key_left("web", "azproxy cert HOST --acme --new-account");
        assert!(line.starts_with("Next: azproxy cert HOST --acme --new-account   (") && line.contains("is still on web;") && line.ends_with(")\n"), "{line}");
        assert!(line.contains("The token of a zone that was given with --dns-01 is still there too"), "{line}");
        assert_eq!(line.lines().count(), 1);
    }

    #[test]
    fn the_help_of_cert_says_what_is_the_way_in_and_how_the_dns_proof_is_renewed() {
        let dir = TempDir::new("azproxy-cli");
        let env = env(&dir);
        let (code, text, _) = go(&env, "help cert");
        assert_eq!(code, 0);
        for word in ["--acme", "--accept-terms", "--staging", "--new-account", "--email", "waiting for the CA's weekly limit", "so that they renew by themselves", "--name", "azproxy acme off HOST", "RFC 9773", "https://letsencrypt.org/docs/rate-limits/"] {
            assert!(text.contains(word), "{word}: {text}");
        }
        assert!(!text.contains("Planned") && !text.contains("planned"), "{text}");
        assert_eq!(go(&env, "cert --help").1, text);
    }
}

#[test]
fn trust_and_apply_take_a_signed_removal_once_and_the_settings_reach_the_next_start() {
    use crate::records::{bundle_text, fingerprint, generate_control_key, public_text, sign, Body, PageState, Record};

    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let root = dir.path().join("lib");
    let root_flag = format!("--root {}", root.display());
    assert_eq!(go(&env, &format!("keygen {root_flag}")).0, 0);
    let store = Store::new(root.clone());
    let proxy = fingerprint(&store.bridge_public().unwrap());
    let (public, secret) = generate_control_key(&mut OsRng).unwrap();
    let key_file = dir.path().join("owner-control.pub");
    std::fs::write(&key_file, public_text(&public)).unwrap();
    for line in ["trust", "apply", "trust a b"] {
        assert_eq!(go(&env, line).0, 64, "{line}");
    }
    let (code, out, _) = go(&env, &format!("trust {} {root_flag}", key_file.display()));
    assert_eq!((code, out.contains("from now on")), (0, true), "{out}");
    assert!(go(&env, &format!("trust {} {root_flag}", key_file.display())).1.contains("nothing changed"));
    let (other, _) = generate_control_key(&mut OsRng).unwrap();
    let other_file = dir.path().join("other.pub");
    std::fs::write(&other_file, public_text(&other)).unwrap();
    assert_eq!(go(&env, &format!("trust {} {root_flag}", other_file.display())).0, 2, "another owner key is refused without --replace");

    store.ensure_site("a.example.org").unwrap();
    let record = |seq: u64, body: Body| Record { proxy: proxy.clone(), seq, issued: env.now, until: None, body };
    let removal = record(1, Body::Page { host: "a.example.org".to_string(), state: PageState::Removed });
    let settings = record(1, Body::Proxy { limits: vec![("poll-seconds".to_string(), 30)] });
    let entries: Vec<_> = [&removal, &settings].iter().map(|record| sign(&secret, record, env.now, &mut OsRng).unwrap()).collect();
    let file = dir.path().join("records.txt");
    std::fs::write(&file, bundle_text(&entries)).unwrap();
    let (code, out, _) = go(&env, &format!("apply {} {root_flag}", file.display()));
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("applied page seq 1: site a.example.org taken away") && out.contains("2 applied, 0 refused") && out.contains("systemctl restart azproxy"), "{out}");
    assert!(store.site_names().is_empty());
    let (code, out, _) = go(&env, &format!("apply {} {root_flag}", file.display()));
    assert_eq!(code, 0, "a bundle that was applied is no error when it comes again: {out}");
    assert!(out.contains("record-replayed") && out.contains("0 applied, 2 already applied, 0 refused"), "{out}");
    // The settings of the record are the ones a run takes, and a flag of the person at the server wins over them.
    let parsed = args::parse(help::find("serve").unwrap(), &words(&root_flag)).unwrap();
    let (config, _) = resolve(&parsed).unwrap();
    assert_eq!(limits_of(&parsed, &config).unwrap().poll_seconds, 30);
    let flagged = args::parse(help::find("serve").unwrap(), &words(&format!("{root_flag} --limit poll-seconds=90"))).unwrap();
    assert_eq!(limits_of(&flagged, &config).unwrap().poll_seconds, 90);
}

/// A proxy on this computer with a key, that trusts the control key of the home folder of `env`.
fn proxy_that_trusts_this_computer(dir: &TempDir, env: &Env) -> (PathBuf, Store, String) {
    let root = dir.path().join("lib");
    let root_flag = format!("--root {}", root.display());
    assert_eq!(go(env, &format!("keygen {root_flag}")).0, 0);
    let (code, public, err) = go(env, "control-key");
    assert_eq!((code, err.as_str()), (0, ""), "{public}");
    let key_file = dir.path().join("owner-control.pub");
    std::fs::write(&key_file, &public).unwrap();
    assert_eq!(go(env, &format!("trust {} {root_flag}", key_file.display())).0, 0);
    let store = Store::new(root.clone());
    (root, store, root_flag)
}

fn site_with(env: &Env, line: &str, answer: bool) -> (Result<i32, Failure>, String, Vec<String>) {
    let parsed = args::parse(help::find("site").unwrap(), &words(line)).unwrap();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut asked = Vec::new();
    let result = site_command(
        &parsed,
        env,
        &mut |question| {
            asked.push(question.to_string());
            answer
        },
        &mut out,
        &mut err,
    );
    (result, String::from_utf8(out).unwrap(), asked)
}

#[test]
fn control_key_makes_the_key_once_and_prints_only_its_public_half() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (code, out, err) = go(&env, "control-key");
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(out.starts_with("azproxy-control-public 1\nsuite 3\nkey ") && out.lines().count() == 3, "{out}");
    let secret = std::fs::read_to_string(dir.path().join("home").join("control.key")).unwrap();
    assert!(secret.starts_with("azproxy-control-key 1\n") && !out.contains(secret.lines().nth(2).unwrap().trim_start_matches("seed ")), "the secret half is not printed");
    assert_eq!(go(&env, "control-key").1, out, "the same key the second time");
    assert!(crate::records::public_from_text(&out).is_ok());
}

#[test]
fn a_site_is_taken_away_only_after_the_answer_yes_and_the_folder_is_kept() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (root, store, root_flag) = proxy_that_trusts_this_computer(&dir, &env);
    store.ensure_site("a.example.org").unwrap();
    let (result, _, asked) = site_with(&env, &format!("remove a.example.org {root_flag}"), false);
    let failure = result.unwrap_err();
    assert_eq!((failure.exit, failure.code.as_str()), (2, "not-confirmed"));
    assert_eq!(asked.len(), 1, "it asks once");
    assert!(asked[0].contains("a.example.org") && asked[0].starts_with("Take the site "), "{asked:?}");
    assert_eq!(store.site_names(), ["a.example.org"], "nothing changed");
    assert!(!dir.path().join("home").join("issued").exists(), "nothing was signed");
    let (result, out, asked) = site_with(&env, &format!("remove a.example.org {root_flag}"), true);
    assert_eq!(result.unwrap(), 0, "{out}");
    assert_eq!(asked.len(), 1);
    assert!(out.contains("applied page seq 1800000000: site a.example.org taken away") && out.contains("1 applied, 0 refused") && out.contains(".removed"), "{out}");
    assert!(store.site_names().is_empty());
    assert!(root.join("sites").join(".removed").is_dir());
    store.ensure_site("b.example.org").unwrap();
    let (code, out, err) = go(&env, &format!("site remove b.example.org {root_flag} --yes"));
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("taken away"), "{out}");
}

#[test]
fn signed_records_for_a_file_ask_nothing_send_nothing_and_name_the_proxy_by_its_fingerprint() {
    use crate::{
        home::{Home, ProxyRecord},
        records::{fingerprint, open, parse_bundle, public_from_text, Body, PageState},
    };

    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let home = Home::new(dir.path().join("home"));
    home.save_record(&ProxyRecord { name: "web".to_string(), login: "deploy@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![4; 32], link: crate::fixtures::link(4), version: "azproxy_0.1.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }).unwrap();
    let (_, public, _) = go(&env, "control-key");
    let file = dir.path().join("records.txt");
    let (code, out, err) = go(&env, &format!("site remove a.example.org --proxy web --out {}", file.display()));
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    assert!(out.contains("signed 1 record for web") && out.contains(&format!("azproxy apply {}", file.display())), "{out}");
    let entries = parse_bundle(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let record = open(&public_from_text(&public).unwrap(), env.now, &entries[0]).unwrap();
    assert_eq!(record.proxy, fingerprint(&[4; 32]));
    assert_eq!(record.body, Body::Page { host: "a.example.org".to_string(), state: PageState::Removed });
    let (code, out, _) = go(&env, &format!("set poll-seconds=30 sites=4 --proxy web --out {}", file.display()));
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("signed 1 record for web"), "{out}");
    let entries = parse_bundle(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(entries.len(), 2, "the second bundle is appended to the first");
    let record = open(&public_from_text(&public).unwrap(), env.now, &entries[1]).unwrap();
    assert_eq!(record.body, Body::Proxy { limits: vec![("poll-seconds".to_string(), 30), ("sites".to_string(), 4)] });
    assert_eq!(record.seq, env.now, "the counter of the proxy is its own");
}

#[test]
fn valid_days_gives_the_records_an_end_and_says_that_only_proxies_of_this_version_take_it() {
    use crate::{
        home::{Home, ProxyRecord},
        records::{open, parse_bundle, public_from_text},
    };

    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let home = Home::new(dir.path().join("home"));
    home.save_record(&ProxyRecord { name: "web".to_string(), login: "deploy@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![4; 32], link: crate::fixtures::link(4), version: "azproxy_0.1.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }).unwrap();
    let (_, public, _) = go(&env, "control-key");
    let public = public_from_text(&public).unwrap();
    let plain = dir.path().join("plain.txt");
    let ended = dir.path().join("ended.txt");
    let (code, out, err) = go(&env, &format!("site remove a.example.org --proxy web --out {}", plain.display()));
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    assert!(!out.contains("the records end"), "{out}");
    let (code, out, err) = go(&env, &format!("site remove a.example.org --proxy web --valid-days 90 --out {}", ended.display()));
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    assert!(out.contains("the records end 90 days from now") && out.contains("older version refuses a record that has an end"), "{out}");
    let record_of = |file: &std::path::Path| {
        let entries = parse_bundle(&std::fs::read_to_string(file).unwrap()).unwrap();
        open(&public, env.now, &entries[0]).unwrap()
    };
    assert_eq!(record_of(&plain).until, None, "a record with no --valid-days has no end of its own");
    assert_eq!(record_of(&ended).until, Some(env.now + 90 * 86_400));
    let one = dir.path().join("one.txt");
    let (code, out, _) = go(&env, &format!("set poll-seconds=30 --proxy web --valid-days 1 --out {}", one.display()));
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("the records end 1 day from now"), "{out}");
    assert_eq!(record_of(&one).until, Some(env.now + 86_400));
}

#[test]
fn records_with_an_end_are_applied_by_the_proxy_of_this_computer_and_a_wrong_number_of_days_is_a_usage_failure() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (_, store, root_flag) = proxy_that_trusts_this_computer(&dir, &env);
    store.ensure_site("a.example.org").unwrap();
    let (code, out, err) = go(&env, &format!("site remove a.example.org {root_flag} --yes --valid-days 366"));
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("the records end 366 days from now") && out.contains("1 applied, 0 refused"), "{out}");
    assert!(store.site_names().is_empty());
    for line in ["set poll-seconds=30 --root /x --valid-days 0", "set poll-seconds=30 --root /x --valid-days 367", "set poll-seconds=30 --root /x --valid-days many", "site remove a.example.org --root /x --yes --valid-days 1.5"] {
        let (code, out, err) = go(&env, line);
        assert_eq!(code, 64, "{line}: {err}");
        assert!(out.is_empty() && err.contains("--valid-days is a number of days from 1 to 366") && err.lines().count() == 1, "{line}: {out:?} {err:?}");
    }
}

#[test]
fn a_bundle_in_a_file_is_taken_by_apply_on_the_server_the_same_way() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (_, store, root_flag) = proxy_that_trusts_this_computer(&dir, &env);
    store.ensure_site("a.example.org").unwrap();
    let file = dir.path().join("records.txt");
    let fingerprint = crate::control::proxy_fingerprint(&store).unwrap();
    assert_eq!(go(&env, &format!("site remove a.example.org {root_flag} --out {}", file.display())).0, 0);
    assert_eq!(store.site_names(), ["a.example.org"], "--out sends nothing");
    assert!(dir.path().join("home").join("issued").join(format!("{fingerprint}.txt")).is_file());
    let (code, out, _) = go(&env, &format!("apply {} {root_flag}", file.display()));
    assert_eq!(code, 0, "{out}");
    assert!(store.site_names().is_empty());
}

#[test]
fn a_change_whose_record_the_proxy_took_for_one_it_had_applied_is_a_refusal_and_a_file_that_is_applied_again_is_not() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (_, store, root_flag) = proxy_that_trusts_this_computer(&dir, &env);
    let (code, out, err) = go(&env, &format!("set poll-seconds=30 {root_flag}"));
    assert_eq!(code, 0, "{out}{err}");
    // This computer lost its counters: the next record has the number of the time again, which the proxy applied already.
    let fingerprint = crate::control::proxy_fingerprint(&store).unwrap();
    std::fs::remove_file(dir.path().join("home").join("issued").join(format!("{fingerprint}.txt"))).unwrap();
    let (code, out, err) = go(&env, &format!("set poll-seconds=30 {root_flag}"));
    assert_eq!(code, 2, "the change did not happen, and the command says so: {out}{err}");
    assert!(out.contains("(record-replayed)") && out.contains("0 applied, 1 refused"), "{out}");
    // A file of records that is applied a second time holds the records of before: that is no error.
    let file = dir.path().join("records.txt");
    assert_eq!(go(&env, &format!("set sites=4 {root_flag} --out {}", file.display())).0, 0);
    assert_eq!(go(&env, &format!("apply {} {root_flag}", file.display())).0, 0);
    let (code, out, _) = go(&env, &format!("apply {} {root_flag}", file.display()));
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("1 already applied, 0 refused"), "{out}");
}

#[test]
fn set_writes_the_settings_the_next_start_reads_and_says_to_restart() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (_, _, root_flag) = proxy_that_trusts_this_computer(&dir, &env);
    let (code, out, err) = go(&env, &format!("set poll-seconds=30 container-bytes=8m {root_flag}"));
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("applied proxy seq 1800000000: 2 settings written") && out.contains("sudo systemctl restart azproxy"), "{out}");
    let parsed = args::parse(help::find("serve").unwrap(), &words(&root_flag)).unwrap();
    let (config, _) = resolve(&parsed).unwrap();
    let limits = limits_of(&parsed, &config).unwrap();
    assert_eq!((limits.poll_seconds, limits.sdt.container_bytes), (30, 8 * 1024 * 1024));
    let (code, out, _) = go(&env, &format!("set sites=8 {root_flag}"));
    assert_eq!(code, 0, "{out}");
    let limits = limits_of(&parsed, &config).unwrap();
    assert_eq!((limits.poll_seconds, limits.sites), (config.poll_seconds, 8), "a record holds the settings whole: the ones that are not in it are at their built-in values");
}

#[test]
fn what_cannot_be_signed_or_applied_is_a_failure_that_says_why_and_changes_nothing() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let root = dir.path().join("lib");
    let root_flag = format!("--root {}", root.display());
    assert_eq!(go(&env, &format!("keygen {root_flag}")).0, 0);
    let (code, _, err) = go(&env, &format!("site remove a.example.org {root_flag} --yes"));
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("no control key") && err.contains("azproxy control-key"), "{err}");
    assert!(!dir.path().join("home").join("control.key").exists(), "a command that signs makes no key");
    let (code, public, _) = go(&env, "control-key");
    assert_eq!(code, 0);
    let (code, _, err) = go(&env, &format!("site remove a.example.org {root_flag} --yes"));
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("trusts no owner key"), "a proxy that was not given the key says so: {err}");
    assert!(!public.is_empty());
    let (code, _, err) = go(&env, "site remove a.example.org --proxy nope --yes");
    assert_eq!(code, 2);
    assert!(err.contains("nope"), "{err}");
}

#[test]
fn a_wrong_site_or_set_command_is_a_usage_failure_with_one_line() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    for line in [
        "site",
        "site nope",
        "site remove",
        "site remove a.example.org",
        "site remove Not_A_Host --root /x --yes",
        "site remove a.example.org --root /x --proxy y --yes",
        "site remove a b c --root /x",
        "set",
        "set poll-seconds=30",
        "set poll-seconds --root /x",
        "set poll-seconds=1 --root /x",
        "set sites=4 --root /x --proxy y",
        "set nonsense=1 --proxy y",
    ] {
        let (code, out, err) = go(&env, line);
        assert_eq!(code, 64, "{line}: {err}");
        assert!(out.is_empty() && err.starts_with("azproxy: ") && err.lines().count() == 1, "{line}: {out:?} {err:?}");
    }
}

#[test]
fn control_link_sets_and_takes_away_the_link_of_a_proxy_and_status_says_so() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let root = dir.path().join("lib");
    let root_flag = format!("--root {}", root.display());
    assert_eq!(go(&env, &format!("keygen {root_flag}")).0, 0);
    let link = "https://sim.test/l/abcdefghijkl";
    let (code, out, err) = go(&env, &format!("control-link {link} {root_flag}"));
    assert_eq!((code, err.as_str()), (0, ""), "{out}");
    assert!(out.contains(&format!("takes records from the bundle at {link}")), "{out}");
    let status = go(&env, &format!("status {root_flag}")).1;
    assert!(status.contains(&format!("control       follows {link}, and has no owner key")), "{status}");
    let (code, out, _) = go(&env, &format!("control-link --remove {root_flag}"));
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("follows no control link now"), "{out}");
    assert!(go(&env, &format!("control-link --remove {root_flag}")).1.contains("followed no control link"));
    assert!(go(&env, &format!("status {root_flag}")).1.contains("no owner key and no link"));
    for line in [
        "control-link".to_string(),
        format!("control-link {link}"),
        format!("control-link {link} --remove {root_flag}"),
        format!("control-link {link} {root_flag} --proxy y"),
        format!("control-link notalink {root_flag}"),
        format!("control-link {link}#pk={} {root_flag}", "ab".repeat(32)),
    ] {
        let (code, out, err) = go(&env, &line);
        assert_eq!(code, 64, "{line}: {err}");
        assert!(out.is_empty() && err.starts_with("azproxy: ") && err.lines().count() == 1, "{line}: {out:?} {err:?}");
    }
    assert!(read_link_of(&root).is_none(), "a link that was refused is not kept");
}

fn read_link_of(root: &std::path::Path) -> Option<crate::link::PublicLink> {
    crate::pull::read_link(&Store::new(root.to_path_buf())).unwrap()
}

#[test]
fn a_file_that_is_there_gets_the_new_records_added_and_the_proxy_takes_the_file_as_a_bundle_from_the_link() {
    use crate::{
        link_sim::LinkSim,
        pull::{set_link, Puller},
    };

    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (_, store, root_flag) = proxy_that_trusts_this_computer(&dir, &env);
    store.ensure_site("a.example.org").unwrap();
    store.ensure_site("b.example.org").unwrap();
    let file = dir.path().join("records.txt");
    let (code, out, _) = go(&env, &format!("site remove a.example.org {root_flag} --out {}", file.display()));
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("(1 in the file now)"), "{out}");
    let (code, out, _) = go(&env, &format!("set poll-seconds=30 {root_flag} --out {}", file.display()));
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("(2 in the file now)"), "{out}");
    let (code, out, _) = go(&env, &format!("site remove b.example.org {root_flag} --out {}", file.display()));
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("(3 in the file now)"), "{out}");
    assert_eq!(store.site_names(), ["a.example.org", "b.example.org"], "--out sends nothing");
    // The proxy follows a link that serves the file.
    let sim = LinkSim::new();
    sim.put("abcdefghijkl", std::fs::read_to_string(&file).unwrap().as_bytes());
    set_link(&store, "https://sim.test/l/abcdefghijkl").unwrap();
    let limits = Limits::default();
    let looked = Puller { store: &store, limits: &limits, transport: &*sim }.look(env.now).unwrap();
    assert!(looked.pull.note.contains("3 applied, 0 refused") && looked.restart, "{:?}", looked.pull);
    assert!(store.site_names().is_empty());
    let status = go(&env, &format!("status {root_flag}")).1;
    assert!(status.contains("control       follows https://sim.test/l/abcdefghijkl: ok, looked 0 s ago: a bundle of"), "{status}");
    // Another file name is another bundle, and a file that is no bundle is never written over.
    let other = dir.path().join("other.txt");
    std::fs::write(&other, "hello\n").unwrap();
    let (code, _, err) = go(&env, &format!("site remove a.example.org {root_flag} --out {}", other.display()));
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("no bundle of records") && std::fs::read_to_string(&other).unwrap() == "hello\n", "{err}");
}

#[test]
fn list_json_has_a_row_for_each_proxy_and_the_networks_it_is_in() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (code, out, _) = go(&env, "list --json");
    assert_eq!(code, 0);
    assert_eq!(serde_json::from_str::<serde_json::Value>(&out).unwrap(), serde_json::json!({ "machines": [] }));
    let home = Home::new(env.home.clone().unwrap());
    let record = crate::home::ProxyRecord { name: "web".to_string(), login: "u@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "127.0.0.1".to_string(), port: 8080, bridge_public: vec![1; 32], link: crate::fixtures::link(1), version: "v".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System };
    home.save_record(&record).unwrap();
    networks::run(&args::parse(help::find("network").unwrap(), &words("create main web")).unwrap(), &home, &mut Vec::new()).unwrap();
    let json: serde_json::Value = serde_json::from_str(&go(&env, "list --json").1).unwrap();
    assert_eq!((json["machines"][0]["name"].as_str(), json["machines"][0]["networks"][0].as_str()), (Some("web"), Some("main")));
    assert!(go(&env, "list").1.ends_with("not connected  in main\nNext: azproxy status\n"));
}

#[test]
fn discover_and_announce_read_their_numbers_and_refuse_what_is_out_of_range_with_one_sentence() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    for line in ["discover --seconds 0", "discover --seconds 31", "discover --seconds x", "announce --name pi --seconds 0", "announce --name pi --seconds 86401", "announce --name pi --ssh-port 0", "announce --name pi --port 70000", "announce", "announce --name ../x", "announce --name pi extra"] {
        let (code, out, err) = go(&env, line);
        assert_eq!(code, 64, "{line}: {err}");
        assert!(out.is_empty() && err.starts_with("azproxy: ") && err.lines().count() == 1, "{line}: {out:?} {err:?}");
    }
}

#[cfg(feature = "install")]
#[test]
fn remove_and_update_refuse_before_they_ask_a_server_and_forget_needs_no_server() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    assert_eq!(go(&env, "remove").0, 64);
    assert_eq!(go(&env, "remove nope --yes").0, 2);
    assert_eq!(go(&env, "update").0, 2, "no proxy to update");
    let home = Home::new(env.home.clone().unwrap());
    let record = crate::home::ProxyRecord { name: "web".to_string(), login: "u@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "127.0.0.1".to_string(), port: 8080, bridge_public: vec![1; 32], link: crate::fixtures::link(1), version: "v".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System };
    home.save_record(&record).unwrap();
    networks::run(&args::parse(help::find("network").unwrap(), &words("create main web")).unwrap(), &home, &mut Vec::new()).unwrap();
    // Without --yes and without anybody to answer, nothing is changed; the question names the network the server leaves.
    let parsed = args::parse(help::find("remove").unwrap(), &words("web --forget")).unwrap();
    let mut asked = Vec::new();
    let mut no = |question: &str| {
        asked.push(question.to_string());
        false
    };
    let refused = remove_over(&Scripted::new(1), &parsed, &env, &mut no, &mut Vec::<u8>::new(), &mut Vec::<u8>::new()).unwrap_err();
    assert_eq!((refused.exit, refused.code.as_str()), (2, "not-confirmed"));
    assert!(asked[0].ends_with("It leaves the network main and its proxy list."), "{asked:?}");
    assert_eq!(home.names(), ["web"]);
    assert_eq!(home.network("main").unwrap().members, ["web"]);
    // remove takes the server out of its networks and out of the list of this computer.
    let (code, out, err) = go(&env, "remove web --forget --yes --json");
    assert_eq!(code, 0, "{err}");
    let json: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!((json["name"].as_str(), json["state"].as_str()), (Some("web"), Some("forgotten")));
    assert_eq!(json["networks_left"], serde_json::json!(["main"]));
    assert!(err.contains("network main: web left, 0 servers now"), "{err}");
    assert!(home.names().is_empty());
    assert!(home.network("main").unwrap().members.is_empty());
}

#[cfg(feature = "install")]
#[test]
fn install_with_lan_refuses_a_public_address_before_anything_is_sent() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (code, _, err) = go(&env, "install --ssh root@8.8.8.8 --key k --lan");
    assert_eq!(code, 2);
    assert!(err.contains("not an address of a local network"), "{err}");
}

/// A state folder with the site `local` live in it (what `serve --file` makes), and the folder of the page.
fn state_with_a_site(dir: &TempDir, env: &Env) -> (std::path::PathBuf, std::path::PathBuf) {
    let home = Home::new(env.home.clone().unwrap());
    let folder = dir.path().join("site");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("azproxy.json"), "{\"format\": 3, \"site\": {\"name\": \"Local\", \"hosts\": [\"local.test\"], \"kind\": \"static\"}}").unwrap();
    std::fs::write(folder.join("index.html"), b"<h1>local</h1>").unwrap();
    localserve::prepare(&home, &folder, "127.0.0.1", crate::config::Exposure::ThisComputer, 8080, env.now, &mut OsRng).unwrap();
    (crate::pages::local_state(&home), folder)
}

#[test]
fn site_list_and_show_and_status_read_a_state_folder_and_end_with_what_to_type() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (root, _) = state_with_a_site(&dir, &env);
    let (code, out, err) = go(&env, &format!("site list --root {}", root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("local   live v1800000000\n") && out.contains("\none server answered\n"), "{out}");
    assert_eq!(out.lines().last().unwrap(), "Next: azproxy deploy FOLDER --site local   (a new version)");
    let (code, out, err) = go(&env, &format!("site show local --root {}", root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("  mode       auto\n  live       v1800000000 (root ") && out.contains("  size       14 B\n"), "{out}");
    assert!(out.lines().last().unwrap().starts_with("Next: "), "{out}");
    let (code, out, err) = go(&env, &format!("site show nope --root {}", root.display()));
    assert_eq!(code, 2, "{out}");
    assert!(err.contains("no server has a site nope (the sites: local)"), "{err}");
    let (code, out, _) = go(&env, &format!("site list --root {} --json", root.display()));
    assert_eq!(code, 0);
    let json: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!((json["proxies"][0]["sites"][0]["host"].as_str(), json["proxies"][0]["sites"][0]["live"]["version"].as_u64(), json["sites"][0]["agree"].as_bool()), (Some("local"), Some(1_800_000_000), Some(true)));
    assert!(json["network"].is_null() && json["next"].as_str().is_some_and(|next| next.starts_with("Next: ")), "{json}");
    // On a server, status is the long text of the proxy there, and --json is the same listing as site list.
    let (code, out, _) = go(&env, &format!("status --root {}", root.display()));
    assert!(code == 0 && out.contains("site          local"), "{out}");
    let (_, out, _) = go(&env, &format!("status --root {} --json", root.display()));
    assert_eq!(serde_json::from_str::<serde_json::Value>(&out).unwrap()["sites"][0]["host"].as_str(), Some("local"));
    for line in ["site list local", "site show", "site list --out x --root r", "site list --root r --proxy web", "status web --proxy web", "status --root r --network main", "status --long --json"] {
        let (code, out, err) = go(&env, line);
        assert_eq!(code, 64, "{line}: {out} {err}");
    }
}

#[test]
fn another_word_for_a_command_works_and_says_the_word_to_type_and_server_is_another_word_for_proxy() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (code, out, err) = go(&env, "ls");
    assert_eq!(code, 0);
    assert_eq!(out, go(&env, "list").1);
    assert_eq!(err, "azproxy: ls is another word for list: type azproxy list next time\n");
    for (word, name) in [("rm", "remove"), ("upgrade", "update")] {
        assert_eq!(help::alias_of(word).map(|command| command.name), Some(name));
    }
    assert!(go(&env, "help all").1.contains("Other words: ls is list"));
    // --server is --proxy, for every command that has --proxy.
    #[cfg(feature = "install")]
    {
        let (code, _, err) = go(&env, "status --server nope");
        assert_eq!(code, 2);
        assert!(err.contains("azproxy install USER@HOST"), "{err}");
    }
    let direct = args::parse(help::find("deploy").unwrap(), &words("--percent 5 --site a.test --version 2 --server web")).unwrap();
    assert_eq!(direct.value("proxy"), Some("web"));
    // --node is --proxy as well, and --server where install lists it
    let node = args::parse(help::find("deploy").unwrap(), &words("--percent 5 --site a.test --version 2 --node web")).unwrap();
    assert_eq!(node.value("proxy"), Some("web"));
    assert!(go(&env, "help all").1.contains("--server and --node are --proxy"));
}

#[cfg(feature = "install")]
#[test]
fn node_is_the_server_of_install() {
    let install = args::parse(help::find("install").unwrap(), &words("--node pages --key /k")).unwrap();
    assert_eq!(install.value("server"), Some("pages"));
    assert_eq!(install.value("proxy"), None);
}

/// The list of a network cannot be signed: the control key of the owner is not on this computer.
#[cfg(feature = "install")]
#[test]
fn a_removal_that_the_others_do_not_hear_of_stops_before_the_server_and_can_be_said_again() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let home = Home::new(env.home.clone().unwrap());
    let record = |name: &str| crate::home::ProxyRecord { name: name.to_string(), login: "u@192.0.2.1".to_string(), ssh_port: 22, key: "/k".into(), bind: "127.0.0.1".to_string(), port: 8080, bridge_public: vec![1; 32], link: crate::fixtures::link(1), version: "v".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System };
    for name in ["web", "eu"] {
        home.save_record(&record(name)).unwrap();
    }
    networks::run(&args::parse(help::find("network").unwrap(), &words("create main web eu")).unwrap(), &home, &mut Vec::new()).unwrap();
    // the servers go by this list, which names both
    let member = |name: &str, id: &str| crate::proxylist::Member { name: name.to_string(), id: id.repeat(16), link: crate::fixtures::link_beside(&id.repeat(16)), addresses: vec!["192.0.2.1".parse().unwrap()], place: None, port: None };
    let list = crate::proxylist::ProxyList { network: "main".to_string(), serial: 1, issued: 1, members: vec![member("eu", "ab"), member("web", "cd")] };
    let file = home.dir().join("lists").join("main.txt");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, format!("{}sig 00\n", list.body())).unwrap();
    assert!(crate::proxylist::saved(&home, "main").unwrap().list().is_some(), "the file of the list is where this test puts it");
    // The server is looked at first. When it does not answer, the command ends and all settings stay as they were.
    let (code, _, err) = go(&env, "remove web --yes");
    assert_ne!(code, 0);
    assert!(err.contains("Nothing was changed. Next: azproxy remove web --forget"), "{err}");
    assert_eq!(home.network("main").unwrap().members, ["eu", "web"]);
    let parsed = args::parse(help::find("remove").unwrap(), &words("web --yes")).unwrap();
    for _ in 0..2 {
        let mut ssh = Scripted::new(1).answering(vec![output(0, "HAS=unit\nHAS=program\nLOOKED=yes\n", "")]);
        ssh.key.line = crate::scripted::ed25519_line("192.0.2.1", 22, 1);
        azworkspace_core::ssh::pin(&home.known_hosts(), &ssh.key).unwrap();
        let mut err = Vec::<u8>::new();
        let failure = remove_over(&ssh, &parsed, &env, &mut |_| false, &mut Vec::<u8>::new(), &mut err).unwrap_err();
        let err = format!("{}{}", String::from_utf8(err).unwrap(), failure.message);
        assert!(err.contains("still runs as before") && err.contains("Next: azproxy remove web   (the same command again"), "{err}");
        assert_eq!(home.names(), ["eu", "web"], "the server stays in the list of this computer");
        assert_eq!(still_in(&home, "web"), ["main"], "the network is tried again, though the file here does not name it any more");
    }
    // a removal that did not end is known by its note, and a list that cannot be read counts as one that names the server
    note_leaving(&home, "eu", &["main".to_string(), "gone".to_string()]).unwrap();
    assert_eq!(still_in(&home, "eu"), ["main"]);
    note_leaving(&home, "eu", &[]).unwrap();
    // the machine is gone: its record goes, and the command says that the others do not know
    let (code, _, err) = go(&env, "remove web --forget --yes");
    assert_ne!(code, 0, "{err}");
    assert!(err.contains("were not told that web is out of main"), "{err}");
    assert_eq!(home.names(), ["eu"]);
    assert_eq!(std::fs::read_to_string(home.dir().join("lists/main.leaving")).unwrap(), "web\n", "the next list goes without it");
}

#[cfg(feature = "install")]
#[test]
fn remove_shows_what_goes_before_it_asks_and_an_empty_server_is_no_question() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let home = Home::new(env.home.clone().unwrap());
    let record = crate::home::ProxyRecord { name: "web".to_string(), login: "u@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "127.0.0.1".to_string(), port: 8080, bridge_public: vec![1; 32], link: crate::fixtures::link(1), version: "v".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System };
    home.save_record(&record).unwrap();
    let parsed = args::parse(help::find("remove").unwrap(), &words("web")).unwrap();
    let ssh = Scripted::new(1).answering(vec![output(0, "HAS=unit\nHAS=folder\nLOOKED=yes\n", "")]);
    azworkspace_core::ssh::pin(&home.known_hosts(), &ssh.key).unwrap();
    let (mut out, mut asked) = (Vec::<u8>::new(), Vec::new());
    let mut no = |question: &str| {
        asked.push(question.to_string());
        false
    };
    let refused = remove_over(&ssh, &parsed, &env, &mut no, &mut out, &mut Vec::<u8>::new()).unwrap_err();
    assert_eq!((refused.exit, refused.code.as_str()), (2, "not-confirmed"));
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("the service azproxy.service") && out.contains("/var/lib/azproxy"), "{out}");
    assert!(asked.len() == 1 && asked[0].contains("Take azproxy away from u@example.org?"), "{asked:?}");
    assert_eq!((home.names(), ssh.scripts().len()), (vec!["web".to_string()], 1), "it was only looked at");
    let ssh = Scripted::new(1).answering(vec![output(0, "LOOKED=yes\n", ""), output(0, "LOOKED=yes\n", "")]);
    let done = remove_over(&ssh, &parsed, &env, &mut |question| panic!("{question}"), &mut Vec::<u8>::new(), &mut Vec::<u8>::new());
    assert_eq!(done.unwrap(), 0);
    assert!(home.names().is_empty());
}

#[test]
fn serve_file_refuses_what_does_not_fit_before_it_makes_anything() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    for (line, code) in [("serve --lan", 64), ("serve --public", 64), ("serve --file", 64), ("serve --file x --root r", 64), ("serve --file x --port 0", 64), ("serve --file x --bind nope", 64), ("serve --file x --bind 8.8.8.8", 2), ("serve --file x --lan --bind 203.0.113.9", 2)] {
        let (status, out, err) = go(&env, line);
        assert_eq!(status, code, "{line}: {out} {err}");
        assert!(out.is_empty() && err.starts_with("azproxy: ") && err.lines().count() == 1, "{line}: {out:?} {err:?}");
    }
    assert!(!env.home.as_ref().unwrap().join("serve").exists(), "nothing was made");
    let (_, _, err) = go(&env, "serve --file x --bind 8.8.8.8");
    assert!(err.contains("--public"), "{err}");
}

#[test]
fn serve_file_serves_a_folder_on_this_computer_and_says_what_it_is() {
    use std::{
        io::{Read, Write as _},
        net::TcpStream,
        sync::atomic::Ordering,
    };

    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let folder = dir.path().join("site");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("azproxy.json"), "{\"format\": 3, \"site\": {\"name\": \"Look\", \"hosts\": [\"look.test\"], \"kind\": \"static\"}}").unwrap();
    std::fs::write(folder.join("index.html"), b"<h1>from a folder</h1>").unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let parsed = args::parse(help::find("serve").unwrap(), &words(&format!("--file {} --port {port}", folder.display()))).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let runner = {
        let (env, stop) = (env.clone(), Arc::clone(&stop));
        std::thread::spawn(move || {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let result = serve_file(&parsed, &env, &mut out, &mut err, &stop);
            (result, String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
        })
    };
    let mut body = String::new();
    for _ in 0..100 {
        if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
            let _ = stream.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
            let mut text = String::new();
            let _ = stream.read_to_string(&mut text);
            if text.starts_with("HTTP/1.1 200") {
                body = text;
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    stop.store(true, Ordering::SeqCst);
    let (result, out, err) = runner.join().unwrap();
    assert_eq!(result.unwrap(), 0, "{err}");
    assert!(body.contains("<h1>from a folder</h1>"), "{body:?} {err}");
    assert!(out.starts_with("This serves ") && out.contains(&format!("Open on this computer:  http://127.0.0.1:{port}/\n")) && out.lines().last().unwrap().starts_with("Next: "), "{out}");
    assert!(err.contains("listening on http://127.0.0.1:") && err.contains("(this computer only)"), "{err}");
}

/// A computer with a proxy `web` (the keys of a state folder made by keygen) in each of the networks, and a folder of the static
/// template for `pages.test`.
fn deploy_bench(dir: &TempDir, env: &Env, networks: &[&str]) -> (Home, PathBuf) {
    let root = dir.path().join("lib");
    go(env, &format!("keygen --root {}", root.display()));
    let bridge = Store::new(&root).bridge_key().unwrap();
    let home = Home::new(env.home.clone().unwrap());
    home.save_record(&crate::home::ProxyRecord { name: "web".to_string(), login: "u@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: bridge.slot_public(), link: crate::fixtures::link(1), version: "v".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }).unwrap();
    for name in networks {
        let mut network = azlin_sdt::network::Network::new(name).unwrap();
        network.add("web").unwrap();
        home.save_network(&network).unwrap();
    }
    (home, static_site(env, dir, "pages.test"))
}

fn scope_of(env: &Env, home: &Home, line: &str) -> Result<(Parsed, Option<folders::Binding>), Failure> {
    let parsed = args::parse(help::find("deploy").unwrap(), &words(line)).unwrap();
    let _ = env;
    deploy_scope(home, &parsed, "pages.test")
}

#[test]
fn a_deploy_finds_its_network_from_what_was_said_then_what_is_remembered_then_the_only_network() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (home, site) = deploy_bench(&dir, &env, &["main"]);
    // the only network there is
    let (scoped, binding) = scope_of(&env, &home, "").unwrap();
    assert_eq!((scoped.value("network"), binding), (Some("main"), None));
    // what is remembered for the site wins over the only network, and what was said wins over both
    let remembered = folders::Binding { host: "pages.test".to_string(), network: "west".to_string(), folder: folders::normal(&site), staging: folders::Staging::Staged };
    folders::write(&home, &remembered).unwrap();
    let (scoped, binding) = scope_of(&env, &home, "").unwrap();
    assert_eq!((scoped.value("network"), binding.as_ref().map(|one| one.staging)), (Some("west"), Some(folders::Staging::Staged)));
    let (scoped, binding) = scope_of(&env, &home, "--network main").unwrap();
    assert_eq!((scoped.value("network"), binding), (Some("main"), None), "what is remembered for another network is not this network's");
    // one proxy, or the proxy of this computer: no network at all
    let (scoped, binding) = scope_of(&env, &home, "--proxy web").unwrap();
    assert_eq!((scoped.value("network"), scoped.value("proxy"), binding), (None, Some("web"), None));
    let (scoped, _) = scope_of(&env, &home, "--root /srv/azproxy").unwrap();
    assert_eq!((scoped.value("network"), scoped.value("root")), (None, Some("/srv/azproxy")));
    assert_eq!(scope_of(&env, &home, "--proxy web --network main").unwrap_err().exit, 64);
    assert_eq!(scope_of(&env, &home, "--root /x --proxy web").unwrap_err().exit, 64);
}

#[test]
fn a_deploy_says_what_is_missing_when_it_cannot_find_out_for_itself() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (home, _site) = deploy_bench(&dir, &env, &[]);
    let (alone, _) = scope_of(&env, &home, "").unwrap();
    assert_eq!((alone.value("proxy"), alone.value("network")), (Some("web"), None), "the only server needs no network");
    let mut second = home.record("web").unwrap();
    second.name = "web2".to_string();
    home.save_record(&second).unwrap();
    let error = scope_of(&env, &home, "").unwrap_err();
    assert_eq!(error.exit, 64);
    assert!(error.message.contains("say which server: --proxy NAME (web, web2), or put them into one network: azproxy network create main web web2"), "{}", error.message);
    let none = Home::new(dir.path().join("nobody"));
    assert!(scope_of(&env, &none, "").unwrap_err().message.contains("there is no server yet. Next: azproxy install USER@HOST"));

    let dir = TempDir::new("azproxy-cli");
    let env = self::env(&dir);
    let (home, _site) = deploy_bench(&dir, &env, &["east", "west"]);
    let error = scope_of(&env, &home, "").unwrap_err();
    assert_eq!(error.exit, 64);
    assert!(error.message.contains("say which network: --network NAME (the networks: east, west)"), "{}", error.message);
    assert!(scope_of(&env, &home, "--network west").is_ok());
}

#[test]
fn a_new_site_on_a_database_in_a_file_stays_a_preview_and_the_deploy_says_so() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (root, _) = local_proxy(&dir, &env);
    std::fs::write(root.join("azrun.sock"), b"").unwrap();
    let app = dir.path().join("shop");
    assert_eq!(go(&env, &format!("template init laravel {}", app.display())).0, 0);
    std::fs::create_dir_all(app.join("public")).unwrap();
    std::fs::write(app.join("public/index.php"), "<?php echo 1;").unwrap();
    let file = app.join("azproxy.json");
    let text = std::fs::read_to_string(&file).unwrap();
    let deploy = |first: &str| {
        std::fs::write(&file, text.replace("\"first\": \"staged\"", first)).unwrap();
        go(&env, &format!("deploy {} --root {}", app.display(), root.display()))
    };
    for (first, status) in [("\"first\": \"live\"", 1), ("\"first\": \"staged\"", 0)] {
        let (code, out, err) = deploy(first);
        assert_eq!(code, status, "{first}: {out} {err}");
        assert!(out.contains("stays a preview") && !out.contains("is live for everybody"), "{out}");
        assert!(out.contains("Next: azproxy relay bind --site shop.example.org --root ") && out.contains("Next: azproxy deploy --percent 100 --site shop.example.org --root "), "{out}");
        assert!(out.contains("Next: azproxy site setup shop.example.org setup.json --root "), "{out}");
    }
    let (code, out, err) = go(&env, &format!("deploy --percent 100 --site shop.example.org --root {}", root.display()));
    assert!(code == 2 && format!("{out}{err}").contains("no database address"), "{code}: {out} {err}");
    let site = crate::store::Store::new(&root).site("shop.example.org").unwrap();
    assert!(site.current().unwrap().is_none());
    crate::relay::store::save_config(&site.relay_dir(), &crate::fixtures::database_of_an_app()).unwrap();
    let (code, out, err) = go(&env, &format!("deploy --percent 100 --setup-later --site shop.example.org --root {}", root.display()));
    assert!(code == 0 && out.contains("no server runs there now") && out.contains("Next: azproxy site setup shop.example.org setup.json --root ") && !out.contains("live for everybody"), "{code}: {out} {err}");
}

#[test]
fn a_deploy_that_cannot_be_what_was_asked_is_refused_before_anything_is_built_or_sent() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (root, site) = local_proxy(&dir, &env);
    let home = Home::new(env.home.clone().unwrap());
    for (line, why) in [
        (format!("deploy {} extra --root {}", site.display(), root.display()), "too many words (2 given, 1 taken)"),
        (format!("deploy {} --root {} --percent 101", site.display(), root.display()), "--percent is a whole number from 0 to 100"),
        (format!("deploy {} --root {} --percent many", site.display(), root.display()), "--percent is a whole number from 0 to 100"),
        (format!("deploy {} --root {} --site other.test", site.display(), root.display()), "is not one of the hosts"),
    ] {
        let (code, out, err) = go(&env, &line);
        assert_eq!(code, 64, "{line}: {out} {err}");
        assert!(err.contains(why), "{line}: {err}");
    }
    let (code, _, err) = go(&env, &format!("deploy {} --root {}", dir.path().join("nothing.sdt").display(), root.display()));
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("is not there"), "{err}");
    assert!(builds::read(&home, "pages.test").unwrap().is_empty(), "nothing was packaged");
    assert!(!root.join("sites").join("pages.test").exists(), "nothing was sent");

    // a site of the kind wasix is refused with the reason on a proxy that has no app runner
    let app = dir.path().join("app");
    let (code, _, err) = go(&env, &format!("template init php {}", app.display()));
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = go(&env, &format!("deploy {} --root {}", app.display(), root.display()));
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("kind wasix needs the app runner, and this proxy has none") && err.contains("azproxy install --runner"), "{err}");
    assert!(!root.join("sites").join("pages.test").exists());

    // the file of a deploy is read back first: a file that is cut short is refused
    let file = dir.path().join("site.sdt");
    zip_file(&env, &site, &file, 1);
    let mut bytes = std::fs::read(&file).unwrap();
    bytes.truncate(bytes.len() / 2);
    let cut = dir.path().join("cut.sdt");
    std::fs::write(&cut, bytes).unwrap();
    let (code, _, err) = go(&env, &format!("deploy {} --root {}", cut.display(), root.display()));
    assert_eq!(code, 2, "{err}");
    let (code, _, err) = go(&env, &format!("deploy {} --root {} --version 3", file.display(), root.display()));
    assert_eq!(code, 64, "{err}");
    assert!(err.contains("the version of a file is written in it"), "{err}");
}

#[test]
fn a_folder_is_deployed_to_a_proxy_on_this_computer_and_each_later_version_gets_its_share() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (root, site) = local_proxy(&dir, &env);
    let _server = crate::fixtures::visited(&root);
    let home = Home::new(env.home.clone().unwrap());

    // the first version is live for everybody, and the site is in the mode staged from then on
    let (code, out, err) = go(&env, &format!("deploy {} --root {}", site.display(), root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with(&format!("packaged {}: 4 files, 0 variants, ", site.display())) && out.contains(", version 1, root "), "{out}");
    assert!(out.contains("accepted: version 1 is live (4 files)\n"), "{out}");
    assert!(out.contains("pages.test: version 1 is live for everybody. From now on the site is in the mode staged"), "{out}");
    assert!(out.lines().last().unwrap().starts_with("Next: azproxy site list --root "), "{out}");
    let (_, shown, _) = go(&env, &format!("site show pages.test --root {}", root.display()));
    assert!(shown.contains("  mode       staged\n") && shown.contains("  live       v1 (root "), "{shown}");
    assert_eq!(builds::read(&home, "pages.test").unwrap().len(), 1);

    // a changed folder gets the share that was asked for, and the rest of the visitors keep the live version
    std::fs::write(site.join("index.html"), b"<h1>two</h1>").unwrap();
    let (code, out, err) = go(&env, &format!("deploy {} --root {} --percent 50", site.display(), root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("accepted: version 2 is kept, not live (4 files)"), "{out}");
    assert!(out.contains("pages.test: v2 to 50 of every 100 visitors, v1 to the rest\n"), "{out}");
    let last = out.lines().last().unwrap();
    assert!(last.starts_with("Next: azproxy deploy --percent 100 --site pages.test --root ") && last.contains("to undo: azproxy rollback --site pages.test"), "{out}");
    let (_, shown, _) = go(&env, &format!("site show pages.test --root {}", root.display()));
    assert!(shown.contains("50"), "the share is on: {shown}");

    // no folder and no file: the share goes to the version that is on the servers already
    let (code, out, err) = go(&env, &format!("deploy --percent 100 --site pages.test --root {}", root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("pages.test: v2 is live for everybody\n"), "{out}");
    assert_eq!(builds::read(&home, "pages.test").unwrap().len(), 2);

    // the file that is already live goes out again without a record: nothing changes
    let (code, out, err) = go(&env, &format!("deploy {} --root {}", dir.path().join("lib/../home/builds/pages.test.sdt").display(), root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("pages.test: version 2 is live for everybody already"), "{out}");

    // a site that its owner set to auto goes live with each file, so a share below 100 is refused with the command that sets the mode
    assert_eq!(go(&env, &format!("site mode pages.test auto --root {}", root.display())).0, 0);
    std::fs::write(site.join("index.html"), b"<h1>three</h1>").unwrap();
    let (code, _, err) = go(&env, &format!("deploy {} --root {} --percent 10", site.display(), root.display()));
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("pages.test is in the mode auto") && err.contains("azproxy site mode pages.test staged"), "{err}");
    assert_eq!(builds::read(&home, "pages.test").unwrap().len(), 2, "it was refused before the folder was packaged");
    let (code, out, err) = go(&env, &format!("deploy {} --root {}", site.display(), root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("pages.test: version 3 is live for everybody (the site is in the mode auto"), "{out}");
}

#[test]
fn a_first_version_with_first_staged_in_azproxy_json_is_kept_back_until_a_share_is_given() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (root, site) = local_proxy(&dir, &env);
    let _server = crate::fixtures::visited(&root);
    with_key(&site, "deploy", "{ \"first\": \"staged\" }");
    let (code, out, err) = go(&env, &format!("deploy {} --root {}", site.display(), root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("accepted: version 1 is kept, not live (4 files)"), "{out}");
    assert!(out.contains("pages.test: version 1 is on every server and nobody sees it yet"), "{out}");
    assert!(out.lines().last().unwrap().starts_with("Next: azproxy deploy --percent 100 --site pages.test --root "), "{out}");
    let (code, out, err) = go(&env, &format!("deploy --percent 100 --site pages.test --root {}", root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("pages.test: v1 is live for everybody\n"), "{out}");
}

#[test]
fn first_staged_keeps_each_version_back_until_one_has_been_live() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (root, site) = local_proxy(&dir, &env);
    let _server = crate::fixtures::visited(&root);
    with_key(&site, "deploy", "{ \"first\": \"staged\" }");
    let (code, out, err) = go(&env, &format!("deploy {} --root {}", site.display(), root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("pages.test: version 1 is on every server and nobody sees it yet"), "{out}");
    // v1 was never rolled out (a first run that stopped): v2 is still the first live version of the site, so it is kept back too.
    std::fs::write(site.join("index.html"), b"<h1>two</h1>").unwrap();
    let (code, out, err) = go(&env, &format!("deploy {} --root {}", site.display(), root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("accepted: version 2 is kept, not live"), "{out}");
    assert!(out.contains("pages.test: version 2 is on every server and nobody sees it yet"), "{out}");
    assert!(!out.contains("is live for everybody"), "{out}");
    let (code, out, err) = go(&env, &format!("site list --root {}", root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("nothing live"), "{out}");
    let (code, out, err) = go(&env, &format!("deploy --percent 100 --site pages.test --root {}", root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("pages.test: v2 is live for everybody\n"), "{out}");
    // Once a version has been live, first = "staged" has done its work: the next version gets the share of the deploy.
    std::fs::write(site.join("index.html"), b"<h1>three</h1>").unwrap();
    let (code, out, err) = go(&env, &format!("deploy {} --root {}", site.display(), root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("pages.test: v3 is live for everybody\n"), "{out}");
}

#[test]
fn the_share_of_azproxy_json_is_used_when_percent_is_not_given_and_the_flag_wins_over_it() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (root, site) = local_proxy(&dir, &env);
    let _server = crate::fixtures::visited(&root);
    assert_eq!(go(&env, &format!("deploy {} --root {}", site.display(), root.display())).0, 0);
    with_key(&site, "deploy", "{ \"percent\": 10 }");
    std::fs::write(site.join("index.html"), b"<h1>two</h1>").unwrap();
    let (code, out, err) = go(&env, &format!("deploy {} --root {}", site.display(), root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("pages.test: v2 to 10 of every 100 visitors, v1 to the rest"), "{out}");
    std::fs::write(site.join("index.html"), b"<h1>three</h1>").unwrap();
    let (code, out, err) = go(&env, &format!("deploy {} --root {} --percent 100", site.display(), root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("pages.test: v3 is live for everybody"), "{out}");
}

/// The server has the record and goes on with the version before: that is all that is known, and it is no version that is live.
#[test]
fn a_share_that_the_server_took_and_does_not_give_is_not_called_live() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (root, site) = local_proxy(&dir, &env);
    assert_eq!(go(&env, &format!("deploy {} --root {}", site.display(), root.display())).0, 0);
    let store = Store::new(&root).site("pages.test").unwrap();
    let first = crate::site::Site::load(&store.current().unwrap().unwrap()).unwrap();
    let mut stuck = crate::serving::Holder::take(&store).unwrap();
    stuck.tell(crate::serving::Gives { live: Some((first.version, first.root)), ..crate::serving::Gives::default() });
    std::fs::write(site.join("index.html"), b"<h1>two</h1>").unwrap();
    let (code, out, err) = go(&env, &format!("deploy {} --root {} --percent 100", site.display(), root.display()));
    assert_eq!(code, 75, "{out}{err}");
    assert!(out.contains("not known yet: it took the order and still gives v1") && !out.contains("is live for everybody"), "{out}");
    drop(stuck);
    let (code, out, err) = go(&env, &format!("deploy --percent 100 --site pages.test --version 2 --root {}", root.display()));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("no server runs there now") && !out.contains("is live for everybody"), "{out}");
}

/// Visitors of a paused site get the page of the pause, whatever version the server would give them.
#[test]
fn a_deploy_to_a_paused_site_does_not_say_that_everybody_sees_it() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (root, site) = local_proxy(&dir, &env);
    let _server = crate::fixtures::visited(&root);
    assert_eq!(go(&env, &format!("deploy {} --root {}", site.display(), root.display())).0, 0);
    let store = Store::new(&root);
    let keys = Home::new(env.home.clone().unwrap()).control_keys(false).unwrap();
    let id = crate::records::fingerprint(&store.bridge_public().unwrap());
    let member = crate::proxylist::Member { name: "a".to_string(), id, link: crate::fixtures::link(1), addresses: vec!["203.0.113.1".parse().unwrap()], place: None, port: None };
    let list = crate::proxylist::ProxyList { network: "main".to_string(), serial: 1, issued: env.now, members: vec![member] };
    crate::proxylist::accept(&store, &crate::proxylist::sign(&list, &keys.keys, env.now, &mut OsRng).unwrap(), env.now).unwrap();
    let pause = crate::pause::Pause { network: "main".to_string(), host: "pages.test".to_string(), paused: true, issued: env.now };
    crate::pause::accept(&store, &crate::pause::sign(&pause, &keys.keys, env.now, &mut OsRng).unwrap(), env.now).unwrap();
    std::fs::write(site.join("index.html"), b"<h1>two</h1>").unwrap();
    let (code, out, err) = go(&env, &format!("deploy {} --root {} --percent 100", site.display(), root.display()));
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("pages.test: the site is paused; when it goes on (azproxy site go-on pages.test --network NAME): v2 is live for everybody\n"), "{out}");
}

/// The mode staged comes after the file and needs the control key: without it nothing goes out, instead of a version that is live beside a
/// failure about a key.
#[test]
fn a_first_deploy_without_a_control_key_sends_nothing() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let root = dir.path().join("lib");
    assert_eq!(go(&env, &format!("keygen --root {}", root.display())).0, 0);
    let site = static_site(&env, &dir, "pages.test");
    let (code, out, err) = go(&env, &format!("deploy {} --root {}", site.display(), root.display()));
    assert_ne!(code, 0, "{out}{err}");
    assert_eq!(Store::new(&root).site("pages.test").unwrap().current().unwrap(), None, "{out}{err}");
    assert!(!out.contains("is live"), "{out}");
}

/// The words of a rollback are read in the middle of an incident: they say that everybody is back only when it is so.
#[test]
fn a_rollback_that_the_server_refuses_does_not_say_that_everybody_is_back() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (root, site) = local_proxy(&dir, &env);
    let _server = crate::fixtures::visited(&root);
    assert_eq!(go(&env, &format!("deploy {} --root {}", site.display(), root.display())).0, 0);
    std::fs::write(site.join("index.html"), b"<h1>two</h1>").unwrap();
    assert_eq!(go(&env, &format!("deploy {} --root {} --percent 100", site.display(), root.display())).0, 0);
    // In the mode auto a proxy takes no rollout record.
    assert_eq!(go(&env, &format!("site mode pages.test auto --root {}", root.display())).0, 0);
    let (code, out, err) = go(&env, &format!("rollback --site pages.test --root {}", root.display()));
    assert_eq!(code, 2, "{out}{err}");
    assert!(out.contains("record-mode") && err.contains("the proxy refused"), "{out}{err}");
    assert!(!out.contains("everybody is back"), "{out}");
    let (code, out, err) = go(&env, &format!("deploy --percent 100 --site pages.test --version 2 --root {}", root.display()));
    assert_eq!(code, 2, "{out}{err}");
    assert!(!out.contains("is live for everybody"), "{out}");
}

#[test]
fn a_share_without_numbers_finds_the_site_and_the_versions_on_the_servers_and_says_when_there_is_nothing() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (root, _) = state_with_a_site(&dir, &env);
    // the only site the servers have is the site; nothing is staged, so there is nothing to give a share of
    let (code, out, err) = go(&env, &format!("deploy --percent 5 --root {}", root.display()));
    assert_eq!(code, 2, "{out}");
    assert!(err.contains("deploy: no version is staged for local on the servers") && err.contains("azproxy deploy FOLDER"), "{err}");
    let (code, _, err) = go(&env, &format!("preview --site local --root {}", root.display()));
    assert_eq!(code, 2);
    assert!(err.contains("preview: no version is staged for local"), "{err}");
    // nothing older is kept, so there is no way back
    let (code, _, err) = go(&env, &format!("rollback --root {}", root.display()));
    assert_eq!(code, 2);
    assert!(err.contains("rollback: local has no older version on the servers to go back to"), "{err}");
    // a version that nobody has is refused with the numbers this computer knows
    let (code, _, err) = go(&env, &format!("deploy --percent 100 --site local --version 99 --root {}", root.display()));
    assert_eq!(code, 2);
    assert!(err.contains("no build 99 of local") && err.contains("the servers that answered do not have it either"), "{err}");
    // a share that is no share needs no server at all
    for line in ["deploy --percent many", "deploy --percent 101", "rollback extra"] {
        let (code, _, _) = go(&env, line);
        assert_eq!(code, 64, "{line}");
    }
}

#[test]
fn a_share_that_is_not_told_which_servers_says_so_before_it_asks_anybody() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (code, _, err) = go(&env, "deploy --percent 5 --site a.test");
    assert_eq!(code, 64);
    assert!(err.contains("there is no server yet. Next: azproxy install USER@HOST"), "{err}");
    let dir = TempDir::new("azproxy-cli");
    let env = self::env(&dir);
    let (home, site) = deploy_bench(&dir, &env, &["east", "west"]);
    for (line, command) in [("deploy --percent 5", "deploy"), ("preview", "preview"), ("rollback", "rollback")] {
        let (code, _, err) = go(&env, &format!("{line} --site a.test"));
        assert_eq!(code, 64, "{line}");
        assert!(err.contains(&format!("{command}: say which network: --network NAME (the networks: east, west)")), "{err}");
    }
    // a folder that is two sites says which one to name
    for host in ["a.test", "b.test"] {
        folders::write(&home, &folders::Binding { host: host.to_string(), network: "east".to_string(), folder: folders::normal(&site), staging: folders::Staging::Staged }).unwrap();
    }
    let found = folders::of_folder(&home, &site).unwrap();
    assert_eq!(found.len(), 2);
}

#[cfg(feature = "install")]
#[test]
fn a_key_of_the_key_store_is_for_the_app_and_public_is_https_on_every_address() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (code, _, err) = go(&env, "install --ssh root@example.org --key store:azlin-workspace-ssh-main-3f9a");
    assert_eq!(code, 64);
    assert!(err.contains("AzWorkspace keeps in the key store") && err.contains("--key FILE"), "{err}");
    let (code, _, err) = go(&env, "install --ssh root@example.org --key k --public --https-bind 0.0.0.0");
    assert_eq!(code, 64);
    assert!(err.contains("--public or --https-bind ADDRESS, not both"), "{err}");
    // a proxy that the app installed with a key of the key store: the ssh of this program says whose it is, and runs nothing
    let target = |key: PathBuf| azworkspace_core::ssh::Target { host: "example.org".to_string(), port: 22, user: "u".to_string(), key_path: key, known_hosts: dir.path().join("known_hosts") };
    let ssh = CliSsh::default();
    let refused = azworkspace_core::ssh::SshTransport::run(&ssh, &target(crate::sshkey::store_key("azlin-workspace-ssh-main-3f9a")), "true", std::time::Duration::from_secs(1)).unwrap_err();
    assert_eq!(refused.key, "azproxy-key-in-store");
    let failure = crate::remote::failure_of(&refused);
    assert_eq!((failure.exit, failure.code.as_str()), (2, "key-in-store"));
    assert!(failure.message.contains("kept in the key store of AzWorkspace") && failure.message.contains("--key FILE"), "{}", failure.message);
    let copy = azworkspace_core::ssh::SshTransport::copy_file(&ssh, &target(crate::sshkey::store_key("k")), Path::new("/nonexistent"), "/tmp/x", std::time::Duration::from_secs(1)).unwrap_err();
    assert_eq!(copy.key, "azproxy-key-in-store");
    assert!(go(&env, "help install").1.contains("--public"));
}

#[cfg(feature = "install")]
#[test]
fn install_from_the_list_of_servers_says_what_is_wrong_before_it_connects() {
    use crate::servers::{KeyRef, ServerEntry};
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let home = Home::new(env.home.clone().unwrap());
    let (code, _, err) = go(&env, "install --server pages");
    assert_eq!(code, 2);
    assert!(err.contains("no server \"pages\"") && err.contains("azproxy install USER@HOST"), "{err}");
    let entry = ServerEntry { name: "pages".to_string(), login: "root@pages.example.org".to_string(), ssh_port: 2222, host_key: None, key: Some(KeyRef::Store("azlin-workspace-ssh-main-3f9a".to_string())), written_by: Some("AzWorkspace 0.1.0".to_string()) };
    home.save_server(&entry).unwrap();
    let (code, _, err) = go(&env, "install --server pages --ssh root@example.org");
    assert_eq!(code, 64);
    assert!(err.contains("not both"), "{err}");
    let (code, _, err) = go(&env, "install --server pages");
    assert_eq!(code, 64);
    assert!(err.contains("key store of AzWorkspace") && err.contains("--key FILE") && err.contains("server pages"), "{err}");
    let (code, _, err) = go(&env, "install --server pages --key store:x");
    assert_eq!(code, 64);
    assert!(err.contains("key store"), "{err}");
    assert_eq!(go(&env, "install --ssh root@example.org --key store:x").0, 64);
}

#[test]
fn the_flags_of_the_certificate_on_a_deploy_are_checked_before_anything_is_built_or_sent() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    for flag in ["--accept-terms", "--staging", "--new-account", "--email me@example.org"] {
        let (code, out, err) = go(&env, &format!("deploy x.sdt --proxy web {flag}"));
        assert_eq!(code, 64, "{flag}: {err}");
        assert!(out.is_empty() && err.contains("goes with --acme"), "{flag}: {err}");
    }
    let (code, out, err) = go(&env, "deploy x.sdt --proxy web --acme");
    assert_eq!(code, 64);
    assert!(out.is_empty() && err.contains("add --accept-terms") && err.contains("No file was put on a server"), "{err}");
    let (code, out, err) = go(&env, "deploy x.sdt --root /var/lib/azproxy --acme --accept-terms");
    assert_eq!(code, 64);
    assert!(out.is_empty() && err.contains("--network NAME or --proxy NAME"), "{err}");
}

#[test]
fn the_help_of_deploy_names_the_certificate_flags_and_the_first_run_orders_the_certificate_with_the_deploy() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (code, text, _) = go(&env, "help deploy");
    assert_eq!(code, 0);
    for word in ["--acme", "--accept-terms", "--staging", "--new-account", "--email ADDRESS", "an address of one of the servers"] {
        assert!(text.contains(word), "{word}: {text}");
    }
    let (_, first, _) = go(&env, "help");
    assert!(first.contains("azproxy deploy my-site --site HOST --acme --accept-terms"), "{first}");
    assert!(!first.contains("azproxy cert HOST --acme"), "the order of the certificate is a part of the deploy now: {first}");
}

mod deploy_acme {
    use std::net::IpAddr;

    use super::*;
    use crate::{
        args,
        ca::HOST,
        home::ProxyRecord,
        sitelist::CertificateRound,
    };

    /// The look-up of these tests: the site `www.example.test` is at the address of the server, `away.example.test` is somewhere else.
    fn fake(host: &str) -> Vec<IpAddr> {
        match host {
            "www.example.test" => vec!["192.0.2.10".parse().unwrap()],
            "away.example.test" => vec!["198.51.100.7".parse().unwrap()],
            _ => Vec::new(),
        }
    }

    fn record(name: &str, login: &str) -> ProxyRecord {
        ProxyRecord { name: name.to_string(), login: login.to_string(), ssh_port: 22, key: "/k".into(), bind: "0.0.0.0".to_string(), port: 8080, bridge_public: vec![4; 32], link: crate::fixtures::link(4), version: "azproxy_0.1.0".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: crate::unit::Mode::System }
    }

    /// The deploy of version 7 of `host` to the proxy `web1` (installed on a login that is an address), with the flags `line`.
    struct Bed {
        _dir: TempDir,
        env: Env,
        home: Home,
        parsed: Parsed,
        host: String,
    }

    fn bed(host: &str, line: &str) -> Bed {
        let dir = TempDir::new("azproxy-cli");
        let mut env = env(&dir);
        env.resolve = Some(fake);
        let home = Home::new(env.home.clone().unwrap());
        home.save_record(&record("web1", "deploy@192.0.2.10")).unwrap();
        let parsed = args::parse(help::find("deploy").unwrap(), &words(line)).unwrap();
        Bed { _dir: dir, env, home, parsed, host: host.to_string() }
    }

    fn target(bed: &Bed, certificates: Option<CertificateRound>) -> Target {
        Target { host: bed.host.clone(), scoped: bed.parsed.clone(), binding: None, held: None, certificates, standing: folders::Staging::New, newcomer: false }
    }

    fn job<'a>(bed: &'a Bed, limits: &'a Limits) -> Job<'a> {
        Job { parsed: &bed.parsed, env: &bed.env, home: &bed.home, limits, file: Path::new("site.sdt"), version: 7, build: [0; 32], percent: None, first_staged: false, on_a_file: false, folder: None, setup: SetupOf::NoStep }
    }

    fn lacking() -> Option<CertificateRound> {
        Some(CertificateRound { words: None, lacking: vec!["web1".to_string()] })
    }

    fn texts(out: Vec<u8>, err: Vec<u8>) -> (String, String) {
        (String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
    }

    #[test]
    fn a_certificate_that_every_server_has_is_said_and_no_order_is_made() {
        let bed = bed(HOST, "--proxy web1 --acme --accept-terms");
        let (limits, mut out, mut err) = (Limits::default(), Vec::new(), Vec::new());
        let round = CertificateRound { words: Some("certificate 60 days".to_string()), lacking: Vec::new() };
        let status = order_certificate_with(&job(&bed, &limits), &target(&bed, Some(round)), &|_, _, _, _| panic!("a certificate is in place: no order is made"), &mut out, &mut err).unwrap();
        let (out, err) = texts(out, err);
        assert_eq!((status, out.as_str(), err.as_str()), (0, "www.example.test: a certificate is in place already (certificate 60 days)\n", ""));
    }

    #[test]
    fn a_name_that_points_nowhere_is_said_with_the_servers_and_the_line_to_run_again_and_no_order_is_made() {
        let bed = bed("away.example.test", "--proxy web1 --acme --accept-terms");
        let (limits, mut out, mut err) = (Limits::default(), Vec::new(), Vec::new());
        let status = order_certificate_with(&job(&bed, &limits), &target(&bed, lacking()), &|_, _, _, _| panic!("the name points nowhere: no order is made"), &mut out, &mut err).unwrap();
        let (out, err) = texts(out, err);
        assert_eq!(status, 1, "a certificate was asked for, and there is none");
        assert!(err.is_empty(), "{err}");
        assert!(out.starts_with("away.example.test: the certificate is not ordered yet. away.example.test is 198.51.100.7, and the servers are web1 192.0.2.10. Point the name at one of them"), "{out}");
        assert!(out.contains(", then run it again\n") && out.ends_with("Next: azproxy cert away.example.test --acme --proxy web1 --accept-terms\n"), "{out}");
        // Some servers have a certificate and web1 has none: the words name web1.
        let some = Some(CertificateRound { words: Some("certificate 60 days".to_string()), lacking: vec!["web1".to_string()] });
        let (mut out, mut err) = (Vec::new(), Vec::new());
        order_certificate_with(&job(&bed, &limits), &target(&bed, some), &|_, _, _, _| panic!("not pointing"), &mut out, &mut err).unwrap();
        assert!(String::from_utf8(out).unwrap().starts_with("away.example.test: web1 has no certificate while the others have one. away.example.test is 198.51.100.7"));
    }

    #[test]
    fn a_name_that_points_at_a_server_without_a_certificate_asks_the_flags_of_the_deploy_to_the_order() {
        let bed = bed(HOST, "--proxy web1 --acme --accept-terms --staging --email me@example.test");
        let (limits, mut out, mut err) = (Limits::default(), Vec::new(), Vec::new());
        let asked = std::cell::RefCell::new(Vec::new());
        let status = order_certificate_with(
            &job(&bed, &limits),
            &target(&bed, lacking()),
            &|scope, ask, _, _| {
                asked.borrow_mut().push(format!("{} {} {} {} {:?}", scope.name(), matches!(scope, acme_owner::Scope::Proxy(_)), ask.host, ask.staging, ask.email));
                Ok(0)
            },
            &mut out,
            &mut err,
        )
        .unwrap();
        assert_eq!(status, 0);
        assert_eq!(*asked.borrow(), ["web1 true www.example.test true Some(\"me@example.test\")"]);
        assert!(out.is_empty() && err.is_empty());
    }

    #[test]
    fn an_order_that_fails_says_the_version_is_on_the_servers_and_is_not_done() {
        let bed = bed(HOST, "--proxy web1 --acme --accept-terms");
        let limits = Limits::default();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let failing = |_: acme_owner::Scope<'_>, _: &acme_owner::Ask<'_>, _: &mut dyn Write, _: &mut dyn Write| Err(Failure::new(exit::REFUSED, "acme-not-ready", "cert: 1 of 1 server cannot answer the authority"));
        let status = order_certificate_with(&job(&bed, &limits), &target(&bed, lacking()), &failing, &mut out, &mut err).unwrap();
        let (out, err) = texts(out, err);
        assert_eq!(status, 1);
        assert_eq!(err, "azproxy: www.example.test: version 7 is on the servers and the certificate was not ordered: cert: 1 of 1 server cannot answer the authority\n");
        assert_eq!(out, "Next: azproxy cert www.example.test --acme --proxy web1 --accept-terms\n");
    }

    #[test]
    fn a_trouble_before_the_order_has_the_same_sentence_as_a_trouble_in_it() {
        for line in ["--proxy nope --acme --accept-terms", "--network gone --acme --accept-terms"] {
            let bed = bed(HOST, line);
            let limits = Limits::default();
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let status = order_certificate_with(&job(&bed, &limits), &target(&bed, lacking()), &|_, _, _, _| panic!("{line}: no order is made"), &mut out, &mut err).unwrap();
            let (out, err) = texts(out, err);
            assert_ne!(status, exit::OK, "{line}: {err}");
            assert!(err.starts_with("azproxy: www.example.test: version 7 is on the servers and the certificate was not ordered: "), "{line}: {err}");
            assert!(out.starts_with("Next: azproxy cert www.example.test --acme"), "{line}: {out}");
        }
    }

    /// The test bed of `acme_owner_test.rs`: a scripted ssh for the server and the authority of `ca_test.rs`.
    #[cfg(feature = "install")]
    #[test]
    fn the_order_of_a_deploy_runs_through_the_servers_and_the_authority_of_the_test_bed() {
        use std::sync::Arc;

        use azul_crypto::rng::testing::SeqRng;

        use crate::{
            ca::{ca, SharedCa, Zone, DIRECTORY},
            scripted::{output, Scripted},
        };

        const SHA: &str = "sha256 0123456789abcdef";
        let bed = bed(HOST, "--proxy web1 --acme --accept-terms");
        let (key, _) = acme::account_key(&bed.home, "web1", DIRECTORY, &mut SeqRng::counting(9, 4096), false).unwrap();
        let thumb = acme::thumbprint(&key);
        let facts = format!("AZ-ACME-THUMBPRINT={thumb}\nAZ-ACME-HTTPS=on\nAZ-ACME-REDIRECT=80\nAZ-ACME-DIRECTORY=ca.test\nAZ-ACME-PORT80=ours\n");
        let armed = format!("{facts}AZ-SITE=www.example.test\nAZ-STATE=armed\n");
        let went = format!("AZ-ACME-CERT=serving, 89 days left, {SHA}\nAZ-ACME-NOTE=89 days left, serving.\nAZ-ACME-OUTCOME=issued\nAZ-SITE=www.example.test\nAZ-STATE=changed\n");
        let ssh = Scripted::on("192.0.2.10", 22, 1).answering(vec![output(0, "AZ-SETTINGS-BEGIN\nAZ-SETTINGS-END\n", ""), output(0, &facts, ""), output(0, &armed, ""), output(0, &went, "")]);
        azworkspace_core::ssh::pin(&bed.home.known_hosts(), &ssh.key).unwrap();
        let zone: Zone = Arc::default();
        let authority = Arc::new(ca(&zone));
        let connect = move |_: &str| -> Result<Box<dyn azul_storage::Transport>, String> { Ok(Box::new(SharedCa(Arc::clone(&authority)))) };
        let (limits, mut out, mut err) = (Limits::default(), Vec::new(), Vec::new());
        let status = order_certificate_with(
            &job(&bed, &limits),
            &target(&bed, lacking()),
            &|scope, ask, out, err| {
                // The deploy asks the authority that its flags name; the test bed has one authority, which answers at its own directory.
                let own = acme_owner::Ask { directory: Some(DIRECTORY), ..ask.clone() };
                acme_owner::run_remote(&ssh, &bed.home, scope, &own, &connect, &mut SeqRng::counting(1, 4096), &|_| {}, out, err)
            },
            &mut out,
            &mut err,
        )
        .unwrap();
        let (out, err) = texts(out, err);
        assert_eq!(status, 0, "{err}");
        assert!(out.ends_with("Next: azproxy status --proxy web1\n"), "{out}");
        assert!(!err.contains("is on the servers"), "{err}");
        assert_eq!(ssh.scripts().len(), 4, "what the server has, the check, the settings and the order");
    }

    /// `azproxy network` with the words `line`, typed on the computer `home` of the owner of `servers`.
    #[cfg(feature = "install")]
    fn typed(servers: &crate::scripted::Servers, home: &Home, line: &str) -> (Result<i32, Failure>, String, String) {
        let dir = TempDir::new("azproxy-cli");
        let env = Env { home: Some(home.dir().to_path_buf()), resolve: Some(fake), ..env(&dir) };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let status = network_command_with(servers, &args::parse(help::find("network").unwrap(), &words(line)).unwrap(), &env, &mut out, &mut err);
        let (out, err) = texts(out, err);
        (status, out, err)
    }

    /// The serial and the names of the list of `main` that a computer of the owner has.
    #[cfg(feature = "install")]
    fn kept(home: &Home) -> Option<(u64, Vec<String>)> {
        crate::proxylist::saved(home, "main").unwrap().list().map(|list| crate::scripted::said(&list))
    }

    #[cfg(feature = "install")]
    fn listed(serial: u64, names: &[&str]) -> Option<(u64, Vec<String>)> {
        Some((serial, names.iter().map(ToString::to_string).collect()))
    }

    /// The time in the test bed of the commands.
    #[cfg(feature = "install")]
    const NOW: u64 = 1_800_000_000;

    /// A server that is taken out of a network by hand is out of the signed list too: without it the others go on giving it every version.
    #[cfg(feature = "install")]
    #[test]
    fn a_change_of_the_members_signs_a_list_and_gives_it_to_those_that_are_in() {
        let (servers, home) = crate::scripted::Servers::new(&["one", "two"], NOW);
        let run = |line: &str| typed(&servers, &home, line);
        assert_eq!(run("create main").0.unwrap(), 0);
        assert!(kept(&home).is_none() && servers.given().is_empty(), "an empty network has no list");
        assert_eq!(run("add main one").0.unwrap(), 0);
        assert_eq!((kept(&home), servers.given()), (listed(1, &["one"]), vec!["one".to_string()]));
        assert_eq!(run("add main one").0.unwrap(), 0);
        assert_eq!((kept(&home), servers.given()), (listed(1, &["one"]), Vec::new()), "a member that is one already signs nothing");
        // two joins and cannot be reached, so it hears of the list from one.
        servers.silence("two", true);
        let (status, out, err) = run("add main two");
        assert_eq!((status.unwrap(), kept(&home)), (exit::TRY_LATER, listed(2, &["one", "two"])), "{out}{err}");
        assert!(out.contains("proxy list of main: serial 2, 2 servers; given to one; two did not take it"), "{out}");
        let (status, out, err) = run("remove main two");
        assert_eq!((status.unwrap(), kept(&home)), (0, listed(3, &["one"])), "{out}{err}");
        assert!(out.contains("proxy list of main: serial 3, 1 server; given to one") && out.contains("two was not told that it is out"), "{out}");
        assert_eq!(servers.held("one"), listed(3, &["one"]), "the server that stays gets the list without the one that left");
    }

    /// The owner takes a server out while no server can be reached. The list is signed and lies on this computer only: the command must not
    /// say that the others hand it on, and must give it when it is typed again.
    #[cfg(feature = "install")]
    #[test]
    fn a_list_that_no_server_took_is_given_again_and_the_command_does_not_say_that_all_is_well() {
        let (servers, home) = crate::scripted::Servers::new(&["one", "two"], NOW);
        let run = |line: &str| typed(&servers, &home, line);
        // Without a control key nothing is signed, and none is made: no server would trust it.
        let (key, away) = (home.control_key_file(), home.dir().join("away"));
        std::fs::rename(&key, &away).unwrap();
        let (status, _, err) = run("create main one");
        assert!(status.is_err() && !key.exists() && servers.given().is_empty(), "{err}");
        assert!(err.contains("Next: azproxy network add main one"), "{err}");
        std::fs::rename(&away, &key).unwrap();
        assert_eq!(run("add main one").0.unwrap(), 0, "what could not be signed is made up for");
        servers.silence("two", true);
        assert_eq!(run("add main two").0.unwrap(), exit::TRY_LATER, "two is not reached, one has the list");
        assert_eq!(crate::proxylist::undelivered(&home, "main"), ["two"]);
        // two may know no server that is still in, so the list is given to it again until it has it.
        let (status, _, err) = run("add main two");
        assert_eq!(status.unwrap(), exit::TRY_LATER);
        assert!(err.contains("the new list of main is not on two") && err.contains("Next: azproxy network add main two"), "{err}");
        assert_eq!(kept(&home), listed(2, &["one", "two"]), "the same list is given again, and the number stays");
        // Now one does not answer either: nobody would take a list, and nobody says whether another computer signed one.
        servers.silence("one", true);
        servers.given();
        for line in ["remove main two", "remove main two", "add main one"] {
            let failure = run(line).0.unwrap_err();
            assert_eq!((failure.code.as_str(), failure.exit), ("nobody-says", exit::TRY_LATER), "{line}: not 0 while nobody has it");
            assert!(failure.message.contains("so no server list was signed. Next: the same command again"), "{}", failure.message);
        }
        assert_eq!((kept(&home), servers.given()), (listed(2, &["one", "two"]), Vec::new()));
        servers.silence("one", false);
        let (status, _, err) = run("add main one");
        assert_eq!(status.unwrap(), 0);
        assert!(err.contains("two was taken out of main before"), "{err}");
        assert_eq!((servers.held("one"), servers.held("two")), (listed(3, &["one"]), None));
        servers.given();
        assert_eq!((run("add main one").0.unwrap(), servers.given()), (0, Vec::new()), "delivered: nothing more to give");
        // A server that was installed anew under its name has another key: the list with the old one lets the old one in.
        home.save_record(&ProxyRecord { bridge_public: vec![6; 32], link: crate::fixtures::link(6), ..servers.record("one") }).unwrap();
        assert_eq!((run("add main one").0.unwrap(), servers.given()), (0, vec!["one".to_string()]));
    }

    /// A list is the whole network. A computer that knows a part of the servers must not sign the others out.
    #[cfg(feature = "install")]
    #[test]
    fn a_second_computer_keeps_the_servers_that_it_does_not_know_and_both_changes_hold() {
        let (servers, first) = crate::scripted::Servers::new(&["one", "three", "two"], NOW);
        let place = crate::position::Position { lat: 48_137_000, lon: 11_575_000, label: None };
        first.save_place("one", &place).unwrap();
        assert_eq!(typed(&servers, &first, "create main one two").0.unwrap(), 0);
        let second = servers.computer("second", &first, &["one", "three"]);
        // It has no such network yet: one says what is in it.
        let (status, out, err) = typed(&servers, &second, "add main three");
        assert_eq!(status.unwrap(), 0, "{out}{err}");
        assert!(out.contains("one holds a newer server list than this computer had") && out.contains("New here: one, two.") && out.contains("without a login here or with another key: two."), "{out}");
        assert!(out.contains("given to one, three; two without a login on this computer: from the other servers"), "{out}");
        assert_eq!((kept(&second), servers.held("one"), servers.held("three")), (listed(2, &["one", "three", "two"]), listed(2, &["one", "three", "two"]), listed(2, &["one", "three", "two"])));
        // An install there changes nothing about two.
        let again = |home: &Home| crate::proxylist::renew(&servers, home, "main", "one", fake, NOW, &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new());
        assert!(matches!(again(&second), Renewed::Same));
        second.save_record(&ProxyRecord { peer_port: Some(8080), ..servers.record("one") }).unwrap();
        assert!(matches!(again(&second), Renewed::Signed(done) if done.list.serial == 3 && done.list.members.len() == 3 && done.others == ["two"]));
        // The first computer has the list of before; it goes on from the newest one.
        let (status, out, err) = typed(&servers, &first, "remove main two");
        assert_eq!(status.unwrap(), 0, "{out}{err}");
        assert!(out.contains("New here: three."), "{out}");
        for name in ["one", "three", "two"] {
            assert_eq!(servers.held(name), listed(4, &["one", "three"]), "{name}");
        }
        // It knew one under another port, and this command was not about one. The second computer does not know its place, and left it as it was.
        let one = crate::proxylist::saved(&first, "main").unwrap().list().unwrap().members[0].clone();
        assert_eq!((one.port, one.place), (Some(8080), Some(place)));
        // Back on the second one: two is out here as well, and does not come back.
        let (status, out, err) = typed(&servers, &second, "add main one");
        assert_eq!(status.unwrap(), 0, "{out}{err}");
        assert_eq!(servers.held("three").unwrap().1, ["one", "three"]);
        assert_eq!(second.network("main").unwrap().members, ["one", "three"]);
    }

    /// Two people put servers into one network, each from a computer of their own, and both call one `two`. The second machine must not take the place of
    /// the first: the others would send no visitor and no version to that one any more, and nobody would have said so.
    #[cfg(feature = "install")]
    #[test]
    fn a_machine_does_not_take_the_place_of_another_one_that_has_its_name_in_the_network() {
        let (servers, first) = crate::scripted::Servers::new(&["one", "three", "two"], NOW);
        assert_eq!(typed(&servers, &first, "create main one two").0.unwrap(), 0);
        // The new machine is the one at the address of three, and it is called two here.
        let second = servers.computer("second", &first, &["one", "three"]);
        second.save_record(&ProxyRecord { name: "two".to_string(), ..servers.record("three") }).unwrap();
        servers.given();
        // The same command again is refused again.
        for _ in 0..2 {
            let (status, out, _) = typed(&servers, &second, "add main two");
            let failure = status.unwrap_err();
            assert_eq!((failure.code.as_str(), failure.exit), ("name-taken", exit::REFUSED), "{out}{}", failure.message);
            assert!(failure.message.contains("azproxy network remove main two"), "{}", failure.message);
            assert_eq!((servers.held("one"), servers.given()), (listed(1, &["one", "two"]), Vec::new()));
        }
        // The person says that the other one is gone: now the name is free.
        assert_eq!(typed(&servers, &second, "remove main two").0.unwrap(), 0);
        assert_eq!(servers.held("one"), listed(2, &["one"]));
        let (status, out, err) = typed(&servers, &second, "add main two");
        assert_eq!((status.unwrap(), servers.held("one")), (0, listed(3, &["one", "two"])), "{out}{err}");
    }

    #[cfg(feature = "install")]
    #[test]
    fn a_server_without_a_login_here_is_taken_out_by_its_name() {
        let (servers, first) = crate::scripted::Servers::new(&["one", "two"], NOW);
        assert_eq!(typed(&servers, &first, "create main one two").0.unwrap(), 0);
        let second = servers.computer("second", &first, &["one"]);
        // The network is there already, and this says so: nothing is signed.
        let (status, out, _) = typed(&servers, &second, "create main one");
        assert_eq!((status.unwrap_err().code.as_str(), servers.held("one")), ("network-exists", listed(1, &["one", "two"])), "{out}");
        assert_eq!(typed(&servers, &second, "remove main nobody").0.unwrap_err().code, "not-a-member");
        let (status, out, err) = typed(&servers, &second, "remove main two");
        assert_eq!((status.unwrap(), servers.held("one")), (0, listed(2, &["one"])), "{out}{err}");
        assert!(out.contains("two was not told that it is out"), "{out}");
    }

    /// A computer whose copy of the list is damaged or gone, while the servers that it knows are off: it cannot know who else is in the network.
    #[cfg(feature = "install")]
    #[test]
    fn a_damaged_or_missing_list_here_signs_nobody_out_while_no_server_answers() {
        for is_there in [true, false] {
            let (servers, first) = crate::scripted::Servers::new(&["four", "one", "two"], NOW);
            assert_eq!(typed(&servers, &first, "create main four one two").0.unwrap(), 0);
            let second = servers.computer("second", &first, &["one", "two"]);
            assert_eq!(typed(&servers, &second, "add main one").0.unwrap(), 0);
            let path = second.dir().join("lists/main.txt");
            if is_there {
                std::fs::write(&path, "torn").unwrap();
            } else {
                std::fs::remove_file(&path).unwrap();
            }
            servers.given();
            servers.silence("one", true);
            servers.silence("two", true);
            for line in ["add main one", "remove main two", "remove main two"] {
                let failure = typed(&servers, &second, line).0.unwrap_err();
                assert_eq!((failure.code.as_str(), failure.exit, failure.message.contains("on this computer is damaged")), ("nobody-says", exit::TRY_LATER, is_there), "{line}: {}", failure.message);
            }
            assert_eq!((servers.given(), kept(&second)), (Vec::new(), None));
            // One is back and says who is in it. four, which this computer does not know, stays, and two is out: a person said so.
            servers.silence("one", false);
            let (status, out, err) = typed(&servers, &second, "add main one");
            assert_eq!((status.unwrap(), servers.held("one")), (0, listed(2, &["four", "one"])), "{out}{err}");
            assert_eq!(servers.held("four"), listed(1, &["four", "one", "two"]), "it takes the new one from one at its next look");
        }
    }

    /// The command to type next names a server that it can be typed with.
    #[cfg(feature = "install")]
    #[test]
    fn the_server_to_type_next_is_one_that_this_computer_has_a_login_for() {
        let (servers, first) = crate::scripted::Servers::new(&["four", "one"], NOW);
        let second = servers.computer("second", &first, &["one"]);
        let missing = ["four".to_string(), "one".to_string()];
        assert_eq!(to_give_the_list(&second, "main", "four", &missing), "azproxy network add main one   (until this command ends with 0)");
        assert_eq!(to_give_the_list(&second, "main", "four", &missing[..1]), "azproxy install USER@SERVER --name four --network main");
    }

    /// The last server that this computer has a login for is taken out: none of those that stay hears of it from here.
    #[cfg(feature = "install")]
    #[test]
    fn a_removal_that_no_server_that_stays_heard_of_is_no_success() {
        let (servers, first) = crate::scripted::Servers::new(&["four", "one", "two"], NOW);
        assert_eq!(typed(&servers, &first, "create main four one two").0.unwrap(), 0);
        let second = servers.computer("second", &first, &["two"]);
        assert_eq!(typed(&servers, &second, "add main two").0.unwrap(), 0);
        let (_, shown, _) = typed(&servers, &second, "show main");
        assert!(shown.contains("proxies 3 of at most 15\n") && shown.contains("  one              no login on this computer: azproxy install USER@SERVER --name one --network main\n"), "{shown}");
        let (status, out, err) = typed(&servers, &second, "remove main two");
        assert_eq!(status.unwrap(), exit::TRY_LATER, "{out}{err}");
        let (_, shown, _) = typed(&servers, &second, "show main");
        assert!(shown.contains("proxies 2 of at most 15\n") && !shown.contains("  two "), "{shown}");
        assert!(out.contains("four did not take it (this computer has no login for it)") && out.contains("no server has this list"), "{out}");
        assert!(err.contains("has no login for the servers that stay in main") && err.contains("--name four --network main"), "{err}");
        assert_eq!(crate::proxylist::undelivered(&second, "main"), ["four", "one"]);
        servers.tell(&second, &["one"]);
        assert_eq!(typed(&servers, &second, "add main one").0.unwrap(), 0);
        assert_eq!(servers.held("one"), listed(2, &["four", "one"]));
    }

    /// A computer that is behind is offline while a person takes a server out there, and types what the command says until it ends with 0.
    #[cfg(feature = "install")]
    #[test]
    fn a_removal_on_a_computer_that_is_behind_and_offline_holds_when_the_servers_answer_again() {
        let (servers, first) = crate::scripted::Servers::new(&["four", "one", "three", "two"], NOW);
        let silence = |is_silent: bool| ["four", "one", "three", "two"].iter().for_each(|name| servers.silence(name, is_silent));
        assert_eq!(typed(&servers, &first, "create main one three two").0.unwrap(), 0);
        let second = servers.computer("second", &first, &["one", "three", "two"]);
        assert_eq!(typed(&servers, &second, "add main one").0.unwrap(), 0);
        // The first computer goes on: the servers are two lists further, with the same names.
        assert_eq!(typed(&servers, &first, "add main four").0.unwrap(), 0);
        assert_eq!(typed(&servers, &first, "remove main four").0.unwrap(), 0);
        silence(true);
        for line in ["remove main three", "add main one", "add main one"] {
            assert_eq!(typed(&servers, &second, line).0.unwrap_err().code, "nobody-says", "{line}");
        }
        assert_eq!(kept(&second), listed(1, &["one", "three", "two"]), "the number does not go up while nobody answers");
        silence(false);
        let (status, out, err) = typed(&servers, &second, "add main one");
        assert_eq!((status.unwrap(), servers.held("one"), servers.held("two")), (0, listed(4, &["one", "two"]), listed(4, &["one", "two"])), "{out}{err}");
        assert!(!out.contains("New here"), "{out}");
    }

    /// The same, when the servers changed in the meantime: one was put in elsewhere, and one was taken out.
    #[cfg(feature = "install")]
    #[test]
    fn a_command_that_is_typed_again_and_again_offline_does_not_beat_the_list_of_the_servers() {
        let (servers, first) = crate::scripted::Servers::new(&["five", "four", "one", "three", "two"], NOW);
        let silence = |is_silent: bool| ["five", "four", "one", "three", "two"].iter().for_each(|name| servers.silence(name, is_silent));
        assert_eq!(typed(&servers, &first, "create main one three two").0.unwrap(), 0);
        let second = servers.computer("second", &first, &["five", "one", "three", "two"]);
        assert_eq!(typed(&servers, &second, "add main one").0.unwrap(), 0);
        assert_eq!(typed(&servers, &first, "remove main three").0.unwrap(), 0);
        assert_eq!(typed(&servers, &first, "add main four").0.unwrap(), 0);
        silence(true);
        for _ in 0..4 {
            assert_eq!(typed(&servers, &second, "remove main two").0.unwrap_err().code, "nobody-says");
        }
        // A server that joins answers, and the ones that are in do not: the list is signed once, however often it is given.
        servers.silence("five", false);
        for _ in 0..4 {
            assert_eq!(typed(&servers, &second, "add main five").0.unwrap(), exit::TRY_LATER);
        }
        assert_eq!(kept(&second), listed(2, &["five", "one", "three"]));
        silence(false);
        let (status, out, err) = typed(&servers, &second, "add main five");
        assert_eq!(status.unwrap(), 0, "{out}{err}");
        assert_eq!((servers.held("one"), servers.held("five")), (listed(4, &["five", "four", "one"]), listed(4, &["five", "four", "one"])), "{out}{err}");
    }

    /// One server takes the list without the server that a person took out, and a silent one holds a newer list that still names it.
    #[cfg(feature = "install")]
    #[test]
    fn a_removal_is_noted_until_every_server_has_a_list_without_the_server() {
        let (servers, first) = crate::scripted::Servers::new(&["four", "one", "three", "two"], NOW);
        assert_eq!(typed(&servers, &first, "create main one three two").0.unwrap(), 0);
        let second = servers.computer("second", &first, &["one", "three", "two"]);
        assert_eq!(typed(&servers, &second, "add main one").0.unwrap(), 0);
        servers.silence("one", true);
        assert_eq!(typed(&servers, &first, "add main four").0.unwrap(), exit::TRY_LATER);
        assert_eq!(typed(&servers, &first, "remove main four").0.unwrap(), exit::TRY_LATER);
        servers.silence("one", false);
        servers.silence("two", true);
        servers.silence("three", true);
        assert_eq!(typed(&servers, &second, "remove main three").0.unwrap(), exit::TRY_LATER);
        assert_eq!((servers.held("one"), servers.held("two")), (listed(2, &["one", "two"]), listed(3, &["one", "three", "two"])));
        servers.silence("two", false);
        servers.silence("three", false);
        let (status, out, err) = typed(&servers, &second, "add main two");
        assert_eq!((status.unwrap(), servers.held("one"), servers.held("two")), (0, listed(4, &["one", "two"]), listed(4, &["one", "two"])), "{out}{err}");
        assert!(!crate::proxylist::is_leaving(&second, "main", "three"), "every server has it");
    }

    /// A person takes a server out, and the list cannot be signed. What was decided holds for the next list, also when that is about another server.
    #[cfg(feature = "install")]
    #[test]
    fn a_signing_that_fails_loses_no_removal() {
        let (servers, home) = crate::scripted::Servers::new(&["one", "three", "two"], NOW);
        let run = |line: &str| typed(&servers, &home, line);
        assert_eq!(run("create main one three two").0.unwrap(), 0);
        let (key, away) = (home.control_key_file(), home.dir().join("away"));
        let without_key = |line: &str| {
            std::fs::rename(&key, &away).unwrap();
            let done = run(line);
            std::fs::rename(&away, &key).unwrap();
            assert!(done.0.is_err(), "{}{}", done.1, done.2);
        };
        without_key("remove main three");
        assert_eq!(servers.held("three"), listed(1, &["one", "three", "two"]));
        let (status, out, err) = run("add main one");
        assert_eq!((status.unwrap(), servers.held("two")), (0, listed(2, &["one", "two"])), "{out}{err}");
        assert!(err.contains("three was taken out of main before") && err.contains("azproxy network add main three"), "{err}");
        let (status, _, err) = run("add main three");
        assert_eq!((status.unwrap(), servers.held("two")), (0, listed(3, &["one", "three", "two"])));
        assert!(!err.contains("before"), "a list was signed since: {err}");
        // The later word counts.
        without_key("remove main three");
        assert_eq!(run("add main three").0.unwrap(), 0);
        assert_eq!(servers.held("two").unwrap().1, ["one", "three", "two"]);
        // Another computer signs a list with it in the meantime.
        without_key("remove main three");
        let second = servers.computer("second", &home, &["one", "two"]);
        second.save_record(&ProxyRecord { peer_port: Some(8080), ..servers.record("one") }).unwrap();
        assert_eq!(typed(&servers, &second, "add main one").0.unwrap(), 0);
        assert_eq!(run("add main one").0.unwrap(), 0);
        assert_eq!(servers.held("two").unwrap().1, ["one", "two"]);
    }

    /// Two computers signed at the same time, and the lists name the same servers: half of the servers know one of them by an old port, or by an old key.
    #[cfg(feature = "install")]
    #[test]
    fn two_lists_with_one_number_and_the_same_names_are_no_agreement() {
        let (servers, first) = crate::scripted::Servers::new(&["one", "two"], NOW);
        assert_eq!(typed(&servers, &first, "create main one two").0.unwrap(), 0);
        let second = servers.computer("second", &first, &["one", "two"]);
        assert_eq!(typed(&servers, &second, "add main one").0.unwrap(), 0);
        let at = |home: &Home, name: &str, port: u16, silent: &str| {
            servers.silence(silent, true);
            home.save_record(&ProxyRecord { peer_port: Some(port), ..servers.record(name) }).unwrap();
            assert_eq!(typed(&servers, home, &format!("add main {name}")).0.unwrap(), exit::TRY_LATER);
            servers.silence(silent, false);
        };
        at(&first, "one", 8080, "two");
        at(&second, "two", 9090, "one");
        assert_eq!((servers.held("one").unwrap().0, servers.held("two").unwrap().0), (2, 2));
        // A third computer that sees both.
        let third = servers.computer("third", &first, &["one", "two"]);
        third.save_record(&first.record("one").unwrap()).unwrap();
        third.save_record(&second.record("two").unwrap()).unwrap();
        servers.given();
        let (status, out, err) = typed(&servers, &third, "add main one");
        assert_eq!((status.unwrap(), servers.given()), (0, vec!["one".to_string(), "two".to_string()]), "{out}{err}");
        assert_eq!((servers.held("one"), servers.held("two")), (listed(3, &["one", "two"]), listed(3, &["one", "two"])));
        assert_eq!((typed(&servers, &third, "add main one").0.unwrap(), servers.given()), (0, Vec::new()), "they agree now");
    }

    /// A backup of the owner's computer from before a server was taken out names that server as one of the network.
    #[cfg(feature = "install")]
    #[test]
    fn an_old_backup_does_not_bring_a_removed_server_back() {
        let (servers, first) = crate::scripted::Servers::new(&["one", "three", "two"], NOW);
        assert_eq!(typed(&servers, &first, "create main one three two").0.unwrap(), 0);
        let backup = servers.computer("backup", &first, &["one", "three", "two"]);
        backup.save_network(&first.network("main").unwrap()).unwrap();
        std::fs::create_dir_all(backup.dir().join("lists")).unwrap();
        std::fs::copy(first.dir().join("lists/main.txt"), backup.dir().join("lists/main.txt")).unwrap();
        assert_eq!(typed(&servers, &first, "remove main three").0.unwrap(), 0);
        servers.given();
        let (status, out, err) = typed(&servers, &backup, "add main two");
        assert_eq!((status.unwrap(), servers.given()), (0, Vec::new()), "{out}{err}");
        assert!(out.contains("No longer in it: three."), "{out}");
        assert_eq!((kept(&backup), backup.network("main").unwrap().members), (listed(2, &["one", "two"]), vec!["one".to_string(), "two".to_string()]));
        assert!(matches!(crate::proxylist::renew(&servers, &backup, "main", "two", fake, NOW, &mut azul_crypto::rng::OsRng, &mut Vec::new(), &mut Vec::new()), Renewed::Same));
        // Only the word of the owner brings it back.
        assert_eq!(typed(&servers, &backup, "add main three").0.unwrap(), 0);
        assert_eq!(servers.held("one"), listed(3, &["one", "three", "two"]));
    }

    #[cfg(feature = "install")]
    #[test]
    fn a_server_that_does_not_answer_stops_no_change_and_gets_the_list_when_it_is_back() {
        let (servers, home) = crate::scripted::Servers::new(&["one", "three", "two"], NOW);
        assert_eq!(typed(&servers, &home, "create main one two").0.unwrap(), 0);
        servers.silence("two", true);
        let (status, out, err) = typed(&servers, &home, "add main three");
        assert_eq!(status.unwrap(), exit::TRY_LATER, "{out}{err}");
        assert!(err.contains("two did not say which server list of main it holds") && err.contains("it gets the new list from the others when it is back"), "{err}");
        assert_eq!((servers.held("one"), servers.held("two")), (listed(2, &["one", "three", "two"]), listed(1, &["one", "two"])));
        servers.silence("two", false);
        assert_eq!(typed(&servers, &home, "add main three").0.unwrap(), 0);
        assert_eq!(servers.held("two"), listed(2, &["one", "three", "two"]));
    }

    /// Two computers changed the network while each saw another server. A server that only one of the two lists names is not let in by the next one:
    /// nobody can say whether the other computer took it out.
    #[cfg(feature = "install")]
    #[test]
    fn of_two_lists_with_one_number_the_next_one_has_only_the_servers_of_both() {
        let (servers, first) = crate::scripted::Servers::new(&["four", "one", "three", "two"], NOW);
        assert_eq!(typed(&servers, &first, "create main one three two").0.unwrap(), 0);
        let second = servers.computer("second", &first, &["four", "one", "three", "two"]);
        servers.silence("three", true);
        servers.silence("two", true);
        assert_eq!(typed(&servers, &first, "remove main three").0.unwrap(), exit::TRY_LATER);
        servers.silence("three", false);
        servers.silence("two", false);
        servers.silence("one", true);
        second.save_network(&azlin_sdt::network::Network { name: "main".to_string(), epoch: 1, members: vec!["two".to_string()] }).unwrap();
        assert_eq!(typed(&servers, &second, "add main four").0.unwrap(), exit::TRY_LATER);
        servers.silence("one", false);
        assert_eq!((servers.held("one"), servers.held("two")), (listed(2, &["one", "two"]), listed(2, &["four", "one", "three", "two"])));
        let (status, out, err) = typed(&servers, &first, "add main one");
        assert_eq!(status.unwrap(), 0, "{out}{err}");
        assert!(err.contains("only one of them names four, three") && err.contains("azproxy network add main four three"), "{err}");
        assert_eq!((servers.held("one"), servers.held("two")), (listed(3, &["one", "two"]), listed(3, &["one", "two"])));
        assert_eq!(typed(&servers, &second, "add main four").0.unwrap(), 0, "the word of the owner puts it in");
        assert_eq!(servers.held("one"), listed(4, &["four", "one", "two"]));
    }

    #[test]
    fn a_certificate_on_a_share_or_a_link_is_refused_with_the_command_that_orders_it() {
        let dir = TempDir::new("azproxy-cli");
        let env = env(&dir);
        for line in ["deploy --percent 25 --proxy web --acme --accept-terms", "deploy --proxy web --acme --accept-terms", "deploy https://pages.example.org/site.sdt --proxy web --acme --accept-terms"] {
            let (code, out, err) = go(&env, line);
            assert_eq!(code, 64, "{line}: {err}");
            assert!(out.is_empty() && err.contains("--acme goes with a folder or a .sdt file") && err.contains("azproxy cert HOST --acme --accept-terms --network NAME"), "{line}: {err}");
        }
        for line in ["deploy --percent 25 --proxy web --accept-terms", "deploy https://pages.example.org/site.sdt --proxy web --staging", "deploy --proxy web --email me@example.test"] {
            let (code, out, err) = go(&env, line);
            assert_eq!(code, 64, "{line}: {err}");
            assert!(out.is_empty() && err.contains("goes with --acme"), "{line}: {err}");
        }
        let (code, _, err) = go(&env, "deploy --percent 25 --proxy web --acme");
        assert_eq!(code, 64);
        assert!(err.contains("add --accept-terms"), "the flags of the certificate are read first: {err}");
    }
}

#[cfg(feature = "install")]
#[test]
fn the_dns_token_comes_on_the_standard_input_and_is_checked_before_anything_is_done() {
    fn token_in(_cap: usize) -> std::io::Result<Vec<u8>> {
        Ok(b"tok-very-secret\n".to_vec())
    }
    let dir = TempDir::new("azproxy-cli");
    let plain = env(&dir);
    let (code, _, err) = go(&plain, "install --ssh root@203.0.113.7 --network main --token tok-very-secret");
    assert_eq!(code, 64);
    assert!(err.contains("--token takes - only") && !err.contains("tok-very"), "{err}");
    let (code, _, err) = go(&plain, "install --ssh root@203.0.113.7 --network main --token -");
    assert_eq!(code, 64, "{err}");
    let with = Env { stdin: Some(Input::new(token_in)), ..plain.clone() };
    let (code, _, err) = go(&with, "install --ssh root@203.0.113.7 --token -");
    assert_eq!(code, 64);
    assert!(err.contains("the network main has no DNS name yet: give it once with --dns NAME"), "the first server makes the network: {err}");
    let (code, _, err) = go(&with, "install --ssh root@203.0.113.7 --network main --token -");
    assert_eq!(code, 64);
    assert!(err.contains("has no DNS name yet"), "{err}");
    // A program that calls run itself (AzWorkspace) hands over the token it holds in memory: no file, no argument, no variable.
    let held = b"tok-in-memory\n".to_vec();
    let memory = Env { stdin: Some(Input::new(move |cap| Ok(held.iter().copied().take(cap).collect()))), ..plain.clone() };
    let (code, _, err) = go(&memory, "install --ssh root@203.0.113.7 --network main --token -");
    assert_eq!(code, 64);
    assert!(err.contains("has no DNS name yet") && !err.contains("tok-in-memory"), "{err}");
    let (code, _, err) = go(&with, "remove web --token -");
    assert_eq!(code, 64);
    assert!(err.contains("give --yes") && !err.contains("tok-very"), "{err}");
}

/// A stand-in `ssh` that knows the exchanges `known`, writes the arguments it got to `args.txt` and the exchange it "used" into the log
/// that `-E` names.
#[cfg(all(unix, feature = "install"))]
fn fake_ssh(dir: &TempDir, known: &[&str], used: &str) -> azworkspace_core::ssh::OpenSsh {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.path().join("ssh");
    let listing: String = known.iter().map(|name| format!("echo {name}\n")).collect();
    let body = format!(
        "#!/bin/sh\nif [ \"$1\" = \"-Q\" ]; then\n{listing}exit 0\nfi\necho \"$@\" > '{args}'\nLOG=''\nwhile [ $# -gt 0 ]; do if [ \"$1\" = \"-E\" ]; then LOG=\"$2\"; fi; shift; done\n[ -n \"$LOG\" ] && echo 'debug1: kex: algorithm: {used}' > \"$LOG\"\ncat >/dev/null\necho ok\n",
        args = dir.path().join("args.txt").display()
    );
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    azworkspace_core::ssh::OpenSsh { ssh: path.display().to_string(), ..azworkspace_core::ssh::OpenSsh::default() }
}

#[cfg(all(unix, feature = "install"))]
fn ssh_target(dir: &TempDir) -> azworkspace_core::ssh::Target {
    std::fs::create_dir_all(dir.path().join("home")).unwrap();
    azworkspace_core::ssh::Target { host: "box.example".to_string(), port: 22, user: "root".to_string(), key_path: dir.path().join("id"), known_hosts: dir.path().join("home").join("known_hosts") }
}

#[cfg(all(unix, feature = "install"))]
#[test]
fn ssh_offers_the_post_quantum_exchanges_only_and_a_server_without_them_is_refused() {
    use azworkspace_core::ssh::SshTransport as _;
    let dir = TempDir::new("azproxy-kex-strict");
    let ssh = CliSsh { ssh: fake_ssh(&dir, &["curve25519-sha256", "sntrup761x25519-sha512", "mlkem768x25519-sha256"], "mlkem768x25519-sha256"), ..CliSsh::default() };
    let output = ssh.run(&ssh_target(&dir), "true\n", std::time::Duration::from_secs(10)).unwrap();
    assert_eq!(output.kex.as_deref(), Some("mlkem768x25519-sha256"));
    let args = std::fs::read_to_string(dir.path().join("args.txt")).unwrap();
    assert!(args.contains("KexAlgorithms=mlkem768x25519-sha256,sntrup761x25519-sha512 "), "{args}");
    assert!(ssh.said.lock().unwrap().is_empty());
    // an ssh that knows no post-quantum exchange starts no connection without the flag
    let old = CliSsh { ssh: fake_ssh(&dir, &["curve25519-sha256"], "curve25519-sha256"), ..CliSsh::default() };
    std::fs::remove_file(dir.path().join("args.txt")).unwrap();
    let error = old.run(&ssh_target(&dir), "true\n", std::time::Duration::from_secs(10)).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-local-no-pq-kex");
    assert!(!dir.path().join("args.txt").exists(), "ssh was started");
}

#[cfg(all(unix, feature = "install"))]
#[test]
fn the_flag_lets_ssh_fall_back_to_a_classical_exchange_and_says_so_once_for_each_server() {
    use azworkspace_core::ssh::SshTransport as _;
    let dir = TempDir::new("azproxy-kex-classical");
    let env = Env { allow_classical_kex: true, ..env(&dir) };
    let ssh = CliSsh { ssh: fake_ssh(&dir, &["curve25519-sha256", "sntrup761x25519-sha512@openssh.com"], "curve25519-sha256"), ..CliSsh::of(&env) };
    let target = ssh_target(&dir);
    for _ in 0..2 {
        let output = ssh.run(&target, "true\n", std::time::Duration::from_secs(10)).unwrap();
        assert_eq!(output.kex.as_deref(), Some("curve25519-sha256"));
    }
    let args = std::fs::read_to_string(dir.path().join("args.txt")).unwrap();
    assert!(args.contains("KexAlgorithms=^sntrup761x25519-sha512@openssh.com "), "the post-quantum exchange comes first: {args}");
    assert_eq!(*ssh.said.lock().unwrap(), vec!["box.example".to_string()], "one line for the server, not one for each command");
}

#[test]
fn the_flag_of_the_key_exchange_is_taken_by_every_verb_wherever_it_stands() {
    let dir = TempDir::new("azproxy-kex-flag");
    let env = env(&dir);
    let (plain, _, _) = go(&env, "list");
    let (code, out, err) = go(&env, "list --allow-classical-kex");
    assert_eq!(code, plain, "{err}");
    assert!(!err.contains("unknown flag"), "{err}");
    assert_eq!(out, go(&env, "list").1);
    assert_eq!(go(&env, "--allow-classical-kex list").0, plain);
    assert!(help::all().contains("--allow-classical-kex"));
}

#[cfg(feature = "install")]
#[test]
fn check_names_the_site_it_needs_and_the_network_it_cannot_guess() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(run(&words("check"), &env, &mut out, &mut err), 64);
    assert!(String::from_utf8_lossy(&err).contains("azproxy check --site HOST"), "{}", String::from_utf8_lossy(&err));
    let mut err = Vec::new();
    assert_eq!(run(&words("check --site pages.test"), &env, &mut out, &mut err), 64);
    assert!(String::from_utf8_lossy(&err).contains("there is no server yet"), "{}", String::from_utf8_lossy(&err));
}

/// A server that was off when the owner took a site from the network shows it still: the next install must not sign it back.
#[cfg(feature = "install")]
#[test]
fn a_site_that_was_taken_from_the_network_is_not_brought_to_a_new_server() {
    use crate::{netsite::NetworkSite, sitelist::{Listing, ProxySites, SiteInfo}};

    let dir = TempDir::new("azproxy-cli");
    let home = Home::new(dir.path().join("home"));
    let shown = |host: &str| SiteInfo::from_json(&serde_json::json!({"host": host, "mode": "auto", "live": {"version": 1, "root": "00"}, "staged": [], "previews": {"count": 0, "open": 0, "last_end": 0}, "bytes": 0, "changed": 0})).unwrap();
    let hosts = ["both.test", "gone.test", "here.test", "never.test", "torn.test"];
    let server = |name: &str, sites: Vec<SiteInfo>| ProxySites { proxy: name.to_string(), address: String::new(), sites: Ok(sites), memory: None, peers: None, disk: None };
    for network in ["main", "other"] {
        home.save_network(&azlin_sdt::network::Network { name: network.to_string(), epoch: 1, members: vec!["fra1".to_string()] }).unwrap();
    }
    for (network, host, gone) in [("main", "gone.test", true), ("main", "both.test", true), ("other", "both.test", false), ("main", "here.test", false)] {
        let text = NetworkSite { network: network.to_string(), host: host.to_string(), publisher: [3; 32], mode: crate::plan::Mode::Auto, closed: false, approval: None, gone, issued: 1_800_000_000 };
        crate::netsite::note(&home, &text).unwrap();
    }
    let torn = home.dir().join("network-sites/main/torn.test.txt");
    std::fs::write(&torn, "azproxy-netw").unwrap();
    // Nobody knows what it says: the removal from one server leaves it.
    assert!(crate::netsite::forget_last(&home, "main", "torn.test").is_err() && torn.is_file());
    // The removal from one server, as the line says it: the note of the network stays.
    crate::netsite::forget_last(&home, "main", "gone.test").unwrap();
    let mut listing = Listing { proxies: vec![server("fra1", hosts.map(shown).to_vec()), server("new1", vec![shown("gone.test")])] };
    let without = leave_out_gone(&home, &mut listing, "main", "new1");
    let left = |at: usize| listing.proxies[at].sites.as_ref().unwrap().iter().map(|site| site.host.as_str()).collect::<Vec<_>>();
    assert_eq!((left(0), left(1)), (vec!["here.test", "never.test"], vec!["gone.test"]));
    let ends: Vec<(&str, End)> = without.iter().map(|(host, why)| (host.as_str(), why.end())).collect();
    assert_eq!(ends, [("both.test", End::Done), ("gone.test", End::Done), ("torn.test", End::NotKnown)]);
    let words: Vec<String> = without.iter().map(|(host, why)| why.words(host, "main")).collect();
    // the advice would take away the site of the other network
    assert!(words[0].ends_with("fra1 has it for the network other"), "{words:?}");
    assert!(words[1].contains("azproxy site remove gone.test --proxy fra1") && words[2].contains("torn.test.txt is damaged"), "{words:?}");
}

/// The password of an order is thrown away only when no server can carry the order out.
#[test]
fn an_order_may_be_on_a_server_that_failed_after_it_took_the_records() {
    let row = |status: i32, code: &str| outcome::failed::<()>(&Failure::new(status, code, "why"));
    let half = row(exit::FAILED, outcome::HALF_APPLIED);
    assert!(may_carry_out(&half) && !is_without_it(&half));
    let lost = row(exit::TRY_LATER, outcome::SSH_LOST);
    assert!(may_carry_out(&lost) && !is_without_it(&lost));
    for none in [row(exit::TRY_LATER, outcome::SSH_UNREACHABLE), row(exit::REFUSED, "record-signature")] {
        assert!(!may_carry_out(&none) && is_without_it(&none), "{none:?}");
    }
    // It began here and failed: nobody waits for it, and the file stays.
    let here = row(exit::FAILED, "disk");
    assert!(!may_carry_out(&here) && !is_without_it(&here));
}

/// Whoever has servers sees them and no beginning; whoever has none hears how to get one.
#[cfg(feature = "install")]
#[test]
fn the_bare_command_shows_the_servers_there_are() {
    let dir = TempDir::new("azproxy-cli");
    let env = env(&dir);
    assert!(go(&env, "").1.contains("azproxy install USER@HOST"), "the beginning");
    deploy_bench(&dir, &env, &[]);
    let (code, text, _) = go(&env, "");
    assert!(code == 0 && text.contains("web") && text.contains("example.org") && text.contains("The seven verbs:"), "{text}");
    assert!(!text.contains("azproxy install USER@HOST"), "{text}");
}
