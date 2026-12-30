use super::*;

fn yaml(text: &str) -> serde_yaml::Value {
    serde_yaml::from_str(text).unwrap()
}

/// A job of the matrix `os: macos-15`, `family: {key: web, heavy: true}`, on macOS.
fn context() -> Context {
    let mut context = Context::new();
    context.set_matrix(&[
        ("os".to_string(), yaml("macos-15")),
        ("family".to_string(), yaml("{key: web, heavy: true}")),
        ("shard".to_string(), yaml("3")),
    ]);
    context.set("runner.os", Value::Text("macOS".to_string()));
    context.set("env.SCRIPTING", Value::Text("true".to_string()));
    context
}

fn is(source: &str) -> Tri {
    condition(source, &context())
}

#[test]
fn a_matrix_value_is_compared_with_text() {
    assert_eq!(is("matrix.os == 'macos-15'"), Tri::True);
    assert_eq!(is("matrix.os == 'ubuntu-22.04'"), Tri::False);
    assert_eq!(is("matrix.os != 'ubuntu-22.04'"), Tri::True);
    assert_eq!(is("${{ matrix.os == 'macos-15' }}"), Tri::True);
}

#[test]
fn a_text_is_compared_without_regard_to_case() {
    assert_eq!(is("matrix.os == 'MacOS-15'"), Tri::True);
    assert_eq!(is("runner.os == 'macos'"), Tri::True);
}

#[test]
fn a_nested_matrix_value_has_a_dotted_name() {
    assert_eq!(is("matrix.family.key == 'web'"), Tri::True);
    assert_eq!(is("matrix.family['key'] == 'web'"), Tri::True);
    assert_eq!(is("matrix.family.heavy"), Tri::True);
    assert_eq!(is("matrix.family.heavy == false"), Tri::False);
}

#[test]
fn a_number_in_the_matrix_equals_its_text() {
    assert_eq!(is("matrix.shard == 3"), Tri::True);
    assert_eq!(is("matrix.shard == '3'"), Tri::True);
    assert_eq!(is("matrix.shard > 2"), Tri::True);
    assert_eq!(is("matrix.shard <= 2"), Tri::False);
}

#[test]
fn a_name_the_matrix_lacks_is_null() {
    assert_eq!(is("matrix.missing"), Tri::False);
    assert_eq!(is("matrix.missing == 'x'"), Tri::False);
    assert_eq!(is("!matrix.missing"), Tri::True);
}

#[test]
fn without_a_matrix_its_names_are_unknown() {
    let mut context = Context::new();
    context.set("runner.os", Value::Text("Linux".to_string()));
    assert_eq!(condition("matrix.os == 'x'", &context), Tri::Unknown);
    assert_eq!(condition("runner.os == 'Linux'", &context), Tri::True);
}

#[test]
fn what_happens_in_the_run_is_unknown() {
    assert_eq!(is("github.event_name == 'workflow_dispatch'"), Tri::Unknown);
    assert_eq!(is("steps.build.outputs.ok == 'true'"), Tri::Unknown);
    assert_eq!(is("success()"), Tri::Unknown);
    assert_eq!(is("failure()"), Tri::Unknown);
    assert_eq!(is("cancelled()"), Tri::Unknown);
    assert_eq!(is("inputs.thing"), Tri::Unknown);
}

#[test]
fn always_is_true() {
    assert_eq!(is("always()"), Tri::True);
    assert_eq!(is("${{ always() }}"), Tri::True);
}

#[test]
fn and_is_false_when_one_side_is_false() {
    assert_eq!(is("github.event_name == 'push' && matrix.os == 'ubuntu-22.04'"), Tri::False);
    assert_eq!(is("matrix.os == 'ubuntu-22.04' && github.event_name == 'push'"), Tri::False);
    assert_eq!(is("github.event_name == 'push' && matrix.os == 'macos-15'"), Tri::Unknown);
    assert_eq!(is("matrix.os == 'macos-15' && env.SCRIPTING == 'true'"), Tri::True);
}

