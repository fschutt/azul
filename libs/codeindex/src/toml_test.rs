use super::*;

const CARGO: &str = r##"
# a comment
[package]
name = "azul-code"   # trailing
version = "0.1.0"
edition = "2021"
description = """
    many
    lines
"""
authors = ["A <a@b.c>", 'B']

[lib]
name = "azul_code"
path = "src/lib.rs"

[[bin]]
name = "azcode"
path = "src/main.rs"

[[bin]]
name = "other"

[features]
default = ["a", "b"]
a = []
b = ["dep:x", "y/z",
     "w"]

[dependencies]
serde = "1.0"
azul-appkit = { path = "../azul-appkit", features = ["x", "y"], default-features = false }
renamed = { package = "real", version = "2" }
ws.workspace = true
syn = { version = "2.0.101", features = ["full", "parsing"] }

[dependencies.tokio]
version = "1"
path = "../tokio"

[target.'cfg(unix)'.dependencies]
libc = "0.2"

[workspace]
members = ["a", "b/*"]
exclude = [
    "c",
]
"##;

#[test]
fn a_cargo_manifest_is_read() {
    let t = parse(CARGO);
    let p = t.table(&["package"]).expect("package");
    assert_eq!(p.str("name"), Some("azul-code"));
    assert_eq!(p.str("edition"), Some("2021"));
    assert!(p.str("description").expect("d").contains("many\n    lines"));
    assert_eq!(p.get("authors").and_then(|v| v.as_arr()).map(|a| a.len()), Some(2));
    assert_eq!(t.table(&["lib"]).and_then(|l| l.str("path")), Some("src/lib.rs"));
    let bins = t.all(&["bin"]);
    assert_eq!(bins.len(), 2);
    assert!(bins[0].array_item);
    assert_eq!(bins[1].str("name"), Some("other"));
}

#[test]
fn arrays_over_several_lines_and_inline_tables() {
    let t = parse(CARGO);
    let f = t.table(&["features"]).expect("features");
    let b: Vec<&str> = f.get("b").and_then(|v| v.as_arr()).expect("b").iter().filter_map(|v| v.as_str()).collect();
    assert_eq!(b, vec!["dep:x", "y/z", "w"]);
    let d = t.table(&["dependencies"]).expect("deps");
    assert_eq!(d.str("serde"), Some("1.0"));
    let ak = d.get("azul-appkit").expect("appkit");
    assert_eq!(ak.get("path").and_then(|v| v.as_str()), Some("../azul-appkit"));
    assert_eq!(ak.get("default-features").and_then(|v| v.as_bool()), Some(false));
    assert_eq!(d.get("renamed").and_then(|v| v.get("package")).and_then(|v| v.as_str()), Some("real"));
    assert_eq!(d.get("ws.workspace").and_then(|v| v.as_bool()), Some(true));
}

#[test]
fn sub_tables_and_quoted_names() {
    let t = parse(CARGO);
    assert_eq!(t.table(&["dependencies", "tokio"]).and_then(|x| x.str("path")), Some("../tokio"));
    let target = t.tables.iter().find(|x| x.path.first().map(|s| s.as_str()) == Some("target")).expect("target");
    assert_eq!(target.path, vec!["target", "cfg(unix)", "dependencies"]);
    assert_eq!(target.str("libc"), Some("0.2"));
    let w = t.table(&["workspace"]).expect("workspace");
    assert_eq!(w.get("exclude").and_then(|v| v.as_arr()).map(|a| a.len()), Some(1));
}

#[test]
fn numbers_booleans_and_junk() {
    let t = parse("a = 1_000\nb = true\nc = 1.5\nd = 1979-05-27\ne = nonsense here\nf = \"ok\"\n= broken\n[x\ng = 1\n");
    let r = &t.tables[0];
    assert_eq!(r.get("a"), Some(&Value::Int(1000)));
    assert_eq!(r.get("b"), Some(&Value::Bool(true)));
    assert_eq!(r.get("c"), Some(&Value::Other));
    assert_eq!(r.str("f"), Some("ok"));
}

#[test]
fn escapes_and_literal_strings() {
    let t = parse("a = \"x\\ty\\u00e9\\\"\"\nb = 'C:\\path'\nc = '''raw\nline'''\n");
    let r = &t.tables[0];
    assert_eq!(r.str("a"), Some("x\ty\u{e9}\""));
    assert_eq!(r.str("b"), Some("C:\\path"));
    assert_eq!(r.str("c"), Some("raw\nline"));
}

#[test]
fn bad_input_never_panics() {
    for s in ["", "[", "[[", "[a", "a =", "a = [", "a = {", "a = \"", "a = '''", "\"\"\"", "[a]\n[[a]]\n[a.b.c]", "a = [[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[1]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]", "\u{feff}a = 1", "a.b.c = 1", "= = =", "a = { b = { c = { d = 1"] {
        let _ = parse(s);
    }
    for cut in 0..CARGO.len() {
        if CARGO.is_char_boundary(cut) {
            let _ = parse(&CARGO[..cut]);
        }
    }
}
