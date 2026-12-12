use super::*;
use crate::index::{Index, Options, Progress};
use crate::testutil::*;

const LIB: &str = "//! The base crate.\n\npub mod shapes;\npub mod util;\n\n/// A shared helper.\npub fn helper(x: u32) -> u32 {\n    let _y = twice!(x);\n    x + 1\n}\n\npub struct Config {\n    pub name: String,\n    verbose: bool,\n}\n\nimpl Config {\n    /// Makes a config.\n    pub fn new(name: &str) -> Config {\n        Config { name: name.to_string(), verbose: false }\n    }\n\n    pub fn is_verbose(&self) -> bool {\n        self.verbose\n    }\n}\n\nmacro_rules! twice {\n    ($e:expr) => { $e + $e };\n}\n";

const SHAPES: &str = "use crate::util::Matrix;\nuse super::helper;\n\npub enum Color { Red, Green }\n\npub struct Circle { pub r: f32, pub center: Matrix }\n\nimpl Circle {\n    pub fn area(&self) -> f32 { self.r * self.r }\n    pub fn grow(&mut self, by: f32) { self.r += by; }\n    pub fn demo(&self) -> f32 {\n        let c = Circle { r: 1.0, center: Matrix::identity() };\n        let d: Circle = Circle::unit();\n        let total = helper(2);\n        c.area() + d.area() + self.area() + total as f32\n    }\n    fn unit() -> Circle { Circle { r: 1.0, center: Matrix::identity() } }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn grows() {\n        let mut c = Circle::unit();\n        c.grow(1.0);\n        assert_eq!(Color::Red as u8, 0);\n    }\n}\n";

const UTIL: &str = "pub struct Matrix { pub rows: u32 }\n\nimpl Matrix {\n    pub fn identity() -> Matrix { Matrix { rows: 1 } }\n    pub fn rows(&self) -> u32 { self.rows }\n}\n\npub fn helper() {}\n";

const MAIN: &str = "use base::shapes::{Circle, Color};\nuse base::Config;\n\nfn main() {\n    let cfg = Config::new(\"x\");\n    let name = cfg.name.clone();\n    let v = cfg.is_verbose();\n    let circle = Circle { r: 2.0, center: base::util::Matrix::identity() };\n    println!(\"{}\", circle.area());\n    let _ = (name, v, Color::Green);\n}\n";

const GO_MAIN: &str = "package main\n\nimport (\n\t\"fmt\"\n\n\t\"example.com/g/store\"\n)\n\nfunc main() {\n\ts := store.New(\"x\")\n\ts.Put(\"a\", 1)\n\tfmt.Println(s.Len(), helper())\n}\n\nfunc helper() int { return 1 }\n";

const GO_STORE: &str = "// Package store keeps values.\npackage store\n\n// Store holds values.\ntype Store struct {\n\tname  string\n\titems map[string]int\n}\n\n// New makes a store.\nfunc New(name string) *Store { return &Store{name: name} }\n\n// Put stores a value.\nfunc (s *Store) Put(k string, v int) { s.items[k] = v }\n\nfunc (s *Store) Len() int { return len(s.items) }\n";

struct Fx {
    t: TempDir,
    ix: Index,
}

fn fixture(name: &str) -> Fx {
    let t = TempDir::new(name);
    t.write("q/Cargo.toml", "[workspace]\nmembers = [\"base\", \"app\"]\n");
    t.write("q/base/Cargo.toml", "[package]\nname = \"base\"\nversion = \"0.1.0\"\n");
    t.write("q/base/src/lib.rs", LIB);
    t.write("q/base/src/shapes.rs", SHAPES);
    t.write("q/base/src/util.rs", UTIL);
    t.write("q/app/Cargo.toml", "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\nbase = { path = \"../base\" }\n");
    t.write("q/app/src/main.rs", MAIN);
    t.write("g/go.mod", "module example.com/g\n\ngo 1.22\n");
    t.write("g/main.go", GO_MAIN);
    t.write("g/store/store.go", GO_STORE);
    let o = Options { threads: 2, ..Options::default() };
    let ix = Index::open(&[t.join("q"), t.join("g")], &o, &|_p: Progress| {});
    Fx { t, ix }
}

