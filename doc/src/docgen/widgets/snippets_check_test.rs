//! The snippets against the toolchains of the machine.
//!
//! Every snippet of every widget is written to a file and handed to the syntax check of its
//! language, where the machine has that language. A snippet that does not parse fails the test;
//! a language without a tool on the machine is listed as skipped, never as passed.
//!
//! `AZ_WIDGET_SNIPPETS_DIR=<dir>` also keeps the files, for a look at what the printers print.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use super::{
    catalog::{self, Catalog},
    def, snippets,
};
use crate::api::ApiData;

fn catalog() -> Catalog {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("api.json");
    let api = ApiData::from_str(&std::fs::read_to_string(path).expect("api.json")).expect("parses");
    let version = api
        .get_version(api.get_latest_version_str().expect("a version"))
        .expect("version");
    let defs = def::load_defs(&def::defs_dir()).unwrap_or_else(|e| panic!("{e}"));
    catalog::build(version, &defs).unwrap_or_else(|e| panic!("{e}"))
}

/// `true` if `tool` starts here (whatever its exit status says of the probe).
fn has(tool: &str, arg: &str) -> bool {
    Command::new(tool).arg(arg).output().is_ok()
}

/// How one language is checked: the file extension and the command; `{file}` is the path.
struct Check {
    lang: &'static str,
    extension: &'static str,
    tool: &'static str,
    probe: &'static str,
    args: &'static [&'static str],
    /// A generated file of `target/codegen` the check needs (`{codegen}` in `args` is that
    /// directory); without it the language is skipped.
    needs: Option<&'static str>,
    /// Compile all the snippets of the language as one file: a header with a thousand
    /// declarations is parsed once, not once per widget.
    combine: bool,
}

const fn check(
    lang: &'static str,
    extension: &'static str,
    tool: &'static str,
    probe: &'static str,
    args: &'static [&'static str],
    needs: Option<&'static str>,
) -> Check {
    Check {
        lang,
        extension,
        tool,
        probe,
        args,
        needs,
        combine: needs.is_some(),
    }
}

const CHECKS: &[Check] = &[
    check(
        "rust",
        "rs",
        "rustfmt",
        "--version",
        &["--edition", "2021", "--emit", "stdout", "{file}"],
        None,
    ),
    check(
        "python",
        "py",
        "python3",
        "--version",
        &["-m", "py_compile", "{file}"],
        None,
    ),
    check(
        "node",
        "js",
        "node",
        "--version",
        &["--check", "{file}"],
        None,
    ),
    check("ruby", "rb", "ruby", "--version", &["-c", "{file}"], None),
    check("php", "php", "php", "--version", &["-l", "{file}"], None),
    check("lua", "lua", "luac", "-v", &["-p", "{file}"], None),
    check("go", "go", "gofmt", "-h", &["-e", "{file}"], None),
    check(
        "c",
        "h",
        "gcc",
        "--version",
        &[
            "-x",
            "c",
            "-fsyntax-only",
            "-Wno-unused-function",
            "-I",
            "{codegen}",
            "{file}",
        ],
        Some("azul.h"),
    ),
    check(
        "cpp",
        "hpp",
        "g++",
        "--version",
        &[
            "-x",
            "c++",
            "-std=c++17",
            "-fsyntax-only",
            "-Wno-unused-function",
            "-I",
            "{codegen}",
            "{file}",
        ],
        Some("azul17.hpp"),
    ),
];

fn file_of(dir: &Path, lang: &str, class: &str, extension: &str) -> PathBuf {
    dir.join(lang)
        .join(format!("{}.{extension}", catalog::file_stem(class)))
}

