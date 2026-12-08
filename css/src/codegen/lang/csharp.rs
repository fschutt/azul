//! C# codegen backend targeting `Azul.cs` (namespace `Azul` for P/Invoke `NativeMethods.Az*`
//! bindings and `AzulUi` for DOM wrapper classes).
//!
//! Marshals `Vec`s with `AzulCodegen.Vec` (`copyFromPtr`), builds strings with `AzulCodegen.Str`,
//! and emits `App.Create` / `WindowCreateOptions.Create<AppData>` for standalone projects.

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::fmt::Write;

use crate::codegen::{
    doc::{render, Doc},
    ir::{
        snake_to_lower_camel, snake_to_upper_camel, EnumShape, Expr, Ident, Item, ItemParam,
        Module, Prim,
    },
    lang::{
        dom::{
            is_dom_item, one_line, optional_or_unit_limitation, registration_note,
            wrapper_struct_limitation, WrapperDom, WrapperDomSyntax,
        },
        escape_quoted, item_comments, item_doc, unicode_u4, variant_ctor_method, ConcatPart,
        ExprSyntax, MethodLayout,
    },
    lower_types::is_c_like_enum,
    CodegenBackend, GeneratedFile,
};

/// The C# printer.
#[derive(Debug, Copy, Clone, Default)]
pub struct CSharp;

static KEYWORDS: &[&str] = &[
    "abstract", "as", "base", "bool", "break", "byte", "case", "catch", "char", "checked",
    "class", "const", "continue", "decimal", "default", "delegate", "do", "double", "else",
    "enum", "event", "explicit", "extern", "false", "finally", "fixed", "float", "for",
    "foreach", "goto", "if", "implicit", "in", "int", "interface", "internal", "is", "lock",
    "long", "namespace", "new", "null", "object", "operator", "out", "override", "params",
    "private", "protected", "public", "readonly", "ref", "return", "sbyte", "sealed", "short",
    "sizeof", "stackalloc", "static", "string", "struct", "switch", "this", "throw", "true",
    "try", "typeof", "uint", "ulong", "unchecked", "unsafe", "ushort", "using", "virtual",
    "void", "volatile", "while",
];

fn field(name: &str) -> String {
    if KEYWORDS.contains(&name) {
        format!("@{name}")
    } else {
        name.to_string()
    }
}

/// The C# type name of an api.json type: C-like enums drop the `Az` prefix.
fn ty_name(ty: &str) -> String {
    if is_c_like_enum(ty) {
        ty.to_string()
    } else {
        format!("Az{ty}")
    }
}

impl ExprSyntax for CSharp {
    fn int(&self, value: i128, ty: Prim) -> String {
        match ty {
            Prim::Isize => format!("(nint){value}"),
            Prim::Usize => format!("(nuint){value}"),
            Prim::U64 => format!("{value}UL"),
            Prim::I64 => format!("{value}L"),
            _ => value.to_string(),
        }
    }

    fn float(&self, text: &str, ty: Prim) -> String {
        let (t, suffix) = if ty == Prim::F64 { ("double", "") } else { ("float", "f") };
        match text {
            "nan" => format!("{t}.NaN"),
            "inf" => format!("{t}.PositiveInfinity"),
            "-inf" => format!("{t}.NegativeInfinity"),
            _ => format!("{text}{suffix}"),
        }
    }

    fn boolean(&self, b: bool) -> String {
        b.to_string()
    }

    fn string(&self, s: &str) -> Doc {
        Doc::text(format!(
            "AzulCodegen.Str(\"{}\")",
            escape_quoted(s, &[], &unicode_u4)
        ))
    }

