use std::fs::File;
use std::io::{ErrorKind, Read as _, Write as _};
use std::os::fd::BorrowedFd;
use std::os::unix::net::UnixStream;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::*;

fn line() -> (Line, Line) {
    let (one, other) = Line::pair().unwrap();
    (Line::of(one).unwrap(), Line::of(other).unwrap())
}

/// A message of any shape, as a program that was taken over can send it.
fn send_raw(to: &Line, message: &[u8], handles: &[BorrowedFd<'_>]) {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(4))];
    let mut control = SendAncillaryBuffer::new(&mut space);
    if !handles.is_empty() {
        assert!(control.push(SendAncillaryMessage::ScmRights(handles)));
    }
    rustix::net::sendmsg(
        to.0.get_ref(),
        &[IoSlice::new(message)],
        &mut control,
        SendFlags::NOSIGNAL,
    )
    .unwrap();
}

#[tokio::test]
async fn a_wire_that_one_side_opens_carries_a_question_and_its_answer() {
    let (asks, answers) = line();
    let mut ours = asks.open().unwrap();
    let mut theirs = answers.opened().await.unwrap();
    ours.write_all(b"how much?").await.unwrap();
    let mut heard = [0u8; 9];
    theirs.read_exact(&mut heard).await.unwrap();
    assert_eq!(&heard, b"how much?");
    theirs.write_all(b"three").await.unwrap();
    drop(theirs);
    let mut answer = Vec::new();
    ours.read_to_end(&mut answer).await.unwrap();
    assert_eq!(answer, b"three");
    let gone = ours.write_all(b"and now?").await.unwrap_err();
    assert_eq!(gone.kind(), ErrorKind::BrokenPipe);
}

/// RED when a thread waits for good because the other program takes its question and says no word.
#[tokio::test(flavor = "multi_thread")]
async fn a_thread_that_waits_for_an_answer_gives_up_in_time() {
    let (asks, answers) = line();
    let mut ours = asks.open_waiting(Duration::from_millis(300)).unwrap();
    let mut theirs = answers.opened().await.unwrap();
    theirs.write_all(b"three").await.unwrap();
    let mut answer = [0u8; 5];
    ours.read_exact(&mut answer).unwrap();
    assert_eq!(&answer, b"three");
    // `theirs` is there and silent
    let late = ours.read_exact(&mut answer).unwrap_err();
    assert_eq!(late.kind(), ErrorKind::WouldBlock);
    let late = ours.write_all(&vec![0; 8 << 20]).unwrap_err();
    assert_eq!(late.kind(), ErrorKind::WouldBlock);
}

/// The bytes do not fit into the socket at once, so both sides have to wait for each other many times.
#[tokio::test]
async fn both_directions_of_a_wire_flow_at_the_same_time() {
    let (asks, answers) = line();
    let (a, b) = (asks.open().unwrap(), answers.opened().await.unwrap());
    let long = 3 << 20;
    let run = |wire: Wire, byte: u8| async move {
        let (mut from, mut to) = tokio::io::split(wire);
        let send = async {
            to.write_all(&vec![byte; long]).await.unwrap();
            to.shutdown().await.unwrap();
        };
        let mut came = Vec::new();
        let (_, read) = tokio::join!(send, from.read_to_end(&mut came));
        read.unwrap();
        came
    };
    let (at_a, at_b) = tokio::join!(run(a, 1), run(b, 2));
    assert!(at_a.len() == long && at_a.iter().all(|x| *x == 2));
    assert!(at_b.len() == long && at_b.iter().all(|x| *x == 1));
}

#[tokio::test]
async fn a_message_arrives_whole_with_its_handle() {
    let (asks, answers) = line();
    for word in [b"first", b"other"] {
        let (mut ours, theirs) = UnixStream::pair().unwrap();
        asks.send(word, &theirs).await.unwrap();
        ours.write_all(word).unwrap();
        drop(ours);
        let (message, handle) = answers.receive::<5>().await.unwrap();
        assert_eq!(&message, word);
        let mut through = Vec::new();
        UnixStream::from(handle).read_to_end(&mut through).unwrap();
        assert_eq!(through, word);
    }
}

/// The line goes on after a wrong message: one program that sends nonsense does not stop the questions of the others.
#[tokio::test]
async fn a_message_of_another_shape_is_refused_and_the_next_one_is_read() {
    let (asks, answers) = line();
    let some = File::open("/dev/null").unwrap();
    let h = some.as_fd();
    let shapes: [(&[u8], &[BorrowedFd<'_>]); 6] = [
        (b"right", &[]),
        (b"right", &[h, h]),
        (b"right", &[h, h, h, h]),
        (b"shor", &[h]),
        (b"longer", &[h]),
        (b"a lot longer", &[h, h, h]),
    ];
    for (message, handles) in shapes {
        send_raw(&asks, message, handles);
        send_raw(&asks, b"right", &[h]);
        let why = answers.receive::<5>().await.unwrap_err();
        assert_eq!(why.kind(), ErrorKind::InvalidData, "{message:?}");
        assert_eq!(&answers.receive::<5>().await.unwrap().0, b"right");
    }
}

/// What is no socket of the kind is refused: a question on it would wait for a disk, or for a stranger.
#[tokio::test]
async fn a_handle_that_is_no_wire_is_refused() {
    let (asks, answers) = line();
    let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let (seq, _other) = Line::pair().unwrap();
    let file = File::open("/dev/null").unwrap();
    for handle in [udp.as_fd(), tcp.as_fd(), seq.as_fd(), file.as_fd()] {
        asks.send(&A_WIRE, handle).await.unwrap();
        assert!(answers.opened().await.is_err());
    }
    asks.open().unwrap();
    assert!(answers.opened().await.is_ok());
    assert!(Line::of(udp.into()).is_err() && Line::of(file.into()).is_err());
}

#[tokio::test]
async fn a_line_without_its_other_end_says_so() {
    let (asks, answers) = line();
    drop(asks);
    let why = answers.receive::<1>().await.unwrap_err();
    assert_eq!(why.kind(), ErrorKind::UnexpectedEof);
    assert!(answers.open().is_err());
}

/// Nobody takes the messages: the sender hears that the line is full, and goes on when there is room.
#[tokio::test]
async fn a_full_line_answers_at_once_and_has_room_again() {
    let (asks, answers) = line();
    let some = File::open("/dev/null").unwrap();
    let mut waiting = 0;
    let why = loop {
        match asks.give(b"m", &some) {
            Ok(()) => waiting += 1,
            Err(why) => break why,
        }
        assert!(waiting < 100_000);
    };
    // either the room of the socket or the number of handles on their way is at its end
    assert!(waiting > 16, "{waiting}: {why}");
    for _ in 0..waiting {
        answers.receive::<1>().await.unwrap();
    }
    asks.send(b"m", &some).await.unwrap();
    answers.receive::<1>().await.unwrap();
}

/// The other program holds the same socket for a moment, and can take the mark away that says "do not wait".
#[tokio::test]
async fn a_socket_without_the_mark_does_not_stop_the_thread() {
    use rustix::fs::{fcntl_setfl, OFlags};
    let (ours, theirs) = Wire::pair().unwrap();
    let same = theirs.try_clone().unwrap();
    let mut wire = Wire::of(theirs).unwrap();
    fcntl_setfl(&same, OFlags::empty()).unwrap();
    let mut byte = [0u8; 1];
    let waits = tokio::time::timeout(std::time::Duration::from_millis(50), wire.read(&mut byte));
    assert!(waits.await.is_err(), "the read ended without a byte");
    let much = vec![0u8; 8 << 20];
    let filled = tokio::time::timeout(std::time::Duration::from_millis(200), wire.write_all(&much));
    assert!(filled.await.is_err(), "nobody read, and all was written");
    drop(ours);
}

/// Whoever answers a question can hear that nobody waits for the answer any more. RED when something that was never read hides it: a verb that does not
/// read its body would go on for nobody.
#[tokio::test]
async fn an_end_hears_that_the_other_one_has_gone() {
    let half = Duration::from_millis(50);
    for unread in [&b""[..], b"a question"] {
        let (mut ours, theirs) = Wire::pair().unwrap();
        let theirs = Shared::new(Wire::of(theirs).unwrap());
        ours.write_all(unread).await.unwrap();
        assert!(tokio::time::timeout(half, theirs.left()).await.is_err());
        // it can still be spoken to
        theirs.clone().write_all(b"yes").await.unwrap();
        let mut heard = [0u8; 3];
        ours.read_exact(&mut heard).await.unwrap();
        drop(ours);
        let left = tokio::time::timeout(3 * LOOK, theirs.left()).await;
        assert!(left.is_ok(), "{unread:?}");
        // and what it had said is still there
        let mut question = vec![0; unread.len()];
        theirs.clone().read_exact(&mut question).await.unwrap();
        assert_eq!(question, unread);
    }
}
