//! The budget of nodes of the YAML read: what it counts, what it refuses and how fast.

use super::*;
use std::time::{Duration, Instant};

#[test]
fn every_scalar_list_and_mapping_is_one_node_and_an_alias_counts_at_every_use() {
    assert_eq!(count_nodes("a", 100), 1);
    assert_eq!(count_nodes("[1, 2, 3]", 100), 4);
    assert_eq!(count_nodes("a: 1\nb: [x, y]\n", 100), 1 + 2 + 1 + 3, "a mapping, two keys, one scalar and a list of two");
    // the anchor is a list of three scalars (4 nodes); the second list holds it twice
    assert_eq!(count_nodes("one: &x [1, 2, 3]\ntwo: [*x, *x]\n", 100), 1 + 2 + 4 + (1 + 2 * 4), "a mapping, two keys, the list, the second list and two copies");
    let tagged = count_nodes("!tagged [1, 2]", 100);
    assert!((4..=5).contains(&tagged), "{tagged}");
}

#[test]
fn a_text_over_the_budget_stops_the_count_one_node_past_it() {
    let long = format!("[{}]", vec!["x"; 50].join(", "));
    assert_eq!(count_nodes(&long, 10), 11);
    assert_eq!(count_nodes(&long, 51), 51);
    assert!(read_within(&long, 50).unwrap_err().contains("more than 50 YAML nodes"));
    assert!(read_within(&long, 51).is_ok());
}

#[test]
fn a_file_of_a_few_hundred_kilobytes_that_stands_for_billions_of_nodes_is_refused_at_once() {
    let mut text = String::from("anchor: &x [");
    text.push_str(&vec!["1"; 100_000].join(","));
    text.push_str("]\ncopies: [");
    text.push_str(&vec!["*x"; 40_000].join(","));
    text.push_str("]\n");
    assert!(text.len() < 400_000, "{}", text.len());
    let began = Instant::now();
    let why = read(&text).unwrap_err();
    assert!(why.contains("more than 200000 YAML nodes"), "{why}");
    assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
}

#[test]
fn a_workflow_with_aliases_inside_the_budget_reads_as_serde_yaml_reads_it() {
    let text = "env: &env\n  A: 1\n  B: two\njobs:\n  one:\n    env: *env\n    steps: [{run: a}, {run: b}]\n  two:\n    env: *env\n";
    let read = read(text).unwrap();
    assert_eq!(read, serde_yaml::from_str::<Yaml>(text).unwrap());
    assert_eq!(read["jobs"]["two"]["env"]["B"], Yaml::String("two".to_string()));
}

#[test]
fn a_text_that_is_invalid_gives_the_error_of_serde_yaml() {
    let why = read("a: [1, 2\nb: 3\n").unwrap_err();
    assert!(!why.contains("YAML nodes"), "{why}");
    assert!(read("").is_ok(), "an empty text is a null value");
}
