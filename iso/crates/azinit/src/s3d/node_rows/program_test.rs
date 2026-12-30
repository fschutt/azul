use std::sync::Mutex;

use azlin_proto::args;

use super::*;
use crate::s3d::node_rows::statement::Statement;

/// A token as the database's provider makes it, which ends at `ends`.
fn token(name: &str, ends: i64) -> String {
    let claims = format!("{{\"exp\":{ends},\"id\":\"{name}\"}}");
    format!("h.{}.s", azlin_proto::b64url(claims.as_bytes()))
}

/// A database that answers to some tokens, and keeps what it was sent.
#[derive(Clone, Default)]
struct Db {
    answers_to: Arc<Mutex<Vec<String>>>,
    sent: Arc<Mutex<Vec<(String, String)>>>,
}

impl Db {
    fn answers_to(&self, tokens: &[&str]) {
        *self.answers_to.lock().unwrap() = tokens.iter().map(|t| (*t).to_string()).collect();
    }

    /// The token and the body of each request since the last look.
    fn sent(&self) -> Vec<(String, String)> {
        std::mem::take(&mut self.sent.lock().unwrap())
    }

    fn program(&self, token: &str) -> Program<Db> {
        Program::new(
            Client::new(self.clone(), "https://db.test", Some(token.to_string())),
            7,
            Tests::No,
        )
    }
}

impl HttpPost for Db {
    fn post_json<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        assert_eq!(url, "https://db.test/v2/pipeline");
        let bearer = bearer.unwrap_or_default().to_string();
        let knows = self.answers_to.lock().unwrap().contains(&bearer);
        self.sent
            .lock()
            .unwrap()
            .push((bearer, String::from_utf8(body).unwrap()));
        let rows = r#"{"results":[{"type":"ok","response":{"type":"execute","result":{"cols":[],"rows":[]}}}]}"#;
        let answer = if knows {
            (200, rows.into())
        } else {
            (401, "not this token".into())
        };
        Box::pin(async move { Ok(answer) })
    }
}

fn step(stmt: Stmt) -> Step {
    Step::of(&Texts::new(), &stmt).unwrap()
}

fn row_of(server: i64) -> Step {
    step(Stmt::new("select * from nodes where id = ?", args![server]))
}

#[tokio::test]
async fn the_database_gets_the_text_of_the_list_and_the_token_of_the_program() {
    let db = Db::default();
    db.answers_to(&["t1"]);
    let program = db.program("t1");
    let steps = vec![
        row_of(7),
        step(Stmt::new(
            "select * from buckets where block_id in (3,4)",
            args![],
        )),
    ];
    for call in [Call::Each, Call::Together] {
        let answer = program
            .answer(Question::Rows {
                call,
                steps: steps.clone(),
                uses: Uses::NodeToml,
            })
            .await;
        let Answer::Said { status: 200, body } = answer else {
            panic!("{answer:?}")
        };
        assert!(String::from_utf8(body).unwrap().contains("results"));
        let sent = db.sent();
        let [(bearer, body)] = sent.as_slice() else {
            panic!("{sent:?}")
        };
        assert_eq!(bearer, "t1");
        assert!(
            body.contains("select * from nodes where id = ?") && body.contains("block_id in (3,4)"),
            "{body}"
        );
        assert_eq!(
            body.contains("BEGIN IMMEDIATE"),
            call == Call::Together,
            "{body}"
        );
    }
}

#[tokio::test]
async fn one_wrong_statement_stops_the_whole_question() {
    let db = Db::default();
    db.answers_to(&["t1"]);
    let program = db.program("t1");
    let bucket = Step {
        statement: Statement::DropTestBucket,
        lists: Vec::new(),
        args: Vec::new(),
    };
    for wrong in [row_of(8), bucket] {
        let question = Question::Rows {
            call: Call::Each,
            steps: vec![row_of(7), wrong],
            uses: Uses::NodeToml,
        };
        let answer = program.answer(question).await;
        assert!(matches!(answer, Answer::Refused(_)), "{answer:?}");
    }
    assert!(db.sent().is_empty(), "the database got a part of it");
}

