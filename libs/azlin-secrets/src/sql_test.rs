use super::*;

#[test]
fn the_rows_of_a_pipeline_answer() {
    let answer = r#"{"baton":null,"results":[
        {"type":"ok","response":{"type":"execute","result":{"cols":[],"rows":[
            [{"type":"text","value":"a 1"}],[{"type":"integer","value":"2"}]]}}},
        {"type":"ok","response":{"type":"close"}}]}"#;
    assert_eq!(rows(answer), Ok(vec!["a 1".to_string(), "2".to_string()]));
    let refused = r#"{"results":[{"type":"error","error":{"message":"no such table: secrets"}}]}"#;
    assert_eq!(
        rows(refused),
        Err(SecretsError::Other("no such table: secrets".into()))
    );
}

#[test]
fn quoting_and_hex() {
    assert_eq!(text("it's"), "'it''s'");
    assert_eq!(unhex(&hex(&[0, 15, 255])), Some(vec![0, 15, 255]));
    assert_eq!(unhex("0"), None);
    assert_eq!(unhex("zz"), None);
}
