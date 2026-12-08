//! The DOM printers of the wrapper bindings print a widget in the idiom of their language: the
//! widget class with its builder chain, an enum, a list, a color and an optional text.
//!
//! Each language has one test. `every_wrapper_language_prints_every_kind_of_value` is the sweep:
//! none of them answers `not expressible` for a value the DOM lowering emits.

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use crate::codegen::{
    backend_for,
    ir::{EnumShape, Expr, Ident, Item, Module},
};

/// The languages whose DOM goes through wrapper classes.
const WRAPPER_LANGUAGES: &[&str] = &[
    "csharp", "go", "haskell", "java", "kotlin", "lua", "node", "ocaml", "pascal", "python",
    "ruby", "scala",
];

fn module(value: Expr) -> Module {
    Module {
        items: vec![Item {
            name: Ident::from_text("render_widget"),
            doc: Vec::new(),
            ty: "Dom".to_string(),
            params: Vec::new(),
            value,
        }],
        app: None,
        library: None,
    }
}

fn print(lang: &str, value: Expr) -> String {
    backend_for(lang)
        .unwrap_or_else(|| panic!("no printer for {lang}"))
        .emit_module(&module(value))
}

/// `Button::create("Save").with_button_type(Primary).dom()`: a plain widget with an enum.
fn button() -> Expr {
    let create = Expr::call("Button", "create", vec![Expr::str("Save")]);
    let typed = Expr::method(
        create,
        "Button",
        "with_button_type",
        vec![Expr::unit("ButtonType", EnumShape::CLike, "Primary")],
    );
    Expr::method(typed, "Button", "dom", Vec::new())
}

/// `DropDown::create(["English", "German"]).with_selected(1).dom()`: a list and a number.
fn drop_down() -> Expr {
    let choices = Expr::vec(
        "StringVec",
        "String",
        vec![Expr::str("English"), Expr::str("German")],
    );
    let create = Expr::call("DropDown", "create", vec![choices]);
    let selected = Expr::method(
        create,
        "DropDown",
        "with_selected",
        vec![Expr::int(1, crate::codegen::ir::Prim::Usize)],
    );
    Expr::method(selected, "DropDown", "dom", Vec::new())
}

/// `Badge::create("New").with_color(ColorU::from_str("#336699")).dom()`: a color.
fn badge() -> Expr {
    let create = Expr::call("Badge", "create", vec![Expr::str("New")]);
    let color = Expr::call("ColorU", "from_str", vec![Expr::str("#336699")]);
    let colored = Expr::method(create, "Badge", "with_color", vec![color]);
    Expr::method(colored, "Badge", "dom", Vec::new())
}

/// `FileInput::create(Some("a.txt")).dom()` and `FileInput::create(None).dom()`: an optional text.
fn file_input(path: Option<&str>) -> Expr {
    let option = match path {
        Some(p) => Expr::variant("OptionString", EnumShape::Tagged, "Some", vec![Expr::str(p)]),
        None => Expr::unit("OptionString", EnumShape::Tagged, "None"),
    };
    let create = Expr::call("FileInput", "create", vec![option]);
    Expr::method(create, "FileInput", "dom", Vec::new())
}

/// `Table::create([Row::create("a"), Row::create("b")]).dom()`: a list of widget instances.
fn rows() -> Expr {
    let row = |text: &str| Expr::method(Expr::call("ListViewRow", "create", vec![Expr::str(text)]), "ListViewRow", "with_height", vec![Expr::int(3, crate::codegen::ir::Prim::U32)]);
    let rows = Expr::vec("ListViewRowVec", "ListViewRow", vec![row("a"), row("b")]);
    let create = Expr::call("ListView", "create", vec![rows]);
    Expr::method(create, "ListView", "dom", Vec::new())
}

/// `text` without whitespace and without the trailing commas a broken list leaves: the printers
/// put one item of a list on a line, and the tests ask only for what is printed.
fn squash(text: &str) -> String {
    text.split_whitespace()
        .collect::<String>()
        .replace(",)", ")")
        .replace(",}", "}")
        .replace(",]", "]")
        .replace(";]", "]")
}

fn assert_has(lang: &str, code: &str, needle: &str) {
    assert!(
        squash(code).contains(&squash(needle)),
        "{lang} does not print `{needle}`:\n{code}"
    );
}

fn assert_prints(lang: &str, code: &str) {
    assert!(
        !code.contains("not expressible"),
        "{lang} gives up on a widget:\n{code}"
    );
}

