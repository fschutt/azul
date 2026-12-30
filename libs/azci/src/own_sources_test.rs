#![cfg(unix)]

use std::os::unix::fs::symlink;

use super::*;
use crate::scratch::Scratch;

/// A home with keys, a checkout, a rustup and the folder of azci, below the real path of a new folder.
fn machine(name: &str) -> (Scratch, PathBuf, Private) {
    let scratch = Scratch::new(std::env::temp_dir().join(format!("azci-sources-{name}-{}", std::process::id())));
    fs::create_dir_all(&*scratch).unwrap();
    let base = fs::canonicalize(&*scratch).unwrap();
    for folder in ["home/.ssh/deep", "home/.config/gh", "home/p/.git/objects", "home/p/tools", "home/.rustup/toolchains/stable", "home/.cargo/bin", "home/secret/toolchains", "home/secret/bin", "azci/jobs/x", "azci/toolchains", "azci/bin", "disk/rustup/toolchains", "keys"] {
        fs::create_dir_all(base.join(folder)).unwrap();
    }
    for file in ["home/.cargo/bin/rustup", "home/secret/bin/rustup", "azci/bin/rustup", "home/.ssh/key"] {
        fs::write(base.join(file), file).unwrap();
    }
    let private = Private::with(Some(&base.join("home")), &[base.join("home")], &[base.join("keys")], &[base.join("azci")]);
    (scratch, base, private)
}

fn why(end: Result<impl Sized, NoBox>) -> Hidden {
    match end.map(|_| ()) {
        Err(NoBox::NotShown { why, .. }) => why,
        other => panic!("{other:?}"),
    }
}

#[test]
fn no_box_shows_a_home_keys_azci_or_the_system_and_no_folder_that_holds_them() {
    let (_scratch, base, private) = machine("look");
    let look = |path: &str| why(private.checkout(&base.join(path), Whose::Persons));
    // the last two hold all of it
    for path in ["home", "", "/"] {
        assert_eq!(look(path), Hidden::Home, "{path}");
    }
    for (path, keys) in [("home/.ssh", "home/.ssh"), ("home/.ssh/deep", "home/.ssh"), ("home/.config", "home/.config/gh"), ("home/.config/gh/x", "home/.config/gh"), ("keys/x", "keys")] {
        assert_eq!(look(path), Hidden::Keys(base.join(keys)), "{path}");
    }
    for path in ["azci", "azci/jobs", "azci/jobs/x"] {
        assert_eq!(look(path), Hidden::Azci(base.join("azci")), "{path}");
    }
    for path in ["/etc", "/etc/ssl/private", "/proc/self", "/run/user/1000", "/dev/shm/x", "/usr", "/var"] {
        assert_eq!(look(path), Hidden::System, "{path}");
    }
    for path in ["home/p", "home/p/tools", "home/.sshd", "disk/rustup", "/run/media/me/disk/p", "/srv/p"] {
        assert_eq!(private.checkout(&base.join(path), Whose::Persons), Ok(base.join(path)), "{path}");
    }
    // a place of azci lies in its folder, and its home is still nobody's
    assert_eq!(private.checkout(&base.join("azci/jobs/x"), Whose::Azci), Ok(base.join("azci/jobs/x")));
    assert_eq!(why(private.checkout(&base.join("home"), Whose::Azci)), Hidden::Home);
}

