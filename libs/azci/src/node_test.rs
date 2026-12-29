use super::*;
use crate::scratch::Scratch;

#[test]
fn a_target_is_user_at_host_and_maybe_a_port() {
    assert_eq!(parse_target("me@box"), Ok(("me@box".to_string(), 22)));
    assert_eq!(parse_target("me@127.0.0.1:5022"), Ok(("me@127.0.0.1".to_string(), 5022)));
    for bad in ["box", "me@", "@box", "me@box:x", "-oProxyCommand=x@box", "me@bo x"] {
        assert!(parse_target(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_machine_is_added_with_the_key_that_ssh_would_take_when_none_is_named() {
    let words = |line: &str| line.split_whitespace().map(str::to_string).collect::<Vec<_>>();
    let told = AddArgs::parse(&words("me@box --name box")).unwrap();
    assert_eq!((told.target.as_str(), told.key.as_deref(), told.name.as_deref()), ("me@box", None, Some("box")));
    assert_eq!(AddArgs::parse(&words("me@box --key k")).unwrap().key.as_deref(), Some("k"));
    assert!(AddArgs::parse(&words("me@box --key")).is_err() && AddArgs::parse(&words("--key k")).is_err());

    let home = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-usual-key-{}", std::process::id())));
    fs::create_dir_all(home.join(".ssh")).unwrap();
    assert!(usual_key(&home).unwrap_err().contains("--key FILE"), "nothing there: the way out is named");
    fs::write(home.join(".ssh/id_rsa"), "x").unwrap();
    assert!(usual_key(&home).unwrap().ends_with(".ssh/id_rsa"));
    fs::write(home.join(".ssh/id_ed25519"), "x").unwrap();
    assert!(usual_key(&home).unwrap().ends_with(".ssh/id_ed25519"), "the newer kind first");
}

#[cfg(target_os = "macos")]
#[test]
fn a_file_with_bsd_flags_is_packed_for_another_machine_with_the_flags_left_out() {
    let dir = Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-node-tar-{}", std::process::id())));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("f"), "x").unwrap();
    assert!(Command::new("chflags").arg("hidden").arg(dir.join("f")).status().unwrap().success());
    let packed = |flags: &[&str]| {
        let out = Command::new("tar").arg("-C").arg(&dir).args(flags).args(["--no-xattrs", "-cf", "-", "f"]).env("COPYFILE_DISABLE", "1").output().unwrap();
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout).contains("fflags")
    };
    assert!(packed(&[]), "the file carries its flags when every flag is given");
    assert!(!packed(tar_create_flags()));
}

#[test]
fn only_a_mac_leaves_the_bsd_flags_out_of_the_tar_it_sends() {
    assert_eq!(tar_create_flags(), if cfg!(target_os = "macos") { &["--no-fflags"][..] } else { &[][..] });
}

#[test]
fn a_node_survives_its_text() {
    let node = Node {
        name: "vm".to_string(),
        login: "me@127.0.0.1".to_string(),
        port: 5022,
        key: PathBuf::from("/home/me/a key=1"),
        control: None,
        pins: None,
        kex: Default::default(),
    };
    assert_eq!(Node::parse("vm", &node.to_text()), Some(node));
    assert_eq!(Node::parse("vm", "port=1\n"), None);
    assert!(key_path_fits(Path::new("/keys/a\nkex=classical")).is_err() && key_path_fits(Path::new("/keys/a b")).is_ok());
}

#[test]
fn a_node_name_cannot_leave_the_folder() {
    assert!(valid_name("lima-1.local"));
    for bad in ["", "..", "a/b", "-x", ".hidden"] {
        assert!(!valid_name(bad), "{bad}");
    }
}

#[test]
fn a_machine_is_linux_or_a_mac_on_x86_64_or_aarch64() {
    assert_eq!(machine_of("Linux x86_64\n"), Ok(("linux", "x86_64")));
    assert_eq!(machine_of("Linux aarch64\n"), Ok(("linux", "aarch64")));
    assert_eq!(machine_of("Darwin arm64\n"), Ok(("macos", "aarch64")));
    assert_eq!(machine_of("Darwin x86_64\n"), Ok(("macos", "x86_64")));
    for bad in ["Linux riscv64", "Darwin", "FreeBSD amd64", "", "MINGW64_NT-10.0 x86_64"] {
        let why = machine_of(bad).unwrap_err();
        assert!(why.contains("Linux or a Mac"), "{why}");
    }
}

#[test]
fn the_program_of_a_node_is_named_for_its_system() {
    assert_eq!(program_name("linux", "aarch64"), "azci-aarch64-unknown-linux-musl");
    assert_eq!(program_name("macos", "aarch64"), "azci-aarch64-apple-darwin");
    assert_eq!(program_name("macos", "x86_64"), "azci-x86_64-apple-darwin");
}

#[test]
fn a_job_with_variables_names_var_bytes_when_the_node_ends_with_a_failure() {
    let plain = start_failure("box", &"exit status: 2", 0);
    assert_eq!(plain, "node box did not start the job: azci on the node ended with exit status: 2");
    let with = start_failure("box", &"exit status: 2", 17);
    assert!(with.starts_with(&plain), "{with}");
    assert!(with.ends_with("; the job has variables, which go to the node with --var-bytes (protocol 3)"), "{with}");
    assert!(crate::update::PROTO >= 3, "a node that reports a protocol below 3 fails on --var-bytes");
}

#[test]
fn the_variables_of_a_job_go_over_stdin_and_the_command_line_shows_no_value() {
    let mut spec = Spec { command: "make test".to_string(), ..Spec::default() };
    spec.variables = vec![("TOKEN_KIND".to_string(), "value with a space and a\nnew line".to_string()), ("EMPTY".to_string(), String::new()), ("SIGN".to_string(), "a=b".to_string())];
    let packed = pack_variables(&spec.variables).unwrap();
    assert!(pack_variables(&[("A".to_string(), "a\0B\0c".to_string())]).is_err());
    assert_eq!(unpack_variables(&packed).unwrap(), spec.variables);
    let args = receive_args(&spec, 0, packed.len());
    assert!(args.iter().all(|a| !a.contains("a space") && !a.contains("a=b") && a != "--var"), "{args:?}");
    assert!(args.windows(2).any(|w| w[0] == "--var-bytes" && w[1] == packed.len().to_string()), "{args:?}");
    assert!(!receive_args(&spec, 0, 0).contains(&"--var-bytes".to_string()), "a job of an empty set of variables has a stream of zero bytes");
    assert_eq!(args.last().map(String::as_str), Some(crate::tool_use::handed_command("make test").as_str()));
    assert!(!args.contains(&"--memory-mb".to_string()));
    let args = receive_args(&Spec { memory_mb: Some(8192), ..spec.clone() }, 0, 0);
    assert!(args.windows(2).any(|w| w[0] == "--memory-mb" && w[1] == "8192"), "{args:?}");
    assert_eq!(unpack_variables(b"").unwrap(), Vec::<(String, String)>::new());
    for damaged in [&b"NAME\0value"[..], b"NAME\0", b"=x\0v\0", b"A=B\0v\0", b"\0v\0", b"\xff\0v\0"] {
        assert!(unpack_variables(damaged).is_err(), "{damaged:?}");
    }
}

#[test]
fn a_node_file_with_a_login_that_ssh_reads_as_an_option_is_damaged_and_the_login_follows_two_dashes() {
    let bad = "login=-oProxyCommand=touch x@h\nport=22\nkey=/k\n";
    assert!(Node::parse("n", bad).is_none());
    assert!(Node::parse("n", "login=me@box\nport=22\nkey=/k\n").is_some());
    let node = Node::parse("n", "login=me@box\nport=2222\nkey=/k\n").unwrap();
    let args: Vec<String> = node.ssh("true").get_args().map(|a| a.to_string_lossy().into_owned()).collect();
    let at = args.iter().position(|a| a == "me@box").unwrap();
    assert_eq!(args[at - 1], "--", "{args:?}");
    assert_eq!(args[at + 1], "true");
}

fn scratch(name: &str) -> Scratch {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-node-{name}-{}-{nanos}", std::process::id())))
}

fn node_in(control: Option<PathBuf>, port: u16) -> Node {
    Node { name: "n".to_string(), login: "me@box".to_string(), port, key: PathBuf::from("/k"), control, pins: None, kex: Default::default() }
}

fn args_of(command: &Command) -> Vec<String> {
    command.get_args().map(|a| a.to_string_lossy().into_owned()).collect()
}

#[test]
fn every_command_of_a_node_offers_ssh_the_post_quantum_key_exchanges_only() {
    let has = |args: &[String], option: &str| args.windows(2).any(|w| w[0] == "-o" && w[1] == option);
    let strict = node_in(None, 22);
    let args = args_of(&strict.ssh("true"));
    assert!(has(&args, "KexAlgorithms=mlkem768x25519-sha256,sntrup761x25519-sha512,sntrup761x25519-sha512@openssh.com"), "{args:?}");
    assert!(has(&args_of(&strict.azci(&["status".to_string()])), "KexAlgorithms=mlkem768x25519-sha256,sntrup761x25519-sha512,sntrup761x25519-sha512@openssh.com"));
    // the exchanges this ssh knows, and with the flag the classical default after them
    let known = Some(vec!["curve25519-sha256".to_string(), "mlkem768x25519-sha256".to_string()]);
    let classical = Node { kex: Kex { allow_classical: true, known: known.clone() }, ..node_in(None, 22) };
    assert!(has(&args_of(&classical.ssh("true")), "KexAlgorithms=^mlkem768x25519-sha256"));
    let pq = Node { kex: Kex { allow_classical: false, known }, ..node_in(None, 22) };
    assert!(has(&args_of(&pq.ssh("true")), "KexAlgorithms=mlkem768x25519-sha256"));
    let args = args_of(&pq.ssh("true"));
    assert_eq!(args[args.len() - 3], "--", "the options stay in front of the login: {args:?}");
}

#[test]
fn the_commands_of_a_node_share_one_connection_when_the_name_of_the_socket_fits() {
    let folder = Path::new("/home/me/.azlin/ci/ssh");
    let options = node_in(None, 22).mux_options(folder);
    assert_eq!(options.len(), 3, "{options:?}");
    assert_eq!(options[0], "ControlMaster=auto");
    assert!(options[1].starts_with("ControlPath=/home/me/.azlin/ci/ssh/cm-"), "{options:?}");
    assert_eq!(options[2], "ControlPersist=60");
    // the same node gives the same socket, another port another one
    assert_eq!(node_in(None, 22).mux_options(folder), options);
    assert_ne!(node_in(None, 2222).mux_options(folder), options);
    // a folder that leaves no room for the name: every command makes its own connection
    let deep = PathBuf::from(format!("/{}/ssh", "x".repeat(100)));
    assert!(node_in(None, 22).mux_options(&deep).is_empty());
}

#[test]
fn a_node_with_a_store_makes_the_folder_of_its_sockets_and_names_the_socket_in_the_command() {
    let keep = scratch("mux-folder");
    let folder = keep.to_path_buf().join("ssh");
    let node = node_in(Some(folder.clone()), 22);
    let args = args_of(&node.ssh("true"));
    assert!(folder.is_dir(), "the folder of the sockets is made");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
    }
    let named = args.iter().any(|a| a.starts_with("ControlPath="));
    assert_eq!(named, !node.mux_options(&folder).is_empty(), "{args:?}");
    // a node without a store has no folder to name
    assert!(!args_of(&node_in(None, 22).ssh("true")).iter().any(|a| a.starts_with("ControlPath=")));
}

#[test]
fn a_caller_with_its_own_control_socket_keeps_it_and_the_node_adds_none() {
    let keep = scratch("mux-own");
    let node = node_in(Some(keep.to_path_buf().join("ssh")), 22);
    let own = vec!["ControlPath=/own/socket".to_string(), "ControlMaster=auto".to_string()];
    let args = args_of(&node.azci_with(&own, &["status".to_string()]));
    let paths: Vec<&String> = args.iter().filter(|a| a.starts_with("ControlPath=")).collect();
    assert_eq!(paths, ["ControlPath=/own/socket"], "{args:?}");
    assert!(!keep.to_path_buf().join("ssh").exists(), "the folder of the node is left alone");
}

#[test]
fn a_root_that_fits_keeps_its_sockets_in_its_own_ssh_folder() {
    let root = Path::new("/home/me/.azlin/ci");
    assert_eq!(control_folder(root, Some(Path::new("/home/me"))), Ok(PathBuf::from("/home/me/.azlin/ci/ssh")));
    assert_eq!(mux_off_line(root, Some(Path::new("/home/me"))), None);
}

#[test]
fn a_root_too_deep_for_a_socket_gets_a_short_folder_under_the_home_that_one_root_keeps() {
    let home = Path::new("/home/me");
    let deep = PathBuf::from(format!("/{}/home", "x".repeat(100)));
    let folder = control_folder(&deep, Some(home)).unwrap();
    assert!(folder.starts_with("/home/me/.azlin/ssh/"), "{}", folder.display());
    assert_eq!(folder.file_name().unwrap().len(), 8, "{}", folder.display());
    assert_eq!(control_folder(&deep, Some(home)), Ok(folder.clone()), "one root keeps one folder");
    let other = PathBuf::from(format!("/{}/other", "x".repeat(100)));
    assert_ne!(control_folder(&other, Some(home)), Ok(folder.clone()), "another root another folder");
    // the sockets of a node in that folder fit
    assert!(node_in(None, 22).mux_options(&folder).len() == 3);
    assert_eq!(mux_off_line(&deep, Some(home)), None);
}

#[test]
fn a_root_and_a_home_that_are_both_too_deep_give_one_line_that_says_why_mux_is_off() {
    let deep = PathBuf::from(format!("/{}/home", "x".repeat(100)));
    let deep_home = PathBuf::from(format!("/{}", "h".repeat(100)));
    let line = mux_off_line(&deep, Some(&deep_home)).unwrap();
    assert!(line.starts_with("ssh mux off: the folders /"), "{line}");
    assert!(line.contains("too long for the name of a socket (at most 70 bytes)"), "{line}");
    assert!(!line.contains('\n'), "one line: {line}");
    let none = mux_off_line(&deep, None).unwrap();
    assert!(none.starts_with("ssh mux off: ") && none.contains("no home folder"), "{none}");
}

#[test]
fn a_node_of_a_deep_store_shares_its_connection_through_the_short_folder() {
    let Some(home) = user_home() else { return };
    let keep = scratch("mux-deep");
    let store = Store { root: keep.to_path_buf() };
    fs::create_dir_all(store.root.join("nodes")).unwrap();
    fs::write(store.root.join("nodes").join("n"), "login=me@box\nport=22\nkey=/k\n").unwrap();
    let node = Node::load(&store, "n").unwrap();
    let folder = node.control.clone().expect("a folder for the sockets");
    // the root of a test is too deep for a socket name (a path with `..` in the target folder): the short folder under the home serves
    if socket_fits(&store.root.join("ssh")) {
        assert_eq!(folder, store.root.join("ssh"));
    } else {
        assert!(folder.starts_with(home.join(".azlin/ssh")), "{}", folder.display());
    }
    assert_eq!(node.mux_options(&folder).len(), 3, "{}", folder.display());
}

#[test]
fn a_join_ends_with_what_the_probe_of_the_node_said_about_the_device() {
    let vps = "cores=8\nmemory_mb=16384\nos=linux\narch=x64\ntools=git\nkvm=no\nkvm_why=there is no /dev/kvm on this machine\n";
    let boxed = "cores=16\nmemory_mb=65536\nos=linux\narch=x64\ntools=git\nkvm=yes\nkvm_why=/dev/kvm opens for reading and writing by this user\n";
    assert_eq!(kvm_line("azbuild-vps1", Some(vps)), "/dev/kvm on azbuild-vps1: kvm no: there is no /dev/kvm on this machine");
    assert_eq!(kvm_line("box", Some(boxed)), "/dev/kvm on box: kvm yes: /dev/kvm opens for reading and writing by this user");
    assert!(kvm_line("far", None).contains("the node gave no answer"), "{}", kvm_line("far", None));
    assert!(kvm_line("far", Some("hello")).contains("the node gave no answer"));
}


#[test]
fn a_host_key_that_was_confirmed_in_the_store_is_the_only_one_ssh_takes() {
    let dir = scratch("pins");
    let root = dir.join("a store");
    fs::create_dir_all(root.join("nodes")).unwrap();
    fs::write(root.join("nodes/web1"), "login=me@Web1.example\nport=2222\nkey=/k\n").unwrap();
    let store = Store { root: root.clone() };
    let has = |args: &[String], option: &str| args.windows(2).any(|w| w[0] == "-o" && w[1] == option);

    // no file, and a file with other hosts or the same host on another port: the rule of the user's own file
    let open = Node::load(&store, "web1").unwrap();
    assert_eq!(open.pins, None);
    assert!(has(&args_of(&open.ssh("true")), "StrictHostKeyChecking=accept-new"));
    fs::write(root.join("known_hosts"), "web1.example ssh-ed25519 AAAA\n[other]:2222 ssh-ed25519 AAAA\n").unwrap();
    assert_eq!(Node::load(&store, "web1").unwrap().pins, None);

    // the host has its line: that file only, and no key beside it
    fs::write(root.join("known_hosts"), "[other]:2222 ssh-ed25519 AAAA\n[web1.example]:2222 ssh-ed25519 AAAA\n").unwrap();
    let pinned = Node::load(&store, "web1").unwrap();
    let args = args_of(&pinned.ssh("true"));
    assert!(has(&args, "StrictHostKeyChecking=yes"), "{args:?}");
    assert!(has(&args, &format!("UserKnownHostsFile=\"{}\"", root.join("known_hosts").display())), "{args:?}");
    assert!(args.iter().any(|a| a.starts_with("GlobalKnownHostsFile=")), "{args:?}");
    assert!(has(&args, "HostKeyAlias=[Web1.example]:2222"), "{args:?}");
    assert!(!args_of(&open.ssh("true")).iter().any(|a| a.starts_with("HostKeyAlias=")), "without a pin the user's own config decides");
    assert!(!args.iter().any(|a| a.contains("accept-new")), "{args:?}");
    assert_ne!(pinned.control_path(Path::new("/s")), open.control_path(Path::new("/s")), "a connection from before the pin is not used again");

    // a file that cannot be read as one is no reason to take a new key
    fs::remove_file(root.join("known_hosts")).unwrap();
    fs::create_dir(root.join("known_hosts")).unwrap();
    assert!(Node::load(&store, "web1").unwrap().pins.is_some());
}
