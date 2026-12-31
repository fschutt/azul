use std::{
    io::Write as _,
    process::{Command, Stdio},
};

use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    home::Home,
    install::{run as install, InstallArgs},
    scripted::{output, Scripted},
};

const PROBE: &str = "KERNEL=Linux\nARCH=x86_64\nPRIVILEGE=root\nSYSTEMD=1\nINSTALLED=\nSTAGE=ok\n";
const TRIPLE: &str = "x86_64-unknown-linux-musl";
const NOW: u64 = 1_800_000_000;

fn elf(machine: u16) -> Vec<u8> {
    let mut bytes = vec![0u8; 64];
    bytes[..4].copy_from_slice(b"\x7fELF");
    bytes[4] = 2;
    bytes[5] = 1;
    bytes[6] = 1;
    bytes[16] = 2;
    bytes[18..20].copy_from_slice(&machine.to_le_bytes());
    bytes
}

/// `sh -n`: the shell reads the script and says whether it parses, and runs none of it. What the script does on a server (the commands
/// `useradd`, `usermod`, `systemctl`, the paths under `/etc` and `/usr/local`) is not run by these tests, which only read the script: the
/// run on a server is the acceptance run of the app runner.
fn parses(script: &str) {
    let mut child = Command::new("sh").arg("-n").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}\n{script}", String::from_utf8_lossy(&out.stderr));
}

/// A folder with the programs of the runner for an x86_64 server and `tools` packages.
fn folder(dir: &TempDir, tools: &[&str]) -> PathBuf {
    let folder = dir.path().join("runner");
    std::fs::create_dir_all(folder.join("tools")).unwrap();
    std::fs::write(folder.join(format!("azrun-{TRIPLE}")), elf(0x3e)).unwrap();
    std::fs::write(folder.join(format!("wasmer-{TRIPLE}")), elf(0x3e)).unwrap();
    for name in tools {
        std::fs::write(folder.join("tools").join(name), format!("package {name}")).unwrap();
    }
    folder
}

#[test]
fn the_files_of_the_runner_are_named_for_the_cpu_and_a_missing_one_says_how_to_get_it() {
    let dir = TempDir::new("app-install");
    let empty = dir.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let no_azrun = find_files(&empty, TRIPLE).unwrap_err();
    assert!(no_azrun.message.contains(&format!("there is no azrun-{TRIPLE}")) && no_azrun.message.contains("Leave --runner-files out"), "{}", no_azrun.message);

    let full = folder(&dir, &["b", "a"]);
    std::fs::remove_file(full.join(format!("wasmer-{TRIPLE}"))).unwrap();
    assert!(find_files(&full, TRIPLE).unwrap_err().message.contains(&format!("there is no wasmer-{TRIPLE}")));

    std::fs::write(full.join(format!("wasmer-{TRIPLE}")), elf(0x3e)).unwrap();
    std::fs::write(full.join("tools").join(".DS_Store"), "x").unwrap();
    std::fs::write(full.join("tools").join(".b.part"), "x").unwrap();
    let found = find_files(&full, TRIPLE).unwrap();
    assert_eq!(found.azrun, full.join(format!("azrun-{TRIPLE}")));
    assert_eq!(found.tools, vec![full.join("tools").join("a"), full.join("tools").join("b")], "the packages are taken in the order of their names, and a file that starts with a dot is none");

    for number in 0..=TOOLS_MAX {
        std::fs::write(full.join("tools").join(format!("p{number:02}")), "x").unwrap();
    }
    assert_eq!(find_files(&full, TRIPLE).unwrap_err().code, "too-many-tools");
}