#[test]
fn a_rustup_gives_its_toolchains_and_its_program_and_no_variable_makes_it_give_more() {
    let (_scratch, base, private) = machine("rustup");
    fs::write(base.join("home/.rustup/settings.toml"), "version = \"12\"\ndefault_toolchain = \"stable\"\nprofile = \"a b\"\n[overrides]\n\"/home/me/customer\" = \"nightly\"\n").unwrap();
    let of = |rustup: &str, cargo: &str| private.rustup(&base.join(rustup), &base.join(cargo));
    let theirs = of("home/.rustup", "home/.cargo").unwrap().unwrap();
    assert_eq!((theirs.toolchains, theirs.settings.as_str()), (base.join("home/.rustup/toolchains"), "version = \"12\"\ndefault_toolchain = \"stable\"\n"));
    let (mut text, mut program) = (String::new(), theirs.program);
    program.read_to_string(&mut text).unwrap();
    assert_eq!(text, "home/.cargo/bin/rustup");
    fs::write(base.join("home/.rustup/settings.toml"), "version = ").unwrap();
    assert!(matches!(of("home/.rustup", "home/.cargo"), Err(NoBox::Made(why)) if why.contains("settings.toml")));
    fs::remove_file(base.join("home/.rustup/settings.toml")).unwrap();
    // no toolchains there: the box gets the rustup of azci
    for (rustup, cargo) in [("home", "home/.cargo"), ("home/p", "home/.cargo"), ("home/.ssh", "home/.cargo"), ("home/.rustup", "home"), ("nothing", "home/.cargo")] {
        assert!(of(rustup, cargo).unwrap().is_none(), "{rustup} {cargo}");
    }
    assert_eq!(why(of("azci", "home/.cargo")), Hidden::Azci(base.join("azci")));
    assert_eq!(why(of("home/.rustup", "azci")), Hidden::Azci(base.join("azci")));
    // links of the person are followed, and what they lead to is looked at
    symlink(base.join("disk/rustup"), base.join("home/moved")).unwrap();
    assert_eq!(of("home/moved", "home/.cargo").unwrap().unwrap().toolchains, base.join("disk/rustup/toolchains"));
    fs::create_dir_all(base.join("home/odd/bin")).unwrap();
    symlink("../.ssh", base.join("home/odd/toolchains")).unwrap();
    symlink("../../.ssh/key", base.join("home/odd/bin/rustup")).unwrap();
    assert_eq!(why(of("home/odd", "home/.cargo")), Hidden::Keys(base.join("home/.ssh")));
    assert_eq!(why(of("home/.rustup", "home/odd")), Hidden::Keys(base.join("home/.ssh")));
}

#[test]
fn a_link_that_a_job_put_into_a_checkout_leads_nowhere_by_whatever_name_it_is_reached() {
    let (_scratch, base, private) = machine("links");
    symlink("../secret", base.join("home/p/planted")).unwrap();
    symlink("../../secret/toolchains", base.join("home/p/tools/toolchains")).unwrap();
    // the person's own links lead into the checkout, and there a job has put another one
    symlink("p/planted", base.join("home/out")).unwrap();
    symlink(base.join("home"), base.join("other")).unwrap();
    // another checkout than the one of this job, and the folder of azci
    symlink(base.join("home/secret"), base.join("azci/jobs/x/planted")).unwrap();
    let planted = base.join("home/p/planted");
    for (path, link) in [("home/p/planted", &planted), ("other/p/planted", &planted), ("home/out", &planted), ("home/p/tools", &base.join("home/p/tools/toolchains")), ("azci/jobs/x/planted", &base.join("azci/jobs/x/planted"))] {
        assert!(base.join(path).join("toolchains").is_dir(), "{path}");
        assert_eq!(why(private.rustup(&base.join(path), &base.join("home/.cargo"))), Hidden::Link(link.clone()), "{path}");
        if path != "home/p/tools" {
            assert_eq!(why(private.rustup(&base.join("home/.rustup"), &base.join(path))), Hidden::Link(link.clone()), "{path}");
        }
    }
    // a home that a variable names can be a folder that a job made, and opens no checkout
    fs::create_dir_all(base.join("home/p/made/.rustup")).unwrap();
    symlink("../../../secret/toolchains", base.join("home/p/made/.rustup/toolchains")).unwrap();
    let named = Private::with(Some(&base.join("home")), &[base.join("home/p/made"), base.join("home")], &[], &[base.join("azci")]);
    assert_eq!(why(named.rustup(&base.join("home/p/made/.rustup"), &base.join("home/.cargo"))), Hidden::Link(base.join("home/p/made/.rustup/toolchains")));
    // another repository of the person, also over a link of their own
    fs::create_dir_all(base.join("disk/project/.git")).unwrap();
    fs::create_dir_all(base.join("home/wrong")).unwrap();
    symlink(base.join("disk/project"), base.join("home/wrong/toolchains")).unwrap();
    assert_eq!(why(private.rustup(&base.join("home/wrong"), &base.join("home/.cargo"))), Hidden::Repository);
    // a home that is a repository itself is no checkout of a job
    fs::create_dir_all(base.join("home/.git")).unwrap();
    symlink(base.join("disk/rustup"), base.join("home/moved")).unwrap();
    assert!(private.rustup(&base.join("home/moved"), &base.join("home/.cargo")).unwrap().is_some());
    symlink("round", base.join("disk/round")).unwrap();
    assert!(matches!(private.real(&base.join("disk/round/x")), Err(NoBox::Made(why)) if why.contains("too many links")));
}

