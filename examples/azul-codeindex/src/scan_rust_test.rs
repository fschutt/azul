use super::limits::Limits;
use super::model::*;
use super::scan_rust::*;

fn scan(s: &str) -> FileScan {
    scan_rust(s.as_bytes(), &Limits::default())
}

fn names(f: &FileScan) -> Vec<String> {
    (0..f.items.len()).map(|i| f.name(i)).collect()
}

fn find<'a>(f: &'a FileScan, name: &str) -> &'a Item {
    f.items.iter().find(|i| f.strings.text(i.name) == name).unwrap_or_else(|| panic!("no item {} in {:?}", name, names(f)))
}

fn text_of<'a>(src: &'a str, it: &Item) -> &'a str {
    &src[it.start as usize..it.end as usize]
}

#[test]
fn a_function_has_a_name_a_span_and_a_signature() {
    let src = "pub fn add(a: u32, b: u32) -> u32 {\n    a + b\n}\n";
    let f = scan(src);
    assert_eq!(f.items.len(), 1);
    let it = &f.items[0];
    assert_eq!(it.kind, Kind::Fn);
    assert_eq!(it.vis, VIS_PUB);
    assert_eq!(&src[it.name_start as usize..(it.name_start + it.name_len as u32) as usize], "add");
    assert_eq!(text_of(src, it), "pub fn add(a: u32, b: u32) -> u32 {\n    a + b\n}");
    assert_eq!(&src[it.start as usize..it.sig_end as usize].trim_end(), &"pub fn add(a: u32, b: u32) -> u32");
    assert_eq!((it.line, it.line_end, it.name_col), (0, 2, 7));
    assert!(it.has(F_HAS_BODY));
    assert_eq!(f.strings.text(it.extra), "u32");
}

#[test]
fn structs_with_fields_tuple_structs_and_unit_structs() {
    let src = "#[derive(Debug, Clone)]\npub struct P<T> where T: Copy { pub x: T, y: Vec<u8>, pub(crate) z: &'static str }\nstruct T2(pub u8, Foo<Bar>);\nstruct U;\n";
    let f = scan(src);
    let p = find(&f, "P");
    assert_eq!(p.kind, Kind::Struct);
    assert!(p.has(F_HAS_DERIVE));
    assert_eq!(f.strings.text(p.extra2), "Debug,Clone");
    let fields: Vec<&Item> = f.items.iter().filter(|i| i.kind == Kind::Field && f.items[i.parent as usize].kind == Kind::Struct && f.strings.text(f.items[i.parent as usize].name) == "P").collect();
    assert_eq!(fields.len(), 3);
    assert_eq!(f.strings.text(fields[0].name), "x");
    assert_eq!(fields[0].vis, VIS_PUB);
    assert_eq!(f.strings.text(fields[1].extra), "Vec");
    assert_eq!(fields[2].vis, VIS_CRATE);
    assert_eq!(f.strings.text(fields[2].extra), "str");
    let t2 = f.items.iter().position(|i| f.strings.text(i.name) == "T2").unwrap();
    let tf: Vec<&Item> = f.items.iter().filter(|i| i.parent == t2 as u32).collect();
    assert_eq!(tf.len(), 2);
    assert_eq!(f.strings.text(tf[0].name), "0");
    assert_eq!(f.strings.text(tf[1].name), "1");
    assert_eq!(f.strings.text(tf[1].extra), "Foo");
    let u = find(&f, "U");
    assert_eq!(u.kind, Kind::Struct);
    assert!(!u.has(F_HAS_BODY));
}

#[test]
fn enums_have_variants_with_fields() {
    let src = "pub enum E<T> { A, B(u8, T), C { x: i32, y: i32 }, D = 4, #[doc(hidden)] F }\n";
    let f = scan(src);
    let e = find(&f, "E");
    assert_eq!(e.kind, Kind::Enum);
    let vs: Vec<String> = f.items.iter().filter(|i| i.kind == Kind::Variant).map(|i| f.strings.text(i.name)).collect();
    assert_eq!(vs, vec!["A", "B", "C", "D", "F"]);
    let c = f.items.iter().position(|i| f.strings.text(i.name) == "C").unwrap();
    let cf: Vec<String> = f.items.iter().filter(|i| i.parent == c as u32).map(|i| f.strings.text(i.name)).collect();
    assert_eq!(cf, vec!["x", "y"]);
}