#[test]
fn the_script_of_the_runner_parses_and_names_the_user_the_unit_the_group_and_the_packages() {
    let default = Instance::default();
    let names = Names::new(None).unwrap();
    let tools = vec!["ab".repeat(32), "cd".repeat(32)];
    let script = runner_script("/tmp/stage", &"11".repeat(32), &"22".repeat(32), &tools, Some(40), &default, &names);
    parses(&script);
    for line in [
        "STAGE='/tmp/stage'",
        &format!("WANT_AZRUN='{}'", "11".repeat(32)),
        &format!("WANT_ENGINE='{}'", "22".repeat(32)),
        "BIN=/usr/local/bin/azrun",
        "ENGINE=/usr/local/lib/azrun/wasmer",
        "RHOME=/var/lib/azrun",
        "UNIT=/etc/systemd/system/azrun.service",
        "DROPIN_DIR=/etc/systemd/system/azproxy.service.d",
        "useradd --system --user-group --home-dir \"$RHOME\" --no-create-home --shell /usr/sbin/nologin azrun",
        "print-unit --engine \"$ENGINE\"",
        "printf '%s\\n' 40 > \"$STAGE/share\"\n$SUDO install -m 0644 \"$STAGE/share\" /usr/local/lib/azrun/memory-percent\n",
        "cat > \"$STAGE/dropin\" <<'AZ_DROPIN'\n[Service]\nSupplementaryGroups=azrun\nAZ_DROPIN\n",
        "if ! id -nG azproxy | tr ' ' '\\n' | grep -qx azrun; then",
        "$SUDO usermod -aG azrun azproxy",
        &format!("for H in {} {}; do", tools[0], tools[1]),
        // the package folder belongs to the user of the runner, so every write there has to run as that user
        "package \"$STAGE/tool-$N\" \"$RHOME/tools\" \"$H\"",
        "cat \"$1\" | $AS sh -c 'umask 027; cat > \"$1.part\"",
        "AZ-ERROR=checksum",
        "AZ-ERROR=binary-does-not-run",
        "AZ-ERROR=link",
        "systemctl restart azproxy.service",
        "SOCKET=present",
        "if [ \"$CHANGED\" = 1 ]; then $SUDO systemctl try-restart alert-azproxy.service",
    ] {
        assert!(script.contains(line), "{line}\n{script}");
    }

    assert!(!script.lines().any(|line| line.contains("$SUDO") && line.contains("$RHOME/tools/")), "{script}");

    let blog = Instance::new(Some("blog")).unwrap();
    let blog_names = Names::new(Some("blog")).unwrap();
    let bare = runner_script("/tmp/stage", &"11".repeat(32), &"22".repeat(32), &[], None, &blog, &blog_names);
    parses(&bare);
    assert!(bare.contains("id -nG azproxy-blog | tr ' ' '\\n' | grep -qx azrun-blog") && bare.contains("$SUDO usermod -aG azrun-blog azproxy-blog"), "the user of each instance joins the group of its own runner\n{bare}");
    for line in ["RHOME=/var/lib/azrun-blog", "UNIT=/etc/systemd/system/azrun-blog.service", "DROPIN_DIR=/etc/systemd/system/azproxy-blog.service.d", "print-unit --instance blog --engine \"$ENGINE\"", "/run/azrun-blog/azrun.sock", "try-restart alert-azproxy-blog.service"] {
        assert!(bare.contains(line), "{line}\n{bare}");
    }
    assert!(!bare.contains("memory-percent"), "the server keeps the share it has");
    assert!(!bare.contains("for H in"), "a server with no package has no loop for them");
}