#[test]
fn the_folder_of_azci_lies_in_no_checkout() {
    let (_scratch, base, private) = machine("store");
    fs::create_dir_all(base.join("home/p/.azci/box")).unwrap();
    symlink(base.join("disk"), base.join("azci/box")).unwrap();
    symlink("../../azci", base.join("home/p/to-azci")).unwrap();
    for good in ["azci", "azci/box", "home/.azlin"] {
        fs::create_dir_all(base.join(good)).unwrap();
        assert_eq!(private.store(&base.join(good)), Ok(()), "{good}");
    }
    for bad in ["home/p", "home/p/.azci", "home/p/.azci/box"] {
        assert_eq!(private.store(&base.join(bad)), Err(NoBox::StoreInCheckout { store: base.join(bad), top: base.join("home/p") }), "{bad}");
    }
    assert_eq!(why(private.store(&base.join("home/p/to-azci"))), Hidden::Link(base.join("home/p/to-azci")));
}

#[test]
fn a_mount_has_the_real_path_of_its_source_and_no_way_out_of_it() {
    let (_scratch, base, private) = machine("mounts");
    for folder in ["azci/run/programs", "azci/run/rustup", "azci/seen", "azci/tmp", "azci/cargo/registry", "azci/cache", "azci/node", "azci/commits/one/objects"] {
        fs::create_dir_all(base.join(folder)).unwrap();
    }
    fs::write(base.join("azci/run/programs/sudo"), "").unwrap();
    let (files, own, seen, temporary, cargo, cache) = (base.join("home/p"), base.join("azci/run"), base.join("azci/seen"), base.join("azci/tmp"), base.join("azci/cargo"), base.join("azci/cache"));
    let sources = Sources { private: &private, files: &files, whose: Whose::Persons, own: &own, seen: &seen, temporary: &temporary, cargo: &cargo, cache: &cache };
    let from = |source: Source| sources.mount(&source, "/x", How::Read).map(|mount| mount.from().to_path_buf());
    for (source, path) in [
        (Source::Checkout(PathBuf::new()), "home/p"),
        (Source::Checkout(".git".into()), "home/p/.git"),
        (Source::Own("programs/sudo"), "azci/run/programs/sudo"),
        (Source::Own("rustup"), "azci/run/rustup"),
        (Source::Seen, "azci/seen"),
        (Source::Temporary, "azci/tmp"),
        (Source::Cargo(Shared::Registry), "azci/cargo/registry"),
        (Source::Cache, "azci/cache"),
        (Source::Node(base.join("azci/node")), "azci/node"),
        (Source::Objects(base.join("home/p/.git/objects")), "home/p/.git/objects"),
        (Source::Copied(base.join("azci/commits/one/objects")), "azci/commits/one/objects"),
        (Source::Repository(base.join("home/p/.git")), "home/p/.git"),
        (Source::Toolchains(base.join("home/.rustup/toolchains")), "home/.rustup/toolchains"),
    ] {
        assert_eq!(from(source.clone()), Ok(base.join(path)), "{source:?}");
        assert!(!from(source).unwrap().as_os_str().to_string_lossy().ends_with('/'));
    }
    for source in [Source::Checkout("..".into()), Source::Checkout("a/../../x".into()), Source::Checkout("/etc".into()), Source::Objects(base.join("home/p/.git")), Source::Copied(base.join("azci/commits/one")), Source::Toolchains(base.join("home/.rustup")), Source::Toolchains(base.join("home/p/toolchains")), Source::Own("nothing")] {
        assert!(matches!(from(source.clone()), Err(NoBox::Made(_))), "{source:?}");
    }
    assert_eq!(why(from(Source::Repository(base.join("azci/jobs")))), Hidden::Azci(base.join("azci")));
    let home = Sources { files: &base.join("home"), ..sources };
    assert_eq!(why(home.mount(&Source::Checkout(".git".into()), "/x", How::Read)), Hidden::Home);
}

