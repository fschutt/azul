//! Kotlin JNA codegen backend targeting `package com.azul` (`Azul.kt`).
//!
//! Emits `AzulNative<Module>.Az*` calls, `apply`-initialized JNA structs/unions, `azVec` copies,
//! and Kotlin wrapper chains (`Dom.createDiv()`, `.withChild(...)`) for DOM and app exports.

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::fmt::Write;

use crate::codegen::{
    doc::{render, Doc},
    ir::{snake_to_lower_camel, EnumShape, Expr, Ident, Item, Module, Prim},
    lang::{
        dom::{
            is_dom_item, one_line, optional_or_unit_limitation, registration_note,
            wrapper_struct_limitation, WrapperDom, WrapperDomSyntax,
        },
        escape_quoted, expr_doc, item_comments, item_doc, java::native_class, unicode_utf16,
        variant_ctor_method, ConcatPart, ExprSyntax, MethodLayout,
    },
    lower_types::is_c_like_enum,
    CodegenBackend, GeneratedFile,
};

/// The Kotlin printer.
#[derive(Debug, Copy, Clone, Default)]
pub struct Kotlin;

static KEYWORDS: &[&str] = &[
    "as", "break", "class", "continue", "do", "else", "false", "for", "fun", "if", "in",
    "interface", "is", "null", "object", "package", "return", "super", "this", "throw", "true",
    "try", "typealias", "typeof", "val", "var", "when", "while",
];

fn field(name: &str) -> String {
    if KEYWORDS.contains(&name) {
        format!("`{name}`")
    } else {
        name.to_string()
    }
}

/// `AzX.ByValue().apply { a = ..; b = .. }`
fn apply_block(ty: &str, statements: Vec<Doc>, broken: bool) -> Doc {
    Doc::cat(vec![
        Doc::text(format!("Az{ty}.ByValue().apply ")),
        Doc::list("{", statements, "; ", "}", true, broken, false),
    ])
}

impl ExprSyntax for Kotlin {
    fn int(&self, value: i128, ty: Prim) -> String {
        match ty {
            Prim::U8 | Prim::I8 | Prim::Bool => format!("{value}.toByte()"),
            Prim::U16 | Prim::I16 => format!("{value}.toShort()"),
            Prim::U64 | Prim::I64 | Prim::Usize | Prim::Isize => format!("{value}L"),
            _ => value.to_string(),
        }
    }

    fn float(&self, text: &str, ty: Prim) -> String {
        let (t, suffix) = if ty == Prim::F64 { ("Double", "") } else { ("Float", "f") };
        match text {
            "nan" => format!("{t}.NaN"),
            "inf" => format!("{t}.POSITIVE_INFINITY"),
            "-inf" => format!("{t}.NEGATIVE_INFINITY"),
            _ => format!("{text}{suffix}"),
        }
    }

    fn boolean(&self, b: bool) -> String {
        // JNA maps the C `bool` fields to `Byte`
        format!("{}.toByte()", u8::from(b))
    }

    fn string(&self, s: &str) -> Doc {
        Doc::text(format!("azStr(\"{}\")", escape_quoted(s, &['$'], &unicode_utf16)))
    }

    fn call(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(
            format!("{}.Az{class}_{}", native_class(class), snake_to_lower_camel(method)),
            args,
            broken,
        )
    }

    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, broken: bool) -> Doc {
        match shape {
            EnumShape::CLike => Doc::text(format!("{ty}.{variant}.value")),
            EnumShape::Tagged => Doc::call(
                format!("{}.Az{ty}_{}", native_class(ty), variant_ctor_method(variant)),
                args,
                broken,
            ),
            EnumShape::TaggedShadowed | EnumShape::Generic { .. } => {
                let mut st = vec![Doc::text(format!(
                    "{variant}.tag = Az{ty}_Tag.{variant}.value.toByte()"
                ))];
                if let Some(payload) = args.into_iter().next() {
                    st.push(Doc::cat(vec![Doc::text(format!("{variant}.payload = ")), payload]));
                }
                st.push(Doc::text(format!("setType(\"{variant}\")")));
                apply_block(ty, st, broken)
            }
        }
    }

    fn strukt(&self, ty: &str, fields: Vec<(String, Doc)>, broken: bool) -> Doc {
        let st = fields
            .into_iter()
            .map(|(k, d)| Doc::cat(vec![Doc::text(format!("{} = ", field(&k))), d]))
            .collect();
        apply_block(ty, st, broken)
    }

    fn vec(&self, ty: &str, elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        if items.is_empty() {
            return Doc::text(format!("AzulNativeVec.Az{ty}_create()"));
        }
        let helper = if is_c_like_enum(elem) { "azVecInts" } else { "azVec" };
        let mut args = vec![Doc::text(format!("AzulNativeVec::Az{ty}_copyFromPtr"))];
        args.extend(items);
        Doc::call(helper, args, broken)
    }

    fn unsupported(&self, _what: &str) -> Doc {
        Doc::text("TODO(\"not expressible with the Kotlin bindings\")")
    }
}

