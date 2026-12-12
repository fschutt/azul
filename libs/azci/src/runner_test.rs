use super::*;
use crate::tool_use::Used;

fn tool(name: &str) -> Used {
    Used { name: name.to_string(), digest: format!("sha384:{}", "b".repeat(96)), package: true }
}

fn flag_values(args: &[String], flag: &str) -> Vec<String> {
    args.windows(2)
        .filter(|pair| pair[0] == flag)
        .map(|pair| pair[1].clone())
        .collect()
}

#[test]
fn cargo_and_rustc_run_with_a_home_and_a_big_stack() {
    for used in [vec![tool("cargo")], vec![tool("rustc")], vec![tool("cargo"), tool("rustc")]] {
        let spec = Spec { tools: used, ..Spec::default() };
        let args = wasmer_args(None, &spec);
        // once each, and in front of the program: `wasmer run <flags> wasmer/bash`
        assert_eq!(flag_values(&args, "--stack-size"), ["33554432"]);
        assert_eq!(flag_values(&args, "--env"), ["HOME=/tmp"]);
        let stack = args.iter().position(|a| a == "--stack-size").unwrap();
        assert!(stack < args.iter().position(|a| a == "wasmer/bash").unwrap());
    }
}

#[test]
fn other_tools_get_no_setting_and_diff_is_never_asked_for_its_version() {
    for name in ["diff", "cmp", "grep", "gh"] {
        let spec = Spec { tools: vec![tool(name)], ..Spec::default() };
        let args = wasmer_args(None, &spec);
        assert!(!args.iter().any(|a| a == "--stack-size" || a == "--env"), "{name}");
        assert!(!args.iter().any(|a| a.contains("--version")), "{name}");
    }
}

#[test]
fn what_the_job_names_wins_over_a_default() {
    let spec = Spec {
        tools: vec![tool("cargo")],
        variables: vec![("HOME".to_string(), "/work/home".to_string())],
        ..Spec::default()
    };
    assert_eq!(flag_values(&wasmer_args(None, &spec), "--env"), ["HOME=/work/home"]);
}
