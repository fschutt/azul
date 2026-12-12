use std::path::Path;

use azlin_secrets::HttpResponse;

use super::*;

const PATCHED: &str = r#"{"base":{"repo":"r","ref":"v1","commit":"c"},"patches":[
    {"file":"a.patch","sha384":"x","upstream":"","why":"no TLS without it"},
    {"file":"b.patch","sha384":"y","upstream":"","why":"hard links\nfail"}]}"#;

fn tool(record: Option<&str>) -> Tool {
    Tool {
        name: "gh".to_string(),
        version: "2.0".to_string(),
        target: "wasm32-wasix".to_string(),
        bytes: 2_500_000,
        provenance: Provenance::parse(record),
        variables: Vec::new(),
    }
}

#[test]
fn the_variables_a_tool_reads_are_a_list_of_names() {
    let read = |env: Value| tool_of(&json!({ "name": "gh", "env": env })).variables;
    assert_eq!(
        read(json!(r#"["GH_TOKEN","GITHUB_TOKEN"]"#)),
        ["GH_TOKEN", "GITHUB_TOKEN"]
    );
    for nothing in [json!("[]"), Value::Null, json!("not json"), json!("{}")] {
        assert!(read(nothing.clone()).is_empty(), "{nothing}");
    }
    assert_eq!(read(json!(r#"["A B", 3, "1X", "", "ok_1"]"#)), ["ok_1"]);
    let many: Vec<String> = (0..40).map(|n| format!("V{n}")).collect();
    assert_eq!(read(json!(many)).len(), 32);
}

#[test]
fn a_tool_with_patches_is_marked_and_says_why_one_line_each() {
    let patched = tool(Some(PATCHED));
    assert_eq!(patched.provenance.mark(), "patched");
    assert_eq!(
        patched.warnings(),
        [
            "warning: gh 2.0 is patched (a.patch): no TLS without it",
            "warning: gh 2.0 is patched (b.patch): hard links fail",
        ]
    );
    assert_eq!(table(&[patched]).len(), 3);
}

#[test]
fn no_patches_means_original_and_no_record_says_so() {
    let original = tool(Some(r#"{"base":{},"patches":[]}"#));
    assert_eq!(original.provenance, Provenance::Original);
    assert!(original.warnings().is_empty());
    let unknown = tool(None);
    assert_eq!(unknown.provenance.mark(), "not recorded");
    assert!(unknown.warnings().is_empty());
}

#[test]
fn a_record_that_cannot_be_read_is_never_taken_for_original() {
    for record in ["", "{", "[]", r#"{"base":{}}"#, r#"{"patches":"none"}"#] {
        let tool = tool(Some(record));
        assert_eq!(tool.provenance, Provenance::Unreadable, "{record}");
        assert_eq!(tool.warnings().len(), 1);
    }
}

/// A store with one tool, in a local file or behind the server's interface.
struct Fake {
    column: bool,
}

impl Fake {
    fn answer(&self, sql: &str) -> Vec<String> {
        if sql.contains("pragma_table_info") {
            let mut columns = vec!["name".to_string(), "size".to_string()];
            if self.column {
                columns.extend(["provenance".to_string(), "env".to_string()]);
            }
            return columns;
        }
        let record = if sql.contains("'provenance', provenance") {
            json!(PATCHED)
        } else {
            Value::Null
        };
        let env = if sql.contains("'env', env") {
            json!(r#"["GH_TOKEN"]"#)
        } else {
            Value::Null
        };
        vec![json!({
            "name": "gh", "version": "2.0", "target": "wasm32-wasix", "size": 10,
            "provenance": record, "env": env,
        })
        .to_string()]
    }
}

impl Transport for Fake {
    fn http(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        assert_eq!(request.url, "https://store.example/v2/pipeline");
        let body: Value = serde_json::from_str(request.body.as_deref().unwrap()).unwrap();
        let rows: Vec<Value> = self
            .answer(body["requests"][0]["stmt"]["sql"].as_str().unwrap())
            .into_iter()
            .map(|value| json!([{ "type": "text", "value": value }]))
            .collect();
        let answer = json!({
            "results": [{ "type": "ok", "response": { "result": { "rows": rows } } }]
        });
        Ok(HttpResponse { status: 200, body: answer.to_string() })
    }

    fn sqlite(&self, _: &Path, statements: &[String]) -> Result<Vec<String>, String> {
        Ok(self.answer(&statements[0]))
    }
}

#[test]
fn a_local_store_and_a_server_list_the_same() {
    let file = Database::File(PathBuf::from("tools.db"));
    let server = Database::Server {
        url: "libsql://store.example/".to_string(),
        token: Zeroizing::new("token".to_string()),
    };
    let fake = Fake { column: true };
    let tools = list(&file, &fake).unwrap();
    assert_eq!(tools, list(&server, &fake).unwrap());
    assert_eq!(tools[0].provenance.mark(), "patched");
    assert_eq!(tools[0].variables, ["GH_TOKEN"]);
}

#[test]
fn a_store_without_the_column_has_nothing_recorded() {
    let file = Database::File(PathBuf::from("tools.db"));
    let tools = list(&file, &Fake { column: false }).unwrap();
    assert_eq!(tools[0].provenance, Provenance::NotRecorded);
    assert!(tools[0].variables.is_empty());
}
