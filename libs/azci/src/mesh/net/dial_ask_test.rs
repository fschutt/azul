use super::*;
use crate::mesh::net::{
    endpoint::{bind, port_of, Lan},
    keys::Identity,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_machine_says_its_id_and_goes_on_to_answer() {
    let bound = bind(&Identity::generate().unwrap(), None, Lan::Off).await.unwrap();
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port_of(&bound.endpoint).unwrap()));
    // the listener takes connections, as the service does
    let there = bound.endpoint.clone();
    let listener = tokio::spawn(async move {
        while let Some(incoming) = there.accept().await {
            tokio::spawn(async move {
                // drop: the asking side hangs up in the middle, and that is the case under test
                let _ = incoming.await;
            });
        }
    });
    for _ in 0..2 {
        assert_eq!(ask(address).await, Ok(bound.endpoint.id()));
    }
    bound.endpoint.close().await;
    listener.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_port_where_nobody_speaks_quic_gives_an_error() {
    let silent = std::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let why = ask(silent.local_addr().unwrap()).await.unwrap_err();
    assert!(why.contains("asking 127.0.0.1"), "{why}");
}

#[test]
fn only_a_raw_ed25519_key_is_a_key() {
    let id = Identity::generate().unwrap().secret.public();
    let bytes = [BEFORE_THE_KEY.as_slice(), id.as_bytes()].concat();
    assert_eq!(key_of(&CertificateDer::from(bytes.clone())), Some(id));
    for bad in [Vec::new(), bytes[..43].to_vec(), [bytes.as_slice(), &[0]].concat(), vec![0x30; 44]] {
        assert_eq!(key_of(&CertificateDer::from(bad)), None);
    }
}