/// A parameter's Kotlin name (a keyword in backticks, the way the bindings
/// spell `withClass`'s parameter `class`).
fn kotlin_param(name: &Ident) -> String {
    field(&name.lower_camel())
}

/// The body of a `kotlin.String` literal (`$` escaped: Kotlin interpolates it).
fn kotlin_str_body(s: &str) -> String {
    escape_quoted(s, &['$'], &unicode_utf16)
}

/// A `kotlin.String` literal.
fn kotlin_str(s: &str) -> String {
    format!("\"{}\"", kotlin_str_body(s))
}

/// The DOM through the wrapper classes (`Dom`, `SmallAriaInfo`).
#[derive(Debug, Copy, Clone, Default)]
struct KotlinDom;

impl WrapperDomSyntax for KotlinDom {
    fn base(&self) -> &dyn ExprSyntax {
        &Kotlin
    }

    fn native_string(&self, s: &str) -> Doc {
        Doc::text(kotlin_str(s))
    }

    fn factory(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        if super::java::NO_WRAPPER_CLASSES.contains(&class) {
            // a plain struct without a wrapper class: the raw function returns the value its methods take
            return Doc::call(
                format!("{}.Az{class}_{}", native_class(class), snake_to_lower_camel(method)),
                args,
                broken,
            );
        }
        Doc::call(format!("{class}.{}", snake_to_lower_camel(method)), args, broken)
    }

    fn method(&self, recv: Doc, _class: &str, method: &str, args: Vec<Doc>, layout: MethodLayout) -> Doc {
        Doc::chained(
            recv,
            Doc::call(format!(".{}", snake_to_lower_camel(method)), args, layout.args_tall),
        )
    }

    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, _broken: bool) -> Doc {
        match (shape, variant) {
            (EnumShape::CLike, _) => Doc::text(format!("{ty}.{variant}.value")),
            (_, "Some") => args.into_iter().next().unwrap_or_else(|| Doc::text("null")),
            _ => Doc::text("null"),
        }
    }

    fn list(&self, ty: &str, _elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        if items.is_empty() {
            return Doc::text(format!("{ty}.create()"));
        }
        Doc::call(format!("{ty}.of"), items, broken)
    }

    fn limitation(&self, e: &Expr) -> Option<String> {
        optional_or_unit_limitation(e).or_else(|| wrapper_struct_limitation(e))
    }

    fn param(&self, name: &Ident) -> Doc {
        Doc::text(kotlin_param(name))
    }

    /// A string template: `"by ${author}"`.
    fn concat(&self, parts: &[ConcatPart<'_>]) -> Doc {
        let mut out = String::from("\"");
        for p in parts {
            match p {
                ConcatPart::Lit(s) => out.push_str(&kotlin_str_body(s)),
                ConcatPart::Param(i) => { let _ = write!(out, "${{{}}}", kotlin_param(i)); },
            }
        }
        out.push('"');
        Doc::text(out)
    }

    fn item_call_limitation(&self) -> Option<&'static str> {
        None
    }

    /// `renderCard("Hi", title)`: another top-level function of the file
    /// (named like `dom_item_fn` names it).
    fn item_call(&self, item: &Ident, _params: &[Ident], args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(item.lower_camel(), args, broken)
    }
}

