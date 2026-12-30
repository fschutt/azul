use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};

use azlin_proto::args;
use azlin_proto::hrana::{Client, HttpPost, Value};
use tokio::sync::{mpsc, Mutex};

use super::*;
use crate::s3d::node_rows::program::{self, Program};
use crate::s3d::node_rows::statement::Tests;
use crate::s3d::node_rows::talk::Stream;
use crate::util::http::rows_client;

/// A database with one row, whose text is as long as somebody wants.
#[derive(Clone)]
struct Db(usize);

impl HttpPost for Db {
    fn post_json<'a>(
        &'a self,
        _url: &'a str,
        _bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        let row = format!(
            r#"{{"cols":[{{"name":"value"}}],"rows":[[{{"type":"text","value":"{}"}}]]}}"#,
            "x".repeat(self.0)
        );
        let done = r#"{"cols":[],"rows":[]}"#;
        let answer = if String::from_utf8(body).unwrap().contains("BEGIN IMMEDIATE") {
            format!(
                r#"{{"results":[{{"type":"ok","response":{{"type":"batch","result":{{"step_results":[{done},{row},{done},null],"step_errors":[null,null,null,null]}}}}}}]}}"#
            )
        } else {
            format!(
                r#"{{"results":[{{"type":"ok","response":{{"type":"execute","result":{row}}}}}]}}"#
            )
        };
        Box::pin(async move { Ok((200, answer.into_bytes())) })
    }
}

/// The line that init gives the two programs, without init.
struct Line {
    to: mpsc::Sender<Box<dyn Stream>>,
    opened: AtomicUsize,
}

impl Opens for Line {
    fn open(&self) -> io::Result<Box<dyn Stream>> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        let (here, there) = tokio::io::duplex(4096);
        self.to
            .try_send(Box::new(there))
            .map_err(|why| io::Error::other(why.to_string()))?;
        Ok(Box::new(here))
    }
}

/// A line, and what comes out of it at the other end.
fn line() -> (Arc<Line>, mpsc::Receiver<Box<dyn Stream>>) {
    let (to, from) = mpsc::channel(64);
    (
        Arc::new(Line {
            to,
            opened: AtomicUsize::new(0),
        }),
        from,
    )
}

fn program(db: Db) -> Arc<dyn Answers> {
    let client = Client::new(db, "https://db.test", Some("t".to_string()));
    Arc::new(Program::new(client, 7, Tests::No))
}

/// A program at the other end of `from`, until the line ends.
fn begin(answers: Arc<dyn Answers>, from: mpsc::Receiver<Box<dyn Stream>>) {
    let from = Arc::new(Mutex::new(from));
    tokio::spawn(async move {
        program::run(answers, || {
            let from = Arc::clone(&from);
            async move {
                let next = from.lock().await.recv().await;
                Ok(next)
            }
        })
        .await
    });
}

#[tokio::test]
async fn the_store_reads_the_same_through_the_line_as_by_itself() {
    let (line, from) = line();
    // more than the connection and one piece hold
    let db = Db(talk::PIECE_MAX * 2);
    begin(program(db.clone()), from);
    for way in [Way::here(program(db.clone())), Way::there(line)] {
        let client = rows_client(way);
        let rows = client
            .query("select * from node_config", args![])
            .await
            .unwrap();
        assert_eq!(rows.first().unwrap().str("value").len(), db.0);
        let rows = client
            .transaction(&[Stmt::new("select * from node_config", args![])])
            .await
            .unwrap();
        assert_eq!(rows[0].first().unwrap().str("value").len(), db.0);
    }
}

#[tokio::test]
async fn many_questions_at_once_get_their_own_answers() {
    let (line, from) = line();
    begin(program(Db(100)), from);
    let client = rows_client(Way::there(line));
    let asked = (0..40).map(|_| client.query("select * from node_config", Vec::new()));
    for rows in futures::future::join_all(asked).await {
        assert_eq!(rows.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn a_statement_that_is_not_on_the_list_is_not_even_asked() {
    let (line, _from) = line();
    let client = rows_client(Way::there(Arc::clone(&line) as Arc<dyn Opens>));
    let error = client
        .query("select * from accounts", args![])
        .await
        .unwrap_err();
    assert!(error.to_string().contains("not on the list"), "{error}");
    assert_eq!(line.opened.load(Ordering::SeqCst), 0);
}

/// init starts a program that died anew. What the old one did with the question is not known.
#[tokio::test]
async fn a_program_that_ends_in_the_middle_leaves_the_question_open() {
    let (line, mut from) = line();
    let client = rows_client(Way::there(line));
    let dies = async {
        let mut stream = from.recv().await.unwrap();
        let _question: Question = talk::take(&mut stream, 10_000).await.unwrap();
        drop(stream);
    };
    let (answer, ()) = tokio::join!(client.query("select * from node_config", Vec::new()), dies);
    let error = answer.unwrap_err();
    assert!(
        matches!(&error, azlin_proto::hrana::HranaError::Transport(why) if why.contains("not known")),
        "{error:?}"
    );
}

#[tokio::test]
async fn no_sql_goes_over_the_line() {
    let (line, mut from) = line();
    let client = rows_client(Way::there(line));
    let reads = async {
        let mut stream = from.recv().await.unwrap();
        let question: serde_json::Value = talk::take(&mut stream, 10_000).await.unwrap();
        question.to_string()
    };
    let (_, question) = tokio::join!(
        client.query("select * from blocks where id in (5,6)", vec![Value::Null]),
        reads
    );
    assert!(
        question.contains("other_blocks") && question.contains("[5,6]"),
        "{question}"
    );
    assert!(
        !question.contains("select") && !question.contains("from"),
        "{question}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_program_that_hangs_is_given_up() {
    let (line, from) = line();
    let client = rows_client(Way::there(line));
    let error = client
        .query("select * from node_config", Vec::new())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("not known"), "{error}");
    drop(from);
}
