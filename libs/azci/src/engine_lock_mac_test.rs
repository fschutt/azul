use super::*;
use crate::{engine_lock::Start, scratch::Scratch};
use azlin_syscalls::profile_mac::{checked, open_as_a_whole};

fn place_of(name: &str) -> Scratch {
    // the real path: a name that goes through a link gets one rule more
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().canonicalize().unwrap();
    let folder = Scratch::new(checkout.join("target").join(format!("azci-engine-lock-mac-{name}-{}", std::process::id())));
    for inner in ["work", "node", "loop"] {
        std::fs::create_dir_all(folder.join(inner)).unwrap();
        std::fs::write(folder.join(inner).join("file"), "planted").unwrap();
    }
    folder
}

#[test]
fn no_path_stands_in_the_text_of_the_profile() {
    let place = place_of("text");
    let odd = place.join("a\") (allow default) (literal \"");
    std::fs::create_dir_all(&odd).unwrap();
    let door = Net::Door("127.0.0.1:4711".parse().unwrap());
    let reach = Reach { write: vec![odd.clone()], loopback: Some(place.join("loop")), services: vec![place.join("node/5432")], net: door, ..Reach::nothing(Lock::Mac) };
    let (text, named) = profile(Path::new("/bin/cat"), &reach).unwrap();
    assert!(!text.contains("allow default") && !text.contains("azci-engine-lock"), "{text}");
    assert!(text.contains("(remote tcp \"localhost:4711\")") && !text.contains("udp"), "{text}");
    assert!(named.iter().any(|(_, path)| *path == odd.canonicalize().unwrap()));
    let (service, _) = named.iter().find(|(_, path)| path.ends_with("node/5432")).unwrap();
    for right in ["network-outbound", "file-test-existence"] {
        assert!(text.contains(&format!("(allow {right} (literal (param \"{service}\")))")), "{right}: {text}");
    }
    assert_eq!(text.matches(&format!("\"{service}\"")).count(), 2, "{text}");
}

/// macOS asks for a path as it was written before it follows a link in it.
#[cfg(unix)]
#[test]
fn a_folder_that_is_named_through_a_link_is_known_by_both_names() {
    let place = place_of("names");
    std::fs::create_dir(place.join("real")).unwrap();
    std::fs::rename(place.join("node"), place.join("real/node")).unwrap();
    std::os::unix::fs::symlink(place.join("real"), place.join("link")).unwrap();
    let written = place.join("link/node");
    let (text, named) = profile(Path::new("/bin/cat"), &Reach { read: vec![written.clone()], ..Reach::nothing(Lock::Mac) }).unwrap();
    let name_of = |wanted: &Path| named.iter().find(|(_, path)| path == wanted).map(|(name, _)| name.clone()).unwrap();
    assert!(text.contains(&format!("(allow file-read* file-test-existence (subpath (param \"{}\")))", name_of(&written.canonicalize().unwrap()))), "{text}");
    // by the other name it is found, and not read
    let other = name_of(&written);
    assert!(text.contains(&rule_of_another_name(&other)) && text.matches(&format!("\"{other}\"")).count() == 2, "{text}");
}

/// The files of the system that an engine reads, and the service that it asks for names, by the names that a program writes.
#[test]
fn the_files_of_the_system_have_their_short_names_too() {
    for name in ["etc/hosts", "etc/resolv.conf", "var/run/resolv.conf", "etc/ssl"] {
        assert!(READS.contains(&format!("\"/{name}\"")) && READS.contains(&format!("\"/private/{name}\"")), "{name}");
    }
    assert!(DNS.contains("(allow file-test-existence (literal \"/private/var/run/mDNSResponder\") (literal \"/var/run/mDNSResponder\"))"));
    assert_eq!(checked(DNS), Ok(()));
}

#[test]
fn a_folder_that_an_engine_writes_keeps_its_place_and_is_no_link() {
    let place = place_of("keeps");
    let reach = Reach { write: vec![place.join("work")], cache: Some(place.join("node")), ..Reach::nothing(Lock::Mac) };
    let (text, named) = profile(Path::new("/bin/cat"), &reach).unwrap();
    for (name, _) in named.iter().skip(1) {
        let (opened, kept) = (text.rfind("(subpath (param").unwrap(), text.find(&format!("(deny file-write-unlink (literal (param \"{name}\")))")).unwrap());
        // the last rule that fits counts
        assert!(kept > opened, "{text}");
    }
    #[cfg(unix)]
    {
        // the engine of a step has put a link in the place of the folder
        std::fs::rename(place.join("work"), place.join("old")).unwrap();
        std::os::unix::fs::symlink(place.join("node"), place.join("work")).unwrap();
        assert!(profile(Path::new("/bin/cat"), &reach).unwrap_err().contains("it is a link"));
    }
}

#[test]
fn an_engine_asks_no_service_and_starts_no_program() {
    let (text, _) = profile(Path::new("/bin/cat"), &Reach::nothing(Lock::Mac)).unwrap();
    assert_eq!(checked(&text), Ok(()));
    assert_eq!(open_as_a_whole(&text), ["mach-bootstrap", "dynamic-code-generation"]);
    assert!(text.contains(ENGINE), "the calls that the engine makes at its start: {text}");
    assert!(text.ends_with("(deny process-fork)\n(deny file-write-setugid)\n") && !text.contains("(allow process-fork"), "{text}");
    for word in ["mach-lookup", "mach-register", "network-", "kern.proc", "/private/var/run/syslog"] {
        assert!(!text.contains(word), "{word}: {text}");
    }
}

/// Plain programs of the system in the place of the engine.
#[test]
fn a_program_behind_the_profile_reads_and_writes_only_its_job() {
    let place = place_of("inside");
    let reach = Reach { write: vec![place.join("work")], ..Reach::nothing(Lock::Mac) };
    let worked = |program: &str, words: &[&str], reach: &Reach| {
        let words: Vec<String> = words.iter().map(|word| (*word).to_string()).collect();
        Start::new(Path::new(program), &words, None, reach).unwrap().output().unwrap().status.success()
    };
    let at = |name: &str| place.join(name).display().to_string();
    for (program, words, allowed) in [
        ("/bin/cat", vec![at("work/file")], true),
        ("/bin/cat", vec![at("node/file")], false),
        ("/bin/ls", vec![at("node")], false),
        ("/usr/bin/touch", vec![at("work/new")], true),
        ("/usr/bin/touch", vec![at("node/new")], false),
        ("/bin/cat", vec!["/private/etc/passwd".to_string()], false),
        ("/usr/bin/env", vec!["/usr/bin/true".to_string()], false),
    ] {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        assert_eq!(worked(program, &words, &reach), allowed, "{program} {words:?}");
        assert!(worked(program, &words, &Reach { lock: Lock::Off, ..reach.clone() }), "without the lock: {program} {words:?}");
    }
}