#[test]
fn or_is_true_when_one_side_is_true() {
    assert_eq!(is("github.event_name == 'push' || matrix.os == 'macos-15'"), Tri::True);
    assert_eq!(is("matrix.os == 'macos-15' || github.event_name == 'push'"), Tri::True);
    assert_eq!(is("github.event_name == 'push' || matrix.os == 'x'"), Tri::Unknown);
    assert_eq!(is("matrix.os == 'x' || matrix.os == 'y'"), Tri::False);
}

#[test]
fn not_keeps_what_is_unknown() {
    assert_eq!(is("!(github.event_name == 'push')"), Tri::Unknown);
    assert_eq!(is("!(matrix.os == 'macos-15')"), Tri::False);
    assert_eq!(is("!cancelled()"), Tri::Unknown);
}

#[test]
fn the_literals_are_known() {
    assert_eq!(is("true"), Tri::True);
    assert_eq!(is("false"), Tri::False);
    assert_eq!(is("null"), Tri::False);
    assert_eq!(is("''"), Tri::False);
    assert_eq!(is("'x'"), Tri::True);
    assert_eq!(is("0"), Tri::False);
}

#[test]
fn an_empty_condition_is_true() {
    assert_eq!(is(""), Tri::True);
    assert_eq!(is("  "), Tri::True);
}

#[test]
fn text_functions_work_on_known_text() {
    assert_eq!(is("contains(matrix.os, 'macos')"), Tri::True);
    assert_eq!(is("contains(matrix.os, 'windows')"), Tri::False);
    assert_eq!(is("startsWith(matrix.os, 'macos')"), Tri::True);
    assert_eq!(is("endsWith(matrix.os, '-15')"), Tri::True);
    assert_eq!(is("endsWith(github.ref, '-15')"), Tri::Unknown);
}

#[test]
fn contains_looks_into_a_list() {
    assert_eq!(is("contains(fromJSON('[\"a\", \"b\"]'), 'a')"), Tri::True);
    assert_eq!(is("contains(fromJSON('[\"a\", \"b\"]'), 'c')"), Tri::False);
    assert_eq!(is("contains(fromJSON('[\"a\", \"b\"]'), github.ref)"), Tri::Unknown);
}

#[test]
fn a_function_that_is_not_worked_out_is_unknown() {
    assert_eq!(is("hashFiles('**/Cargo.lock') != ''"), Tri::Unknown);
    assert_eq!(is("somethingElse(matrix.os) == 'macos-15'"), Tri::Unknown);
    assert_eq!(is("format('{0}', github.sha) == 'x'"), Tri::Unknown);
    assert_eq!(is("format('{1}', matrix.os) == 'x'"), Tri::Unknown);
    assert_eq!(is("format('{', matrix.os) == '{'"), Tri::Unknown);
}

#[test]
fn text_that_does_not_parse_is_unknown() {
    assert_eq!(is("matrix.os ==="), Tri::Unknown);
    assert_eq!(is("(matrix.os"), Tri::Unknown);
    assert_eq!(is("matrix.os == 'unclosed"), Tri::Unknown);
    assert_eq!(is("a @ b"), Tri::Unknown);
}

#[test]
fn an_expression_too_long_or_too_deep_is_unknown_and_does_not_crash() {
    let long = format!("matrix.os == '{}'", "a".repeat(LONGEST));
    assert_eq!(is(&long), Tri::Unknown);
    let deep = format!("{}true{}", "(".repeat(5_000), ")".repeat(5_000));
    assert_eq!(is(&deep), Tri::Unknown);
    let nots = format!("{}true", "!".repeat(5_000));
    assert_eq!(is(&nots), Tri::Unknown);
    let calls = format!("{}1{}", "contains(".repeat(1_000), ")".repeat(1_000));
    assert_eq!(is(&calls), Tri::Unknown);
}

#[test]
fn a_text_with_parts_is_filled_where_known() {
    let context = context();
    assert_eq!(
        interpolate("build-${{ matrix.os }}-${{ matrix.shard }}", &context),
        Value::Text("build-macos-15-3".to_string())
    );
    assert_eq!(interpolate("x-${{ github.sha }}", &context), Value::unknown());
    assert_eq!(interpolate("no parts", &context), Value::Text("no parts".to_string()));
    assert_eq!(interpolate("open ${{ matrix.os", &context), Value::unknown());
}

