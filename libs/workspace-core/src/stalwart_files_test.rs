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
    for file in &pinned() {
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
    assert!(apply.contains("if [ 0 = 0 ]; then echo \"AZ-ERROR=not-checked:$VER\""));
    assert!(script_for_mode(StepId::Download, &spec, X86, Mode::Check).is_ok());
}

/// The Download step in a real `sh`, with `/opt/stalwart` in a folder of the test and a `curl` that serves
/// files of the test: no network, no root, and nothing of the computer is changed.
#[cfg(target_os = "linux")]
mod run {
    use super::*;
    use crate::stalwart_plan::{fetch_script, replace_script};
    use azul_storage::testing::TempDir;
    use std::{
        fs,
        os::unix::fs::{symlink, PermissionsExt},
        path::Path,
        process::Command,
    };

    const NEW: &str = "v9.9.9-v9.9.8";
    const OLD: &str = "v1.2.4-v2.0.1";

    fn sh(script: &str) -> String {
        let out = Command::new("sh").arg("-euc").arg(script).output().unwrap();
        assert!(out.status.success(), "{script}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    fn program(path: &Path, text: &str) {
        fs::write(path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    struct Bed {
        dir: TempDir,
        spec: Spec,
    }

    /// What a run of the script came to.
    struct Ran {
        code: i32,
        said: String,
        /// The addresses that were asked, by their last part.
        asked: Vec<String>,
        /// The release the link names.
        link: String,
    }

    impl Bed {
        /// A computer without a mail server. `addresses`: where the archive of the server is said to be.
        fn new(addresses: &[&str]) -> Bed {
            let dir = TempDir::new("stalwart-files");
            let at = dir.path().display().to_string();
            for folder in ["bin", "served", "make", "opt"] {
                fs::create_dir_all(dir.path().join(folder)).unwrap();
            }
            program(&dir.path().join("make/stalwart"), "#!/bin/sh\necho 9.9.9\n");
            program(&dir.path().join("make/stalwart-cli"), "#!/bin/sh\necho cli\n");
            sh(&format!("cd '{at}/make' && tar -czf ../served/server stalwart && tar -cJf ../served/tool stalwart-cli && printf wrong > ../served/wrong && : > ../served/empty"));
            // `curl`: the last part of the address is the file, one that is not there is a 404
            program(&dir.path().join("bin/curl"), &format!("#!/bin/sh\nwhile [ $# -gt 0 ]; do case \"$1\" in -o) out=$2; shift ;; https://*) url=$1 ;; esac; shift; done\necho \"${{url##*/}}\" >> '{at}/asked'\ncp '{at}/served/'\"${{url##*/}}\" \"$out\" 2>/dev/null || exit 22\n"));
            program(&dir.path().join("bin/sudo"), "#!/bin/sh\n[ \"$1\" = -n ] && shift\nexec \"$@\"\n");
            for name in ["apt-get", "dnf"] {
                program(&dir.path().join("bin").join(name), "#!/bin/sh\nexit 1\n");
            }
            fs::write(dir.path().join("asked"), "").unwrap();
            let mut spec = Spec::new("example.org", Release { stalwart: "v9.9.9".to_string(), cli: "v9.9.8".to_string() }, &Limits::default()).unwrap();
            let file = |program: Program, version: &str, name: &str, addresses: &[&str]| ReleaseFile {
                program,
                version: version.to_string(),
                triple: X86.to_string(),
                sha256: sh(&format!("sha256sum '{at}/served/{name}' | cut -d' ' -f1")),
                size: 100_000,
                addresses: addresses.iter().map(|a| format!("https://files.example/{a}")).collect(),
            };
            spec.files = vec![file(Program::Server, "v9.9.9", "server", addresses), file(Program::Tool, "v9.9.8", "tool", &["tool"])];
            Bed { dir, spec }
        }

        /// The computer has the release `OLD`, whole.
        fn with_old(self) -> Bed {
            let old = self.dir.path().join("opt/releases").join(OLD);
            fs::create_dir_all(&old).unwrap();
            program(&old.join("stalwart"), "#!/bin/sh\necho 1.2.4\n");
            program(&old.join("stalwart-cli"), "#!/bin/sh\necho cli\n");
            sh(&format!("cd '{}' && sha256sum stalwart stalwart-cli > SHA256SUMS", old.display()));
            symlink(&old, self.dir.path().join("opt/bin")).unwrap();
            self
        }

        fn run(&self, script: &str) -> Ran {
            let at = self.dir.path().display().to_string();
            let script = script.replace("/opt/stalwart", &format!("{at}/opt"));
            let path = format!("{at}/bin:{}", std::env::var("PATH").unwrap_or_default());
            let out = Command::new("sh").arg("-c").arg(&script).env("PATH", path).output().unwrap();
            let link = fs::read_link(self.dir.path().join("opt/bin")).ok().and_then(|l| l.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
            let asked = fs::read_to_string(self.dir.path().join("asked")).unwrap().lines().map(str::to_string).collect();
            Ran { code: out.status.code().unwrap_or(-1), said: format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)), asked, link }
        }

        fn apply(&self) -> Ran {
            self.run(&script_for(StepId::Download, &self.spec, X86).unwrap().script)
        }

        fn look(&self) -> Ran {
            self.run(&script_for_mode(StepId::Download, &self.spec, X86, Mode::Check).unwrap().script)
        }

        fn replace(&self, guard: &str) -> Ran {
            self.run(&replace_script(&self.spec, X86, guard).unwrap().script)
        }
    }

    #[test]
    fn a_release_that_is_only_fetched_can_be_run_by_the_user_of_the_service() {
        let bed = Bed::new(&["server"]).with_old();
        let fetch = fetch_script(&bed.spec, X86).unwrap();
        assert!(fetch.starts_with("umask 077\n"), "{fetch}");
        let ran = bed.run(&fetch);
        assert!(ran.code == 0 && ran.said.contains("AZ-STATE=changed"), "{}", ran.said);
        assert_eq!(ran.link, OLD, "the server goes on with the program that it runs");
        let mode = |path: &str| fs::metadata(bed.dir.path().join(path)).unwrap().permissions().mode() & 0o777;
        assert_eq!(["opt", "opt/releases", &format!("opt/releases/{NEW}"), &format!("opt/releases/{NEW}/stalwart")].map(mode), [0o755; 4]);
        assert_eq!(mode(&format!("opt/releases/{NEW}/SHA256SUMS")), 0o644);
    }

    #[test]
    fn a_new_server_gets_the_release_and_a_second_run_changes_nothing() {
        let bed = Bed::new(&["server"]);
        let look = bed.look();
        assert!(look.code == 0 && look.said.contains("AZ-STATE=needed") && look.asked.is_empty(), "{}", look.said);
        let first = bed.apply();
        assert!(first.code == 0 && first.said.contains("VERSION=9.9.9\nAZ-STATE=changed"), "{}", first.said);
        assert_eq!((first.link.as_str(), first.asked.len()), (NEW, 2));
        let second = bed.apply();
        assert!(second.said.contains("AZ-STATE=unchanged") && second.asked.len() == 2, "{}", second.said);
        // a program that was changed is drift, and the same release puts it back
        fs::write(bed.dir.path().join("opt/releases").join(NEW).join("stalwart"), "#!/bin/sh\necho evil\n").unwrap();
        let look = bed.look();
        assert!(look.said.contains("AZ-DRIFT=checksum:stalwart") && look.said.contains("AZ-STATE=drift"), "{}", look.said);
        assert!(bed.apply().said.contains("VERSION=9.9.9\nAZ-STATE=changed"));
        assert!(bed.look().said.contains("AZ-STATE=unchanged"));
    }

    #[test]
    fn a_server_with_another_release_keeps_it() {
        let bed = Bed::new(&["server"]).with_old();
        for ran in [bed.look(), bed.apply()] {
            assert!(ran.code == 0 && ran.said.contains("VERSION=1.2.4\nAZ-STATE=unchanged"), "{}", ran.said);
            assert_eq!((ran.link.as_str(), ran.asked.len()), (OLD, 0));
        }
        // its files were changed: that is said, and nothing is put over it
        fs::write(bed.dir.path().join("opt/releases").join(OLD).join("stalwart"), "x").unwrap();
        let look = bed.look();
        assert!(look.said.contains(&format!("AZ-DRIFT=version:{OLD}")) && look.said.contains("AZ-STATE=drift"), "{}", look.said);
        let ran = bed.apply();
        assert!(ran.code == 24 && ran.said.contains(&format!("AZ-ERROR=other-release:{OLD}")), "{}", ran.said);
        assert_eq!((ran.link.as_str(), ran.asked.len()), (OLD, 0));
    }

    #[test]
    fn the_upgrade_replaces_only_while_its_guard_says_yes() {
        let ran = Bed::new(&["server"]).with_old().replace("may_replace() { return 0; }\n");
        assert!(ran.code == 0 && ran.said.contains("AZ-STATE=changed") && ran.link == NEW, "{}", ran.said);
        // no before the download, and no after it (the user went back in the meantime)
        let ran = Bed::new(&["server"]).with_old().replace("may_replace() { return 1; }\n");
        assert!(ran.code == 25 && ran.said.contains("AZ-ERROR=not-held") && ran.link == OLD && ran.asked.is_empty(), "{}", ran.said);
        let ran = Bed::new(&["server"]).with_old().replace("N=0\nmay_replace() { N=$((N + 1)); [ \"$N\" = 1 ]; }\n");
        assert!(ran.code == 25 && ran.link == OLD && ran.asked.len() == 2, "{}", ran.said);
    }

    #[test]
    fn a_file_with_another_hash_is_never_used() {
        for name in ["wrong", "empty"] {
            let ran = Bed::new(&[name]).apply();
            assert!(ran.code == 21 && ran.said.contains("AZ-ERROR=checksum:stalwart.tar.gz"), "{}", ran.said);
            assert_eq!((ran.link.as_str(), ran.asked), ("", vec![name.to_string()]), "nothing is installed and the tool is not fetched");
        }
    }

    #[test]
    fn a_file_that_is_gone_or_wrong_is_taken_from_the_next_address() {
        for first in ["gone", "wrong"] {
            let ran = Bed::new(&[first, "server"]).apply();
            assert!(ran.code == 0 && ran.link == NEW, "{}", ran.said);
            assert_eq!(ran.asked, [first, "server", "tool"]);
        }
        let ran = Bed::new(&["gone"]).apply();
        assert!(ran.code == 21 && ran.said.contains("AZ-ERROR=download:stalwart.tar.gz") && ran.link.is_empty(), "{}", ran.said);
    }
}
