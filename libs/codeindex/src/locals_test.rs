use super::*;
use crate::limits::Limits;
use crate::tok::Tok;

fn lex(lang: Lang, src: &str) -> Vec<Tok> {
    let mut t = Vec::new();
    match lang {
        Lang::Rust => {
            crate::lex_rust::lex_rust(src.as_bytes(), &Limits::default(), &mut t);
        }
        Lang::Go => {
            crate::lex_go::lex_go(src.as_bytes(), &Limits::default(), &mut t);
        }
    }
    t
}

fn rust(src: &str, self_ty: &str) -> Vec<Local> {
    let t = lex(Lang::Rust, src);
    rust_locals(src.as_bytes(), &t, 0, t.len(), self_ty)
}

fn go(src: &str) -> Vec<Local> {
    let t = lex(Lang::Go, src);
    go_locals(src.as_bytes(), &t, 0, t.len())
}

fn names(v: &[Local]) -> Vec<String> {
    v.iter().map(|l| l.name.clone()).collect()
}

fn ty<'a>(v: &'a [Local], n: &str) -> &'a str {
    v.iter().find(|l| l.name == n).map(|l| l.ty.as_str()).unwrap_or("<none>")
}

#[test]
fn rust_parameters_and_self() {
    let v = rust("fn f(&mut self, a: &Foo, mut b: Vec<u8>, (c, d): (u8, u8)) {}", "Me");
    assert_eq!(names(&v), vec!["self", "a", "b", "c", "d"]);
    assert_eq!(ty(&v, "self"), "Me");
    assert_eq!(ty(&v, "a"), "Foo");
    assert_eq!(ty(&v, "b"), "Vec");
    assert_eq!(ty(&v, "c"), "", "a tuple pattern has no single type");
    assert!(v.iter().all(|l| l.param));
}

#[test]
fn rust_let_forms() {
    let v = rust("fn f() { let x: Foo = g(); let mut y = Bar { a: 1 }; let z = Baz::new(3); let (p, q) = t(); let Some(w) = o else { return }; }", "");
    assert_eq!(names(&v), vec!["x", "y", "z", "p", "q", "w"]);
    assert_eq!(ty(&v, "x"), "Foo");
    assert_eq!(v[1].init, Some(("Bar".to_string(), String::new())));
    assert_eq!(v[2].init, Some(("Baz".to_string(), "new".to_string())));
    assert_eq!(ty(&v, "p"), "");
}

#[test]
fn rust_wrappers_and_paths_in_types() {
    let v = rust("fn f(a: Box<Foo>, b: &std::path::PathBuf, c: Arc<Mutex<Bar>>, d: impl Display) {}", "");
    assert_eq!(ty(&v, "a"), "Foo");
    assert_eq!(ty(&v, "b"), "PathBuf");
    assert_eq!(ty(&v, "c"), "Bar");
    assert_eq!(ty(&v, "d"), "Display");
}

#[test]
fn rust_for_closures_and_match_arms() {
    let v = rust("fn f() { for (i, item) in xs.iter().enumerate() {} let g = |a, b: &Foo| a; match r { Ok(val) => val, Err(e) if e.bad() => 0, None => 1, Point { x, y: yy } => x } }", "");
    let n = names(&v);
    for want in ["i", "item", "g", "a", "b", "val", "e", "x", "yy"] {
        assert!(n.contains(&want.to_string()), "{} in {:?}", want, n);
    }
    assert!(!n.contains(&"y".to_string()), "a field label binds nothing");
    assert!(!n.contains(&"None".to_string()));
    assert_eq!(ty(&v, "b"), "Foo");
}

#[test]
fn rust_if_let_and_while_let() {
    let v = rust("fn f() { if let Some(n) = it.next() {} while let Some(top) = st.pop() {} }", "");
    assert_eq!(names(&v), vec!["n", "top"]);
}

#[test]
fn rust_half_typed_code_gives_what_it_can() {
    let v = rust("fn f(a: Foo) { let b = 1; let c: ", "");
    assert!(names(&v).contains(&"a".to_string()));
    assert!(names(&v).contains(&"b".to_string()));
    assert!(rust("", "").is_empty());
    let _ = rust("let", "");
    let _ = rust("fn", "");
    let _ = rust("fn f(", "");
}

#[test]
fn go_receiver_parameters_and_results() {
    let v = go("func (s *Server) Handle(ctx context.Context, a, b int, rest ...string) (n int, err error) {\n}\n");
    let n = names(&v);
    for want in ["s", "ctx", "a", "b", "rest", "n", "err"] {
        assert!(n.contains(&want.to_string()), "{} in {:?}", want, n);
    }
    assert_eq!(ty(&v, "s"), "Server");
    assert_eq!(ty(&v, "ctx"), "Context");
    assert_eq!(ty(&v, "a"), "int");
    assert_eq!(ty(&v, "b"), "int");
    assert_eq!(ty(&v, "rest"), "string");
}

#[test]
fn go_define_var_and_range() {
    let v = go("func f() {\n\ta := Foo{}\n\tb, err := g()\n\tvar c Bar\n\tvar d = &Baz{}\n\tfor i, v := range xs {\n\t}\n\tif x, ok := m[k]; ok {\n\t}\n\te := NewThing()\n\tf := pkg.Other{}\n}\n");
    let n = names(&v);
    for want in ["a", "b", "err", "c", "d", "i", "v", "x", "ok", "e", "f"] {
        assert!(n.contains(&want.to_string()), "{} in {:?}", want, n);
    }
    assert_eq!(ty(&v, "a"), "Foo");
    assert_eq!(ty(&v, "b"), "");
    assert_eq!(ty(&v, "c"), "Bar");
    assert_eq!(ty(&v, "d"), "Baz");
    assert_eq!(ty(&v, "e"), "Thing");
    assert_eq!(ty(&v, "f"), "Other");
}

#[test]
fn go_var_blocks() {
    let v = go("func f() {\n\tvar (\n\t\ta int\n\t\tb, c = 1, 2\n\t)\n}\n");
    assert_eq!(names(&v), vec!["a", "b", "c"]);
    assert_eq!(ty(&v, "a"), "int");
}
