use super::*;

fn door(host: &str, port: u16) -> Door {
    Door { host: host.to_string(), port }
}

#[test]
fn a_door_has_an_address_of_its_own_and_two_ports_of_one_host_share_it() {
    let doors = [door("127.0.0.1", 3306), door("api.stripe.com", 443), door("smtp.example.org", 587), door("smtp.example.org", 465)];
    let addresses: Vec<String> = (0..4).map(|at| address_of(&doors, at).to_string()).collect();
    assert_eq!(addresses, ["127.0.0.1", "192.0.2.2", "192.0.2.3", "192.0.2.3"]);
}

#[test]
fn a_name_that_is_no_door_has_no_address_and_an_address_that_is_none_no_way() {
    let tasks = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    tasks.block_on(async {
        let doors = Doors::new(tokio::runtime::Handle::current(), UnixStream::pair().unwrap().0);
        doors.add([door("api.stripe.com", 443)]);
        assert_eq!(doors.resolve("API.stripe.com.", None, None).await.unwrap(), ["192.0.2.1".parse::<IpAddr>().unwrap()]);
        for name in ["evil.example", "stripe.com", "localhost", "169.254.169.254", ""] {
            assert!(doors.resolve(name, None, None).await.is_err(), "{name}");
        }
        let local: SocketAddr = "0.0.0.0:0".parse().unwrap();
        for peer in ["192.0.2.1:80", "192.0.2.2:443", "127.0.0.1:443", "169.254.169.254:80", "1.1.1.1:443"] {
            assert!(matches!(doors.connect_tcp(local, peer.parse().unwrap()).await, Err(NetworkError::ConnectionRefused)), "{peer}");
        }
    });
}

#[test]
fn the_command_line_names_one_program_and_one_task() {
    let parse = |text: &str| Args::parse(&text.split(' ').map(str::to_string).collect::<Vec<_>>()).map(|args| (args.program, args.task));
    let (module, socket) = (PathBuf::from("m.wasm"), PathBuf::from("s"));
    assert_eq!(parse("--package a --program php --cache c --socket s"), Ok((Program::InPackage { file: "a".into(), name: "php".to_string() }, Task::Serve { socket: socket.clone() })));
    assert_eq!(parse("--module m.wasm --cache c --socket s"), Ok((Program::OfTheSite(module.clone()), Task::Serve { socket })));
    assert_eq!(parse("--task compile --module m.wasm --cache c"), Ok((Program::OfTheSite(module.clone()), Task::Compile { module })));
    for wrong in [
        "--package a --program php --cache c",
        "--package a --program php --socket s",
        "--package a --cache c --socket s",
        "--package a --program php --module m.wasm --cache c --socket s",
        "--package a --program php --cache c --socket s --more x",
        "--task compile --package a --program php --cache c",
        "--task compile --module m.wasm --cache c --socket s",
    ] {
        assert!(parse(wrong).is_err(), "{wrong}");
    }
}

#[test]
fn a_program_that_cannot_serve_is_told_why() {
    let folder = crate::testkit::Scratch::new("compile");
    let file = folder.path().join("own.wasm");
    let said = |bytes: &[u8]| {
        fs::write(&file, bytes).unwrap();
        compile(&file, folder.path())
    };
    let broken = |word: own::Word, part: &str| assert!(matches!(&word, own::Word::Broken(why) if why.contains(part)), "{word:?}");
    broken(said(b"(module)"), "no WebAssembly program");
    broken(said(b"\0asm\x01\0\0\0\xff\xff"), "");
    broken(said(b"\0asm\x01\0\0\0"), "no start");
    // (module (import "env" "steal" (func)) (func (export "_start"))): the types, one import, one function, its name and its body
    let head = b"\0asm\x01\0\0\0\x01\x04\x01\x60\0\0".as_slice();
    let import = b"\x02\x0d\x01\x03env\x05steal\0\0".as_slice();
    let tail = |start: u8| [b"\x03\x02\x01\0\x07\x0a\x01\x06_start\0".as_slice(), &[start], b"\x0a\x04\x01\x02\0\x0b".as_slice()].concat();
    broken(said(&[head, import, &tail(1)].concat()), "steal of env");
    assert_eq!(said(&[head, &tail(0)].concat()), own::Word::Compiled);
    // It is there now, and nothing is compiled a second time.
    let written = || fs::read_dir(folder.path()).unwrap().flatten().filter(|entry| entry.path().extension().is_some_and(|end| end == "bin")).count();
    assert_eq!((written(), said(&[head, &tail(0)].concat()), written()), (1, own::Word::Compiled, 1));
}

#[test]
fn the_host_starts_again_by_the_path_of_the_program_while_the_same_file_is_there() {
    let dir = crate::testkit::Scratch::new("again");
    let (path, kept) = (dir.path().join("azrun"), dir.path().join("kept"));
    fs::write(&path, "this version").unwrap();
    // a second name for the same file, as /proc/self/exe is one
    fs::hard_link(&path, &kept).unwrap();
    assert_eq!(again_by(Some(path.clone()), &kept), path);
    // an update puts the next version in its place
    fs::write(dir.path().join("azrun.new"), "next version").unwrap();
    fs::rename(dir.path().join("azrun.new"), &path).unwrap();
    assert_eq!(again_by(Some(path.clone()), &kept), kept);
    fs::remove_file(&path).unwrap();
    assert_eq!(again_by(Some(path), &kept), kept);
    assert_eq!(again_by(None, &kept), kept);
}