/// The (line, column) of the nth occurrence of `needle` in `text`, `delta` bytes into it.
fn pos(text: &str, needle: &str, nth: usize, delta: usize) -> (u32, u32) {
    let mut from = 0;
    let mut at = 0;
    for _ in 0..=nth {
        at = from + text[from..].find(needle).expect("needle in text");
        from = at + 1;
    }
    let at = at + delta;
    let line = text[..at].matches('\n').count() as u32;
    let ls = text[..at].rfind('\n').map(|i| i + 1).unwrap_or(0);
    (line, (at - ls) as u32)
}

impl Fx {
    fn p(&self, rel: &str) -> PathBuf {
        self.t.join(rel)
    }

    fn goto(&self, rel: &str, text: &str, needle: &str, nth: usize, delta: usize) -> Vec<Location> {
        let (l, c) = pos(text, needle, nth, delta);
        self.ix.goto_definition(&self.p(rel), l, c, text)
    }
}

fn files_of(v: &[Location]) -> Vec<String> {
    v.iter().map(|l| l.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()).collect()
}

#[test]
fn offset_of_counts_bytes_and_clamps_to_the_line() {
    assert_eq!(offset_of("ab\ncde\n", 1, 2), 5);
    assert_eq!(offset_of("ab\ncde\n", 1, 99), 6);
    assert_eq!(offset_of("ab\n", 9, 0), 3);
    assert_eq!(offset_of("", 0, 0), 0);
}

#[test]
fn doc_text_strips_markers() {
    let src = b"/// First line.\n///\n/// Second.\n";
    assert_eq!(doc_text(src, 0, src.len() as u32), "First line.\n\nSecond.");
    let src2 = b"/** Block\n * text\n */";
    assert_eq!(doc_text(src2, 0, src2.len() as u32), "Block\ntext");
    assert_eq!(doc_text(b"", 0, 0), "");
    assert_eq!(doc_text(b"abc", 2, 99), "");
}

#[test]
fn goto_follows_a_use_of_a_sibling_module_item() {
    let f = fixture("q_goto_use");
    let r = f.goto("q/base/src/shapes.rs", SHAPES, "Matrix", 1, 1);
    assert_eq!(files_of(&r), vec!["util.rs"]);
    assert_eq!(r[0].kind, LocKind::Item(Kind::Struct));
    assert!(r[0].exact);
}

#[test]
fn goto_prefers_the_imported_item_over_an_item_of_the_same_name_elsewhere() {
    let f = fixture("q_goto_helper");
    let r = f.goto("q/base/src/shapes.rs", SHAPES, "helper(2)", 0, 1);
    assert_eq!(files_of(&r), vec!["lib.rs"], "use super::helper, not util::helper");
    assert_eq!(r[0].line, 6);
    assert!(r[0].exact);
}

#[test]
fn goto_resolves_associated_functions_and_variants_through_globs() {
    let f = fixture("q_goto_assoc");
    let r = f.goto("q/base/src/shapes.rs", SHAPES, "unit()", 0, 1);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].name, "unit");
    assert_eq!(r[0].container, "Circle");
    assert!(r[0].exact);
    let r = f.goto("q/base/src/shapes.rs", SHAPES, "Red", 0, 1);
    assert_eq!(r[0].kind, LocKind::Item(Kind::Variant));
    assert_eq!(r[0].line, 3);
    let r = f.goto("q/base/src/shapes.rs", SHAPES, "Circle::unit", 1, 0);
    assert_eq!(r[0].kind, LocKind::Item(Kind::Struct), "a glob import `use super::*` brings the struct into the test module");
}

#[test]
fn goto_finds_methods_by_the_type_the_code_says() {
    let f = fixture("q_goto_method");
    // `c.area()`: c = Circle { .. }
    let r = f.goto("q/base/src/shapes.rs", SHAPES, "c.area", 0, 2);
    assert_eq!(r.len(), 1);
    assert_eq!((r[0].name.as_str(), r[0].container.as_str()), ("area", "Circle"));
    assert!(r[0].exact);
    // `d.area()`: d: Circle
    assert!(f.goto("q/base/src/shapes.rs", SHAPES, "d.area", 0, 2)[0].exact);
    // `self.area()`
    assert!(f.goto("q/base/src/shapes.rs", SHAPES, "self.area", 0, 5)[0].exact);
    // `c.grow(..)` in the test module: c = Circle::unit()
    let r = f.goto("q/base/src/shapes.rs", SHAPES, "c.grow", 0, 2);
    assert_eq!(r[0].name, "grow");
    assert!(r[0].exact);
}