#[test]
fn traits_and_impls() {
    let src = "pub trait Shape: Debug { const SIDES: u32; type Out; fn area(&self) -> f64; fn name(&self) -> String { String::new() } }\nimpl<T: Copy> Shape for Wrapper<T> where T: Debug { fn area(&self) -> f64 { 1.0 } }\nimpl Wrapper<u8> { pub fn new() -> Self { Wrapper(0) } }\n";
    let f = scan(src);
    let tr = f.items.iter().position(|i| i.kind == Kind::Trait).unwrap();
    let kids: Vec<(Kind, String)> = f.items.iter().filter(|i| i.parent == tr as u32).map(|i| (i.kind, f.strings.text(i.name))).collect();
    assert_eq!(kids, vec![(Kind::Const, "SIDES".into()), (Kind::TypeAlias, "Out".into()), (Kind::Fn, "area".into()), (Kind::Fn, "name".into())]);
    let area = f.items.iter().find(|i| f.strings.text(i.name) == "area" && i.parent == tr as u32).unwrap();
    assert!(area.has(F_HAS_SELF));
    assert!(!area.has(F_HAS_BODY));
    let impls: Vec<&Item> = f.items.iter().filter(|i| i.kind == Kind::Impl).collect();
    assert_eq!(impls.len(), 2);
    assert_eq!(f.strings.text(impls[0].extra), "Wrapper");
    assert_eq!(f.strings.text(impls[0].extra2), "Shape");
    assert!(impls[0].has(F_TRAIT_IMPL));
    assert_eq!(f.strings.text(impls[1].extra), "Wrapper");
    assert_eq!(impls[1].extra2, 0);
    let new = find(&f, "new");
    assert_eq!(new.parent as usize, f.items.iter().position(|i| std::ptr::eq(i, impls[1])).unwrap());
    assert!(!new.has(F_HAS_SELF));
}

#[test]
fn impl_headers_in_odd_shapes() {
    let src = "impl<'a, T> From<&'a [T]> for Vec<T> {}\nimpl dyn Any {}\nimpl<T> Trait for &mut T {}\nimpl !Send for X {}\nunsafe impl Sync for Y {}\nimpl<F> Fn for for<'a> fn(&'a F) {}\n";
    let f = scan(src);
    let impls: Vec<(String, String)> = f.items.iter().filter(|i| i.kind == Kind::Impl).map(|i| (f.strings.text(i.extra), f.strings.text(i.extra2))).collect();
    assert_eq!(impls[0], ("Vec".into(), "From".into()));
    assert_eq!(impls[1], ("Any".into(), "".into()));
    assert_eq!(impls[2], ("T".into(), "Trait".into()));
    assert_eq!(impls[3], ("X".into(), "Send".into()));
    assert_eq!(impls[4], ("Y".into(), "Sync".into()));
    assert!(f.items.iter().filter(|i| i.kind == Kind::Impl).nth(4).unwrap().has(F_UNSAFE));
}

#[test]
fn modules_inline_and_external_with_path_and_cfg_test() {
    let src = "mod a;\npub(crate) mod b { pub fn inner() {} }\n#[path = \"other/x.rs\"] mod c;\n#[cfg(test)]\nmod tests { fn t() {} }\n#[cfg(not(test))] mod d;\n";
    let f = scan(src);
    assert!(!find(&f, "a").has(F_HAS_BODY));
    assert!(find(&f, "b").has(F_HAS_BODY));
    assert_eq!(find(&f, "b").vis, VIS_CRATE);
    assert_eq!(f.strings.text(find(&f, "c").extra), "other/x.rs");
    assert!(find(&f, "c").has(F_PATH_ATTR));
    assert!(find(&f, "tests").has(F_CFG_TEST));
    assert!(find(&f, "t").has(F_CFG_TEST));
    assert!(!find(&f, "d").has(F_CFG_TEST));
    assert!(!find(&f, "inner").has(F_CFG_TEST));
    assert_eq!(find(&f, "inner").parent as usize, f.items.iter().position(|i| f.strings.text(i.name) == "b").unwrap());
}