/// A DOM item: a top-level function taking its parameters as `String`s
/// that default to the values the item was made with.
fn dom_item_fn(item: &Item) -> String {
    let syntax = WrapperDom(KotlinDom);
    let mut out = String::new();
    for line in &item_comments(&syntax, item) {
        let _ = writeln!(out, "// {line}");
    }
    let name = item.name.lower_camel();
    let params = item
        .params
        .iter()
        .map(|p| {
            p.default.as_ref().map_or_else(
                || format!("{}: String", kotlin_param(&p.name)),
                |d| format!("{}: String = {}", kotlin_param(&p.name), expr_doc(&syntax, d).flat()),
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    match item_doc(&syntax, item) {
        Ok(doc) => { let _ = write!(
            out,
            "fun {name}({params}): Dom {{\n    return {}\n}}\n",
            render(&doc, "    ", 1)
        ); },
        Err(reason) => { let _ = write!(
            out,
            "// not expressible with the Kotlin bindings: {reason}\nfun {name}({params}): Dom? = null\n"
        ); },
    }
    out
}

/// Why the Kotlin bindings cannot register a component library.
const NO_REGISTRATION: &str = "the Kotlin bindings build neither: ComponentDef and \
                               ComponentLibrary have no public factory, and AzulHostInvoker has \
                               no ComponentRenderFn kind (the raw AzComponentRenderFn JNA \
                               callback returns an AzResultStyledDomRenderDomError.ByValue)";

/// The app's `Main.kt` around a DOM module (`m.app`), in the package of the
/// bindings and the ui module. The wrapper layer sets no window title (it
/// is a raw `window_state` field).
fn app_main(m: &Module) -> String {
    let Some(app) = &m.app else {
        return String::new();
    };
    let root = format!("{}()", app.root.lower_camel());
    let body = if app.is_body {
        root
    } else {
        format!("Dom.createBody().withChild({root})")
    };
    format!(
        "// {} - generated by AzBuilder (azul-css codegen, Kotlin).\npackage com.azul\n\n// The \
         app's data: the layout callback gets it back.\nclass AppData\n\nfun layout(data: \
         AppData, info: LayoutCallbackInfo): Dom {{\n    return {body}\n}}\n\nfun main() {{\n    \
         App.create(AppData(), ::layout).use {{ app ->\n        \
         app.run(WindowCreateOptions.create())\n    }}\n}}\n",
        one_line(&app.title)
    )
}

const HELPERS: &str = r"// Copies the items into native memory; AzXxxVec_copyFromPtr clones them.
internal fun <V> azVec(copy: (Pointer?, Long) -> V, vararg items: Structure): V {
    val size = items[0].size()
    val mem = Memory(size.toLong() * items.size)
    items.forEachIndexed { i, item ->
        item.write()
        mem.write(i.toLong() * size, item.pointer.getByteArray(0, size), 0, size)
    }
    return copy(mem, items.size.toLong())
}

// The same for a Vec of C-like enum values.
internal fun <V> azVecInts(copy: (Pointer?, Long) -> V, vararg items: Int): V {
    val mem = Memory(4L * items.size)
    items.forEachIndexed { i, item -> mem.setInt(4L * i, item) }
    return copy(mem, items.size.toLong())
}

internal fun azStr(s: String): AzString.ByValue {
    val bytes = s.toByteArray(Charsets.UTF_8)
    val mem = Memory(maxOf(1, bytes.size).toLong())
    mem.write(0, bytes, 0, bytes.size)
    return AzulNativeStr.AzString_fromUtf8(mem, bytes.size.toLong())
}
";

fn item_fn(item: &Item) -> String {
    let mut out = String::new();
    for line in &item_comments(&Kotlin, item) {
        let _ = writeln!(out, "// {line}");
    }
    let name = item.name.lower_camel();
    let ty = if is_c_like_enum(&item.ty) {
        "Int".to_string()
    } else {
        format!("Az{}.ByValue", item.ty)
    };
    match item_doc(&Kotlin, item) {
        Ok(doc) => { let _ = write!(
            out,
            "fun {name}(): {ty} {{\n    return {}\n}}\n",
            render(&doc, "    ", 1)
        ); },
        Err(reason) => { let _ = write!(
            out,
            "// not expressible with the Kotlin bindings: {reason}\nfun {name}(): {ty}? = null\n"
        ); },
    }
    out
}

impl CodegenBackend for Kotlin {
    fn lang(&self) -> &'static str {
        "kotlin"
    }

    fn aliases(&self) -> &'static [&'static str] {
        &["kt"]
    }

    fn display_name(&self) -> &'static str {
        "Kotlin"
    }

    fn extension(&self) -> &'static str {
        "kt"
    }

    fn exports_dom(&self) -> bool {
        true
    }

    fn emit_module(&self, m: &Module) -> String {
        // The raw-layer helpers (and their imports) serve CSS values only; a
        // module without DOM keeps its exact layout.
        let css = !m.is_dom() || m.items.iter().any(|i| !is_dom_item(i));
        let mut out = String::from(
            "// Generated by azul-css codegen (Kotlin). Do not edit by hand.\npackage com.azul\n",
        );
        if css {
            out.push_str(
                "\nimport com.sun.jna.Memory\nimport com.sun.jna.Pointer\nimport \
                 com.sun.jna.Structure\n",
            );
        }
        for item in &m.items {
            out.push('\n');
            if is_dom_item(item) {
                out.push_str(&dom_item_fn(item));
            } else {
                out.push_str(&item_fn(item));
            }
        }
        if css {
            out.push('\n');
            out.push_str(HELPERS);
        }
        if let Some(lib) = &m.library {
            out.push('\n');
            for line in registration_note(lib, NO_REGISTRATION) {
                let _ = writeln!(out, "// {line}");
            }
        }
        out
    }

    fn emit_project_files(&self, m: &Module) -> Vec<GeneratedFile> {
        if m.app.is_some() {
            let mut build = gradle("azul-app");
            build.push_str(APP_JAR);
            return vec![
                GeneratedFile {
                    path: "build.gradle.kts".to_string(),
                    contents: build,
                },
                GeneratedFile {
                    path: "settings.gradle.kts".to_string(),
                    contents: settings("azul-app"),
                },
                GeneratedFile {
                    path: "src/main/kotlin/Ui.kt".to_string(),
                    contents: self.emit_module(m),
                },
                GeneratedFile {
                    path: "src/main/kotlin/Main.kt".to_string(),
                    contents: app_main(m),
                },
            ];
        }
        let mut main = String::from("package com.azul\n\nfun main() {\n");
        for item in &m.items {
            let name = item.name.lower_camel();
            let _ = write!(
                main,
                "    val {name}Value = {name}()\n    println(\"{name}: ${{{name}Value.len}} properties\")\n"
            );
        }
        main.push_str("}\n");
        vec![
            GeneratedFile {
                path: "build.gradle.kts".to_string(),
                contents: gradle("azul-styles"),
            },
            GeneratedFile {
                path: "settings.gradle.kts".to_string(),
                contents: settings("azul-styles"),
            },
            GeneratedFile {
                path: "src/main/kotlin/Styles.kt".to_string(),
                contents: self.emit_module(m),
            },
            GeneratedFile {
                path: "src/main/kotlin/Main.kt".to_string(),
                contents: main,
            },
        ]
    }
}