#[test]
fn goto_follows_fields_of_self() {
    let f = fixture("q_goto_field");
    let r = f.goto("q/base/src/shapes.rs", SHAPES, "self.r * self.r", 0, 5);
    assert_eq!(r[0].kind, LocKind::Item(Kind::Field));
    assert_eq!(r[0].container, "Circle");
}

#[test]
fn goto_a_local_gives_its_binding() {
    let f = fixture("q_goto_local");
    let r = f.goto("q/base/src/shapes.rs", SHAPES, "total as", 0, 1);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].kind, LocKind::Local);
    assert_eq!(r[0].line, 13);
    let r = f.goto("q/base/src/shapes.rs", SHAPES, "by;", 0, 0);
    assert_eq!(r[0].kind, LocKind::Local, "a parameter");
}

#[test]
fn goto_crosses_crates_through_the_path_dependency() {
    let f = fixture("q_goto_cross");
    let r = f.goto("q/app/src/main.rs", MAIN, "Config::new", 0, 9);
    assert_eq!(files_of(&r), vec!["lib.rs"]);
    assert_eq!(r[0].name, "new");
    assert!(r[0].exact);
    let r = f.goto("q/app/src/main.rs", MAIN, "cfg.is_verbose", 0, 5);
    assert_eq!(r[0].name, "is_verbose");
    assert!(r[0].exact);
    let r = f.goto("q/app/src/main.rs", MAIN, "circle.area", 0, 7);
    assert_eq!(files_of(&r), vec!["shapes.rs"]);
    let r = f.goto("q/app/src/main.rs", MAIN, "Circle, Color", 0, 1);
    assert_eq!(files_of(&r), vec!["shapes.rs"], "a name inside a use tree");
}

#[test]
fn goto_a_path_through_a_crate_name() {
    let f = fixture("q_goto_crate_path");
    let r = f.goto("q/app/src/main.rs", MAIN, "Matrix::identity", 0, 8);
    assert_eq!(r[0].name, "identity");
    assert!(r[0].exact);
    let r = f.goto("q/app/src/main.rs", MAIN, "Matrix::identity", 0, 1);
    assert_eq!(r[0].name, "Matrix");
}

#[test]
fn goto_a_macro_call() {
    let f = fixture("q_goto_macro");
    let r = f.goto("q/base/src/lib.rs", LIB, "twice!(x)", 0, 1);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].kind, LocKind::Item(Kind::Macro));
}

#[test]
fn goto_with_an_unknown_receiver_falls_back_to_the_name_and_says_so() {
    let f = fixture("q_goto_unknown");
    let text = "fn f(x: Mystery) { x.area(); }\n";
    let r = f.goto("q/base/src/loose.rs", text, "area", 0, 1);
    assert!(!r.is_empty());
    assert!(r.iter().all(|l| !l.exact));
    assert_eq!(r[0].name, "area");
}

#[test]
fn goto_nothing_at_a_keyword_a_string_or_whitespace() {
    let f = fixture("q_goto_nothing");
    assert!(f.goto("q/base/src/shapes.rs", SHAPES, "    pub fn area", 0, 1).is_empty());
    let text = "fn f() { let s = \"helper\"; }\n";
    assert!(f.goto("q/base/src/shapes.rs", text, "helper", 0, 2).is_empty());
    assert!(f.ix.goto_definition(&f.p("q/base/src/shapes.rs"), 999, 999, SHAPES).is_empty());
    assert!(f.ix.goto_definition(&f.p("q/base/src/shapes.rs"), 0, 0, "").is_empty());
}

