use super::*;

#[test]
fn an_address_is_read_as_the_kernel_reads_it() {
    let mut address = Address { bytes: [0; LONGEST], length: size_of::<libc::sockaddr_in>() };
    address.bytes[..8].copy_from_slice(&[2, 0, 0x1F, 0x90, 127, 0, 0, 1]);
    assert_eq!(internet(&address), Some("127.0.0.1:8080".parse().unwrap()));
    address.length = 8;
    assert_eq!(internet(&address), None);
    let mut six = Address { bytes: [0; LONGEST], length: size_of::<libc::sockaddr_in6>() };
    six.bytes[..4].copy_from_slice(&[10, 0, 0, 53]);
    six.bytes[23] = 1;
    assert_eq!(internet(&six), Some("[::1]:53".parse().unwrap()));
}

#[test]
fn an_address_is_written_as_it_is_read() {
    for place in ["127.0.0.1:8080", "[::ffff:127.0.0.1]:8080", "[::1]:53"] {
        assert_eq!(internet(&Address::of(place.parse().unwrap())), Some(place.parse().unwrap()));
    }
    assert_eq!((plain("[::ffff:127.0.0.1]:80".parse().unwrap()), plain("[::1]:80".parse().unwrap())), ("127.0.0.1:80".parse().unwrap(), "[::1]:80".parse().unwrap()));
}

#[test]
fn an_app_gets_an_address_of_this_machine_alone() {
    let got = |named: &str, takes: Takes| at_home(named.parse().unwrap(), takes).map(|here| here.to_string());
    for (named, both, six_alone) in [("0.0.0.0:80", "127.0.0.1:80", "127.0.0.1:80"), ("[::]:80", "[::ffff:127.0.0.1]:80", "[::1]:80"), ("[::ffff:0.0.0.0]:80", "[::ffff:127.0.0.1]:80", "[::1]:80"), ("[::1]:80", "[::1]:80", "[::1]:80"), ("127.0.0.1:80", "127.0.0.1:80", "127.0.0.1:80")] {
        assert_eq!((got(named, Takes::Both).as_deref(), got(named, Takes::SixAlone).as_deref()), (Some(both), Some(six_alone)), "{named}");
    }
    for named in ["192.0.2.7:80", "[2001:db8::7]:80", "[::ffff:192.0.2.7]:80", "[fe80::1]:80", "224.0.0.1:80", "255.255.255.255:80"] {
        assert_eq!((got(named, Takes::Both), got(named, Takes::SixAlone)), (None, None), "{named}");
    }
}

#[test]
fn a_name_that_does_not_fit_is_an_error() {
    assert!(named(Path::new("/short")).is_ok());
    assert!(named(Path::new(&format!("/{}", "x".repeat(200)))).is_err());
}