    fn call(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(
            format!("NativeMethods.Az{class}_{}", snake_to_lower_camel(method)),
            args,
            broken,
        )
    }

    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, broken: bool) -> Doc {
        match shape {
            EnumShape::CLike => Doc::text(format!("{ty}.{variant}")),
            EnumShape::Tagged => Doc::call(
                format!("NativeMethods.Az{ty}_{}", variant_ctor_method(variant)),
                args,
                broken,
            ),
            EnumShape::TaggedShadowed | EnumShape::Generic { .. } => {
                let mut inner = vec![Doc::text(format!("tag = Az{ty}_Tag.{variant}"))];
                if let Some(payload) = args.into_iter().next() {
                    inner.push(Doc::cat(vec![Doc::text("payload = "), payload]));
                }
                Doc::cat(vec![
                    Doc::text(format!("new Az{ty} ")),
                    Doc::list(
                        "{",
                        vec![Doc::cat(vec![
                            Doc::text(format!("{variant} = new Az{ty}Variant_{variant} ")),
                            Doc::list("{", inner, ", ", "}", true, broken, false),
                        ])],
                        ", ",
                        "}",
                        true,
                        broken,
                        false,
                    ),
                ])
            }
        }
    }

    fn strukt(&self, ty: &str, fields: Vec<(String, Doc)>, broken: bool) -> Doc {
        let fields = fields
            .into_iter()
            .map(|(k, v)| Doc::cat(vec![Doc::text(format!("{} = ", field(&k))), v]))
            .collect();
        Doc::cat(vec![
            Doc::text(format!("new Az{ty} ")),
            Doc::list("{", fields, ", ", "}", true, broken, true),
        ])
    }

    fn vec(&self, ty: &str, elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        if items.is_empty() {
            return Doc::text(format!("NativeMethods.Az{ty}_create()"));
        }
        let mut args = vec![Doc::text(format!("NativeMethods.Az{ty}_copyFromPtr"))];
        args.extend(items);
        Doc::call(
            format!("AzulCodegen.Vec<{}, Az{ty}>", ty_name(elem)),
            args,
            broken,
        )
    }

    fn unsupported(&self, _what: &str) -> Doc {
        Doc::text("default")
    }
}

/// A parameter's C# name (a keyword gets `@`, like the bindings'
/// `WithClass(string @class)`).
fn cs_param(name: &Ident) -> String {
    field(&name.lower_camel())
}

/// A C# `string` literal.
fn cs_str(s: &str) -> String {
    format!("\"{}\"", escape_quoted(s, &[], &unicode_u4))
}

/// The DOM through the wrapper classes (`Dom`, `SmallAriaInfo`).
#[derive(Debug, Copy, Clone, Default)]
struct CSharpDom;

impl WrapperDomSyntax for CSharpDom {
    fn base(&self) -> &dyn ExprSyntax {
        &CSharp
    }

    fn native_string(&self, s: &str) -> Doc {
        Doc::text(cs_str(s))
    }

    fn factory(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(format!("{class}.{}", snake_to_upper_camel(method)), args, broken)
    }

    fn method(&self, recv: Doc, _class: &str, method: &str, args: Vec<Doc>, layout: MethodLayout) -> Doc {
        Doc::chained(
            recv,
            Doc::call(format!(".{}", snake_to_upper_camel(method)), args, layout.args_tall),
        )
    }

    /// A C# `enum` member (`ButtonType.Primary`), or an optional: the value, or `null`.
    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, _broken: bool) -> Doc {
        match (shape, variant) {
            (EnumShape::CLike, _) => Doc::text(format!("{ty}.{variant}")),
            (_, "Some") => args.into_iter().next().unwrap_or_else(|| Doc::text("null")),
            _ => Doc::text("null"),
        }
    }

    /// `StringVec.FromList("a", "b")`, the constructor every Vec class has.
    fn list(&self, ty: &str, _elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        if items.is_empty() {
            return Doc::text(format!("{ty}.Create()"));
        }
        Doc::call(format!("{ty}.FromList"), items, broken)
    }

    fn limitation(&self, e: &Expr) -> Option<String> {
        optional_or_unit_limitation(e).or_else(|| wrapper_struct_limitation(e))
    }

    fn param(&self, name: &Ident) -> Doc {
        Doc::text(cs_param(name))
    }

    fn concat(&self, parts: &[ConcatPart<'_>]) -> Doc {
        Doc::text(
            parts
                .iter()
                .map(|p| match p {
                    ConcatPart::Lit(s) => cs_str(s),
                    ConcatPart::Param(i) => cs_param(i),
                })
                .collect::<Vec<_>>()
                .join(" + "),
        )
    }

    fn item_call_limitation(&self) -> Option<&'static str> {
        None
    }

    /// `RenderCard("Hi", title)`: another static method of the same class
    /// (named like `dom_item_method` names it).
    fn item_call(&self, item: &Ident, _params: &[Ident], args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(item.upper_camel(), args, broken)
    }
}

/// A parameter's default as a C# constant (a string literal), if it has one.
fn cs_default(p: &ItemParam) -> Option<String> {
    match &p.default {
        Some(Expr::Str(s)) => Some(cs_str(s)),
        _ => None,
    }
}