#[test]
fn queries_use_the_buffer_not_the_stale_index() {
    let f = fixture("q_stale");
    let edited = format!("pub fn brand_new() {{}}\n\n{}", SHAPES);
    let (l, c) = pos(&edited, "Circle::unit", 0, 8);
    let r = f.ix.goto_definition(&f.p("q/base/src/shapes.rs"), l, c, &edited);
    assert_eq!(r[0].name, "unit");
    assert_eq!(r[0].line, 16 + 2, "the line in the edited text, two lines further down");
    let r = f.goto("q/base/src/shapes.rs", &edited, "brand_new", 0, 1);
    assert_eq!(r[0].line, 0);
}

#[test]
fn queries_work_for_a_file_the_index_does_not_know() {
    let f = fixture("q_newfile");
    let text = "use crate::util::Matrix;\nfn z() { Matrix::identity(); }\n";
    let r = f.goto("q/base/src/unsaved.rs", text, "identity", 0, 1);
    assert_eq!(r[0].name, "identity", "found by name: the file has no module yet");
}

#[test]
fn hover_gives_signature_and_doc() {
    let f = fixture("q_hover");
    let (l, c) = pos(SHAPES, "helper(2)", 0, 1);
    let h = f.ix.hover(&f.p("q/base/src/shapes.rs"), l, c, SHAPES).expect("hover");
    assert_eq!(h.signature, "pub fn helper(x: u32) -> u32");
    assert_eq!(h.doc, "A shared helper.");
    let (l, c) = pos(MAIN, "Config::new", 0, 9);
    let h = f.ix.hover(&f.p("q/app/src/main.rs"), l, c, MAIN).expect("hover");
    assert_eq!(h.doc, "Makes a config.");
    assert_eq!(h.container, "Config");
    let (l, c) = pos(SHAPES, "total as", 0, 1);
    let h = f.ix.hover(&f.p("q/base/src/shapes.rs"), l, c, SHAPES).expect("hover a local");
    assert_eq!(h.signature, "total");
    assert!(f.ix.hover(&f.p("q/base/src/shapes.rs"), 99, 0, SHAPES).is_none());
}

#[test]
fn outline_of_an_indexed_file_matches_the_scan_of_its_text() {
    let f = fixture("q_outline");
    let a = f.ix.outline(&f.p("q/base/src/shapes.rs"));
    let b = f.ix.outline_text(&f.p("q/base/src/shapes.rs"), SHAPES);
    assert_eq!(a, b);
    assert!(a.len() > 10);
}

#[test]
fn outline_of_a_buffer_has_signatures() {
    let f = fixture("q_outline_text");
    let o = f.ix.outline_text(&f.p("q/base/src/shapes.rs"), SHAPES);
    let names: Vec<(String, u32)> = o.iter().map(|i| (i.name.clone(), i.depth)).collect();
    assert_eq!(names[0], ("Color".to_string(), 0));
    assert_eq!(names[1], ("Red".to_string(), 1));
    assert!(names.contains(&("impl Circle".to_string(), 0)));
    assert!(names.contains(&("area".to_string(), 1)));
    assert!(names.contains(&("tests".to_string(), 0)));
    assert!(names.contains(&("grows".to_string(), 1)));
    let area = o.iter().find(|i| i.name == "area").expect("area");
    assert_eq!(area.detail, "pub fn area(&self) -> f32");
    assert!(!names.iter().any(|(n, _)| n == "c"), "locals are not in the outline");
}

#[test]
fn outline_of_a_file_off_the_index_reads_the_disk() {
    let f = fixture("q_outline_disk");
    let p = f.t.write("loose/x.rs", "pub fn only() {}\n");
    let o = f.ix.outline(&p);
    assert_eq!(o.len(), 1);
    assert_eq!(o[0].name, "only");
    assert!(f.ix.outline(&f.p("nope/none.rs")).is_empty());
}

#[test]
fn symbols_search_all_roots_and_rank_exact_first() {
    let f = fixture("q_symbols");
    let s = f.ix.symbols("helper", 10);
    let helpers: Vec<&Symbol> = s.iter().filter(|x| x.name == "helper").collect();
    assert_eq!(helpers.len(), 3, "two in Rust, one in Go: {:?}", s);
    assert!(s.iter().any(|x| x.path.ends_with("main.go")));
    let s = f.ix.symbols("Circle", 5);
    assert_eq!(s[0].name, "Circle");
    assert_eq!(s[0].kind, Kind::Struct);
    let s = f.ix.symbols("grow", 5);
    assert_eq!(s[0].name, "grow");
    assert_eq!(s[0].container, "Circle");
    assert!(f.ix.symbols("", 5).is_empty());
    assert!(f.ix.symbols("zzzzqqq", 5).is_empty());
}