#[test]
fn a_job_of_a_member_writes_only_into_folders_of_its_own() {
    let (_scratch, base, private) = machine("member");
    let (place, leftovers) = crate::own_lane::Place::of_member(&base.join("azci"), "sender", "alice/shop", std::time::Duration::ZERO, &|| false, &mut |_| {}).unwrap();
    let (job, own) = (base.join("azci/jobs/x"), base.join("azci/run"));
    let (seen, temporary, left) = (job.join("seen"), job.join("tmp"), place.dir.with_extension("left"));
    let every = [Shared::Registry, Shared::Git, Shared::Rustup];
    for folder in every.map(|shared| leftovers.cargo().join(shared.folder())).into_iter().chain([place.dir.clone(), leftovers.cache(), seen.clone(), temporary.clone(), own.join("programs")]) {
        fs::create_dir_all(folder).unwrap();
    }
    fs::write(own.join("programs/sudo"), "").unwrap();
    let sources = SourcesOfMember { private: &private, place: &place.dir, own: &own, seen: &seen, temporary: &temporary, leftovers: &leftovers };
    for folder in [OwnFolder::Files, OwnFolder::Temporary, OwnFolder::Seen, OwnFolder::Cache].into_iter().chain(every.map(OwnFolder::Cargo)) {
        let mount = sources.mount(&ForMember::Own(folder), "/x").unwrap();
        assert!([&place.dir, &left, &job].iter().any(|own| mount.from().starts_with(own)), "{folder:?}: {}", mount.from().display());
    }
    for what in [OfMachine::Made("programs/sudo"), OfMachine::Toolchains(base.join("home/.rustup/toolchains"))] {
        assert_eq!(sources.mount(&ForMember::Read(what.clone()), "/x").unwrap().how(), How::Read);
        assert_eq!(sources.mount(&ForMember::Over(what), "/x").unwrap().how(), How::Over);
    }
    // a folder of keys that is called like one of toolchains, and one that the job before put in the place of its cache
    assert!(sources.mount(&ForMember::Read(OfMachine::Toolchains(base.join("home/.ssh/toolchains"))), "/x").is_err());
    fs::remove_dir_all(leftovers.cache()).unwrap();
    symlink(base.join("home/.ssh"), leftovers.cache()).unwrap();
    assert!(sources.mount(&ForMember::Own(OwnFolder::Cache), "/x").is_err());
}

#[test]
fn a_program_for_the_box_is_a_regular_file_that_no_link_leads_to() {
    let (_scratch, base, _) = machine("program");
    assert!(program_of(&base.join("home/.cargo/bin/rustup")).is_ok());
    symlink("rustup", base.join("home/.cargo/bin/link")).unwrap();
    assert!(matches!(program_of(&base.join("home/.cargo/bin/link")), Err(NoBox::Made(_))));
    assert_eq!(why(program_of(&base.join("home/.cargo/bin"))), Hidden::Strange);
}