#[test]
fn fill_leaves_what_is_not_known_as_written() {
    let context = context();
    assert_eq!(
        fill("a ${{ matrix.os }} b ${{ github.sha }} c ${{ matrix.shard }}", &context),
        "a macos-15 b ${{ github.sha }} c 3"
    );
    assert_eq!(fill("open ${{ matrix.os", &context), "open ${{ matrix.os");
    assert_eq!(fill("plain", &context), "plain");
}

#[test]
fn too_many_parts_are_not_read() {
    let context = context();
    let many = "${{ matrix.os }}".repeat(MOST_PARTS + 1);
    assert_eq!(interpolate(&many, &context), Value::unknown());
    // fill stops at the limit and leaves the rest as written
    assert!(fill(&many, &context).contains("${{"));
}

#[test]
fn a_text_that_grows_too_long_is_not_made() {
    let mut context = Context::new();
    context.set("env.LONG", Value::Text("x".repeat(LONGEST_MADE / 4)));
    let five = "${{ env.LONG }}".repeat(5);
    assert_eq!(interpolate(&five, &context), Value::unknown());
    let filled = fill(&five, &context);
    assert!(filled.len() <= LONGEST_MADE + "${{ env.LONG }}".len() && filled.ends_with("${{ env.LONG }}"), "{}", filled.len());
}

#[test]
fn a_matrix_value_of_every_kind_is_read() {
    let mut context = Context::new();
    context.set_matrix(&[
        ("a".to_string(), yaml("null")),
        ("b".to_string(), yaml("[1, 2]")),
        ("c".to_string(), yaml("1.5")),
        ("d".to_string(), yaml("!tagged x")),
    ]);
    assert_eq!(condition("matrix.a", &context), Tri::False);
    assert_eq!(condition("contains(matrix.b, 2)", &context), Tri::True);
    assert_eq!(condition("matrix.c == 1.5", &context), Tri::True);
    assert_eq!(condition("matrix.d == 'x'", &context), Tri::Unknown);
}

#[test]
fn the_names_an_expression_reads_are_listed_without_functions_and_words() {
    assert_eq!(references("github.event.inputs.run_mode == 'ci' || github.event_name != 'push'"), vec!["github.event.inputs.run_mode", "github.event_name"]);
    assert_eq!(references("hashFiles('Cargo.lock') && true && !null"), Vec::<String>::new());
    assert_eq!(references("format('{0}-{1}', runner.os, inputs.path)"), vec!["runner.os", "inputs.path"]);
    assert_eq!(references("matrix.os && matrix.os"), vec!["matrix.os"]);
    assert!(references("'unterminated").is_empty());
}

#[test]
fn the_names_of_every_part_of_a_text_are_listed_once_in_order() {
    let text = "key: ${{ runner.os }}-${{ hashFiles('a') }}-${{ secrets.X }} ${{ runner.os }} ${{ inputs.a }}";
    assert_eq!(references_in(text), vec!["runner.os", "secrets.X", "inputs.a"]);
    assert!(references_in("no parts, $HOME and ${VAR}").is_empty());
    assert!(references_in("${{ unterminated").is_empty());
}

#[test]
fn the_names_under_a_prefix_are_listed_and_can_be_forgotten() {
    let mut context = Context::new();
    context.set("github.event.inputs.Run_Mode", Value::Text("ci".to_string()));
    context.set("github.event.inputs.other", Value::Bool(true));
    context.set("inputs.run_mode", Value::Text("ci".to_string()));
    context.set_null_under("inputs");
    assert_eq!(
        context.under("github.event.inputs"),
        [("other".to_string(), Value::Bool(true)), ("run_mode".to_string(), Value::Text("ci".to_string()))]
    );
    // a prefix is a whole word: `github.event.input` is not the start of `github.event.inputs`
    assert!(context.under("github.event.input").is_empty());
    let without = context.without("inputs");
    assert!(without.get("inputs.run_mode").is_unknown());
    assert!(without.get("inputs.other").is_unknown(), "the rest of them are not null any more");
    assert_eq!(without.get("github.event.inputs.run_mode"), Value::Text("ci".to_string()));
    // the context it was made from still knows them
    assert_eq!(context.get("inputs.run_mode"), Value::Text("ci".to_string()));
    assert_eq!(context.get("inputs.other"), Value::Null);
}

