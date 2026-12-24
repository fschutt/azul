use std::time::Duration;

use super::*;

#[tokio::test]
async fn a_part_that_panics_ends_the_listener() {
    let mut parts = Parts::default();
    parts.start("one that is done", async {});
    parts.start("one that goes on", std::future::pending());
    // Neither of the two is a fault.
    assert!(tokio::time::timeout(Duration::from_millis(200), parts.fault()).await.is_err());
    parts.start("the test", async { panic!("as planned") });
    let said = tokio::time::timeout(Duration::from_secs(5), parts.fault()).await.expect("it is seen");
    assert!(said.ends_with("for the test"), "{said}");
}

#[tokio::test]
async fn the_parts_end_with_the_listener() {
    let (tell, mut hear) = tokio::sync::mpsc::channel::<()>(1);
    let mut parts = Parts::default();
    parts.start("the test", async move {
        std::future::pending::<()>().await;
        drop(tell);
    });
    tokio::task::yield_now().await;
    drop(parts);
    assert_eq!(tokio::time::timeout(Duration::from_secs(5), hear.recv()).await, Ok(None), "it holds nothing any more");
}
