use super::*;
use crate::mesh::net::keys::Identity;

/// A UDP port that no process holds at this moment.
fn free_port() -> u16 {
    let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
    socket.local_addr().unwrap().port()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fixed_port_is_the_port_of_the_endpoint_and_a_second_bind_on_it_says_which() {
    let port = free_port();
    let first = bind_at(&Identity::generate().unwrap(), None, Lan::Off, port).await.unwrap();
    assert_eq!(port_of(&first.endpoint), Some(port));
    let why = bind_at(&Identity::generate().unwrap(), None, Lan::Off, port).await.err().expect("the port is taken");
    assert!(why.contains(&format!("UDP port {port}")) && why.contains("azci set port"), "{why}");
    first.endpoint.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_port_the_system_picks_one_each_time() {
    let one = bind(&Identity::generate().unwrap(), None, Lan::Off).await.unwrap();
    let two = bind(&Identity::generate().unwrap(), None, Lan::Off).await.unwrap();
    assert_ne!(port_of(&one.endpoint), port_of(&two.endpoint));
    one.endpoint.close().await;
    two.endpoint.close().await;
}