#[test]
fn csharp_prints_the_class_the_enum_the_list_and_null() {
    let code = print("csharp", button());
    assert_has("csharp", &code, "Button.Create(\"Save\")");
    assert_has("csharp", &code, ".WithButtonType(ButtonType.Primary)");
    assert_has("csharp", &code, ".Dom()");
    let code = print("csharp", drop_down());
    assert_has("csharp", &code, "StringVec.FromList(\"English\", \"German\")");
    assert_has("csharp", &code, ".WithSelected((nuint)1)");
    assert_has("csharp", &print("csharp", badge()), "ColorU.FromStr(\"#336699\")");
    assert_has("csharp", &print("csharp", file_input(None)), "FileInput.Create(null)");
    assert_has("csharp", &print("csharp", file_input(Some("a.txt"))), "FileInput.Create(\"a.txt\")");
    assert_has("csharp", &print("csharp", rows()), "ListViewRowVec.FromList(");
}

#[test]
fn java_prints_the_class_the_enum_number_and_the_varargs_list() {
    let code = print("java", button());
    assert_has("java", &code, "Button.create(\"Save\")");
    assert_has("java", &code, ".withButtonType(ButtonType.Primary.value)");
    assert_has("java", &print("java", drop_down()), "StringVec.of(\"English\", \"German\")");
    assert_has("java", &print("java", badge()), "ColorU.fromStr(\"#336699\")");
    assert_has("java", &print("java", file_input(None)), "FileInput.create(null)");
    assert_has("java", &print("java", rows()), "ListViewRowVec.of(");
}

#[test]
fn kotlin_prints_the_class_the_enum_number_and_the_vararg_list() {
    let code = print("kotlin", button());
    assert_has("kotlin", &code, "Button.create(\"Save\")");
    assert_has("kotlin", &code, ".withButtonType(ButtonType.Primary.value)");
    assert_has("kotlin", &print("kotlin", drop_down()), "StringVec.of(\"English\", \"German\")");
    assert_has("kotlin", &print("kotlin", file_input(None)), "FileInput.create(null)");
}

#[test]
fn scala_prints_the_java_classes_in_scala_syntax() {
    let code = print("scala", button());
    assert_has("scala", &code, "def renderWidget(): Dom =");
    assert_has("scala", &code, "Button.create(\"Save\")");
    assert_has("scala", &code, ".withButtonType(ButtonType.Primary.value)");
    assert!(!code.contains(';'), "Scala has no semicolons:\n{code}");
    assert_has("scala", &print("scala", drop_down()), "StringVec.of(\"English\", \"German\")");
}

#[test]
fn go_prints_the_constructor_function_the_enum_constant_and_the_slice() {
    let code = print("go", button());
    assert_has("go", &code, "azul.ButtonCreate(azul.Str(\"Save\"))");
    assert_has("go", &code, "WithButtonType(azul.ButtonType_Primary)");
    assert_has(
        "go",
        &print("go", drop_down()),
        "azul.StringVecFromList([]string{\"English\", \"German\"})",
    );
    assert_has("go", &print("go", file_input(None)), "azul.FileInputCreate(nil)");
    assert_has("go", &print("go", rows()), "azul.ListViewRowVecFromList([]*azul.ListViewRow{");
}

#[test]
fn node_prints_the_class_the_enum_and_the_array() {
    let code = print("node", button());
    assert_has("node", &code, "azul.Button.create(\"Save\")");
    assert_has("node", &code, ".withButtonType(azul.ButtonType.Primary)");
    assert_has("node", &print("node", drop_down()), "azul.StringVec.fromList([\"English\", \"German\"])");
    assert_has("node", &print("node", file_input(None)), "azul.FileInput.create(null)");
}

#[test]
fn ruby_prints_the_class_the_enum_and_the_array() {
    let code = print("ruby", button());
    assert_has("ruby", &code, "Azul::Button.create(\"Save\")");
    assert_has("ruby", &code, ".with_button_type(Azul::ButtonType::Primary)");
    assert_has("ruby", &code, ".dom");
    assert_has("ruby", &print("ruby", drop_down()), "Azul::StringVec.from_list([\"English\", \"German\"])");
    assert_has("ruby", &print("ruby", file_input(None)), "Azul::FileInput.create(nil)");
}

#[test]
fn lua_prints_the_class_the_enum_and_the_table() {
    let code = print("lua", button());
    assert_has("lua", &code, "azul.Button.create(\"Save\")");
    assert_has("lua", &code, ":with_button_type(azul.ButtonType.Primary)");
    assert_has("lua", &print("lua", drop_down()), "azul.StringVec.from_list({\"English\", \"German\"})");
    assert_has("lua", &print("lua", file_input(None)), "azul.OptionString.none()");
}

#[test]
fn haskell_binds_the_class_actions_and_passes_a_list_and_a_maybe() {
    let code = print("haskell", button());
    assert_has("haskell", &code, "Button.create \"Save\"");
    assert_has("haskell", &code, "Button.withButtonType ButtonType_Primary");
    assert_has("haskell", &code, "import qualified Azul.Button as Button");
    let code = print("haskell", drop_down());
    assert_has("haskell", &code, "StringVec.fromList [\"English\", \"German\"]");
    assert_has("haskell", &print("haskell", file_input(None)), "FileInput.create Nothing");
}