#[test]
fn symbols_find_by_initials_and_respect_the_limit() {
    let f = fixture("q_symbols_fuzzy");
    let s = f.ix.symbols("iv", 10);
    assert!(s.iter().any(|x| x.name == "is_verbose"), "initials of is_verbose: {:?}", s);
    assert_eq!(f.ix.symbols("e", 3).len(), 3);
}

#[test]
fn usages_of_a_public_method_cross_crates_and_skip_the_field_of_the_same_name() {
    let f = fixture("q_usages_pub");
    let (l, c) = pos(SHAPES, "area(&self)", 0, 1);
    let u = f.ix.usages(&f.p("q/base/src/shapes.rs"), l, c, SHAPES, 50);
    assert_eq!(u.len(), 5, "the declaration and four calls: {:?}", u);
    assert!(u.iter().any(|x| x.path.ends_with("main.rs")));
    let (l, c) = pos(UTIL, "rows(&self)", 0, 1);
    let u = f.ix.usages(&f.p("q/base/src/util.rs"), l, c, UTIL, 50);
    assert_eq!(u.len(), 1, "only the declaration: `self.rows` is no call, so it is the field");
}

#[test]
fn usages_of_a_private_item_stay_in_its_module() {
    let f = fixture("q_usages_private");
    let (l, c) = pos(SHAPES, "fn unit", 0, 4);
    let u = f.ix.usages(&f.p("q/base/src/shapes.rs"), l, c, SHAPES, 50);
    assert_eq!(u.len(), 3, "the declaration and two calls");
    assert!(u.iter().all(|x| x.path.ends_with("shapes.rs")));
}

#[test]
fn usages_of_a_local_are_inside_its_function() {
    let f = fixture("q_usages_local");
    let (l, c) = pos(SHAPES, "total as", 0, 1);
    let u = f.ix.usages(&f.p("q/base/src/shapes.rs"), l, c, SHAPES, 50);
    assert_eq!(u.len(), 2, "the binding and the use: {:?}", u);
    assert!(u.iter().all(|x| x.kind == LocKind::Local));
}

#[test]
fn usages_ignore_comments_and_strings() {
    let f = fixture("q_usages_tokens");
    let text = "pub fn zed() {}\n// zed zed\nfn g() { let s = \"zed\"; zed(); }\n";
    let u = f.ix.usages(&f.p("q/base/src/zed.rs"), 0, 8, text, 50);
    assert_eq!(u.len(), 2, "the declaration and the call: {:?}", u);
}

#[test]
fn usages_look_into_the_unsaved_text_of_other_buffers() {
    let mut f = fixture("q_usages_overlay");
    let main_path = f.p("q/app/src/main.rs");
    let edited = MAIN.replace("println!(\"{}\", circle.area());", "println!(\"{}\", circle.area());\n    let extra = circle.area() + circle.area();\n    let _ = extra;");
    f.ix.update_file(&main_path, Some(&edited));
    let (l, c) = pos(SHAPES, "area(&self)", 0, 1);
    let u = f.ix.usages(&f.p("q/base/src/shapes.rs"), l, c, SHAPES, 50);
    assert_eq!(u.len(), 7, "the declaration, three calls in shapes.rs and the three in the unsaved main.rs: {:?}", u);
    f.ix.update_file(&main_path, None);
    let u = f.ix.usages(&f.p("q/base/src/shapes.rs"), l, c, SHAPES, 50);
    assert_eq!(u.len(), 5, "main.rs on disk again");
}

#[test]
fn outline_of_an_unsaved_buffer_has_its_signatures() {
    let mut f = fixture("q_outline_overlay");
    let p = f.p("q/base/src/util.rs");
    f.ix.update_file(&p, Some("pub fn fresh(a: u32, b: u32) -> u32 { a + b }\n"));
    let o = f.ix.outline(&p);
    assert_eq!(o.len(), 1);
    assert!(o[0].detail.contains("a: u32, b: u32"), "{:?}", o[0]);
}

