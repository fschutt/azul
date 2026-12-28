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
fn a_name_that_does_not_fit_is_an_error() {
    assert!(named(Path::new("/short")).is_ok());
    assert!(named(Path::new(&format!("/{}", "x".repeat(200)))).is_err());
}
