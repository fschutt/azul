//! AzCalendar starts AzMeet with the link of a meeting while AzMeet is open: the open window has to get that link.

use azul_storage::testing::TempDir;

use super::*;
use crate::args::parse;

const LINK: &str = "azlin://meet/0123456789abcdefghjkmnpqrs#tvwxyz0123456789abcdefghjk";
const SERVER: &str = "https://meet.example.com";

fn nothing(_: &str) -> Option<String> {
    None
}

fn started(argv: &[&str], env: impl Fn(&str) -> Option<String>) -> Wish {
    Wish::of_start(&parse(argv.iter().copied()).expect("switches of AzMeet"), env)
}

fn room(link: &str, server: Option<&str>) -> Wish {
    Wish::Room { link: link.to_string(), at: server.map_or(At::OfTheWindow, |server| At::Server(server.to_string())) }
}

/// Two starts on one folder, without a window. The link and the server are given as AzCalendar gives them (`meeting::join_env`,
/// `meeting::join_args`).
#[test]
fn the_link_of_a_second_start_reaches_the_window_that_is_open() {
    let calendar = |var: &str| match var {
        "AZMEET_JOIN" => Some(LINK.to_string()),
        "AZMEET_WORKER" => Some(SERVER.to_string()),
        _ => None,
    };
    let wish = started(&["--worker", SERVER], calendar);
    let dir = TempDir::new("meet-second-start");
    let Start::First(window) = begin(&dir.0, &Wish::Window) else {
        panic!("nobody has the folder");
    };
    let asked = std::thread::scope(|scope| {
        let second = scope.spawn(|| begin(&dir.0, &wish));
        let mut asked = Vec::new();
        while asked.is_empty() && !second.is_finished() {
            asked = window.asked();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(matches!(second.join(), Ok(Start::IsOpen)), "the second one ends");
        asked
    });
    let [one_program::Asked::Wish(text)] = asked.as_slice() else {
        panic!("the window is asked for the room, not only to the front: {asked:?}");
    };
    assert_eq!(Wish::of_text(text), Some(room(LINK, Some(SERVER))));
    assert_eq!(wish.step(SERVER), Step::Open(LINK.to_string()));
}

#[test]
fn a_start_is_for_the_room_its_switches_or_its_environment_name() {
    assert_eq!(started(&[], nothing), Wish::Window);
    assert_eq!(started(&["--worker", SERVER], nothing), Wish::Window);
    assert_eq!(started(&["--join", "abc-def-ghj"], nothing), room("abc-def-ghj", None));
    assert_eq!(started(&["--open", LINK, "--join", "abc-def-ghj"], nothing), room(LINK, None));
    for wish in [Wish::Window, room(LINK, None), room(LINK, Some(SERVER))] {
        assert_eq!(Wish::of_text(&wish.text()), Some(wish));
    }
    for odd in ["room", "room\n", "deploy\n/home/ada", "\n\n"] {
        assert_eq!(Wish::of_text(odd), None, "{odd:?}");
    }
}

/// The room of another server is not looked for at this one, which would learn its name.
#[test]
fn a_room_of_another_server_is_not_asked_for_at_this_one() {
    let other = "https://meet.partner.example";
    assert_eq!(room(LINK, Some(other)).step(SERVER), Step::OtherServer(other.to_string()));
    assert_eq!(room(LINK, Some(other)).step(""), Step::OtherServer(other.to_string()), "a window without a server");
    assert_eq!(room(LINK, Some("HTTPS://Meet.Example.com/")).step(SERVER), Step::Open(LINK.to_string()));
    assert_eq!(room(LINK, None).step(SERVER), Step::Open(LINK.to_string()));
}

#[test]
fn what_is_no_link_of_a_room_is_said() {
    let long = format!("{LINK}{}", "0".repeat(MAX_LINK_CHARS));
    for link in ["https://example.org/", "", long.as_str()] {
        assert_eq!(room(link, None).step(SERVER), Step::NotALink);
    }
    assert_eq!(Wish::Window.step(SERVER), Step::Front);
}
