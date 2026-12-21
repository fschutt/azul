use super::*;
use crate::{
    limits::Limits,
    stalwart_plan::{script_for, script_for_mode, Mode, Release, Spec, StepId},
};

const X86: &str = "x86_64-unknown-linux-musl";
const ARM: &str = "aarch64-unknown-linux-musl";

fn spec_of(stalwart: &str) -> Spec {
    Spec::new("example.org", Release { stalwart: stalwart.to_string(), cli: DEFAULT_CLI.to_string() }, &Limits::default()).unwrap()
}

#[test]
fn the_default_release_has_a_sound_file_for_every_cpu_of_the_install() {
    let spec = Spec::new("example.org", Release::default(), &Limits::default()).unwrap();
    for triple in [X86, ARM] {
        let (server, tool) = spec.files_for(triple).unwrap();
        assert_eq!((server.program, server.version.as_str()), (Program::Server, DEFAULT_STALWART));
        assert_eq!((tool.program, tool.version.as_str()), (Program::Tool, DEFAULT_CLI));
        assert_eq!(server.addresses, [format!("https://github.com/stalwartlabs/stalwart/releases/download/{DEFAULT_STALWART}/stalwart-{triple}.tar.gz")]);
        assert_eq!(tool.addresses, [format!("https://github.com/stalwartlabs/cli/releases/download/{DEFAULT_CLI}/stalwart-cli-{triple}.tar.xz")]);
    }
    let hashes: std::collections::HashSet<String> = pinned().into_iter().map(|f| f.sha256).collect();
    assert_eq!(hashes.len(), 4, "four files, four hashes");
}

#[test]
fn a_release_without_a_checked_file_is_refused_in_words() {
    let error = spec_of("v1.2.4").files_for(X86).unwrap_err();
    assert_eq!((error.key.as_str(), error.get("version")), ("azworkspace-install-not-checked", Some("v1.2.4")));
    // the right version for another CPU is no file for this one
    let mut spec = spec_of(DEFAULT_STALWART);
    spec.files.retain(|f| f.triple == ARM);
    assert!(spec.files_for(ARM).is_ok() && spec.files_for(X86).is_err());
}

#[test]
fn an_entry_that_is_not_whole_is_no_entry() {
    let good = ReleaseFile::published(Program::Server, "v1.3.2", X86, &"a".repeat(64), 10);
    assert!(good.is_sound());
    let with = |change: &dyn Fn(&mut ReleaseFile)| {
        let mut file = good.clone();
        change(&mut file);
        find(&[file], Program::Server, "v1.3.2", X86).is_some()
    };
    assert!(with(&|_| {}));
    assert!(!with(&|f| f.sha256 = String::new()));
    assert!(!with(&|f| f.sha256 = "A".repeat(64)), "upper case never equals what sha256sum prints");
    assert!(!with(&|f| f.sha256 = "a".repeat(63)));
    assert!(!with(&|f| f.size = 0));
    assert!(!with(&|f| f.size = MAX_FILE_BYTES + 1));
    assert!(!with(&|f| f.addresses.clear()));
    for address in ["http://github.com/x", "https://github.com/x y", "https://github.com/$(id)", "https://github.com/'", "file:///etc/passwd"] {
        assert!(!with(&|f| f.addresses = vec![address.to_string()]), "{address}");
    }
    assert!(!with(&|f| f.addresses = vec!["https://a.example/x".to_string(); MAX_ADDRESSES + 1]));
}

#[test]
fn the_setup_of_the_test_server_takes_the_same_files() {
    // scripts/ci/stalwart_setup.py starts the server of the mail tests: it must be the version people get
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/ci/stalwart_setup.py");
    let text = std::fs::read_to_string(path).unwrap();
    for file in pinned().iter().filter(|f| f.triple == X86) {
        assert!(text.contains(&format!("'{}'", file.version)), "{} is not in {path}", file.version);
        assert!(text.contains(&format!("'{}'", file.sha256)), "the hash of {} is not in {path}", file.addresses[0]);
    }
}

#[test]
fn a_look_at_an_older_release_still_works_and_the_install_of_one_stops_before_the_download() {
    let spec = spec_of("v1.2.4");
    let apply = script_for(StepId::Download, &spec, X86).unwrap().script;
    let stop = apply.find("AZ-ERROR=not-checked").unwrap();
    assert!(apply.find("AZ-STATE=unchanged").unwrap() < stop, "a server that has the release says so first");
    assert!(stop < apply.find("mktemp").unwrap() && stop < apply.find("curl -fsSL").unwrap());
    assert!(apply.contains("S_SHA=''\n"));
    assert!(script_for_mode(StepId::Download, &spec, X86, Mode::Check).is_ok());
}

