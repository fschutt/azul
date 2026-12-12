use super::*;

fn scan(s: &str) -> FileScan {
    scan_go(s.as_bytes(), &Limits::default())
}

fn find<'a>(f: &'a FileScan, name: &str) -> &'a Item {
    f.items.iter().find(|i| f.strings.text(i.name) == name).unwrap_or_else(|| panic!("no item {} in {:?}", name, (0..f.items.len()).map(|i| f.name(i)).collect::<Vec<_>>()))
}

fn kids(f: &FileScan, parent: &str) -> Vec<(Kind, String)> {
    let p = f.items.iter().position(|i| f.strings.text(i.name) == parent).expect("parent");
    f.items.iter().filter(|i| i.parent == p as u32).map(|i| (i.kind, f.strings.text(i.name))).collect()
}

#[test]
fn package_and_imports() {
    let src = "// Package x does things.\npackage x\n\nimport \"fmt\"\nimport (\n\t\"os\"\n\tlog \"github.com/sirupsen/logrus\"\n\t. \"testing\"\n\t_ \"net/http/pprof\"\n)\n";
    let f = scan(src);
    assert_eq!(f.strings.text(f.package), "x");
    let pk = find(&f, "x");
    assert_eq!(pk.kind, Kind::Package);
    assert!(src[pk.doc_start as usize..pk.doc_end as usize].starts_with("// Package x"));
    let u: Vec<(String, String, u16)> = f.uses.iter().map(|u| (f.strings.text(u.path), f.strings.text(u.alias), u.flags)).collect();
    assert_eq!(u.len(), 5);
    assert_eq!(u[0], ("fmt".into(), "".into(), 0));
    assert_eq!(u[1], ("os".into(), "".into(), 0));
    assert_eq!(u[2], ("github.com/sirupsen/logrus".into(), "log".into(), U_NAMED));
    assert_eq!(u[3].0, "testing");
    assert_ne!(u[3].2 & U_DOT, 0);
    assert_ne!(u[4].2 & U_BLANK, 0);
}

#[test]
fn functions_and_methods() {
    let src = "package p\n\n// Add adds.\nfunc Add(a, b int) int { return a + b }\n\nfunc (s *Server) Run(ctx context.Context) error {\n\treturn nil\n}\n\nfunc (Pair[K, V]) Len() int { return 0 }\n\nfunc helper() (int, error)\n\nfunc gen[T any, U comparable](xs []T) map[U]T { return nil }\n";
    let f = scan(src);
    let add = find(&f, "Add");
    assert_eq!(add.kind, Kind::Fn);
    assert_eq!(add.vis, VIS_PUB);
    assert_eq!(f.strings.text(add.extra), "int");
    assert!(src[add.doc_start as usize..add.doc_end as usize].contains("Add adds"));
    assert_eq!(&src[add.start as usize..add.sig_end as usize].trim_end(), &"func Add(a, b int) int");
    let run = find(&f, "Run");
    assert_eq!(run.kind, Kind::Method);
    assert_eq!(f.strings.text(run.extra), "Server");
    assert!(run.has(F_HAS_BODY));
    assert_eq!(f.strings.text(find(&f, "Len").extra), "Pair");
    assert!(!find(&f, "helper").has(F_HAS_BODY));
    assert_eq!(find(&f, "helper").vis, VIS_PRIVATE);
    assert_eq!(f.strings.text(find(&f, "gen").extra), "map");
    assert_eq!(find(&f, "gen").kind, Kind::Fn);
}