#[test]
fn type_const_static_union_and_macro_rules() {
    let src = "pub type R<T> = Result<T, Error>;\nconst MAX: usize = 4 * { 2 };\npub static mut COUNT: u32 = 0;\nconst _: () = ();\nunion U { a: u32, b: f32 }\n#[macro_export]\nmacro_rules! my { ($x:expr) => { $x }; }\n";
    let f = scan(src);
    assert_eq!(find(&f, "R").kind, Kind::TypeAlias);
    assert_eq!(f.strings.text(find(&f, "R").extra), "Result");
    assert_eq!(find(&f, "MAX").kind, Kind::Const);
    assert_eq!(f.strings.text(find(&f, "MAX").extra), "usize");
    assert_eq!(find(&f, "COUNT").kind, Kind::Static);
    assert_eq!(find(&f, "U").kind, Kind::Union);
    assert_eq!(find(&f, "my").kind, Kind::Macro);
    assert!(find(&f, "my").has(F_MACRO_EXPORT));
    assert_eq!(f.items.iter().filter(|i| i.kind == Kind::Field).count(), 2);
}

#[test]
fn doc_comments_attach_to_the_next_item() {
    let src = "/// First line.\n/// Second line.\n#[inline]\npub fn documented() {}\n\n// not a doc\nfn plain() {}\n";
    let f = scan(src);
    let d = find(&f, "documented");
    assert!(d.doc_end > d.doc_start);
    assert!(src[d.doc_start as usize..d.doc_end as usize].starts_with("/// First"));
    assert!(src[d.doc_start as usize..d.doc_end as usize].ends_with("Second line."));
    assert_eq!(src[d.start as usize..].chars().next(), Some('p'));
    let p = find(&f, "plain");
    assert_eq!((p.doc_start, p.doc_end), (0, 0));
}

#[test]
fn the_inner_doc_of_a_file() {
    let src = "//! The module.\n//! More.\n#![allow(dead_code)]\nfn x() {}\n";
    let f = scan(src);
    assert!(src[f.file_doc_start as usize..f.file_doc_end as usize].starts_with("//! The module."));
    assert_eq!(f.items.len(), 1);
}

#[test]
fn use_trees_are_flattened() {
    let src = "use std::fmt;\nuse std::collections::{HashMap, hash_map::Entry as E, BTreeSet};\npub use crate::a::b::*;\nuse self::x::{self, y};\nuse super::Foo as _;\nuse ::core::ops::Add;\n";
    let f = scan(src);
    let u: Vec<(String, String, bool, bool)> = f.uses.iter().map(|u| (f.strings.text(u.path), f.strings.text(u.alias), u.flags & U_GLOB != 0, u.vis == VIS_PUB)).collect();
    assert_eq!(u[0], ("std::fmt".into(), "fmt".into(), false, false));
    assert_eq!(u[1], ("std::collections::HashMap".into(), "HashMap".into(), false, false));
    assert_eq!(u[2], ("std::collections::hash_map::Entry".into(), "E".into(), false, false));
    assert_eq!(u[3], ("std::collections::BTreeSet".into(), "BTreeSet".into(), false, false));
    assert_eq!(u[4], ("crate::a::b".into(), "".into(), true, true));
    assert_eq!(u[5], ("self::x".into(), "x".into(), false, false));
    assert_eq!(u[6], ("self::x::y".into(), "y".into(), false, false));
    assert_eq!(u[7].0, "super::Foo");
    assert_ne!(f.uses[7].flags & U_BLANK, 0);
    assert_eq!(u[8], ("core::ops::Add".into(), "Add".into(), false, false));
    assert_eq!(f.uses.len(), 9);
}

#[test]
fn items_in_function_bodies_are_found_and_flagged() {
    let src = "fn outer() {\n    use std::mem;\n    fn helper() {}\n    struct Local { a: u8 }\n    let x = { fn deep() {} 1 };\n    if true { impl Local { fn m(&self) {} } }\n    let f = |v| { v + 1 };\n}\nfn after() {}\n";
    let f = scan(src);
    for n in ["helper", "Local", "deep", "m"] {
        assert!(find(&f, n).has(F_IN_BODY), "{}", n);
    }
    assert!(!find(&f, "after").has(F_IN_BODY));
    assert!(!find(&f, "outer").has(F_IN_BODY));
    assert_eq!(f.uses.len(), 1);
    assert_eq!(f.uses[0].parent as usize, f.items.iter().position(|i| f.strings.text(i.name) == "outer").unwrap());
}

