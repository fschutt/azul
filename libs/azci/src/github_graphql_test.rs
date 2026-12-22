use super::*;

/// A repository with two pull requests, and a mutation that repeats what it was given.
struct Sample;

impl Root for Sample {
    fn top(&mut self, mutation: bool, name: &str, args: &Map<String, Value>) -> Result<Value, String> {
        match (mutation, name) {
            (false, "repository") => Ok(json!({"__typename": "Repository", "name": args["name"]})),
            (true, "addComment") => Ok(json!({"commentEdge": {"node": {"__typename": "IssueComment", "body": args["input"]["body"], "url": "u"}}})),
            _ => Err(format!("{name} is not known here")),
        }
    }
    fn field(&mut self, object: &Value, name: &str, args: &Map<String, Value>) -> Option<Result<Value, String>> {
        let pull = |number: u64| json!({"__typename": "PullRequest", "number": number, "title": format!("#{number}"), "labels": {"nodes": [{"name": "a"}, {"name": "b"}]}, "body": null, "long": "x".repeat(200_000)});
        match (object["__typename"].as_str(), name) {
            (Some("Repository"), "pullRequest") => Some(Ok(args["number"].as_u64().map_or(Value::Null, pull))),
            (Some("Repository"), "pullRequests") => Some(connection(vec![pull(1), pull(2)], args)),
            _ => None,
        }
    }
}

fn ask(query: &str, variables: Value) -> Result<Value, String> {
    answer(query, &variables, &mut Sample)
}