#[test]
fn usages_respect_the_limit() {
    let f = fixture("q_usages_limit");
    let (l, c) = pos(SHAPES, "area(&self)", 0, 1);
    assert_eq!(f.ix.usages(&f.p("q/base/src/shapes.rs"), l, c, SHAPES, 2).len(), 2);
}

fn labels(v: &[Completion]) -> Vec<String> {
    v.iter().map(|c| c.label.clone()).collect()
}

#[test]
fn complete_after_a_type_path_lists_associated_items_and_variants() {
    let f = fixture("q_complete_path");
    let text = "use crate::util::Matrix;\nfn f() { Matrix::; }\n";
    let (l, c) = pos(text, "Matrix::;", 0, 8);
    let v = f.ix.complete(&f.p("q/base/src/shapes.rs"), l, c, text, 20);
    let n = labels(&v);
    assert!(n.contains(&"identity".to_string()) && n.contains(&"rows".to_string()), "{:?}", n);
}

#[test]
fn complete_after_a_module_path_lists_its_items() {
    let f = fixture("q_complete_mod");
    let text = "fn f() { crate::util::; }\n";
    let (l, c) = pos(text, "util::;", 0, 6);
    let v = f.ix.complete(&f.p("q/base/src/shapes.rs"), l, c, text, 20);
    let n = labels(&v);
    assert!(n.contains(&"Matrix".to_string()) && n.contains(&"helper".to_string()), "{:?}", n);
}

#[test]
fn complete_after_a_dot_lists_members_of_the_known_type() {
    let f = fixture("q_complete_dot");
    let text = MAIN.replace("println!(\"{}\", circle.area());", "circle.");
    let (l, c) = pos(&text, "circle.\n", 0, 7);
    let v = f.ix.complete(&f.p("q/app/src/main.rs"), l, c, &text, 20);
    let n = labels(&v);
    assert!(n.contains(&"area".to_string()) && n.contains(&"grow".to_string()) && n.contains(&"r".to_string()), "{:?}", n);
    assert!(!n.contains(&"unit".to_string()), "no receiver, no associated function");
}

#[test]
fn complete_a_prefix_ranks_locals_and_items() {
    let f = fixture("q_complete_bare");
    let text = "use crate::util::Matrix;\nfn f(helper_arg: u32) { let hello = 1; hel }\n";
    let (l, c) = pos(text, "hel }", 0, 3);
    let v = f.ix.complete(&f.p("q/base/src/shapes.rs"), l, c, text, 20);
    let n = labels(&v);
    assert!(n.contains(&"hello".to_string()) && n.contains(&"helper_arg".to_string()), "{:?}", n);
    assert_eq!(v[0].kind, CompletionKind::Local);
    let text2 = "fn f() { Mat }\nuse crate::util::Matrix;\n";
    let (l, c) = pos(text2, "Mat }", 0, 3);
    let v = f.ix.complete(&f.p("q/base/src/shapes.rs"), l, c, text2, 20);
    assert_eq!(v[0].label, "Matrix");
}

#[test]
fn complete_gives_nothing_in_strings_and_comments() {
    let f = fixture("q_complete_none");
    let text = "fn f() { let s = \"hel\"; }\n// hel\n";
    let (l, c) = pos(text, "hel\"", 0, 3);
    assert!(f.ix.complete(&f.p("q/base/src/shapes.rs"), l, c, text, 20).is_empty());
    let (l, c) = pos(text, "// hel", 0, 6);
    assert!(f.ix.complete(&f.p("q/base/src/shapes.rs"), l, c, text, 20).is_empty());
}

#[test]
fn complete_unknown_receiver_offers_names_from_the_whole_index() {
    let f = fixture("q_complete_unknown");
    let text = "fn f(x: Mystery) { x.gro }\n";
    let (l, c) = pos(text, "gro }", 0, 3);
    let v = f.ix.complete(&f.p("q/base/src/loose.rs"), l, c, text, 20);
    assert!(labels(&v).contains(&"grow".to_string()), "{:?}", labels(&v));
}

