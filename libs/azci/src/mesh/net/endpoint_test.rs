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

#[test]
fn a_tag_names_the_network_of_a_serving_machine_and_a_text_that_is_no_tag_names_none() {
    let tag = box_tag("home", "a1b2c3");
    assert_eq!(tag, "azci1:box:home:a1b2c3");
    assert_eq!(parse_tag(&tag), Some(("home".to_string(), "a1b2c3".to_string())));
    assert_eq!(parse_tag(BOX_TAG), Some((String::new(), String::new())));
    for text in ["", "azci1:bo", "azci1:boxx", "azci1:box:home", "azci1:box:home:a1:b2", "azci1:box::a1b2c3", "azci1:box:home:", "other:box:home:a1b2c3"] {
        assert_eq!(parse_tag(text), None, "{text:?}");
    }
    assert!(tag.parse::<UserData>().is_ok(), "a tag of the longest name fits the user data of iroh");
    assert!(box_tag(&"a".repeat(crate::mesh::net::names::MAX_LEN), "a1b2c3").parse::<UserData>().is_ok());
}