#[test]
fn ocaml_starts_a_chain_at_create_raw_and_passes_a_list_and_an_option() {
    let code = print("ocaml", button());
    assert_has("ocaml", &code, "Button.create_raw \"Save\"");
    assert_has("ocaml", &code, "Fun.flip Button.with_button_type ButtonType.Primary");
    assert_has("ocaml", &code, "|> Button.dom");
    assert_has("ocaml", &print("ocaml", drop_down()), "StringVec.of_list [\"English\"; \"German\"]");
    assert_has("ocaml", &print("ocaml", file_input(None)), "None");
}

#[test]
fn pascal_calls_the_constructor_the_methods_and_builds_a_color_with_the_raw_function() {
    let code = print("pascal", button());
    assert_has("pascal", &code, "TButton.Create('Save')");
    assert_has("pascal", &code, ".WithButtonType(TAzButtonType.Primary)");
    assert_has("pascal", &code, ".Dom");
    assert_has("pascal", &print("pascal", drop_down()), "TStringVec.FromList(['English', 'German'])");
    assert_has(
        "pascal",
        &print("pascal", badge()),
        "AzColorU_fromStr(azul_string_from('#336699'))",
    );
    assert_has("pascal", &print("pascal", file_input(None)), "AzOptionString_none");
}

#[test]
fn python_prints_a_list_and_none() {
    let code = print("python", button());
    assert_has("python", &code, "Button.create(\"Save\")");
    assert_has("python", &code, ".with_button_type(ButtonType.Primary)");
    assert_has("python", &print("python", drop_down()), "DropDown.create([\"English\", \"German\"])");
    assert_has("python", &print("python", rows()), "ListView.create([");
    assert_has("python", &print("python", file_input(None)), "FileInput.create(None)");
    assert_has("python", &print("python", file_input(Some("a.txt"))), "FileInput.create(\"a.txt\")");
}

#[test]
fn d_prints_an_optional_text_as_a_nullable_string() {
    assert_has("d", &print("d", file_input(None)), "FileInput(Nullable!string.init)");
    assert_has("d", &print("d", file_input(Some("a.txt"))), "FileInput(Nullable!string(\"a.txt\"))");
}

#[test]
fn every_wrapper_language_prints_every_kind_of_value() {
    let values: Vec<(&str, Expr)> = vec![
        ("a plain widget with an enum", button()),
        ("a list and a number", drop_down()),
        ("a color", badge()),
        ("an optional text", file_input(Some("a.txt"))),
        ("no optional text", file_input(None)),
        ("a list of widget instances", rows()),
    ];
    for lang in WRAPPER_LANGUAGES {
        for (what, value) in &values {
            let code = print(lang, value.clone());
            assert_prints(lang, &format!("{what}:\n{code}"));
        }
    }
}

#[test]
fn a_struct_literal_has_no_spelling_and_the_reason_names_it() {
    let literal = Expr::strukt("ColorU", vec![("r", Expr::int(1, crate::codegen::ir::Prim::U8))]);
    let widget = Expr::method(
        Expr::method(Expr::call("Badge", "create", vec![Expr::str("New")]), "Badge", "with_color", vec![literal]),
        "Badge",
        "dom",
        Vec::new(),
    );
    for lang in WRAPPER_LANGUAGES.iter().filter(|l| **l != "python") {
        let code = print(lang, widget.clone());
        assert_has(lang, &code, "not expressible");
        assert_has(lang, &code, "raw ColorU struct literal");
    }
    // Python builds a struct by assigning its fields.
    assert_has("python", &print("python", widget), "_with(ColorU.default(), r=1)");
}

#[test]
fn every_dom_printer_marks_the_widget_part_of_its_program() {
    use crate::codegen::{
        all_backends,
        lang::{comment_line, comment_style_of, widget_part, WIDGET_BEGIN, WIDGET_END},
    };
    for backend in all_backends().into_iter().filter(|b| b.exports_dom()) {
        let lang = backend.lang();
        let style = comment_style_of(lang);
        let code = backend.emit_program(&module(button()));
        let begin = comment_line(style, WIDGET_BEGIN);
        let end = comment_line(style, WIDGET_END);
        assert_eq!(code.matches(&begin).count(), 1, "{lang} has one begin marker:\n{code}");
        assert_eq!(code.matches(&end).count(), 1, "{lang} has one end marker:\n{code}");
        assert!(code.find(&begin) < code.find(&end), "{lang}: the markers are in order:\n{code}");
        let part = widget_part(&code);
        assert!(!part.trim().is_empty(), "{lang}: the widget part is empty:\n{code}");
        assert!(
            part.to_ascii_lowercase().contains("button"),
            "{lang}: the widget part does not build the button:\n{code}"
        );
        assert!(!part.contains(WIDGET_BEGIN) && !part.contains(WIDGET_END));
    }
}

#[test]
fn a_program_without_markers_is_its_own_widget_part() {
    use crate::codegen::lang::widget_part;
    assert_eq!(widget_part("a\nb\n"), "a\nb\n");
}