/// What the database says about the token is for the store to read: a server whose token ended says so.
#[tokio::test]
async fn an_error_of_the_database_goes_on_to_the_store() {
    let db = Db::default();
    let answer = db
        .program("old")
        .answer(Question::Rows {
            call: Call::Each,
            steps: vec![row_of(7)],
            uses: Uses::NodeToml,
        })
        .await;
    assert_eq!(
        answer,
        Answer::Said {
            status: 401,
            body: b"not this token".to_vec()
        }
    );
}

async fn offer(program: &Program<Db>, token: &str, from: TokenFrom, then: Then) -> Taken {
    let answer = program
        .answer(Question::Token(Offer {
            token: Secret::from(token),
            from,
            then,
        }))
        .await;
    let Answer::Token(taken) = answer else {
        panic!("{answer:?}")
    };
    taken
}

/// Which token the next question goes with.
async fn in_use(db: &Db, program: &Program<Db>) -> String {
    let _ = db.sent();
    let _answer = program
        .answer(Question::Rows {
            call: Call::Each,
            steps: vec![row_of(7)],
            uses: Uses::NodeToml,
        })
        .await;
    db.sent()[0].0.clone()
}

#[tokio::test]
async fn a_renewed_token_counts_when_it_lasts_longer_and_answers() {
    let (old, longer, shorter) = (token("a", 2_000), token("b", 3_000), token("c", 1_000));
    let db = Db::default();
    db.answers_to(&[&old, &shorter]);
    let program = db.program(&old);
    let renewed = |token: String| {
        let program = &program;
        async move { offer(program, &token, TokenFrom::Renewed, Then::Use).await }
    };
    for kept in [&old, &shorter] {
        assert!(matches!(renewed(kept.clone()).await, Taken::Kept(_)));
    }
    assert!(
        db.sent().is_empty(),
        "a token that changes nothing is not tried"
    );
    assert!(
        matches!(renewed(longer.clone()).await, Taken::NoAnswer(_)),
        "the database does not know it yet"
    );
    assert_eq!(in_use(&db, &program).await, old);
    db.answers_to(&[&old, &longer]);
    assert_eq!(
        renewed(longer.clone()).await,
        Taken::Right { ends: Some(3_000) }
    );
    assert_eq!(in_use(&db, &program).await, longer);
    assert_eq!(
        program.answer(Question::TokenEnds).await,
        Answer::TokenEnds(Some(3_000))
    );
}

#[tokio::test]
async fn a_given_token_is_tried_first_and_an_old_one_comes_in_only_when_the_one_in_use_is_dead() {
    let (now, older, newer) = (token("a", 2_000), token("b", 1_000), token("c", 3_000));
    let db = Db::default();
    db.answers_to(&[&now, &older, &newer]);
    let program = db.program(&now);
    let given = |token: String, then: Then| {
        let program = &program;
        async move { offer(program, &token, TokenFrom::Given, then).await }
    };
    assert!(
        matches!(given(older.clone(), Then::Use).await, Taken::Kept(_)),
        "the one in use answers and lasts longer"
    );
    assert_eq!(
        given(newer.clone(), Then::Say).await,
        Taken::Right { ends: Some(3_000) }
    );
    assert_eq!(in_use(&db, &program).await, now, "it was only asked about");
    db.answers_to(&[&older]);
    assert!(matches!(
        given(newer.clone(), Then::Use).await,
        Taken::NoAnswer(_)
    ));
    assert_eq!(
        given(older.clone(), Then::Use).await,
        Taken::Right { ends: Some(1_000) }
    );
    assert_eq!(in_use(&db, &program).await, older);
}

#[test]
fn a_question_shows_no_token() {
    let question = Question::Token(Offer {
        token: Secret::from("eyJ.a.b"),
        from: TokenFrom::Given,
        then: Then::Say,
    });
    assert!(!format!("{question:?}").contains("eyJ.a.b"));
    let text = serde_json::to_string(&question).unwrap();
    assert!(text.contains("eyJ.a.b"), "the program gets it: {text}");
}