/// The watch of the server is told the same text, account and program that the script puts there. Fails when one of them is written in two ways: then the owner's
/// own install rings.
#[test]
fn what_the_watch_is_told_is_what_the_script_makes() {
    let dir = TempDir::new("app-install-watch");
    let prepared = read(find_files(&folder(&dir, &[]), TRIPLE).unwrap(), "x86_64").unwrap();
    for (instance, user) in [(None, "azrun"), (Some("blog"), "azrun-blog")] {
        let (instance, names) = (Instance::new(instance).unwrap(), Names::new(instance).unwrap());
        let script = runner_script("/tmp/stage", &prepared.azrun_sha, &prepared.engine_sha, &[], None, &instance, &names);
        let (_, rest) = script.split_once("<<'AZ_DROPIN'\n").unwrap();
        let (dropin, _) = rest.split_once("AZ_DROPIN\n").unwrap();
        let folder = script.lines().find_map(|line| line.strip_prefix("DROPIN_DIR=")).unwrap();
        assert!(script.contains("\"$STAGE/dropin\" \"$DROPIN_DIR/azrun.conf\""));
        let home = script.lines().find_map(|line| line.strip_prefix("RHOME=")).unwrap();
        assert!(script.contains(&format!("--shell /usr/sbin/nologin {user}\n")));
        assert_eq!(
            makes(&prepared, &instance, &names).unwrap(),
            [
                (Item::new(Kind::Program, "/usr/local/bin/azrun"), Comes::As { digest: azlin_watch::digest(&elf(0x3e)) }),
                (Item::new(Kind::Service, format!("{folder}/azrun.conf")), Comes::As { digest: azlin_watch::digest(dropin.as_bytes()) }),
                (Item::new(Kind::User, user), Comes::Account { home: home.to_string(), shell: "/usr/sbin/nologin".to_string() }),
            ]
        );
    }
}

struct Bench {
    _dir: TempDir,
    home: Home,
    ssh: Scripted,
    args: InstallArgs,
}

fn bench(runner_answers: Vec<azworkspace_core::words::Outcome<azworkspace_core::ssh::Output>>, tools: &[&str]) -> Bench {
    let dir = TempDir::new("app-install");
    let key = dir.path().join("id_ed25519");
    std::fs::write(&key, "not a real key").unwrap();
    let binary = dir.path().join("azproxy");
    std::fs::write(&binary, elf(0x3e)).unwrap();
    let files = folder(&dir, tools);
    let mut answers = vec![
        output(0, PROBE, ""),
        output(0, &format!("BRIDGE_PUBLIC={}\nLINK_ID={}\nVERSION=azproxy 0.1.0\nAZ-STATE=changed\n", "ab".repeat(32), "ab".repeat(48)), ""),
        output(0, "SERVICE=active\nBIND=127.0.0.1\nPORT=8080\nHTTP=503\n", ""),
        output(0, PROBE, ""),
    ];
    answers.extend(runner_answers);
    let ssh = Scripted::new(1).answering(answers);
    let args = InstallArgs { ssh: "deploy@example.org".to_string(), key, binary: Some(binary), host_key: Some(ssh.key.fingerprint.clone()), runner: true, runner_files: Some(files), ..InstallArgs::default() };
    Bench { home: Home::new(dir.path().join("home")), _dir: dir, ssh, args }
}

fn go(bench: &Bench) -> (Result<crate::install::Installed, Failure>, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let result = install(&bench.ssh, &bench.home, &bench.args, None, &mut |_| false, &mut OsRng, &mut out, &mut err);
    (result, String::from_utf8(err).unwrap())
}

#[test]
fn install_with_a_runner_copies_the_programs_and_the_packages_and_says_the_runner_listens() {
    let good = output(0, "SOCKET=present\nRUNNER=active\nPROXY=active\nVERSION=azrun 0.1.0\nAZ-STATE=changed\n", "");
    let bench = bench(vec![good], &["one", "two"]);
    let (result, progress) = go(&bench);
    result.unwrap();
    let copies = bench.ssh.copies.lock().unwrap().clone();
    let names: Vec<&str> = copies.iter().map(|(_, remote)| remote.rsplit('/').next().unwrap()).collect();
    assert_eq!(names, vec!["azproxy", "azrun", "wasmer", "tool-1", "tool-2"], "{copies:?}");
    assert!(copies[1].0.ends_with(&format!("azrun-{TRIPLE}")) && copies[3].0.ends_with("tools/one") && copies[4].0.ends_with("tools/two"), "{copies:?}");
    let scripts = bench.ssh.scripts.lock().unwrap().clone();
    assert_eq!(scripts.len(), 5, "connect, install, check, a folder for the runner, the runner");
    assert!(scripts[4].contains("SupplementaryGroups") && scripts[4].contains("for H in "), "{}", scripts[4]);
    assert!(progress.contains("the app runner: copying azrun, the engine and 2 packages to the server"), "{progress}");
    assert!(progress.contains("the app runner is active (azrun 0.1.0) and listens on /run/azrun/azrun.sock: sites of the kind wasix can be deployed"), "{progress}");
}

