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
fn the_command_line_needs_all_four_flags() {
    let words = |text: &str| text.split(' ').map(str::to_string).collect::<Vec<_>>();
    assert!(Args::parse(&words("--package a --program php --cache c --socket s")).is_ok());
    assert!(Args::parse(&words("--package a --program php --cache c")).is_err());
    assert!(Args::parse(&words("--package a --program php --cache c --socket s --more x")).is_err());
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