/// The download of the script with a `curl` that serves files of a folder: no network, and nothing of the computer is changed
/// (the script ends at the unpacking, because the files are no archives).
#[cfg(target_os = "linux")]
mod run {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};

    fn sha256(text: &str) -> String {
        let out = Command::new("sh").arg("-c").arg(format!("printf %s '{text}' | sha256sum | cut -d' ' -f1")).output().unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    /// Runs the script. `served`: `(the end of the address, the text)`; any other address is a 404. Returns the exit code, what it
    /// said, and the addresses that were asked.
    fn download(addresses: &[&str], served: &[(&str, &str)]) -> (i32, String, String) {
        let dir = azul_storage::testing::TempDir::new("stalwart-files");
        let mut answers = String::new();
        for (end, text) in served {
            answers.push_str(&format!("  *{end}) printf %s '{text}' > \"$out\"; exit 0 ;;\n"));
        }
        let stub = format!("#!/bin/sh\nwhile [ $# -gt 0 ]; do case \"$1\" in -o) out=$2; shift ;; https://*) url=$1 ;; esac; shift; done\necho \"$url\" >> '{0}/asked'\ncase \"$url\" in\n{answers}esac\nexit 22\n", dir.path().display());
        fs::write(dir.path().join("curl"), stub).unwrap();
        fs::set_permissions(dir.path().join("curl"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(dir.path().join("asked"), "").unwrap();
        // whatever the script would do as root or install is refused here
        for name in ["sudo", "apt-get", "dnf"] {
            fs::write(dir.path().join(name), "#!/bin/sh\nexit 1\n").unwrap();
            fs::set_permissions(dir.path().join(name), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut spec = spec_of("v9.9.9");
        spec.release.cli = "v9.9.8".to_string();
        let file = |program: Program, version: &str, text: &str, addresses: Vec<String>| ReleaseFile { program, version: version.to_string(), triple: X86.to_string(), sha256: sha256(text), size: 1000, addresses };
        spec.files = vec![
            file(Program::Server, "v9.9.9", "the server", addresses.iter().map(|a| (*a).to_string()).collect()),
            file(Program::Tool, "v9.9.8", "the tool", vec!["https://one.example/tool".to_string()]),
        ];
        let script = script_for(StepId::Download, &spec, X86).unwrap().script;
        let path = format!("{}:{}", dir.path().display(), std::env::var("PATH").unwrap_or_default());
        let out = Command::new("sh").arg("-c").arg(&script).env("PATH", path).output().unwrap();
        let asked = fs::read_to_string(dir.path().join("asked")).unwrap();
        (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stderr).into_owned(), asked)
    }

    #[test]
    fn a_file_with_another_hash_is_never_used() {
        let (code, said, asked) = download(&["https://one.example/server"], &[("one.example/server", "another server"), ("tool", "the tool")]);
        assert_eq!(code, 21, "{said}");
        assert!(said.contains("AZ-ERROR=checksum:stalwart.tar.gz"), "{said}");
        assert_eq!(asked.lines().count(), 1, "the tool is not fetched after that: {asked}");
    }

    #[test]
    fn a_file_that_is_gone_is_taken_from_the_next_address() {
        let two = ["https://one.example/server", "https://two.example/server"];
        let (_, said, asked) = download(&two, &[("two.example/server", "the server"), ("tool", "the tool")]);
        assert!(!said.contains("AZ-ERROR"), "both files were taken: {said}");
        assert_eq!(asked.lines().collect::<Vec<_>>(), ["https://one.example/server", "https://two.example/server", "https://one.example/tool"]);
        // a wrong file at the first address does not stop the second
        let (_, said, asked) = download(&two, &[("one.example/server", "bad"), ("two.example/server", "the server"), ("tool", "the tool")]);
        assert!(!said.contains("AZ-ERROR") && asked.lines().count() == 3, "{said} {asked}");
    }

    #[test]
    fn a_file_that_is_nowhere_is_named() {
        let (code, said, _) = download(&["https://one.example/server"], &[]);
        assert_eq!(code, 21, "{said}");
        assert!(said.contains("AZ-ERROR=download:stalwart.tar.gz"), "{said}");
        let (_, said, _) = download(&["https://one.example/server"], &[("one.example/server", "the server"), ("tool", "not the tool")]);
        assert!(said.contains("AZ-ERROR=checksum:cli.tar.xz"), "{said}");
    }
}