#[test]
fn a_runner_that_is_not_active_or_has_no_socket_fails_with_its_log() {
    let bad = output(0, "SOCKET=none\nRUNNER=failed\nPROXY=active\nLOG=azrun: the engine is not a file\nLOG=exit 1\nVERSION=azrun 0.1.0\nAZ-STATE=changed\n", "");
    let bench = bench(vec![bad], &[]);
    let failure = go(&bench).0.unwrap_err();
    assert_eq!(failure.code, "runner-not-running");
    assert!(failure.message.contains("azrun.service is \"failed\", its socket is not there") && failure.message.contains("azproxy.service is \"active\""), "{}", failure.message);
    assert!(failure.message.ends_with("Its log:\nazrun: the engine is not a file\nexit 1"), "{}", failure.message);
}

#[test]
fn a_runner_program_for_another_cpu_is_refused_before_it_is_copied() {
    let bench = bench(Vec::new(), &[]);
    let folder = bench.args.runner_files.clone().unwrap();
    std::fs::write(folder.join(format!("wasmer-{TRIPLE}")), elf(0xb7)).unwrap();
    let failure = go(&bench).0.unwrap_err();
    assert_eq!(failure.code, "wrong-cpu");
    assert!(failure.message.contains("is built for aarch64 and the server is x86_64"), "{}", failure.message);
    let copies = bench.ssh.copies.lock().unwrap().clone();
    assert!(copies.is_empty(), "the files are read as soon as the CPU is known, so not even the program of the proxy was copied: {copies:?}");
    assert_eq!(bench.ssh.scripts.lock().unwrap().len(), 2, "what the server is was asked, and the empty folder is gone again");
    assert!(bench.ssh.scripts.lock().unwrap()[1].starts_with("rm -rf -- '/tmp/azlin-stage.azproxy-"));
}

#[test]
fn a_folder_that_is_missing_is_refused_before_the_first_connection() {
    let mut bench = bench(Vec::new(), &[]);
    let missing = bench.args.runner_files.clone().unwrap().join("none");
    bench.args.runner_files = Some(missing.clone());
    let failure = go(&bench).0.unwrap_err();
    assert_eq!(failure.code, "no-runner-files");
    assert!(failure.message.contains(&format!("{} is not a folder", missing.display())) && failure.message.contains("--runner-files DIR"), "{}", failure.message);
    assert!(bench.ssh.scripts.lock().unwrap().is_empty() && bench.ssh.copies.lock().unwrap().is_empty(), "the server was not asked anything");

    bench.args.runner_files = None;
    let none = go(&bench).0.unwrap_err();
    assert_eq!(none.code, "no-runner-files", "{}", none.message);
    assert!(bench.ssh.scripts.lock().unwrap().is_empty());
}

