//! Every Vec class of the managed bindings builds from the list of its language.
//!
//! The C ABI builds a Vec from a pointer and a length (`copy_from_ptr`), which no app should
//! write. A Vec class takes `StringVec.FromList("a", "b")` in C#, `StringVec.of("a", "b")` in
//! Java, Kotlin and Scala, `azul.StringVecFromList([]string{"a", "b"})` in Go, a list in the
//! other languages (Python takes a plain list wherever the API takes a Vec). The widgets page prints its snippets with these constructors, and the check of
//! `doc/widget_snippets/check_snippets.py` builds them.
//!
//! These tests read what `azul-doc codegen all` wrote to `target/codegen`, one test per binding,
//! each pinned to the Vec classes of the kinds of item: strings (`StringVec`), numbers
//! (`F32Vec`), a class with a wrapper (`ListViewRowVec`, `DomVec`), a plain struct the shared
//! rule gives no wrapper (`ChartPointVec`) and a tagged union (`StyleTransformVec`,
//! `SvgPathElementVec`), which the JVM bindings take as its raw value.

use super::{
    bug_classes::{generated, ir},
    managed_lang_helpers::{vec_list, vec_list_or_union, vec_raw_items, VecItems},
};

fn assert_contains(path: &str, text: &str, wanted: &[&str]) {
    let missing: Vec<&&str> = wanted.iter().filter(|w| !text.contains(**w)).collect();
    assert!(missing.is_empty(), "{path} lacks:\n{missing:#?}");
}

#[test]
fn the_items_of_a_vec_class_are_classified_by_what_the_binding_passes() {
    let items = |class: &str| {
        let s = ir().find_struct(class).unwrap_or_else(|| panic!("no class {class}"));
        vec_list(s, ir()).unwrap_or_else(|| panic!("{class} has no list constructor")).items
    };
    assert_eq!(items("StringVec"), VecItems::Str);
    assert_eq!(items("F32Vec"), VecItems::Prim("f32".to_string()));
    assert_eq!(items("DomVec"), VecItems::Wrapper("Dom".to_string()));
    assert_eq!(items("ListViewRowVec"), VecItems::Wrapper("ListViewRow".to_string()));
    assert_eq!(items("ChartPointVec"), VecItems::Raw("ChartPoint".to_string()));
}

#[test]
fn a_vec_of_tagged_unions_takes_the_raw_value_in_the_jvm_bindings() {
    let class = |name: &str| ir().find_struct(name).unwrap_or_else(|| panic!("no class {name}"));
    for name in ["StyleTransformVec", "SvgPathElementVec"] {
        assert!(vec_list(class(name), ir()).is_none(), "{name} has no wrapper class for its items");
        let items = vec_list_or_union(class(name), ir()).unwrap_or_else(|| panic!("{name}")).items;
        assert!(matches!(items, VecItems::Wrapper(_)), "{name}: {items:?}");
        assert!(vec_raw_items(class(name), ir()), "{name} takes the raw value of its items");
    }
    assert!(vec_raw_items(class("ChartPointVec"), ir()));
    for name in ["DomVec", "ListViewRowVec", "StringVec", "F32Vec"] {
        assert!(!vec_raw_items(class(name), ir()), "{name} takes wrappers, strings or numbers");
    }
}

#[test]
fn csharp_vec_classes_take_params() {
    let path = "Azul.cs";
    assert_contains(
        path,
        &generated(path),
        &[
            "public static StringVec FromList(params string[] items)",
            "public static F32Vec FromList(params float[] items)",
            "public static ListViewRowVec FromList(params ListViewRow[] items)",
            "public static ChartPointVec FromList(params ChartPoint[] items)",
        ],
    );
}

#[test]
fn java_vec_classes_take_varargs() {
    for (file, wanted) in [
        ("java/StringVec.java", "public static StringVec of(java.lang.String... items)"),
        ("java/F32Vec.java", "public static F32Vec of(float... items)"),
        ("java/ListViewRowVec.java", "public static ListViewRowVec of(ListViewRow... items)"),
        ("java/ChartPointVec.java", "public static ChartPointVec of(AzChartPoint.ByValue... items)"),
        (
            "java/StyleTransformVec.java",
            "public static StyleTransformVec of(AzStyleTransform.ByValue... items)",
        ),
        (
            "java/SvgPathElementVec.java",
            "public static SvgPathElementVec of(AzSvgPathElement.ByValue... items)",
        ),
    ] {
        assert_contains(file, &generated(file), &[wanted]);
    }
}

#[test]
fn kotlin_vec_classes_take_vararg() {
    let path = "kotlin/Azul.kt";
    assert_contains(
        path,
        &generated(path),
        &[
            "@JvmStatic fun of(vararg items: kotlin.String): StringVec",
            "@JvmStatic fun of(vararg items: Float): F32Vec",
            "@JvmStatic fun of(vararg items: ListViewRow): ListViewRowVec",
            "@JvmStatic fun of(vararg items: AzChartPoint.ByValue): ChartPointVec",
            "@JvmStatic fun of(vararg items: AzStyleTransform.ByValue): StyleTransformVec",
            "@JvmStatic fun of(vararg items: AzSvgPathElement.ByValue): SvgPathElementVec",
        ],
    );
}

#[test]
fn go_vec_classes_take_a_slice() {
    let path = "go/wrappers.go";
    assert_contains(
        path,
        &generated(path),
        &[
            "func StringVecFromList(items []string) *StringVec",
            "func F32VecFromList(items []float32) *F32Vec",
            "func ListViewRowVecFromList(items []*ListViewRow) *ListViewRowVec",
            "func ChartPointVecFromList(items []*ChartPoint) *ChartPointVec",
        ],
    );
}

#[test]
fn node_ruby_and_lua_vec_classes_take_an_array_or_a_table() {
    let node = generated("node/azul.js");
    assert_contains("node/azul.js", &node, &["static fromList(items) {"]);
    let ruby = generated("azul.rb");
    assert_contains("azul.rb", &ruby, &["def self.from_list(items)"]);
    let lua = generated("azul.lua");
    assert_contains("azul.lua", &lua, &["from_list = function(items)"]);
}

#[test]
fn haskell_vec_modules_export_from_list() {
    let path = "haskell/src/Azul/StringVec.hs";
    assert_contains(path, &generated(path), &["fromList = I.stringVecFromList"]);
    let path = "haskell/src/Azul/Internal/Api/Str.hs";
    assert_contains(path, &generated(path), &["stringVecFromList :: [String] -> IO StringVec"]);
}

#[test]
fn ocaml_vec_modules_have_of_list() {
    let ml = "ocaml/azul_api_str.ml";
    assert_contains(ml, &generated(ml), &["let of_list (items : string list) : t ="]);
    let mli = "ocaml/azul_api_str.mli";
    assert_contains(mli, &generated(mli), &["val of_list : string list -> t"]);
}

#[test]
fn pascal_vec_classes_take_an_open_array() {
    let path = "azul.pas";
    assert_contains(
        path,
        &generated(path),
        &[
            "class function TStringVec.FromList(const Items: array of string): TStringVec;",
            "class function TListViewRowVec.FromList(const Items: array of TListViewRow): TListViewRowVec;",
            "class function TChartPointVec.FromList(const Items: array of TAzChartPoint): TChartPointVec;",
        ],
    );
}