/// A DOM item: a static method taking its parameters as `string`s; the
/// trailing ones with a default are optional (C# puts every optional
/// parameter after the required ones).
fn dom_item_method(item: &Item) -> String {
    let syntax = WrapperDom(CSharpDom);
    let mut out = String::new();
    for line in &item_comments(&syntax, item) {
        let _ = writeln!(out, "        // {line}");
    }
    let name = item.name.upper_camel();
    let first_optional = item
        .params
        .iter()
        .rposition(|p| cs_default(p).is_none())
        .map_or(0, |i| i + 1);
    let params = item
        .params
        .iter()
        .enumerate()
        .map(|(i, p)| match cs_default(p) {
            Some(d) if i >= first_optional => format!("string {} = {d}", cs_param(&p.name)),
            _ => format!("string {}", cs_param(&p.name)),
        })
        .collect::<Vec<_>>()
        .join(", ");
    match item_doc(&syntax, item) {
        Ok(doc) => { let _ = write!(
            out,
            "        public static Dom {name}({params})\n        {{\n            return {};\n        \
             }}\n",
            render(&doc, "    ", 3)
        ); },
        Err(reason) => { let _ = write!(
            out,
            "        // not expressible with the C# bindings: {reason}\n        public static Dom \
             {name}({params}) => null;\n"
        ); },
    }
    out
}

/// Why the C# bindings cannot register a component library.
const NO_REGISTRATION: &str = "the C# bindings build neither: ComponentDef and ComponentLibrary \
                               have no public factory, and HostInvoker has no ComponentRenderFn \
                               kind (AzComponentDef.render_fn is a bare IntPtr for a native \
                               function that returns an AzResultStyledDomRenderDomError by value)";

/// The namespace and class a module's methods live in.
fn module_names(m: &Module) -> (&'static str, &'static str) {
    if m.is_dom() {
        ("AzulUi", "Ui")
    } else {
        ("AzulStyles", "Styles")
    }
}

/// The app's `Program.cs` around a DOM module (`m.app`). The wrapper layer
/// sets no window title (it is a raw `window_state` field).
fn app_main(m: &Module) -> String {
    let Some(app) = &m.app else {
        return String::new();
    };
    let (ns, class) = module_names(m);
    let root = format!("{ns}.{class}.{}()", app.root.upper_camel());
    let body = if app.is_body {
        root
    } else {
        format!("Dom.CreateBody().WithChild({root})")
    };
    format!(
        "// {} - generated by AzBuilder (azul-css codegen, C#).\n// Copy Azul.cs (target/codegen) \
         and the azul library next to this file.\nusing Azul;\n\n// The app's data: the layout \
         callback gets it back.\npublic sealed class AppData\n{{\n}}\n\npublic static class \
         Program\n{{\n    private static Dom Layout(AppData data, LayoutCallbackInfo info)\n    \
         {{\n        return {body};\n    }}\n\n    public static int Main(string[] args)\n    {{\n        \
         using var app = App.Create(new AppData(), AppConfig.Create());\n        \
         app.Run(WindowCreateOptions.Create<AppData>(Layout));\n        return 0;\n    }}\n}}\n",
        one_line(&app.title)
    )
}

/// The marshalling helpers every generated file carries.
const HELPERS: &str = r"    internal static class AzulCodegen
    {
        // Copies the items into native memory and lets the C API build the Vec
        // (AzXxxVec_copyFromPtr clones them).
        internal static TVec Vec<T, TVec>(Func<IntPtr, UIntPtr, TVec> copy, params T[] items) where T : struct
        {
            if (typeof(T).IsEnum)
            {
                var raw = new uint[items.Length];
                for (int i = 0; i < items.Length; i++) raw[i] = Convert.ToUInt32(items[i]);
                var handle = GCHandle.Alloc(raw, GCHandleType.Pinned);
                try { return copy(handle.AddrOfPinnedObject(), (UIntPtr)items.Length); }
                finally { handle.Free(); }
            }
            int size = Marshal.SizeOf<T>();
            IntPtr buf = Marshal.AllocHGlobal(Math.Max(1, size * items.Length));
            try
            {
                for (int i = 0; i < items.Length; i++) Marshal.StructureToPtr(items[i], buf + i * size, false);
                return copy(buf, (UIntPtr)items.Length);
            }
            finally { Marshal.FreeHGlobal(buf); }
        }

        internal static AzString Str(string s)
        {
            byte[] bytes = Encoding.UTF8.GetBytes(s);
            IntPtr buf = Marshal.AllocHGlobal(Math.Max(1, bytes.Length));
            try
            {
                Marshal.Copy(bytes, 0, buf, bytes.Length);
                return NativeMethods.AzString_fromUtf8(buf, (UIntPtr)bytes.Length);
            }
            finally { Marshal.FreeHGlobal(buf); }
        }
    }