/// A customer has no folder with the files (N542): azrun, the engine and PHP come from the release, each with the SHA-256 that was signed.
#[test]
fn install_with_a_runner_and_no_folder_takes_the_files_of_the_signed_release() {
    let good = output(0, "SOCKET=present\nRUNNER=active\nPROXY=active\nVERSION=azrun 0.3.0\nAZ-STATE=changed\n", "");
    let mut bench = bench(vec![good], &["one"]);
    let dir = TempDir::new("app-install-release");
    let hash = |bytes: &[u8]| hex(&Suite::V1.digest(&[bytes]));
    let (program, php) = (elf(0x3e), b"the package php".to_vec());
    let (server, runner) = (hash(&program), hash(&php));
    let text = format!(
        "azlin-install-manifest 2\nprogram azproxy\nversion 0.3.0\nserial 9\nissued {NOW}\nnext azproxy --help\nfile server-x86_64-linux proxy {server} 64\nfile runner-x86_64-linux runner {server} 64\nfile engine-x86_64-linux engine {server} 64\nfile package-php php {runner} {}\n",
        php.len()
    );
    let source = crate::scripted::signed_source(&dir, &text, &[("proxy", program.as_slice()), ("runner", program.as_slice()), ("engine", program.as_slice()), ("php", php.as_slice())], NOW);
    bench.args.runner_files = None;
    bench.args.server_source = Some(source.clone());
    go(&bench).0.unwrap();
    let copies = bench.ssh.copies.lock().unwrap().clone();
    let from: Vec<String> = copies.iter().skip(1).map(|(local, _)| local.rsplit('/').next().unwrap().to_string()).collect();
    assert_eq!(from, [format!("azrun-{TRIPLE}"), format!("wasmer-{TRIPLE}"), format!("php-{TRIPLE}")]);
    assert!(bench.ssh.scripts.lock().unwrap()[4].contains(&runner), "the server checks the package against the hash of the release");
    // Where the download cannot be reached, the sentence names the files a person can bring.
    let gone = or_by_hand(Failure::new(exit::TRY_LATER, "source-unreachable", "off"), &source, TRIPLE);
    assert!(gone.message.contains("/azproxy/manifest") && gone.message.contains(&format!("azrun-{TRIPLE}, wasmer-{TRIPLE} and tools/php")) && gone.message.ends_with("--runner-files DIR"), "{}", gone.message);
    // A damaged release says what it is, and no file is asked for.
    assert_eq!(or_by_hand(Failure::config("manifest", "bad"), &source, TRIPLE).message, "bad");
}

#[test]
fn a_folder_beside_the_program_counts_when_a_runner_and_an_engine_lie_in_it() {
    let dir = TempDir::new("app-install-beside");
    let beside = folder(&dir, &[]);
    assert!(matches!(Stock::find(None, Some(&beside), None).unwrap(), Stock::Folder(found) if found == beside));
    std::fs::remove_file(beside.join(format!("wasmer-{TRIPLE}"))).unwrap();
    assert_eq!(Stock::find(None, Some(&beside), None).unwrap_err().code, "no-runner-files", "a build without a key cannot check a release");
}

#[test]
fn a_package_file_that_is_missing_stops_the_install_before_anything_is_copied() {
    let bench = bench(Vec::new(), &[]);
    let folder = bench.args.runner_files.clone().unwrap();
    std::fs::remove_file(folder.join(format!("azrun-{TRIPLE}"))).unwrap();
    let failure = go(&bench).0.unwrap_err();
    assert!(failure.message.contains(&format!("there is no azrun-{TRIPLE}")), "{}", failure.message);
    assert!(bench.ssh.copies.lock().unwrap().is_empty(), "{:?}", bench.ssh.copies.lock().unwrap());
}

#[test]
fn the_lines_of_a_log_that_come_back_are_plain_text() {
    let bad = output(0, "SOCKET=none\nRUNNER=failed\nPROXY=active\nLOG=\u{1b}[31mred\u{1b}[0m \u{7}bell\nVERSION=azrun 0.1.0\nAZ-STATE=changed\n", "");
    let bench = bench(vec![bad], &[]);
    let failure = go(&bench).0.unwrap_err();
    assert!(failure.message.ends_with("Its log:\n[31mred[0m bell"), "{:?}", failure.message);
    assert!(!failure.message.contains('\u{1b}') && !failure.message.contains('\u{7}'));
    assert_eq!(plain_line(&"x".repeat(900)).len(), 400);
}

#[test]
fn an_install_without_the_flag_has_no_runner_step() {
    let mut bench = bench(Vec::new(), &[]);
    bench.args.runner = false;
    let (result, progress) = go(&bench);
    result.unwrap();
    assert!(!progress.contains("the app runner"), "{progress}");
    assert_eq!(bench.ssh.scripts.lock().unwrap().len(), 3);
}