#[test]
fn a_question_of_gh_is_answered_field_by_field() {
    let query = r#"
        fragment pr on PullRequest { number title: title, ...more }
        fragment more on PullRequest { labels(first: 100) { nodes { name } totalCount: nodes { name } } }
        # the one of gh pr view
        query PullRequestByNumber($owner: String!, $repo: String!, $pr_number: Int!, $states: [PullRequestState!] = OPEN) {
            repository(owner: $owner, name: $repo) {
                name
                pullRequest(number: $pr_number) { ...pr body ... on Issue { nothing } ... on PullRequest { again: number } }
            }
        }"#;
    let said = ask(query, json!({"owner": "acme", "repo": "site", "pr_number": 7})).unwrap();
    assert_eq!(said, json!({"repository": {"name": "site", "pullRequest": {"number": 7, "title": "#7", "labels": {"nodes": [{"name": "a"}, {"name": "b"}], "totalCount": [{"name": "a"}, {"name": "b"}]}, "body": null, "again": 7}}}));
    let said = ask(r#"{ r: repository(owner: "a", name: "b\u0041") { name pullRequests(first: 1, states: [OPEN, CLOSED]) { totalCount edges { node { number } } pageInfo { hasNextPage } } } }"#, Value::Null).unwrap();
    assert_eq!(said, json!({"r": {"name": "bA", "pullRequests": {"totalCount": 2, "edges": [{"node": {"number": 1}}], "pageInfo": {"hasNextPage": true}}}}));
    // the rest is asked for with the cursor of the first page
    let pages = |args: &str| ask(&format!("{{ repository(name: \"a\") {{ pullRequests{args} {{ nodes {{ number }} pageInfo {{ hasNextPage endCursor }} }} }} }}"), Value::Null).map(|said| said["repository"]["pullRequests"].clone());
    let page = |number: u64, more: bool, end: &str| json!({"nodes": [{"number": number}], "pageInfo": {"hasNextPage": more, "endCursor": end}});
    assert_eq!((pages("(first: 1)"), pages("(first: 1, after: \"1\")"), pages("(last: 1)")), (Ok(page(1, true, "1")), Ok(page(2, false, "2")), Ok(page(2, false, "2"))));
    assert_eq!(pages("").unwrap()["nodes"].as_array().unwrap().len(), 2);
    assert!(pages("(first: 1, after: \"x\")").is_err() && pages("(first: 101)").is_err() && pages("(first: 1, before: \"1\")").is_err());
    let said = ask("mutation CommentCreate($input:AddCommentInput!){addComment(input: $input){commentEdge{node{url body}}}}", json!({"input": {"subjectId": "x", "body": "hi"}})).unwrap();
    assert_eq!(said, json!({"addComment": {"commentEdge": {"node": {"url": "u", "body": "hi"}}}}));
    let said = ask(r#"mutation { addComment(input: {subjectId: "x", body: """ long "text" """}) { commentEdge { node { body } } } }"#, Value::Null).unwrap();
    assert_eq!(said["addComment"]["commentEdge"]["node"]["body"], r#"long "text""#);
}

#[test]
fn what_is_not_known_or_not_readable_is_an_error_with_its_name() {
    for (query, why) in [
        ("{ repository(owner: \"a\", name: \"b\") { pullRequest(number: 1) { mergeQueueEntry { id } } } }", "repository.pullRequest.mergeQueueEntry is not known"),
        ("{ search(query: \"x\") { nodes { id } } }", "search is not known"),
        ("mutation { deleteRef(input: {}) { clientMutationId } }", "deleteRef is not known"),
        ("{ repository(name: \"a\") { ...gone } }", "fragment gone is missing"),
        ("{ repository(name: \"a\") { name @include(if: false) } }", "directive"),
        ("{ a", "ends early"),
        ("", "no question"),
        ("subscription { a }", "subscription is no question"),
        ("{ a(b: \"x) }", "no end"),
        ("{ a \u{1} }", "has no place"),
        ("query { a } query { b }", "two questions"),
        ("{ repository(name: \"a\") }", "what it wants of repository"),
        ("{ repository(name: \"a\") { pullRequest(number: 1) } }", "what it wants of repository.pullRequest"),
    ] {
        let said = ask(query, Value::Null).unwrap_err();
        assert!(said.contains(why), "{query}: {said}");
    }
}

#[test]
fn a_question_that_is_made_to_never_end_ends() {
    let deep = format!("{}a{}", "{ a ".repeat(5000), "}".repeat(5000));
    assert!(ask(&deep, Value::Null).is_err());
    assert!(ask("fragment f on Repository { ...f } { repository(name: \"a\") { ...f } }", Value::Null).unwrap_err().contains("too deep"));
    let mut wide = String::from("fragment f0 on Repository { name }");
    for at in 1..12 {
        wide.push_str(&format!(" fragment f{at} on Repository {{ {} }}", format!("...f{} ", at - 1).repeat(10)));
    }
    assert!(ask(&format!("{wide} {{ repository(name: \"a\") {{ ...f11 }} }}"), Value::Null).unwrap_err().contains("too much"));
    assert!(ask(&format!("{{ a(b: {}1{}) }}", "[".repeat(5000), "]".repeat(5000)), Value::Null).is_err());
    assert!(ask(&"a ".repeat(MOST_TOKENS * 2), Value::Null).unwrap_err().contains("too long"));
    assert!(ask(&format!("{{ {} }}", (0..60).map(|at| format!("a{at}: repository(name: \"a\") {{ name }} ")).collect::<String>()), Value::Null).unwrap_err().contains("questions in one"));
}

#[test]
fn a_small_question_never_becomes_a_large_answer() {
    let started = std::time::Instant::now();
    // a long text many times over, under many names, from the records and from what the question brings
    let many = |field: &str| (0..5000).map(|at| format!("b{at}: {field} ")).collect::<String>();
    let wide = format!("fragment f on PullRequest {{ {} }} {{ {} }}", many("long"), (0..20).map(|at| format!("a{at}: repository(name: \"a\") {{ pullRequest(number: 1) {{ ...f }} }} ")).collect::<String>());
    assert!(ask(&wide, Value::Null).unwrap_err().contains("too large"));
    let given = format!("query($v: String) {{ repository(name: $v) {{ {} }} }}", many("name"));
    assert!(ask(&given, json!({"v": "y".repeat(180_000)})).unwrap_err().contains("too large"));
    // parts that would be copied over and over
    let mut deep = format!("fragment f0 on Repository {{ p: pullRequest(number: 1) {{ {} }} }}", "number ".repeat(9000));
    for at in 1..8 {
        deep.push_str(&format!(" fragment f{at} on Repository {{ {} }}", format!("...f{} ", at - 1).repeat(4)));
    }
    let _ = ask(&format!("{deep} {{ repository(name: \"a\") {{ ...f7 }} }}"), Value::Null);
    assert!(started.elapsed() < std::time::Duration::from_secs(20), "{:?}", started.elapsed());
}