#[test]
fn the_files_that_settings_read_besides_themselves_are_found() {
    let text = "[core]\n\tpath = no\n[include]\n\tpath = more # why\n\tPath = \"with space\"\n[includeIf \"gitdir:/x\"] path = /full/way\n[user]\n\tpath = no\n";
    assert_eq!(included(text), ["more", "with space", "/full/way"]);
}

#[test]
fn settings_with_a_login_are_told_from_those_without() {
    for text in ["[remote \"o\"]\n\turl = https://me:word@github.com/a/b", "url = HTTPS://word@github.com/a/b", "[http \"https://github.com/\"]\n\textraheader = AUTHORIZATION: basic eA==", "[credential]\n\thelper = store", "[remote \"o\"]\n\tpushurl = http://a@b/", "[remote \"o\"]\n\turl = ssh://me:word@example.org/a", "[x]\n\tmyToken = 1", "no settings"] {
        assert!(holds_a_login(text), "{text}");
    }
    for text in ["", "[remote \"o\"]\n\turl = https://github.com/a/b@c", "[remote \"o\"]\n\turl = git@github.com:a/b", "[remote \"o\"]\n\turl = ssh://git@github.com/a/b", "[remote \"o\"]\n\turl = https://github.com/a/tokenizers", "[branch \"token\"]\n\tremote = o", "[user]\n\temail = me@example.org"] {
        assert!(!holds_a_login(text), "{text}");
    }
}

#[test]
fn what_a_program_reads_of_the_system_holds_no_folder_of_a_person_or_of_azci() {
    let (_scratch, base, private) = machine("system");
    fs::create_dir_all(base.join("system/lib")).unwrap();
    let at = |path: &str| private.system_at(&base.join(path), "/usr");
    let Ok(OfSystem::Mount(mount)) = at("system") else { panic!("{:?}", at("system")) };
    assert_eq!((mount.from(), mount.how()), (base.join("system").as_path(), How::Read));
    // a machine does not have each of them, and a link can lead to a package that is gone
    symlink(base.join("gone"), base.join("dangling")).unwrap();
    for path in ["no-such", "system/lib/no-such/deeper", "dangling"] {
        assert!(matches!(at(path), Ok(OfSystem::Absent)), "{path}");
    }
    // a home, keys or azci in there: no box
    assert_eq!(why(private.system_at(&base, "/usr")), Hidden::Home);
    assert_eq!(why(at("keys")), Hidden::Keys(base.join("keys")));
    assert_eq!(why(at("azci")), Hidden::Azci(base.join("azci")));
    // a link that leads somewhere else shows nobody what lies there
    symlink(base.join("home/p"), base.join("system/link")).unwrap();
    assert!(matches!(at("system/link"), Err(NoBox::Made(why)) if why.contains("home/p")));
}

#[test]
fn a_program_of_the_list_is_one_file_and_none_of_a_home_with_keys_or_of_azci() {
    let (_scratch, base, private) = machine("program");
    fs::write(base.join("home/p/tools/tool"), "tool").unwrap();
    let none = base.join("none");
    let sources = Sources { private: &private, files: &none, whose: Whose::Azci, own: &none, seen: &none, temporary: &none, cargo: &none, cache: &none };
    let shown = |path: &str| sources.mount(&Source::Program(base.join(path)), "/x", How::Read);
    assert_eq!(shown("home/p/tools/tool").unwrap().from(), base.join("home/p/tools/tool"));
    assert!(shown("home/p/tools").is_err(), "a folder is no program");
    assert_eq!(why(shown("home/.ssh/key")), Hidden::Keys(base.join("home/.ssh")));
    assert_eq!(why(shown("azci/bin/rustup")), Hidden::Azci(base.join("azci")));
}