/// The Gradle build of a project named `name` (its jar is
/// `build/libs/<name>.jar`).
fn gradle(name: &str) -> String {
    GRADLE.replace("azul-styles", name)
}

/// The `settings.gradle.kts` of a project named `name`.
fn settings(name: &str) -> String {
    format!("rootProject.name = \"{name}\"\n")
}

/// Appended to an app's build: `java -jar` needs kotlin-stdlib and JNA
/// inside the jar and the main class in its manifest (the setup of
/// `lang_kotlin/gradle.rs`).
const APP_JAR: &str = r#"
// A runnable jar: kotlin-stdlib and JNA inside, the main class in the
// manifest. macOS: java -XstartOnFirstThread -Djna.library.path=.. -jar ..
tasks.jar {
    manifest {
        attributes["Main-Class"] = "com.azul.MainKt"
    }
    duplicatesStrategy = DuplicatesStrategy.EXCLUDE
    exclude("META-INF/*.SF", "META-INF/*.DSA", "META-INF/*.RSA")
    from(configurations.runtimeClasspath.get().map { if (it.isDirectory) it else zipTree(it) })
}
"#;

const GRADLE: &str = r#"// Copy target/codegen/kotlin/Azul.kt into src/main/kotlin/, then
//   gradle build && java -Djna.library.path=<dir of libazul> -jar build/libs/azul-styles.jar
plugins {
    kotlin("jvm") version "2.3.21"
    application
}

repositories {
    mavenCentral()
}

dependencies {
    implementation("net.java.dev.jna:jna:5.14.0")
}

application {
    mainClass.set("com.azul.MainKt")
}
"#;