#[test]
fn qualifiers_and_extern() {
    let src = "pub const unsafe fn a() {}\npub async fn b() {}\nunsafe extern \"C\" fn c() {}\nextern \"C\" { fn d(x: i32); static E: u8; }\nextern crate foo as bar;\n";
    let f = scan(src);
    assert!(find(&f, "a").has(F_CONST) && find(&f, "a").has(F_UNSAFE));
    assert!(find(&f, "b").has(F_ASYNC));
    assert!(find(&f, "c").has(F_EXTERN) && find(&f, "c").has(F_UNSAFE));
    assert!(find(&f, "d").has(F_EXTERN));
    assert_eq!(find(&f, "E").kind, Kind::Static);
    let ec = find(&f, "bar");
    assert_eq!(ec.kind, Kind::ExternCrate);
    assert_eq!(f.strings.text(ec.extra), "foo");
}

#[test]
fn macro_calls_and_stray_tokens_do_not_hide_the_items_after_them() {
    let src = "thread_local! { static X: u8 = 1; }\nlazy!(Y);\nfoo::bar! { a b c }\nfn real() {}\n@@@ ;;; )))\nfn also_real() {}\n";
    let f = scan(src);
    assert!(f.items.iter().any(|i| f.strings.text(i.name) == "real"));
    assert!(f.items.iter().any(|i| f.strings.text(i.name) == "also_real"));
}

#[test]
fn generics_with_arrows_and_shifts_do_not_confuse_the_scanner() {
    let src = "fn f<F: Fn(u8) -> Vec<Vec<u8>>, const N: usize>(x: [u8; N], g: impl Fn() -> u8) -> Box<dyn Fn(u8) -> u8 + 'static> where F: Send { todo!() }\nstruct S<T = Vec<Vec<u8>>>(T);\nfn next() {}\n";
    let f = scan(src);
    assert!(f.items.iter().any(|i| f.strings.text(i.name) == "next" && i.kind == Kind::Fn));
    assert_eq!(f.strings.text(find(&f, "f").extra), "Box");
    assert_eq!(find(&f, "S").kind, Kind::Struct);
}

#[test]
fn a_missing_closing_brace_does_not_swallow_the_next_items() {
    let src = "struct A;\nimpl A {\n    fn one(&self) {\n        let x = 1;\n    \n    fn two(&self) {}\n    fn three(&self) {}\n}\n\nfn top() {}\n";
    let f = scan(src);
    for n in ["one", "two", "three", "top"] {
        assert!(f.items.iter().any(|i| f.strings.text(i.name) == n), "missing {}", n);
    }
    let two = find(&f, "two");
    let imp = f.items.iter().position(|i| i.kind == Kind::Impl).unwrap();
    assert_eq!(two.parent as usize, imp, "two is a method of the impl, not a nested fn of one");
    assert!(find(&f, "one").has(F_UNCLOSED));
    assert_ne!(f.notes & N_UNBALANCED, 0);
    assert_eq!(find(&f, "top").parent, NO_PARENT);
}

#[test]
fn a_half_typed_signature_does_not_swallow_the_next_items() {
    let src = "pub struct A {\n    x: u8,\n}\n\npub fn broken(a: u32, b: \n\npub fn fine() {}\n\nimpl A {\n    pub fn m(&self, \n    pub fn n(&self) {}\n}\n";
    let f = scan(src);
    assert!(f.items.iter().any(|i| f.strings.text(i.name) == "fine" && i.parent == NO_PARENT));
    assert!(f.items.iter().any(|i| f.strings.text(i.name) == "n"));
}

#[test]
fn a_truncated_file_keeps_the_items_before_the_cut() {
    let src = "use a::b;\npub struct S { x: u8, y: u16 }\nimpl S { pub fn f(&self) -> u8 { self.x } pub fn g(&self) {} }\nfn tail() {}\n";
    for cut in 0..src.len() {
        let f = scan_rust(&src.as_bytes()[..cut], &Limits::default());
        let need_s = cut > src.find("fn f").unwrap_or(0);
        if need_s {
            assert!(f.items.iter().any(|i| f.strings.text(i.name) == "S"), "cut {}", cut);
        }
    }
}