";

fn item_method(item: &Item) -> String {
    let mut out = String::new();
    for line in &item_comments(&CSharp, item) {
        let _ = writeln!(out, "        // {line}");
    }
    let name = item.name.upper_camel();
    let ty = ty_name(&item.ty);
    match item_doc(&CSharp, item) {
        Ok(doc) => { let _ = write!(
            out,
            "        public static {ty} {name}()\n        {{\n            return {};\n        }}\n",
            render(&doc, "    ", 3)
        ); },
        Err(reason) => { let _ = write!(
            out,
            "        // not expressible with the C# bindings: {reason}\n        public static {ty} \
             {name}() => default;\n"
        ); },
    }
    out
}

impl CodegenBackend for CSharp {
    fn lang(&self) -> &'static str {
        "csharp"
    }

    fn aliases(&self) -> &'static [&'static str] {
        &["c#", "cs", "dotnet"]
    }

    fn display_name(&self) -> &'static str {
        "C#"
    }

    fn extension(&self) -> &'static str {
        "cs"
    }

    fn exports_dom(&self) -> bool {
        true
    }

    fn emit_module(&self, m: &Module) -> String {
        // The raw-layer helpers (and their usings) serve CSS values only; a
        // module without DOM keeps its exact layout.
        let css = !m.is_dom() || m.items.iter().any(|i| !is_dom_item(i));
        let (ns, class) = module_names(m);
        let mut out = String::from("// Generated by azul-css codegen (C#). Do not edit by hand.\n");
        if css {
            out.push_str("using System;\nusing System.Runtime.InteropServices;\nusing System.Text;\n");
        }
        let _ = write!(
            out,
            "using Azul;\n\nnamespace {ns}\n{{\n    public static class {class}\n    {{\n"
        );
        for (i, item) in m.items.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            if is_dom_item(item) {
                out.push_str(&dom_item_method(item));
            } else {
                out.push_str(&item_method(item));
            }
        }
        out.push_str("    }\n");
        if css {
            out.push('\n');
            out.push_str(HELPERS);
        }
        out.push_str("}\n");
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
            return vec![
                GeneratedFile {
                    path: "AzulApp.csproj".to_string(),
                    contents: CSPROJ.to_string(),
                },
                GeneratedFile {
                    path: "Ui.cs".to_string(),
                    contents: self.emit_module(m),
                },
                GeneratedFile {
                    path: "Program.cs".to_string(),
                    contents: app_main(m),
                },
            ];
        }
        let mut main = String::from(
            "// Copy Azul.cs (target/codegen) and the azul library next to this file.\nusing \
             System;\n\nclass Program\n{\n    static void Main()\n    {\n",
        );
        for item in &m.items {
            let name = item.name.upper_camel();
            if item.ty.ends_with("Vec") {
                let _ = write!(
                    main,
                    "        var {0} = AzulStyles.Styles.{1}();\n        Console.WriteLine(\"{1}: \" + \
                     {0}.len + \" properties\");\n",
                    item.name.lower_camel(),
                    name
                );
            } else {
                let _ = write!(
                    main,
                    "        AzulStyles.Styles.{name}();\n        Console.WriteLine(\"{name}: \
                     built\");\n"
                );
            }
        }
        main.push_str("    }\n}\n");
        vec![
            GeneratedFile {
                path: "AzulStyles.csproj".to_string(),
                contents: CSPROJ.to_string(),
            },
            GeneratedFile {
                path: "Styles.cs".to_string(),
                contents: self.emit_module(m),
            },
            GeneratedFile {
                path: "Program.cs".to_string(),
                contents: main,
            },
        ]
    }
}

/// The project file of the CSS project and of an app (the project is named
/// after the file).
const CSPROJ: &str = r#"<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <OutputType>Exe</OutputType>
    <TargetFramework>net8.0</TargetFramework>
    <RollForward>Major</RollForward>
    <Nullable>enable</Nullable>
    <AllowUnsafeBlocks>true</AllowUnsafeBlocks>
  </PropertyGroup>
</Project>
"#;