#[test]
fn a_text_is_put_together_from_known_values() {
    assert_eq!(is("format('{0}/{1}', matrix.os, matrix.shard) == 'macos-15/3'"), Tri::True);
    assert_eq!(is("format('{{0}} {0}', matrix.shard) == '{0} 3'"), Tri::True);
    assert_eq!(is("join(fromJSON('[1, 2]'), '-') == '1-2'"), Tri::True);
    assert_eq!(is("join(fromJSON('[\"a\", \"b\"]')) == 'a,b'"), Tri::True);
    assert_eq!(is("join(github.sha, '-') == ''"), Tri::Unknown);
}

#[test]
fn a_json_text_gives_its_parts() {
    let context = context();
    let value = |source: &str| evaluate(source, &context);
    assert_eq!(value("fromJSON('{\"a\": {\"B\": 7}}').a.b"), Value::Number(7.0));
    assert_eq!(value("fromJSON('{\"a\": [\"x\", \"y\"]}').a[1]"), Value::Text("y".to_string()));
    assert_eq!(value("fromJSON('{\"a\": 1}')['a']"), Value::Number(1.0));
    assert_eq!(value("fromJSON('{\"a\": 1}').missing"), Value::Null);
    assert_eq!(value("fromJSON('{\"a\": 1}')[matrix.os]"), Value::Null);
    assert_eq!(value("fromJSON('[{\"n\": \"x\"}, {\"m\": 1}, {\"n\": \"y\"}]').*.n"), Value::List(vec![Value::Text("x".to_string()), Value::Text("y".to_string())]));
    assert_eq!(value("fromJSON('{\"a\": 1}')[github.sha]"), Value::unknown());
    assert_eq!(value("fromJSON('not json').a"), Value::unknown());
    // the two brackets at the end of the text do not end the expression
    assert_eq!(interpolate("x${{ fromJSON('{\"a\": {\"b\": 1}}').a.b }}y", &context), Value::Text("x1y".to_string()));
    assert_eq!(condition("${{ fromJSON('{\"a\": {\"b\": 1}}').a.b == 1 }}", &context), Tri::True);
}

#[test]
fn the_payload_of_an_event_is_asked_by_its_path() {
    let mut context = Context::new();
    let payload = serde_json::json!({"pull_request": {"number": 7, "draft": false, "labels": [{"name": "bug"}, {"name": "Fast"}]}});
    context.set("github.event", Value::from_json(&payload));
    assert_eq!(evaluate("github.event.pull_request.number", &context), Value::Number(7.0));
    assert_eq!(condition("contains(github.event.pull_request.labels.*.name, 'fast')", &context), Tri::True);
    assert_eq!(condition("contains(github.event.pull_request.labels.*.name, 'slow')", &context), Tri::False);
    assert_eq!(condition("github.event.pull_request.draft == false", &context), Tri::True);
    // the payload is whole: what it does not have is null
    assert_eq!(evaluate("github.event.issue.number", &context), Value::Null);
    assert_eq!(evaluate("github.sha", &context), Value::unknown());
    let text = evaluate("toJSON(github.event.pull_request.labels)", &context).text().unwrap();
    assert_eq!(serde_json::from_str::<serde_json::Value>(&text).unwrap(), payload["pull_request"]["labels"]);
}

#[test]
fn the_state_of_a_running_job_decides_the_status_functions() {
    let mut context = Context::new();
    context.set_status(RunStatus::default());
    assert_eq!(condition("success()", &context), Tri::True);
    assert_eq!(condition("failure() || cancelled()", &context), Tri::False);
    context.set_status(RunStatus { failed: true, cancelled: false });
    assert_eq!(condition("success()", &context), Tri::False);
    assert_eq!(condition("failure()", &context), Tri::True);
    assert_eq!(condition("always() && !cancelled()", &context), Tri::True);
}