#[test]
fn go_goto_resolves_package_selectors_methods_and_package_scope() {
    let f = fixture("q_go_goto");
    let r = f.goto("g/main.go", GO_MAIN, "store.New", 0, 7);
    assert_eq!(files_of(&r), vec!["store.go"]);
    assert_eq!(r[0].kind, LocKind::Item(Kind::Fn));
    assert!(r[0].exact);
    let r = f.goto("g/main.go", GO_MAIN, "s.Put", 0, 3);
    assert_eq!(r[0].kind, LocKind::Item(Kind::Method));
    assert!(r[0].exact, "s := store.New(..) gives the type through the result of New");
    let r = f.goto("g/main.go", GO_MAIN, "helper()", 0, 1);
    assert_eq!(files_of(&r), vec!["main.go"]);
    assert!(r[0].exact);
    let r = f.goto("g/main.go", GO_MAIN, "store.New", 0, 1);
    assert_eq!(r[0].kind, LocKind::Module, "the import name points at the package");
    assert!(r[0].path.ends_with("store.go"));
}

#[test]
fn go_hover_gives_signature_and_doc() {
    let f = fixture("q_go_hover");
    let (l, c) = pos(GO_MAIN, "s.Put", 0, 3);
    let h = f.ix.hover(&f.p("g/main.go"), l, c, GO_MAIN).expect("hover");
    assert_eq!(h.signature, "func (s *Store) Put(k string, v int)");
    assert_eq!(h.doc, "Put stores a value.");
    let (l, c) = pos(GO_MAIN, "store.New", 0, 1);
    let h = f.ix.hover(&f.p("g/main.go"), l, c, GO_MAIN).expect("hover the package");
    assert!(h.signature.contains("package store"));
    assert_eq!(h.doc, "Package store keeps values.");
}

#[test]
fn go_complete_after_a_package_and_after_a_value() {
    let f = fixture("q_go_complete");
    let text = GO_MAIN.replace("s.Put(\"a\", 1)", "store.");
    let (l, c) = pos(&text, "store.\n", 0, 6);
    let v = f.ix.complete(&f.p("g/main.go"), l, c, &text, 20);
    let n = labels(&v);
    assert!(n.contains(&"New".to_string()) && n.contains(&"Store".to_string()), "{:?}", n);
    let text = GO_MAIN.replace("s.Put(\"a\", 1)", "s.");
    let (l, c) = pos(&text, "s.\n", 0, 2);
    let v = f.ix.complete(&f.p("g/main.go"), l, c, &text, 20);
    let n = labels(&v);
    assert!(n.contains(&"Put".to_string()) && n.contains(&"Len".to_string()), "{:?}", n);
    assert!(!n.contains(&"name".to_string()), "unexported fields of another package are not offered: {:?}", n);
}

#[test]
fn go_usages_of_an_exported_name_reach_the_importers() {
    let f = fixture("q_go_usages");
    let (l, c) = pos(GO_STORE, "func New", 0, 6);
    let u = f.ix.usages(&f.p("g/store/store.go"), l, c, GO_STORE, 50);
    assert_eq!(u.len(), 2, "the declaration and store.New in main.go: {:?}", u);
    assert!(u.iter().any(|x| x.path.ends_with("main.go")));
}

#[test]
fn limits_and_odd_input_never_panic() {
    let f = fixture("q_odd");
    let p = f.p("q/base/src/shapes.rs");
    for text in ["", "\n\n\n", "fn", "{{{{{{", "}}}}}", "fn f(", "\"unterminated", "/* open", "\u{feff}", "ä::ö.ü"] {
        for (l, c) in [(0, 0), (0, 1), (1, 0), (0, 99), (99, 99)] {
            let _ = f.ix.goto_definition(&p, l, c, text);
            let _ = f.ix.hover(&p, l, c, text);
            let _ = f.ix.usages(&p, l, c, text, 10);
            let _ = f.ix.complete(&p, l, c, text, 10);
        }
        let _ = f.ix.outline_text(&p, text);
    }
    assert!(f.ix.goto_definition(Path::new("/no/such/file.txt"), 0, 0, "x").is_empty());
    assert!(f.ix.symbols("x", 0).len() <= 1);
}

