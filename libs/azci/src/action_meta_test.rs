use super::*;

const SCRIPT: &str = "name: Labels\ninputs:\n  repo-token:\n    default: ${{ github.token }}\n  sync labels:\n    required: true\n  many:\n    default: 3\noutputs:\n  a:\n    description: x\nruns:\n  using: node24\n  main: ../lib/main.js\n  post: dist/post.js\n  post-if: success()\n";

#[test]
fn a_javascript_action_names_its_programs_from_the_top_of_the_repository() {
    let meta = read(SCRIPT, "init").unwrap();
    let Runs::Script(script) = &meta.runs else { panic!("{meta:?}") };
    assert_eq!((script.main.as_str(), script.post.as_deref(), script.pre.as_deref(), script.post_if.as_deref()), ("lib/main.js", Some("init/dist/post.js"), None, Some("success()")));
    let names: Vec<(&str, Option<&str>, bool)> = meta.inputs.iter().map(|(name, input)| (name.as_str(), input.default.as_deref(), input.required)).collect();
    assert_eq!(names, [("repo-token", Some("${{ github.token }}"), false), ("sync labels", None, true), ("many", Some("3"), false)]);
    // the outputs of a JavaScript action come from its program
    assert!(meta.outputs.is_empty());
}

#[test]
fn a_composite_action_has_steps_and_outputs() {
    let meta = read("name: x\noutputs:\n  it:\n    value: ${{ steps.a.outputs.b }}\nruns:\n  using: Composite\n  steps:\n    - run: echo\n      shell: bash\n", "").unwrap();
    assert!(matches!(&meta.runs, Runs::Steps(steps) if steps.len() == 1));
    assert_eq!(meta.outputs, [("it".to_string(), "${{ steps.a.outputs.b }}".to_string())]);
    let docker = read("runs:\n  using: docker\n  image: docker://alpine:3\n", "").unwrap();
    assert_eq!(docker.runs, Runs::Docker("docker://alpine:3".to_string()));
}

#[test]
fn what_is_not_understood_refuses_the_action() {
    for (text, says) in [
        ("name: x\n", "does not say what it runs"),
        ("runs:\n  using: python\n  main: a.py\n", "no kind of action"),
        ("runs:\n  using: node\n  main: a.js\n", "no kind of action"),
        ("runs:\n  using: node20\n", "names no program"),
        ("runs:\n  using: node20\n  main: ../../etc/x.js\n", "outside the repository"),
        ("runs:\n  using: node20\n  main: /etc/x.js\n", "not a file of the action"),
        ("runs:\n  using: composite\n", "no steps"),
        ("runs: [\n", "refused"),
        ("a: &a [x, x, x, x, x, x, x, x, x, x]\nb: &b [*a, *a, *a, *a, *a, *a, *a, *a, *a, *a]\nc: &c [*b, *b, *b, *b, *b, *b, *b, *b, *b, *b]\nd: &d [*c, *c, *c, *c, *c, *c, *c, *c, *c, *c]\ne: [*d, *d, *d, *d, *d, *d, *d, *d, *d, *d]\n", "more than"),
    ] {
        let why = read(text, "sub").unwrap_err();
        assert!(why.contains(says), "{text:?}: {why}");
    }
    let deep = format!("a: {}{}\nruns:\n  using: node20\n  main: x\n", "[".repeat(60), "]".repeat(60));
    assert!(read(&deep, "").is_err());
}

#[test]
fn the_name_of_an_input_makes_its_variable() {
    assert_eq!(variable_of("repo-token"), "INPUT_REPO-TOKEN");
    assert_eq!(variable_of("sync labels"), "INPUT_SYNC_LABELS");
}

#[test]
fn pairs_take_plain_values_only() {
    let yaml: Yaml = serde_yaml::from_str("{a: 1, b: true, c: null, d: x}").unwrap();
    let found = pairs(Some(&yaml), "its env").unwrap();
    assert_eq!(found, [("a", "1"), ("b", "true"), ("c", ""), ("d", "x")].map(|(name, value)| (name.to_string(), value.to_string())));
    let list: Yaml = serde_yaml::from_str("{a: [1]}").unwrap();
    assert!(pairs(Some(&list), "its env").unwrap_err().contains("a is not a plain value"));
    assert!(pairs(None, "its env").unwrap().is_empty());
}
