use azlin_proto::hrana::Call;

use super::*;
use crate::s3d::node_rows::program::{Question, Uses};

#[tokio::test]
async fn a_message_and_the_bytes_after_it_arrive_whole() {
    // far smaller than both, so they come in many parts
    let (mut here, mut there) = tokio::io::duplex(1000);
    let bytes: Vec<u8> = (0..PIECE_MAX * 2 + 77).map(|n| (n % 251) as u8).collect();
    let sent = bytes.clone();
    let sends = tokio::spawn(async move {
        put(&mut here, &"the head").await.unwrap();
        put_bytes(&mut here, &sent).await.unwrap();
        put_end(&mut here).await.unwrap();
        put(&mut here, &"the next one").await.unwrap();
    });
    assert_eq!(take::<String>(&mut there, 100).await.unwrap(), "the head");
    assert!(take_bytes(&mut there, bytes.len()).await.unwrap() == bytes);
    assert_eq!(
        take::<String>(&mut there, 100).await.unwrap(),
        "the next one"
    );
    sends.await.unwrap();
}

/// A program that is ended in the middle of an answer: the half of the rows is no answer.
#[tokio::test]
async fn bytes_without_their_end_are_an_error() {
    let (mut here, mut there) = tokio::io::duplex(1000);
    put_bytes(&mut here, b"the first half").await.unwrap();
    drop(here);
    let error = take_bytes(&mut there, 1000).await.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
}

#[tokio::test]
async fn what_is_too_long_is_not_read() {
    let length = |bytes: usize| u32::try_from(bytes).unwrap().to_be_bytes();
    let (mut here, mut there) = tokio::io::duplex(1000);
    here.write_all(&length(101)).await.unwrap();
    assert!(take::<String>(&mut there, 100).await.is_err());

    let (mut here, mut there) = tokio::io::duplex(1000);
    here.write_all(&length(PIECE_MAX + 1)).await.unwrap();
    assert!(take_piece(&mut there).await.is_err());

    let (mut here, mut there) = tokio::io::duplex(1000);
    put_bytes(&mut here, &[1; 60]).await.unwrap();
    put_bytes(&mut here, &[2; 41]).await.unwrap();
    let error = take_bytes(&mut there, 100).await.unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
}

#[tokio::test]
async fn the_error_for_a_damaged_message_does_not_repeat_it() {
    let (mut here, mut there) = tokio::io::duplex(1000);
    put(&mut here, &serde_json::json!({"token": "eyJ.a.secret"}))
        .await
        .unwrap();
    let error = take::<Question>(&mut there, 1000)
        .await
        .unwrap_err()
        .to_string();
    assert!(!error.contains("secret"), "{error}");
    put(
        &mut here,
        &Question::Rows {
            call: Call::Each,
            steps: Vec::new(),
            uses: Uses::NodeToml,
        },
    )
    .await
    .unwrap();
    assert!(take::<Question>(&mut there, 1000).await.is_ok());
}