#[test]
fn structs_interfaces_and_aliases() {
    let src = "package p\n\ntype Server struct {\n\tAddr string `json:\"addr\"`\n\tport, backup int\n\t*Base\n\tsync.Mutex\n\thandlers map[string]func(w http.ResponseWriter,\n\t\tr *http.Request)\n\tinner struct {\n\t\tx int\n\t}\n}\n\ntype Reader interface {\n\tRead(p []byte) (n int, err error)\n\tio.Closer\n\tClose() error\n}\n\ntype ID = string\ntype Dur int64\ntype Set[T comparable] map[T]struct{}\ntype Arr [4]int\n";
    let f = scan(src);
    let s = find(&f, "Server");
    assert_eq!(s.kind, Kind::Struct);
    let names: Vec<(Kind, String)> = kids(&f, "Server");
    let n: Vec<&str> = names.iter().map(|x| x.1.as_str()).collect();
    assert_eq!(n, vec!["Addr", "port", "backup", "Base", "Mutex", "handlers", "inner"]);
    let base = f.items.iter().find(|i| f.strings.text(i.name) == "Base").unwrap();
    assert!(base.has(F_EMBEDDED));
    let addr = find(&f, "Addr");
    assert_eq!(f.strings.text(addr.extra), "string");
    assert_eq!(addr.vis, VIS_PUB);
    assert_eq!(find(&f, "port").vis, VIS_PRIVATE);
    assert_eq!(f.strings.text(find(&f, "handlers").extra), "map");
    assert_eq!(find(&f, "Reader").kind, Kind::Interface);
    let im = kids(&f, "Reader");
    assert_eq!(im, vec![(Kind::IfaceMethod, "Read".into()), (Kind::Field, "Closer".into()), (Kind::IfaceMethod, "Close".into())]);
    assert_eq!(find(&f, "ID").kind, Kind::TypeAlias);
    assert_eq!(find(&f, "Dur").kind, Kind::TypeDef);
    assert_eq!(f.strings.text(find(&f, "Dur").extra), "int64");
    assert_eq!(find(&f, "Set").kind, Kind::TypeDef);
    assert_eq!(find(&f, "Arr").kind, Kind::TypeDef);
}

#[test]
fn type_blocks_const_and_var_blocks_with_iota() {
    let src = "package p\n\ntype (\n\tA struct{ x int }\n\tB interface{ M() }\n\tC = int\n)\n\nconst (\n\tRed = iota\n\tGreen\n\tBlue\n)\n\nconst Max int = 10\n\nvar (\n\tx, y int\n\tz = []string{\n\t\t\"a\",\n\t}\n\t_ = 1\n)\n\nvar single = func() int { return 1 }()\n";
    let f = scan(src);
    for (n, k) in [("A", Kind::Struct), ("B", Kind::Interface), ("C", Kind::TypeAlias), ("Red", Kind::Const), ("Green", Kind::Const), ("Blue", Kind::Const), ("Max", Kind::Const), ("y", Kind::Var), ("z", Kind::Var), ("single", Kind::Var)] {
        assert_eq!(find(&f, n).kind, k, "{}", n);
    }
    let x = f.items.iter().find(|i| i.kind == Kind::Var && f.strings.text(i.name) == "x").expect("var x");
    assert_eq!(f.strings.text(x.extra), "int");
    assert_eq!(f.strings.text(find(&f, "Max").extra), "int");
    assert!(!f.items.iter().any(|i| f.strings.text(i.name) == "_"));
    assert_eq!(x.vis, VIS_PRIVATE);
    assert_eq!(find(&f, "Red").vis, VIS_PUB);
}

#[test]
fn strings_and_comments_do_not_make_declarations() {
    let src = "package p\n\nvar s = `\nfunc Fake() {}\ntype Fake2 struct{}\n`\n\n// func Fake3() {}\n/*\nfunc Fake4() {}\n*/\nfunc Real() {}\n";
    let f = scan(src);
    let n: Vec<String> = (0..f.items.len()).map(|i| f.name(i)).collect();
    assert!(!n.iter().any(|x| x.starts_with("Fake")), "{:?}", n);
    assert!(n.contains(&"Real".to_string()));
}

#[test]
fn tests_are_flagged() {
    let f = scan("package p\nimport \"testing\"\nfunc TestAdd(t *testing.T) {}\nfunc TestNoParam() {}\nfunc BenchmarkAdd(b *testing.B) {}\n");
    assert!(find(&f, "TestAdd").has(F_TEST_FN));
    assert!(!find(&f, "TestNoParam").has(F_TEST_FN));
    assert!(find(&f, "BenchmarkAdd").has(F_TEST_FN));
}