/// A server `a` with azproxy, and a signed release with these files; what the server answers.
fn signed_release(dir: &TempDir, files: &[(&str, &[u8])], answers: Vec<azworkspace_core::words::Outcome<azworkspace_core::ssh::Output>>) -> (Home, Scripted, ServerSource, Release) {
    use azul_crypto::{registry::SUITE_STRONG_1024, sig::{sig_keygen, sign}, Policy};
    const NOW: u64 = 1_800_000_000;
    let folder = dir.path().join("source/azproxy");
    std::fs::create_dir_all(&folder).unwrap();
    let mut text = format!("azlin-install-manifest 2\nprogram azproxy\nversion 0.3.1\nserial 3\nissued {NOW}\nnext azproxy --help\n");
    for (platform, bytes) in files {
        std::fs::write(folder.join(format!("azproxy-{platform}")), bytes).unwrap();
        text.push_str(&format!("file {platform} azproxy-{platform} {} {}\n", hex(&Suite::V1.digest(&[bytes])), bytes.len()));
    }
    let keys = sig_keygen(SUITE_STRONG_1024, &mut OsRng).unwrap().1;
    std::fs::write(folder.join("manifest"), &text).unwrap();
    std::fs::write(folder.join("manifest.sig"), sign(&Policy::strongest(), &keys, crate::server_program::DOMAIN, text.as_bytes(), &mut OsRng).unwrap().to_bytes()).unwrap();
    let source = ServerSource { base: format!("file://{}", dir.path().join("source").display()), cache: dir.path().join("programs"), release: Some(hex(&keys.verify_keys().to_bytes())), now: NOW };
    let (ssh, home) = (Scripted::new(1).answering(answers), Home::new(dir.path().join("home")));
    home.save_record(&crate::home::ProxyRecord { name: "a".to_string(), login: "root@example.org".to_string(), ssh_port: 22, key: "/k".into(), bind: "127.0.0.1".to_string(), port: 8080, bridge_public: vec![4; 32], link: crate::fixtures::link(4), version: "azproxy_0.3.1".to_string(), object: None, drive: None, publisher: None, instance: None, peer_port: None, mode: Mode::System }).unwrap();
    azworkspace_core::ssh::pin(&home.known_hosts(), &ssh.key).unwrap();
    let release = crate::server_program::newest(&source).unwrap();
    (home, ssh, source, release)
}

#[test]
fn a_server_gets_the_runner_from_the_signed_release_once() {
    let look = |more: &str| output(0, &format!("ARCH=x86_64\nAZPROXY_ACTIVE=active\nAZPROXY_SHA={}\nAZPROXY_VERSION=azproxy 0.3.1\n{more}", hex(&Suite::V1.digest(&[&elf(0x3e)]))), "");
    let good = output(0, "SOCKET=present\nRUNNER=active\nPROXY=active\nVERSION=azrun 0.1.0\nAZ-STATE=changed\n", "");
    let program = elf(0x3e);
    let all: [(&str, &[u8]); 4] = [("server-x86_64-linux", &program), ("runner-x86_64-linux", &program), ("engine-x86_64-linux", &program), ("package-php", b"php")];
    let go = |files: &[(&str, &[u8])], answers| {
        let dir = TempDir::new("app-install");
        let (home, ssh, source, release) = signed_release(&dir, files, answers);
        let done = add(&ssh, &home, &source, &release, "a", &mut OsRng, &mut |_| {});
        let copies: Vec<String> = ssh.copies.lock().unwrap().iter().map(|(_, remote)| remote.rsplit('/').next().unwrap().to_string()).collect();
        (done.map_err(|failure| failure.code), copies)
    };
    let no_watch = || output(0, "", "");
    assert_eq!(go(&all, vec![look(""), output(0, PROBE, ""), no_watch(), good]), (Ok(()), ["azrun", "wasmer", "tool-1"].map(str::to_string).to_vec()));
    // One that is there and does not run is put there again.
    let azrun = |active: &str| format!("AZRUN_ACTIVE={active}\nAZRUN_SHA={}\nAZRUN_VERSION=azrun 0.1.0\n", "11".repeat(32));
    assert_eq!(go(&all, vec![look(&azrun("failed")), output(0, PROBE, ""), no_watch(), output(0, "SOCKET=present\nRUNNER=active\nPROXY=active\nVERSION=azrun 0.1.0\nAZ-STATE=changed\n", "")]).1.len(), 3);
    // Nothing is copied to a server where it runs, that runs an older azproxy, none or one it does not name, or that the release has no engine for.
    assert_eq!(go(&all, vec![look(&azrun("active"))]), (Ok(()), Vec::new()));
    assert_eq!(go(&all, vec![output(0, &format!("ARCH=x86_64\nAZPROXY_ACTIVE=active\nAZPROXY_SHA={}\nAZPROXY_VERSION=azproxy 0.3.0\n", "cc".repeat(32)), "")]), (Err("old-proxy".to_string()), Vec::new()));
    for silent in ["ARCH=x86_64\n", "ARCH=x86_64\nAZPROXY_ACTIVE=active\nAZPROXY_SHA=\nAZPROXY_VERSION=\n"] {
        assert_eq!(go(&all, vec![output(0, silent, "")]), (Err("unknown-proxy".to_string()), Vec::new()), "{silent}");
    }
    assert_eq!(go(&all[..2], vec![look("")]), (Err("no-server-build".to_string()), Vec::new()));
    assert_eq!(go(&all, vec![look("").map(|mut answer| { answer.stdout = answer.stdout.replace("x86_64", "aarch64"); answer })]).0, Err("no-server-build".to_string()));
}

