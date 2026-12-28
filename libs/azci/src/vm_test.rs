use super::*;

fn folder(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("azci-vm-{}-{name}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn nobody_takes_back_what_somebody_asked_for() {
    assert_eq!(Secure::default(), Secure::Off);
    assert_eq!(Secure::Off.or(Secure::Off), Secure::Off);
    for (one, other) in [(Secure::On, Secure::Off), (Secure::Off, Secure::On), (Secure::On, Secure::On)] {
        assert_eq!(one.or(other), Secure::On);
    }
}

#[test]
fn a_device_is_asked_and_not_only_seen() {
    let folder = folder("device");
    assert!(matches!(asked(&folder.join("nothing")), Err(Lack::Device { .. })));
    // it is there, it opens, and it is no KVM
    let file = folder.join("kvm");
    fs::write(&file, "").unwrap();
    assert!(matches!(asked(&file), Err(Lack::Answer(_))));
}

#[test]
fn a_missing_file_is_named() {
    let folder = folder("files");
    assert_eq!(files_in(&folder), Err(Lack::Program(folder.join("firecracker"))));
    fs::write(folder.join("firecracker"), "").unwrap();
    assert_eq!(files_in(&folder), Err(Lack::Kernel(folder.join("kernel"))));
    fs::write(folder.join("kernel"), "").unwrap();
    assert!(files_in(&folder).is_ok());
}

#[test]
fn the_words_say_the_number_of_locks() {
    assert_eq!(Locks::Three.words(), "3 locks (own virtual machine)");
    assert_eq!(Locks::Two(Lack::Right).words(), "2 locks");
    assert!(Lack::Device { rented: true }.to_string().contains("provider"));
}