#[test]
fn results_with_braces_and_function_types() {
    let src = "package p\n\nfunc a() interface{} { return nil }\nfunc b() struct{ X int } { return struct{ X int }{} }\nfunc c() func(int) error { return nil }\nfunc d() (x int, err error) { return }\nfunc after() {}\n";
    let f = scan(src);
    for n in ["a", "b", "c", "d", "after"] {
        assert!(find(&f, n).has(F_HAS_BODY), "{}", n);
    }
    assert_eq!(f.items.len(), 6, "the package and five functions");
}

#[test]
fn a_missing_closing_brace_does_not_swallow_the_next_declarations() {
    let src = "package p\n\nfunc one() {\n\tx := 1\n\nfunc two() {}\n\ntype T struct {\n\tA int\n\nfunc three() {}\nvar v = 1\n";
    let f = scan(src);
    for n in ["one", "two", "T", "three", "v"] {
        assert!(f.items.iter().any(|i| f.strings.text(i.name) == n && i.parent == NO_PARENT), "missing {}", n);
    }
    assert!(find(&f, "one").has(F_UNCLOSED));
    assert_ne!(f.notes & N_UNBALANCED, 0);
}

#[test]
fn the_scanner_never_panics_on_garbage_and_cuts() {
    let src = "package p\n\nimport (\n\t\"fmt\"\n\tx \"y\"\n)\n\ntype S struct {\n\tA, B int\n\t*C\n}\n\nfunc (s *S) M(a ...int) (int, error) {\n\tif a := 1; a > 0 {\n\t\treturn 1, nil\n\t}\n\treturn 0, nil\n}\n\nconst (\n\tA = iota\n\tB\n)\nvar v = map[string]int{\"a\": 1}\n";
    for cut in 0..src.len() {
        let _ = scan_go(&src.as_bytes()[..cut], &Limits::default());
    }
    for s in [&b"func"[..], b"func (", b"type", b"type (", b"type X", b"type X struct", b"type X struct {", b"import (", b"import", b"const (", b"var (", b"package", b"func f(", b"func f() {", b"type X interface {", b"type X[", b"}}}", b"{{{", b"\xff\xfe func"] {
        let _ = scan_go(s, &Limits::default());
    }
}

#[test]
fn line_numbers_and_columns() {
    let src = "package p\n\nfunc f() {\n}\n\ntype S struct {\n\tA int\n}\n";
    let f = scan(src);
    assert_eq!((find(&f, "f").line, find(&f, "f").line_end, find(&f, "f").name_col), (2, 3, 5));
    assert_eq!((find(&f, "S").line, find(&f, "S").line_end), (5, 7));
    assert_eq!((find(&f, "A").line, find(&f, "A").name_col), (6, 1));
}

#[test]
fn interfaces_embed_generic_types_and_type_elements() {
    let src = "package p\n\ntype Informer[T any] interface {\n\tcache.SharedIndexInformer\n\tLister[T]\n\tworkqueue.TypedInterface[T]\n\tString() string\n}\n\ntype objectPtr[T any] interface {\n\t*T\n\truntime.Object\n}\n\ntype Number interface {\n\t~int | ~int64\n\tint | string\n}\n";
    let f = scan(src);
    let embedded = |parent: &str| -> Vec<String> {
        let p = f.items.iter().position(|i| f.strings.text(i.name) == parent).expect("parent");
        f.items.iter().filter(|i| i.parent == p as u32 && i.has(F_EMBEDDED)).map(|i| f.strings.text(i.name)).collect()
    };
    assert_eq!(embedded("Informer"), vec!["SharedIndexInformer", "Lister", "TypedInterface"]);
    assert_eq!(embedded("objectPtr"), vec!["T", "Object"]);
    assert!(embedded("Number").is_empty());
    assert_eq!(kids(&f, "Informer").len(), 4);
}
