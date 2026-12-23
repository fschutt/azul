use super::*;
use crate::mesh::net::keys::Identity;

/// A UDP port that no process holds at this moment.
fn free_port() -> u16 {
    let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
    socket.local_addr().unwrap().port()
}

/// Binds an endpoint on a port that `pick` names. Another program may take the port between the pick and the bind, so a port
/// that is taken is picked again, up to ten times; the port and the endpoint come back together.
async fn bind_free(pick: &mut dyn FnMut() -> u16) -> (Bound, u16) {
    let mut last = String::new();
    for _ in 0..10 {
        let port = pick();
        match bind_at(&Identity::generate().unwrap(), None, Lan::Off, port).await {
            Ok(bound) => return (bound, port),
            Err(why) => last = why,
        }
    }
    panic!("ten ports in a row were taken: {last}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fixed_port_is_the_port_of_the_endpoint_and_a_second_bind_on_it_says_which() {
    let (first, port) = bind_free(&mut free_port).await;
    assert_eq!(port_of(&first.endpoint), Some(port));
    let why = bind_at(&Identity::generate().unwrap(), None, Lan::Off, port).await.err().expect("the port is taken");
    assert!(why.contains(&format!("UDP port {port}")) && why.contains("azci set port"), "{why}");
    first.endpoint.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_port_that_another_socket_took_after_the_pick_is_picked_again() {
    let holder = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
    let taken = holder.local_addr().unwrap().port();
    let mut picks = vec![free_port(), taken];
    let mut tries = 0;
    let (bound, port) = bind_free(&mut || {
        tries += 1;
        picks.pop().unwrap()
    })
    .await;
    assert_eq!(tries, 2, "the first pick was taken, the second one was free");
    assert_ne!(port, taken);
    assert_eq!(port_of(&bound.endpoint), Some(port));
    bound.endpoint.close().await;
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_relay_that_is_named_is_a_way_to_every_machine_and_without_one_there_is_none() {
    use n0_future::StreamExt;
    let other = Identity::generate().unwrap().secret.public();
    let ways = |relay: Option<&'static str>| async move {
        let bound = bind(&Identity::generate().unwrap(), relay, Lan::Off).await.unwrap();
        let mut found = bound.endpoint.address_lookup().unwrap().resolve(other);
        let mut relays = Vec::new();
        while let Some(item) = found.next().await {
            if let Ok(Ok(item)) = item {
                assert_eq!(item.endpoint_id(), other);
                relays.extend(item.endpoint_info().to_endpoint_addr().relay_urls().map(ToString::to_string));
            }
        }
        drop(found);
        bound.endpoint.close().await;
        relays
    };
    assert_eq!(ways(Some("http://127.0.0.1:9/")).await, ["http://127.0.0.1:9/"]);
    assert!(ways(None).await.is_empty());
    let why = bind(&Identity::generate().unwrap(), Some("https://["), Lan::Off).await.err().expect("no address");
    assert!(why.contains("of ci.toml is not an address"), "{why}");
}
