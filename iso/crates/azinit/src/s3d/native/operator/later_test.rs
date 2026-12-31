use std::time::Duration;

use tokio::sync::oneshot;

use super::*;

/// An order that ends when the test says so.
fn waits() -> (oneshot::Sender<End>, JoinHandle<End>) {
    let (ends, end) = oneshot::channel::<End>();
    let job = tokio::spawn(async move { end.await.unwrap() });
    (ends, job)
}

async fn until_it_ends(later: &Later, ticket: Ticket) -> Stands {
    for _ in 0..500 {
        match later.look(ticket) {
            Stands::Goes => tokio::time::sleep(Duration::from_millis(2)).await,
            stands => return stands,
        }
    }
    panic!("it goes on for ever");
}

#[tokio::test]
async fn the_end_of_an_order_can_be_asked_for_twice() {
    let later = Later::default();
    let (ends, job) = waits();
    let ticket = later.keep(Does::Changes, job).unwrap();
    assert_eq!(later.look(ticket), Stands::Goes);
    ends.send(Ok(StoreDone::SnapshotMade)).unwrap();
    let ended = Stands::Ended(Does::Changes, Ok(StoreDone::SnapshotMade));
    assert_eq!(until_it_ends(&later, ticket).await, ended);
    // the first answer got lost
    assert_eq!(later.look(ticket), ended);
}

#[tokio::test]
async fn an_order_that_broke_off_is_not_said_to_go_on() {
    let later = Later::default();
    let (ends, job) = waits();
    let ticket = later.keep(Does::Changes, job).unwrap();
    // the task panics
    drop(ends);
    assert_eq!(
        until_it_ends(&later, ticket).await,
        Stands::Ended(Does::Changes, Err(broke_off()))
    );
}

/// Nine orders at once. The place of one that ended is free for the next, and the place of one that goes on never is.
#[tokio::test]
async fn a_new_order_takes_the_place_of_one_that_ended_only() {
    let later = Later::default();
    let (mut ends, mut tickets) = (Vec::new(), Vec::new());
    for _ in 0..MOST {
        let (end, job) = waits();
        ends.push(end);
        tickets.push(later.keep(Does::Changes, job).unwrap());
    }
    let (_ninth, job) = waits();
    assert_eq!(later.keep(Does::Changes, job), None);
    let third = ends.remove(3);
    third.send(Ok(StoreDone::Repairs)).unwrap();
    until_it_ends(&later, tickets[3]).await;
    let (_tenth, job) = waits();
    let new = later.keep(Does::Changes, job).unwrap();
    assert_eq!(later.look(tickets[3]), Stands::NotHere);
    for (at, ticket) in tickets.iter().enumerate().filter(|(at, _)| *at != 3) {
        assert_eq!(later.look(*ticket), Stands::Goes, "{at}");
    }
    assert_eq!(later.look(new), Stands::Goes);
}