#[test]
fn queries_run_on_other_threads() {
    let f = fixture("q_threads");
    let ix = &f.ix;
    let p = f.p("q/base/src/shapes.rs");
    std::thread::scope(|s| {
        let hs: Vec<_> = (0..4).map(|_| s.spawn(|| ix.goto_definition(&p, 14, 12, SHAPES).len() + ix.symbols("Circle", 5).len())).collect();
        for h in hs {
            assert!(h.join().expect("a thread") >= 1);
        }
    });
}

/// A crate whose root imports `n` modules by glob; `Target` is declared in the last one.
fn glob_fan(name: &str, n: usize) -> (Fx, String) {
    let mut text = String::new();
    for i in 0..n {
        text.push_str(&format!("pub mod m{} {{", i));
        if i + 1 == n {
            text.push_str(" pub struct Target; ");
        }
        text.push_str("}\n");
    }
    for i in 0..n {
        text.push_str(&format!("pub use m{}::*;\n", i));
    }
    text.push_str("pub fn user() -> Target { loop {} }\n");
    let t = TempDir::new(name);
    t.write("c/Cargo.toml", "[package]\nname = \"c\"\nversion = \"0.1.0\"\n");
    t.write("c/src/lib.rs", &text);
    let o = Options { threads: 2, ..Options::default() };
    let ix = Index::open(&[t.join("c")], &o, &|_p: Progress| {});
    (Fx { t, ix }, text)
}

#[test]
fn a_query_that_runs_out_of_budget_says_exact_false() {
    let (small, text) = glob_fan("q_budget_small", 50);
    let (l, c) = pos(&text, "-> Target", 0, 3);
    let hits = small.ix.goto_definition(&small.p("c/src/lib.rs"), l, c, &text);
    assert!(hits.first().map(|h| h.exact).unwrap_or(false), "{:?}", hits);
    let (big, text) = glob_fan("q_budget_big", 4200);
    let (l, c) = pos(&text, "-> Target", 0, 3);
    let hits = big.ix.goto_definition(&big.p("c/src/lib.rs"), l, c, &text);
    assert!(!hits.is_empty(), "the name is still found");
    assert!(hits.iter().all(|h| !h.exact), "{:?}", hits);
}

#[test]
fn usages_of_a_method_the_index_does_not_define_are_the_same_name_after_a_dot() {
    let f = fixture("q_usages_unknown_method");
    let text = "fn a(x: Option<u32>) -> u32 { x.unwrap_or_else(|| 1) }\nfn b(y: Option<u32>) -> u32 { y.unwrap_or_else(|| 2) + unwrap_or_else }\n";
    let (l, c) = pos(text, "unwrap_or_else(", 0, 2);
    let u = f.ix.usages(&f.p("q/base/src/free.rs"), l, c, text, 50);
    assert_eq!(u.len(), 2, "the two calls, not the bare word: {:?}", u);
}

#[test]
fn completion_of_a_go_receiver_type_that_many_packages_define_uses_the_package_of_the_buffer() {
    let t = TempDir::new("q_go_same_type_name");
    t.write("g/go.mod", "module example.com/g\n\ngo 1.22\n");
    for i in 0..30 {
        t.write(&format!("g/p{}/s.go", i), &format!("package p{}\n\ntype Struct struct {{ Field{} int }}\n\nfunc (s *Struct) Method{}() {{}}\n", i, i, i));
    }
    t.write("g/p7/use.go", "package p7\n\nfunc use(s *Struct) {\n\ts.\n}\n");
    let o = Options { threads: 2, ..Options::default() };
    let ix = Index::open(&[t.join("g")], &o, &|_p: Progress| {});
    let text = "package p7\n\nfunc use(s *Struct) {\n\ts.\n}\n";
    let (l, c) = pos(text, "s.\n", 0, 2);
    let v = ix.complete(&t.join("g/p7/use.go"), l, c, text, 50);
    let n = labels(&v);
    assert!(n.contains(&"Field7".to_string()) && n.contains(&"Method7".to_string()), "{:?}", n);
    assert!(!n.contains(&"Field8".to_string()), "only the type of the package of the buffer: {:?}", n);
}
