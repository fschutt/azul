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
    let record = |whys: &[&str]| {
        let patches: Vec<String> = whys.iter().enumerate().map(|(n, why)| format!(r#"{{"file":"{n}.patch","why":"{why}"}}"#)).collect();
        tool(Some(&format!(r#"{{"patches":[{}]}}"#, patches.join(",")))).warnings()
    };
    assert_eq!(record(&["", "", ""]), ["warning: gh 2.0 has 3 patches"]);
    assert_eq!(record(&["", "slow", ""]), ["warning: gh 2.0 is patched (1.patch): slow", "warning: gh 2.0 has 2 more patches"]);
    assert_eq!(record(&[""; 90]).len(), 1);
    assert_eq!(record(&["x"; 90]).len(), 51);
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
fn the_patch_set_is_the_digest_of_the_digests_of_the_patches_in_the_order_of_the_record() {
    let record = |first: &str, second: &str| {
        format!(r#"{{"patches":[{{"file":"a","sha384":"{first}","why":""}},{{"file":"b","sha384":"{second}","why":""}}]}}"#)
    };
    let (a, b) = ("aa".repeat(48), "bb".repeat(48));
    let set = |record: &str| tool(Some(record)).provenance.patch_set();
    // sha384 of the two digests, each followed by a newline, from Python's hashlib
    assert_eq!(
        set(&record(&a, &b)).as_deref(),
        Some("sha384:e52ad8526a49187da14c705e8210ff3c1aa0cefeb43a154fb1f92b441c2adab2e45c5cd7e812ab12be0fa44e251f358b")
    );
    // the other order is another engine, and the case of the hex digits does not matter
    assert_eq!(
        set(&record(&b, &a)).as_deref(),
        Some("sha384:c1fdb371ff663b64fa657bc155a9b4b00ac7eb6dda40e70719e4af2b2ed76163218532ebe33f13a24cb4a96e426bef21")
    );
    assert_eq!(set(&record(&a.to_ascii_uppercase(), &b)), set(&record(&a, &b)));
    // no patch: the digest of the empty text
    assert_eq!(
        set(r#"{"patches":[]}"#).as_deref(),
        Some("sha384:38b060a751ac96384cd9327eb1b1e36a21fdb71114be07434c0cc7bf63f6e1da274edebfe76f65fbd51ad2f14898b95b")
    );
    // a patch with no digest, a short one, or a record that says nothing: the engine is not known
    assert_eq!(set(&record(&a, "")), None);
    assert_eq!(set(&record(&a, "bb")), None);
    assert_eq!(set(PATCHED), None);
    assert_eq!(tool(None).provenance.patch_set(), None);
    assert_eq!(set("{"), None);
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
fn another_host_with_the_start_of_this_machine_gets_no_request() {
    // the fake asserts its address: a request that went out would stop the test
    for bad in [
        "http://127.0.0.1:80@evil.example",
        "http://localhost.evil.example",
        "http://localhost:80@evil.example/",
        "http://127.0.0.1x",
    ] {
        let server = Database::Server { url: bad.to_string(), token: Zeroizing::new("token".to_string()) };
        let why = list(&server, &Fake { column: true }).unwrap_err();
        assert!(why.contains("starts with libsql:// or https://"), "{bad}: {why}");
    }
}

#[test]
fn a_store_without_the_column_has_nothing_recorded() {
    let file = Database::File(PathBuf::from("tools.db"));
    let tools = list(&file, &Fake { column: false }).unwrap();
    assert_eq!(tools[0].provenance, Provenance::NotRecorded);
    assert!(tools[0].variables.is_empty());
}

#[test]
fn the_usage_line_of_a_missing_verb_is_one_ascii_line_that_names_the_help() {
    for args in [vec![], vec!["nonsense".to_string()], vec!["ls".to_string(), "extra".to_string()]] {
        let line = command(&args).unwrap_err();
        assert!(line.is_ascii() && !line.contains('\n'), "{line:?}");
        assert!(!line.contains(" | azci "), "{line:?}");
        assert!(line.contains("`azci tool --help`"), "{line:?}");
    }
    let help = crate::help::requested(&["tool".to_string(), "--help".to_string()]).unwrap().unwrap();
    for verb in ["ls", "replicate", "fetch", "pack", "artifact"] {
        assert!(help.contains(&format!("azci tool {verb}")), "the help of azci tool names {verb}");
    }
}