#[test]
fn every_snippet_parses_where_the_language_has_a_tool_here() {
    let catalog = catalog();
    let keep = std::env::var_os("AZ_WIDGET_SNIPPETS_DIR").map(PathBuf::from);
    let scratch = keep.clone().unwrap_or_else(|| {
        std::env::temp_dir().join(format!("azul-widget-snippets-{}", std::process::id()))
    });
    let backends = snippets::backends();
    let mut report = Vec::new();
    let mut failures = Vec::new();

    // Write everything once.
    for w in catalog.widgets.iter().filter(|w| w.gap.is_none()) {
        let module = catalog.module(w, false).expect("lowers");
        for b in &backends {
            if let snippets::Snippet::Code(code) = snippets::print_program(b.as_ref(), &module) {
                let file = file_of(&scratch, b.lang(), &w.class, b.extension());
                std::fs::create_dir_all(file.parent().expect("a parent")).expect("mkdir");
                std::fs::write(&file, code).expect("write");
            }
        }
    }

    let codegen = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("target")
        .join("codegen");
    for check in CHECKS {
        if !has(check.tool, check.probe) {
            report.push(format!(
                "{}: skipped, no `{}` on this machine",
                check.lang, check.tool
            ));
            continue;
        }
        if let Some(needed) = check.needs {
            if !codegen.join(needed).is_file() {
                report.push(format!(
                    "{}: skipped, no {needed} in {} (run `azul-doc codegen all`)",
                    check.lang,
                    codegen.display()
                ));
                continue;
            }
        }
        let mut checked = 0usize;
        let args_of = |file: &Path| -> Vec<String> {
            check
                .args
                .iter()
                .map(|a| {
                    a.replace("{file}", &file.to_string_lossy())
                        .replace("{codegen}", &codegen.to_string_lossy())
                })
                .collect()
        };
        if check.combine {
            // One translation unit of every snippet: the includes once, the functions after.
            let mut includes: Vec<String> = Vec::new();
            let mut bodies = String::new();
            let mut files = 0usize;
            for w in catalog.widgets.iter().filter(|w| w.gap.is_none()) {
                let file = file_of(&scratch, check.lang, &w.class, check.extension);
                let Ok(text) = std::fs::read_to_string(&file) else {
                    continue;
                };
                files += 1;
                for line in text.lines() {
                    if line.starts_with("#include") || line.starts_with("#pragma") {
                        if !includes.iter().any(|i| i == line) {
                            includes.push(line.to_string());
                        }
                    } else if !line.contains("Generated by azul-css codegen") {
                        bodies.push_str(line);
                        bodies.push('\n');
                    }
                }
            }
            let all = scratch
                .join(check.lang)
                .join(format!("all.{}", check.extension));
            std::fs::write(&all, format!("{}\n{bodies}", includes.join("\n"))).expect("write");
            let out = Command::new(check.tool)
                .args(args_of(&all))
                .output()
                .expect("runs");
            if out.status.success() {
                report.push(format!(
                    "{}: {files} snippets compile with `{}`, in one file",
                    check.lang, check.tool
                ));
                continue;
            }
            // Say which snippets fail: one by one below.
        }
        for w in catalog.widgets.iter().filter(|w| w.gap.is_none()) {
            let file = file_of(&scratch, check.lang, &w.class, check.extension);
            if !file.exists() {
                continue;
            }
            let out = Command::new(check.tool)
                .args(args_of(&file))
                .output()
                .expect("runs");
            checked += 1;
            if !out.status.success() {
                failures.push(format!(
                    "{} snippet of {}: {}\n{}",
                    check.lang,
                    w.class,
                    String::from_utf8_lossy(&out.stderr).trim(),
                    String::from_utf8_lossy(&out.stdout)
                        .lines()
                        .take(5)
                        .collect::<Vec<_>>()
                        .join("\n"),
                ));
            }
        }
        report.push(format!(
            "{}: {checked} snippets parse with `{}`",
            check.lang, check.tool
        ));
    }
    for line in &report {
        println!("[snippets] {line}");
    }
    if keep.is_none() {
        let _ = std::fs::remove_dir_all(&scratch);
    }
    assert!(
        failures.is_empty(),
        "{} snippets do not parse:\n{}",
        failures.len(),
        failures.join("\n---\n")
    );
}

#[test]
fn the_page_shows_exactly_the_languages_of_the_ui_page() {
    let ids: Vec<String> = snippets::languages().into_iter().map(|l| l.id).collect();
    let shipped: Vec<String> = crate::docgen::SHIPPED_LANGUAGES
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    assert_eq!(
        ids, shipped,
        "the widgets page and ui.html show the same languages: SHIPPED_LANGUAGES, in its order"
    );
}

