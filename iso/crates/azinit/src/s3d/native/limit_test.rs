use super::*;

const LIMIT: Duration = Duration::from_secs(20);

/// Two of them never both hear yes: the client that nothing was done, and the work that it may go on.
#[test]
fn either_the_work_goes_on_or_the_client_hears_that_nothing_was_done() {
    let line = Line::default();
    assert_eq!(line.cross(), Crossing::Goes);
    assert_eq!(line.close(), Closing::TooLate);

    let line = Line::default();
    assert_eq!(line.close(), Closing::NothingDone);
    assert_eq!(line.cross(), Crossing::Closed);
    assert_eq!(line.close(), Closing::NothingDone);
}

/// The work needs a minute, and the line is at `line_at`.
async fn slow(line_at: Duration, behind: BehindTheLine) -> (Result<Crossing, Refused>, Duration) {
    let (line, start) = (Line::default(), Instant::now());
    let its = line.clone();
    let task = tokio::spawn(async move {
        tokio::time::sleep(line_at).await;
        let crossing = its.cross();
        tokio::time::sleep(Duration::from_secs(60).saturating_sub(line_at)).await;
        Ok(crossing)
    });
    let said = answer_of(task, &line, LIMIT, behind).await;
    (said, start.elapsed())
}

/// RED when a client waits as long as the store does.
#[tokio::test(start_paused = true)]
async fn a_client_waits_no_longer_than_its_time() {
    let (before, behind) = (Duration::from_secs(30), Duration::from_secs(10));
    let said = slow(before, BehindTheLine::MayBeDone).await;
    assert_eq!(said, (Err(Refused::TooFew), LIMIT));
    let said = slow(behind, BehindTheLine::MayBeDone).await;
    assert_eq!(said, (Err(Refused::NotNow), LIMIT));
    // what is done is told, also when it is late
    let said = slow(behind, BehindTheLine::IsDone).await;
    assert_eq!(said, (Ok(Crossing::Goes), Duration::from_secs(60)));

    let start = Instant::now();
    let never = std::future::pending::<Result<(), Refused>>();
    assert_eq!(
        in_time(LIMIT, Refused::TooFew, never).await,
        Err(Refused::TooFew)
    );
    assert_eq!(start.elapsed(), LIMIT);
}

/// Nobody knows how far a write came that broke off, so nobody says "nothing was done".
#[tokio::test]
async fn a_write_that_broke_off_may_have_been_done() {
    let task: JoinHandle<Result<(), Refused>> = tokio::spawn(async { panic!("a fault (test)") });
    let line = Line::default();
    let said = answer_of(task, &line, LIMIT, BehindTheLine::MayBeDone).await;
    assert_eq!(said, Err(Refused::NotNow));
}
