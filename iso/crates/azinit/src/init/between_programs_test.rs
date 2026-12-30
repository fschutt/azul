use azlin_proto::node_toml::NativeToml;
use rustix::net::{shutdown, Shutdown};

use super::*;
use crate::util::line::Wire;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn node(more: &str) -> NodeToml {
    let seed = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=";
    let text = format!("node_id = 7\nseed = \"base64:{seed}\"\ncontrol_token = \"t\"\n{more}");
    NodeToml::parse(&text).unwrap()
}

/// Sends one word from `asks` to `answers`.
async fn a_word_goes_over(asks: &OwnedFd, answers: &OwnedFd) {
    let asks = Line::of(asks.try_clone().unwrap()).unwrap();
    let answers = Line::of(answers.try_clone().unwrap()).unwrap();
    let mut one: Wire = asks.open().unwrap();
    one.write_all(b"word").await.unwrap();
    let mut heard = [0u8; 4];
    let mut other = answers.opened().await.unwrap();
    other.read_exact(&mut heard).await.unwrap();
    assert_eq!(&heard, b"word");
}

#[test]
fn a_server_has_only_the_programs_that_its_node_toml_asks_for() {
    // every server has keys, and a build with an address of its own for the control database has `rows` on each
    let always = lines_of(&node(""));
    let rows = always.strip_suffix(&[LineName::Keys]).unwrap();
    assert!(rows.is_empty() || rows == [LineName::Rows]);
    let mut door = node("");
    door.native = Some(NativeToml {
        address: azlin_proto::node_toml::ListenAddress::Every,
        port: 0,
        anchors: Default::default(),
    });
    // the line `proofs` is one between the door and the program with the keys
    assert_eq!(
        lines_of(&door),
        [&[LineName::Connections], &always[..]].concat()
    );
    let copies = node("[offsite]\nurl = \"https://copy.example/dav/\"\n");
    assert_eq!(
        lines_of(&copies),
        [rows, &[LineName::Copies, LineName::Keys]].concat()
    );
}

/// RED when a program that starts again gets another line than the one the other program has: the door would ask nobody after the first new start
/// of the store.
#[tokio::test]
async fn a_line_outlives_the_programs_at_its_ends() {
    let between = Between::default();
    let end = |side| between.end(LineName::Connections, side).unwrap();
    let (door, store) = (end(Side::Asks), end(Side::Answers));
    a_word_goes_over(&door, &store).await;
    drop(store);
    let next = end(Side::Answers);
    a_word_goes_over(&door, &next).await;
    drop((door, next));
    a_word_goes_over(&end(Side::Asks), &end(Side::Answers)).await;
}

#[tokio::test]
async fn each_name_has_a_line_of_its_own() {
    let between = Between::default();
    let mut asks = between
        .ends(&[(LineName::Rows, Side::Asks), (LineName::Copies, Side::Asks)])
        .unwrap();
    for name in [LineName::Copies, LineName::Rows] {
        let answers = between.end(name, Side::Answers).unwrap();
        a_word_goes_over(&asks.take(name).unwrap(), &answers).await;
    }
    assert!(asks.names().is_empty());
}

/// A program that somebody took over shuts its line, which holds for init's copy too. RED when its next start gets that line again: until the server
/// itself starts anew, nobody would answer the store.
#[tokio::test]
async fn a_line_that_was_shut_is_made_anew() {
    for how in [Shutdown::Read, Shutdown::Write, Shutdown::Both] {
        for by in [Side::Asks, Side::Answers] {
            let between = Between::default();
            let end = |side| between.end(LineName::Rows, side).unwrap();
            shutdown(end(by), how).unwrap();
            let (asks, answers) = (end(Side::Asks), end(Side::Answers));
            a_word_goes_over(&asks, &answers).await;
        }
    }
}