/// The printers run on a deep stack: the catalog build nests deeply in a debug build.
fn on_a_big_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(512 << 20)
        .spawn(f)
        .expect("spawns")
        .join()
        .expect("the thread finishes")
}

#[test]
fn every_shipped_language_prints_every_widget_that_has_a_constructor() {
    let failures = on_a_big_stack(|| {
        let catalog = catalog();
        let mut failures = Vec::new();
        for w in catalog.widgets.iter().filter(|w| w.gap.is_none()) {
            let module = catalog.module(w, false).expect("lowers");
            for b in snippets::backends() {
                match snippets::print(b.as_ref(), &module) {
                    snippets::Snippet::Code(_) => {}
                    snippets::Snippet::NoDom => {
                        failures.push(format!("{} prints no DOM at all ({})", b.lang(), w.class));
                    }
                    snippets::Snippet::Limited(reason) => {
                        failures.push(format!("{} / {}: {reason}", b.lang(), w.class));
                    }
                }
            }
        }
        failures
    });
    assert!(
        failures.is_empty(),
        "{} snippets are missing:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn the_program_of_every_language_marks_its_widget_part_and_the_page_text_has_no_marker() {
    use azul_css::codegen::lang::{widget_part, WIDGET_BEGIN, WIDGET_END};
    let failures = on_a_big_stack(|| {
        let catalog = catalog();
        let widget = catalog
            .widgets
            .iter()
            .find(|w| w.class == "Button")
            .expect("the Button widget");
        let module = catalog.module(widget, false).expect("lowers");
        let mut failures = Vec::new();
        for b in snippets::backends() {
            let (snippets::Snippet::Code(page), snippets::Snippet::Code(program)) = (
                snippets::print(b.as_ref(), &module),
                snippets::print_program(b.as_ref(), &module),
            ) else {
                failures.push(format!("{} prints no code for the Button", b.lang()));
                continue;
            };
            if page.contains(WIDGET_BEGIN) || page.contains(WIDGET_END) {
                failures.push(format!("{}: the text of the page has a marker", b.lang()));
            }
            if program.matches(WIDGET_BEGIN).count() != 1 || program.matches(WIDGET_END).count() != 1 {
                failures.push(format!("{}: the program has not one begin and one end marker", b.lang()));
                continue;
            }
            let part = widget_part(&program);
            if part.trim().is_empty() || part.contains(WIDGET_BEGIN) || part.contains(WIDGET_END) {
                failures.push(format!("{}: the widget part is empty or still marked", b.lang()));
            }
            if !part.contains("Button") && !part.contains("button") {
                failures.push(format!("{}: the widget part does not hold the widget", b.lang()));
            }
        }
        failures
    });
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn a_u8_and_a_u16_argument_is_printed_with_its_width() {
    let failures = on_a_big_stack(|| {
        let catalog = catalog();
        let mut failures = Vec::new();
        let cases = [
            // (the widget, the language, the text the narrow argument is printed as)
            ("MoneyInput", "java", "MoneyCurrency.create(\"EUR\", \"\\u20ac\", (byte) 2)"),
            ("MoneyInput", "ocaml", "(Unsigned.UInt8.of_int 2)"),
            ("MicrophoneWidget", "java", "AzAudioConfig_create(48000, (short) 2)"),
            ("MicrophoneWidget", "kotlin", "2.toShort()"),
            ("MicrophoneWidget", "scala", "2.toShort"),
            ("MicrophoneWidget", "ocaml", "(Unsigned.UInt16.of_int 2)"),
        ];
        for (class, lang, needle) in cases {
            let widget = catalog.widgets.iter().find(|w| w.class == class).expect("the widget");
            let module = catalog.module(widget, false).expect("lowers");
            let backend = snippets::backends()
                .into_iter()
                .find(|b| b.lang() == lang)
                .expect("a shipped language");
            match snippets::print(backend.as_ref(), &module) {
                snippets::Snippet::Code(code) if code.contains(needle) => {}
                other => failures.push(format!("{lang} / {class} does not print `{needle}`: {other:?}")),
            }
        }
        failures
    });
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The classes the calls and methods of a widget module name.
fn classes_of(module: &azul_css::codegen::ir::Module, into: &mut std::collections::BTreeSet<String>) {
    use azul_css::codegen::ir::Expr;
    for item in &module.items {
        item.value.walk(&mut |e| {
            if let Expr::Call { class, .. } | Expr::Method { class, .. } = e {
                into.insert(class.clone());
            }
        });
    }
}

#[test]
fn pascal_wraps_exactly_the_classes_with_a_delete_export() {
    use crate::codegen::v2::ir::FunctionKind;
    let wrong = on_a_big_stack(|| {
        let catalog = catalog();
        let mut classes = std::collections::BTreeSet::new();
        for w in catalog.widgets.iter().filter(|w| w.gap.is_none()) {
            classes_of(&catalog.module(w, false).expect("lowers"), &mut classes);
        }
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("api.json");
        let api = ApiData::from_str(&std::fs::read_to_string(path).expect("api.json")).expect("parses");
        let version = api
            .get_version(api.get_latest_version_str().expect("a version"))
            .expect("version");
        let ir = crate::codegen::v2::ir_builder::IRBuilder::new(version)
            .build()
            .expect("the IR builds");
        let mut wrong = Vec::new();
        for class in &classes {
            let has_delete = ir
                .functions
                .iter()
                .any(|f| &f.class_name == class && f.kind == FunctionKind::Delete);
            let listed = azul_css::codegen::lang::pascal::NO_WRAPPER_CLASSES.contains(&class.as_str());
            if has_delete == listed {
                wrong.push(format!(
                    "{class}: {} a _delete export, and {} in NO_WRAPPER_CLASSES",
                    if has_delete { "has" } else { "has no" },
                    if listed { "is" } else { "is not" }
                ));
            }
        }
        wrong
    });
    assert!(
        wrong.is_empty(),
        "css/src/codegen/lang/pascal.rs NO_WRAPPER_CLASSES is not the classes without `_delete`:\n{}",
        wrong.join("\n")
    );
}

#[test]
fn java_wraps_exactly_the_classes_with_a_wrapper_rule() {
    let wrong = on_a_big_stack(|| {
        let catalog = catalog();
        let mut classes = std::collections::BTreeSet::new();
        for w in catalog.widgets.iter().filter(|w| w.gap.is_none()) {
            classes_of(&catalog.module(w, false).expect("lowers"), &mut classes);
        }
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("api.json");
        let api = ApiData::from_str(&std::fs::read_to_string(path).expect("api.json")).expect("parses");
        let version = api
            .get_version(api.get_latest_version_str().expect("a version"))
            .expect("version");
        let ir = crate::codegen::v2::ir_builder::IRBuilder::new(version)
            .build()
            .expect("the IR builds");
        let mut wrong = Vec::new();
        for class in &classes {
            let wrapped = crate::codegen::v2::managed_lang_helpers::has_wrapper_class(class, &ir);
            let listed = azul_css::codegen::lang::java::NO_WRAPPER_CLASSES.contains(&class.as_str());
            if wrapped == listed {
                wrong.push(format!(
                    "{class}: {} a wrapper class, and {} in NO_WRAPPER_CLASSES",
                    if wrapped { "has" } else { "has no" },
                    if listed { "is" } else { "is not" }
                ));
            }
        }
        wrong
    });
    assert!(
        wrong.is_empty(),
        "css/src/codegen/lang/java.rs NO_WRAPPER_CLASSES is not the classes without a wrapper:\n{}",
        wrong.join("\n")
    );
}

#[test]
fn dump_the_ir_for_a_look() {
    let Some(dir) = std::env::var_os("AZ_WIDGET_IR_DIR").map(PathBuf::from) else {
        return;
    };
    // The debug print of the IR is deeply nested: a big stack, as the catalog build needs one.
    std::thread::Builder::new()
        .stack_size(512 << 20)
        .spawn(move || {
            let catalog = catalog();
            std::fs::create_dir_all(&dir).expect("mkdir");
            for w in catalog.widgets.iter().filter(|w| w.gap.is_none()) {
                let module = catalog.module(w, false).expect("lowers");
                std::fs::write(dir.join(format!("{}.txt", w.class)), format!("{module:#?}"))
                    .expect("write");
            }
        })
        .expect("spawns")
        .join()
        .expect("dumps");
}