#[test]
fn the_scanner_never_panics_on_garbage() {
    let samples: Vec<Vec<u8>> = vec![
        b"fn".to_vec(), b"pub".to_vec(), b"impl".to_vec(), b"impl<".to_vec(), b"struct S {".to_vec(), b"enum E { A(".to_vec(),
        b"use a::{b,".to_vec(), b"use ;;;".to_vec(), b"mod".to_vec(), b"#[".to_vec(), b"#[cfg(".to_vec(), b"macro_rules!".to_vec(),
        b"fn f( -> {".to_vec(), b"}}}}}}".to_vec(), b"{{{{{{{{{".to_vec(), b"<<<<>>>>".to_vec(), b"extern".to_vec(),
        b"trait T: {".to_vec(), b"const".to_vec(), b"static mut".to_vec(), b"type".to_vec(), vec![0xff, 0xfe, 0, 1, 2, b'f', b'n'],
        b"fn a() -> impl for<'a> Fn(&'a u8) {}".to_vec(), b"union".to_vec(), b"extern crate".to_vec(), b"use a::*::b;".to_vec(),
    ];
    for s in samples {
        let _ = scan_rust(&s, &Limits::default());
    }
}

#[test]
fn nesting_depth_is_capped() {
    let mut src = String::new();
    for i in 0..600 {
        src.push_str(&" ".repeat(i + 1));
        src.push_str("mod m {\n");
    }
    src.push_str("fn deep() {}\n");
    for _ in 0..600 {
        src.push_str("}\n");
    }
    src.push_str("fn after() {}\n");
    let f = scan(&src);
    assert_ne!(f.notes & N_DEPTH_CAPPED, 0);
    assert!(f.items.iter().any(|i| f.strings.text(i.name) == "after"));
    let mut body = String::from("fn f() ");
    for _ in 0..600 {
        body.push_str("{ ");
    }
    for _ in 0..600 {
        body.push_str("} ");
    }
    body.push_str("\nfn g() {}\n");
    let f = scan(&body);
    assert!(f.items.iter().any(|i| f.strings.text(i.name) == "g"));
}

#[test]
fn the_item_cap_is_reported() {
    let mut src = String::new();
    for i in 0..50 {
        src.push_str(&format!("fn f{}() {{}}\n", i));
    }
    let lim = Limits { max_items_per_file: 10, ..Limits::default() };
    let f = scan_rust(src.as_bytes(), &lim);
    assert_eq!(f.items.len(), 10);
    assert_ne!(f.notes & N_ITEMS_CAPPED, 0);
}

#[test]
fn raw_identifiers_lose_their_prefix() {
    let f = scan("fn r#type() {}\nstruct r#match { r#ref: u8 }\n");
    assert!(f.items.iter().any(|i| f.strings.text(i.name) == "type"));
    assert!(f.items.iter().any(|i| f.strings.text(i.name) == "ref"));
}

#[test]
fn strings_with_code_inside_do_not_make_items() {
    let src = "const S: &str = \"fn fake() {} struct Fake;\";\nconst R: &str = r#\"\nfn raw_fake() {}\n\"#;\n// fn comment_fake() {}\nfn real() {}\n";
    let f = scan(src);
    let n = names(&f);
    assert!(!n.iter().any(|x| x.contains("fake") || x.contains("Fake")), "{:?}", n);
    assert!(n.contains(&"real".to_string()));
}

#[test]
fn line_numbers_follow_the_text() {
    let src = "fn a() {}\n\nstruct B {\n    x: u8,\n}\n\nfn c() {\n}\n";
    let f = scan(src);
    assert_eq!((find(&f, "a").line, find(&f, "a").line_end), (0, 0));
    assert_eq!((find(&f, "B").line, find(&f, "B").line_end), (2, 4));
    assert_eq!(find(&f, "x").line, 3);
    assert_eq!((find(&f, "c").line, find(&f, "c").line_end), (6, 7));
    assert_eq!(f.lines, 8);
}
