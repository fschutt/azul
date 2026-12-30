//! What the box of a program of the list is made of. The box itself is tried on a Linux machine.
use super::*;
use crate::scratch::Scratch;

fn folder(name: &str) -> (Scratch, PathBuf) {
    let scratch = Scratch::new(std::env::temp_dir().join(format!("azci-listed-{name}-{}", std::process::id())));
    fs::create_dir_all(&*scratch).unwrap();
    let base = fs::canonicalize(&*scratch).unwrap();
    (scratch, base)
}

fn program<'a>(base: &'a Path, name: &'a str, path: &'a Path) -> Program<'a> {
    Program { store: base, job: base, work: base, repo: "alice/shop", name, path, beside: &[], stop: &|| false }
}

#[test]
fn a_program_of_the_system_brings_no_folder_and_one_beside_it_brings_its_own_file_only() {
    let (_scratch, base) = folder("plain");
    let guarded = Private::of(&base.join("azci"));
    let with = With::of(&program(&base, "tar", Path::new("/usr/bin/tar")), &guarded).unwrap();
    assert!(matches!(with, With::System) && with.folders(Path::new("/usr/bin/tar")).is_empty());
    assert_eq!(with.inside(Path::new("/usr/bin/tar")), "/usr/bin/tar");
    let tool = base.join("tools/tool");
    let with = With::of(&program(&base, "tool", &tool), &guarded).unwrap();
    let folders = with.folders(&tool);
    let [(Source::Program(from), to, How::Read)] = folders.as_slice() else { panic!("{} folders", folders.len()) };
    assert_eq!((from, to.as_str()), (&tool, tool.to_str().unwrap()));
}

#[test]
fn a_cargo_of_rustup_gets_the_toolchains_and_no_other_file_of_the_home() {
    let (_scratch, base) = folder("rustup");
    for folder in ["home/.cargo/bin", "home/.rustup/toolchains/stable"] {
        fs::create_dir_all(base.join(folder)).unwrap();
    }
    let path = base.join("home/.cargo/bin/rustup");
    fs::write(&path, "rustup").unwrap();
    fs::write(base.join("home/.cargo/credentials.toml"), "secret").unwrap();
    let with = With::of(&program(&base, "cargo", &path), &Private::of(&base.join("azci"))).unwrap();
    assert_eq!(with.inside(&path), "/opt/azci/rust/rustup");
    let folders = with.folders(&path);
    let [(Source::Own("rustup"), settings, How::Over), (Source::Toolchains(from), toolchains, How::Over)] = folders.as_slice() else { panic!("{} folders", folders.len()) };
    assert_eq!((settings.as_str(), toolchains.as_str()), (format!("{HOME}/.rustup").as_str(), format!("{HOME}/.rustup/toolchains").as_str()));
    assert_eq!(*from, base.join("home/.rustup/toolchains"));
    // a cargo that builds finds its rustc in the same place
    let variables: BTreeMap<_, _> = with.variables().into_iter().collect();
    assert_eq!(variables["RUSTUP_HOME"], format!("{HOME}/.rustup"));
    assert!(variables["PATH"].starts_with("/opt/azci/rust:"), "{}", variables["PATH"]);
}

#[test]
fn a_program_gets_five_variables_and_none_of_this_process() {
    let names: Vec<&str> = With::System.variables().into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["HOME", "TMPDIR", "LANG", "TERM", "PATH"]);
}

#[test]
fn a_limit_of_the_line_is_taken_within_what_the_machine_gives() {
    let small = limits_of(&[Beside::Kvm, Beside::Host("static.crates.io".to_string())]).unwrap();
    let longer = limits_of(&[Beside::Size("minutes=120".to_string())]).unwrap();
    assert_eq!((longer.minutes, longer.memory), (120, small.memory));
    // no word gives a program all of the machine
    let most = limits_of(&[Beside::Size("minutes=100000".to_string()), Beside::Size("memory=100000000".to_string())]).unwrap();
    assert!(most.minutes < 100_000 && most.memory < 100_000_000, "{}", most.text());
}

#[test]
fn the_lowest_layer_has_the_links_of_the_machine_and_two_accounts() {
    let (_scratch, base) = folder("lowest");
    let layer = lowest(&base, &[("/bin", PathBuf::from("usr/bin")), ("/etc/alternatives", PathBuf::from("/usr/share/alternatives"))]).unwrap();
    assert_eq!(fs::read_link(layer.join("bin")).unwrap(), Path::new("usr/bin"));
    assert_eq!(fs::read_link(layer.join("etc/alternatives")).unwrap(), Path::new("/usr/share/alternatives"));
    let accounts = fs::read_to_string(layer.join("etc/passwd")).unwrap();
    assert_eq!(accounts.lines().map(|line| line.split(':').next().unwrap()).collect::<Vec<_>>(), ["root", "nobody"]);
    assert!(layer.join("root").is_dir() && layer.join("var/tmp").is_dir());
}