/// A connection that writes down in which order it was used.
struct InOrder {
    ssh: Scripted,
    order: std::sync::Mutex<Vec<&'static str>>,
}

impl SshTransport for InOrder {
    fn scan_host_key(&self, host: &str, port: u16) -> azworkspace_core::words::Outcome<azworkspace_core::ssh::HostKey> {
        self.ssh.scan_host_key(host, port)
    }

    fn run(&self, target: &azworkspace_core::ssh::Target, script: &str, timeout: std::time::Duration) -> azworkspace_core::words::Outcome<azworkspace_core::ssh::Output> {
        let word = if script.contains("AZ-JSON=") {
            "watch"
        } else if script.contains("WANT_AZRUN=") {
            "install"
        } else {
            "look"
        };
        self.order.lock().unwrap().push(word);
        self.ssh.run(target, script, timeout)
    }

    fn copy_file(&self, target: &azworkspace_core::ssh::Target, local: &Path, remote: &str, timeout: std::time::Duration) -> azworkspace_core::words::Outcome<()> {
        self.order.lock().unwrap().push("copy");
        self.ssh.copy_file(target, local, remote, timeout)
    }
}

/// The engine and PHP take longer on a slow line than an announcement is valid. Fails when the watch hears of the install before they are on the server: then
/// the owner's own install rings.
#[test]
fn the_watch_hears_of_the_runner_when_all_its_files_are_there() {
    let dir = TempDir::new("app-install-order");
    let program = elf(0x3e);
    let files: [(&str, &[u8]); 4] = [("server-x86_64-linux", &program), ("runner-x86_64-linux", &program), ("engine-x86_64-linux", &program), ("package-php", b"php")];
    let look = format!("ARCH=x86_64\nAZPROXY_ACTIVE=active\nAZPROXY_SHA={}\nAZPROXY_VERSION=azproxy 0.3.1\n", hex(&Suite::V1.digest(&[&program])));
    let done = output(0, "SOCKET=present\nRUNNER=active\nPROXY=active\nVERSION=azrun 0.1.0\nAZ-STATE=changed\n", "");
    let (home, ssh, source, release) = signed_release(&dir, &files, vec![output(0, &look, ""), output(0, PROBE, ""), output(0, "", ""), done]);
    let ssh = InOrder { ssh, order: std::sync::Mutex::default() };
    add(&ssh, &home, &source, &release, "a", &mut OsRng, &mut |_| {}).unwrap();
    assert_eq!(*ssh.order.lock().unwrap(), ["look", "look", "copy", "copy", "copy", "watch", "install"]);
}