#[test]
fn a_secret_is_carried_by_name_and_never_judged_by_its_text() {
    let mut context = Context::new();
    context.set("secrets.TOKEN", Value::Text(secret_mark("TOKEN")));
    assert_eq!(condition("secrets.TOKEN != ''", &context), Tri::True);
    assert_eq!(condition("secrets.TOKEN == ''", &context), Tri::False);
    assert_eq!(condition("secrets.TOKEN != null", &context), Tri::True);
    assert_eq!(condition("secrets.TOKEN", &context), Tri::True);
    for asks_for_the_text in ["secrets.TOKEN == 'x'", "secrets.TOKEN == 7", "secrets.TOKEN > 'a'", "startsWith(secrets.TOKEN, 'gh')", "contains('ghx', secrets.TOKEN)", "toJSON(secrets.TOKEN) == ''", "fromJSON(secrets.TOKEN)"] {
        assert_eq!(condition(asks_for_the_text, &context), Tri::Unknown, "{asks_for_the_text}");
    }
    assert_eq!(interpolate("Bearer ${{ secrets.TOKEN }}", &context), Value::Text(format!("Bearer {}", secret_mark("TOKEN"))));
}

#[test]
fn a_context_that_is_whole_is_written_as_json() {
    let mut context = Context::new();
    context.set("steps.a.outputs.x", Value::Text("1".to_string()));
    context.set("steps.a.outcome", Value::Text("success".to_string()));
    assert_eq!(evaluate("toJSON(steps)", &context), Value::unknown());
    context.set_null_under("steps");
    let text = evaluate("toJSON(steps)", &context).text().unwrap();
    assert_eq!(serde_json::from_str::<serde_json::Value>(&text).unwrap(), serde_json::json!({"a": {"outputs": {"x": "1"}, "outcome": "success"}}));
    context.set("steps.b.outputs.y", Value::unknown());
    assert_eq!(evaluate("toJSON(steps)", &context), Value::unknown());
}

#[test]
fn hash_files_reads_the_folder_of_the_running_job() {
    let folder = crate::scratch::Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-expr-hash-{}", std::process::id())));
    std::fs::create_dir_all(&*folder).unwrap();
    std::fs::write(folder.join("a.lock"), "one").unwrap();
    let mut context = Context::new();
    context.set_folder(&folder, &Ok(crate::file_worker::Worker::locked()));
    let Value::Text(first) = evaluate("hashFiles('*.lock')", &context) else { panic!("no digest") };
    assert_eq!(first.len(), 64);
    std::fs::write(folder.join("a.lock"), "two").unwrap();
    assert_eq!(evaluate("hashFiles('*.lock')", &context), Value::Text(first.clone()), "one step works it out once");
    context.set_folder(&folder, &Ok(crate::file_worker::Worker::locked()));
    assert_ne!(evaluate("hashFiles('*.lock')", &context), Value::Text(first), "the next step reads the files again");
    assert_eq!(evaluate("hashFiles('*.none')", &context), Value::Text(String::new()));
    assert_eq!(no_digest_in("hashFiles('*.none') || github.nobody", &context), None, "no file is an answer");
}

/// Example: this system has no lock for the process that reads the files.
#[test]
fn hash_files_without_an_answer_is_unknown_and_says_why() {
    let mut context = Context::new();
    context.set_folder(Path::new("/there-is-no-such-folder"), &Err("no lock here".to_string()));
    for text in ["hashFiles('a', 'b') != ''", "${{ format('x-{0}', hashFiles('a', 'b')) }}", "github.nobody || !hashFiles('a', 'b')"] {
        assert_eq!(condition(text, &context), Tri::Unknown, "{text}");
        assert_eq!(no_digest_in(text, &context).as_deref(), Some("hashFiles(a, b) has no answer: no lock here"), "{text}");
    }
    // what decides without it does not ask
    assert_eq!(condition("false && hashFiles('c')", &context), Tri::False);
    assert_eq!(no_digest_in("false && hashFiles('c')", &context), None);
    assert_eq!(no_digest_in("${{ github.nobody }}", &context), None);
}
