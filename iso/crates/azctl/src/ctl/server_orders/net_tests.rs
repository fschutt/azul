//! A change of the network of a server, when the way to the server breaks at each possible moment.

use azinit::contract::orders::{Filter, PrivateNet};
use azlin_proto::node_toml::{Vswitch, DEFAULT_VSWITCH_MTU};
use azlin_proto::placement::fixture;

use super::super::bed::{Fate, Server};
use super::*;

/// Three tries, one right after the other.
const SHORT: Patience = Patience {
    most: Duration::from_millis(40),
    pause: Duration::from_millis(20),
};

const ON: NetChange = NetChange::Firewall(Filter::On);

async fn change(server: &Server, change: &NetChange) -> anyhow::Result<Changed> {
    let mut desk = server.desk(&fixture::map_key(1));
    set(&mut desk, change, SHORT).await
}

fn stays(server: &Server, changed: anyhow::Result<Changed>) {
    let Changed::Stays(Some(net)) = changed.unwrap() else {
        panic!("the change is there, and the server says so");
    };
    assert!(ON.is_seen_in(&net));
    let inside = server.inside();
    assert_eq!((inside.net.filter, inside.undo), (Filter::On, Undo::Quiet));
}

#[tokio::test]
async fn a_change_stays_because_azctl_gets_in_again_and_says_yes() {
    let server = Server::new([]);
    stays(&server, change(&server, &ON).await);
    let had = &server.inside().had;
    assert_eq!(had, &["set-firewall", "keep", "look-at-net"]);
}

/// The new firewall cut the connection over which the answer would have come.
#[tokio::test]
async fn a_change_whose_answer_gets_lost_is_not_made_twice() {
    let server = Server::new([Fate::AnswerLost]);
    stays(&server, change(&server, &ON).await);
    let had = &server.inside().had;
    assert_eq!(had, &["set-firewall", "keep", "look-at-net"]);
}

#[tokio::test]
async fn a_yes_whose_answer_gets_lost_was_a_yes() {
    let server = Server::new([Fate::Arrives, Fate::AnswerLost]);
    stays(&server, change(&server, &ON).await);
}

/// The private network has the wrong number, for example.
#[tokio::test]
async fn who_does_not_get_in_again_says_no_yes_and_hears_that_the_server_helps_itself() {
    let cut_off = std::iter::repeat_n(Fate::NoWayIn, 100);
    let server = Server::new(std::iter::once(Fate::Arrives).chain(cut_off));
    let why = change(&server, &ON).await.unwrap_err();
    assert_eq!(out::kind_of(&why), out::UNREACHABLE);
    let says = why.to_string();
    assert!(
        says.contains("puts the settings from before back"),
        "{says}"
    );
    let inside = server.inside();
    assert_eq!(inside.had, ["set-firewall"]);
    assert!(matches!(inside.undo, Undo::Waits { .. }));
}

/// The yes arrives, its answer gets lost, and after that nothing comes through any more. The change stays on the server, so nobody may hear that it goes
/// back by itself.
#[tokio::test]
async fn who_never_hears_what_became_of_the_yes_is_not_told_that_the_change_goes_back() {
    let cut_off = std::iter::repeat_n(Fate::NoWayIn, 100);
    let fates = [Fate::Arrives, Fate::AnswerLost].into_iter();
    let server = Server::new(fates.chain(cut_off));
    let why = change(&server, &ON).await.unwrap_err();
    assert_eq!(out::kind_of(&why), out::UNREACHABLE);
    let says = why.to_string();
    assert!(!says.contains("from before back"), "{says}");
    assert!(says.contains("then the change stays"), "{says}");
    let inside = server.inside();
    assert_eq!((inside.net.filter, inside.undo), (Filter::On, Undo::Quiet));
}

/// The same loss, and then azctl gets in once more and hears that the change still waits. So the lost yes had not arrived.
#[tokio::test]
async fn a_change_that_still_waits_had_no_yes() {
    let first = [
        Fate::Arrives,
        Fate::NeverArrives,
        Fate::Arrives,
        Fate::NoWayIn,
    ];
    let cut_off = std::iter::repeat_n(Fate::NoWayIn, 100);
    let server = Server::new(first.into_iter().chain(cut_off));
    let why = change(&server, &ON).await.unwrap_err();
    assert!(why.to_string().contains("from before back"), "{why}");
    assert!(matches!(server.inside().undo, Undo::Waits { .. }));
}

#[tokio::test]
async fn a_yes_that_comes_too_late_is_no_success() {
    let server = Server::new([Fate::Arrives, Fate::TooLate]);
    let why = change(&server, &ON).await.unwrap_err();
    assert_eq!(out::kind_of(&why), out::FAILED);
    assert!(why.to_string().contains("in time"), "{why}");
    assert_eq!(server.inside().net.filter, Filter::Off);
}

#[tokio::test]
async fn a_change_that_never_arrived_is_not_called_one() {
    let server = Server::new([Fate::NeverArrives]);
    let why = change(&server, &ON).await.unwrap_err();
    assert!(why.to_string().contains("is not there"), "{why}");
    let inside = server.inside();
    assert_eq!(inside.net.filter, Filter::Off);
    assert!(!inside.had.contains(&"set-firewall"));
}

#[tokio::test]
async fn settings_that_were_there_already_need_no_yes() {
    let server = Server::new([]);
    let off = NetChange::Firewall(Filter::Off);
    let changed = change(&server, &off).await.unwrap();
    assert!(matches!(changed, Changed::WasSo(Some(_))));
    assert_eq!(server.inside().had, ["set-firewall", "look-at-net"]);
}

#[tokio::test]
async fn a_private_network_that_no_server_can_have_goes_nowhere() {
    let server = Server::new([]);
    let impossible = NetChange::Vswitch(PrivateNet::Is(Vswitch {
        vlan_id: 0,
        address: "no address".to_string(),
        mtu: DEFAULT_VSWITCH_MTU,
        iface: None,
    }));
    let why = change(&server, &impossible).await.unwrap_err();
    assert_eq!(out::kind_of(&why), out::USAGE);
    assert!(server.inside().had.is_empty());
}
