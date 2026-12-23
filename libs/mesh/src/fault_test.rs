use super::*;

#[test]
fn a_fault_comes_out_of_an_error_of_the_system_as_it_went_in() {
    for fault in [Fault::NotMember, Fault::TooOld, Fault::Late, Fault::Closed, Fault::Odd(Odd::Kind), Fault::NoProof(NoProof::NotSigned)] {
        let said = format!("{fault:?}");
        assert_eq!(format!("{:?}", Fault::from(io::Error::from(fault))), said);
    }
    assert!(matches!(Fault::from(io::Error::from(io::ErrorKind::ConnectionReset)), Fault::Closed));
    assert!(matches!(Fault::from(io::Error::from(io::ErrorKind::WouldBlock)), Fault::Late));
    assert!(matches!(Fault::from(io::Error::from(io::ErrorKind::OutOfMemory)), Fault::Io(_)));
    assert!(matches!(Fault::from(io::Error::new(io::ErrorKind::InvalidData, rustls::Error::NoApplicationProtocol)), Fault::OtherVersion));
    assert!(matches!(Fault::from(io::Error::new(io::ErrorKind::InvalidData, rustls::Error::DecryptError)), Fault::Tls(_)));
}
