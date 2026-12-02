//! PowerShell code generator for `Azul.psd1` / `Azul.psm1` (`doc/src/codegen/v2/lang_powershell`).
//!
//! Targets the C# bindings (`lang_csharp`) compiled via `Add-Type`, emitting
//! `[Azul.NativeMethods]::Az*` calls, hashtable struct/union casts, `New-CssVec`/`New-CssString`
//! marshalling, and `LayoutCallbackInvokerDelegate` registration.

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
        snake_to_lower_camel, ComponentSpec, EnumShape, Expr, Ident, Item, LibrarySpec, Module,
        Prim,
    },
    lang::{
        dom::{one_line, unused_params},
        expr_doc, item_comments, item_doc, module_any, variant_ctor_method, ConcatPart,
        ExprSyntax, MethodLayout,
    },
    lower_types::is_c_like_enum,
    CodegenBackend, GeneratedFile,
};

/// A parameter's `PowerShell` variable (`$Title`).
fn ps_param(name: &Ident) -> String {
    format!("${}", name.upper_camel())
}

/// The `PowerShell` printer.
#[derive(Debug, Copy, Clone, Default)]
pub struct PowerShell;

/// The .NET type of an api.json type: C-like enums drop the `Az` prefix.
fn ty_name(ty: &str) -> String {
    if is_c_like_enum(ty) {
        format!("Azul.{ty}")
    } else {
        format!("Azul.Az{ty}")
    }
}

/// A single-quoted `PowerShell` string (`'` doubled); every other
/// non-printable or non-ASCII character is joined in as `[char]n`.
fn ps_string(s: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut run = String::new();
    for c in s.chars() {
        if (' '..='~').contains(&c) {
            if c == '\'' {
                run.push_str("''");
            } else {
                run.push(c);
            }
        } else {
            if !run.is_empty() || parts.is_empty() {
                parts.push(format!("'{run}'"));
                run.clear();
            }
            parts.push(format!("[char]{}", u32::from(c)));
        }
    }
    if !run.is_empty() || parts.is_empty() {
        parts.push(format!("'{run}'"));
    }
    if parts.len() == 1 {
        parts.remove(0)
    } else {
        format!("({})", parts.join(" + "))
    }
}

/// `[Type]@{ k = v; .. }`.
fn hashtable(ty: &str, fields: Vec<Doc>, broken: bool) -> Doc {
    Doc::cat(vec![
        Doc::text(format!("[{ty}]")),
        Doc::list("@{", fields, "; ", "}", true, broken, false),
    ])
}

impl ExprSyntax for PowerShell {
    fn int(&self, value: i128, ty: Prim) -> String {
        match ty {
            Prim::U8 => format!("[byte]{value}"),
            Prim::I8 => format!("[sbyte]{value}"),
            Prim::U16 => format!("[uint16]{value}"),
            Prim::I16 => format!("[int16]{value}"),
            Prim::U32 => format!("[uint32]{value}"),
            Prim::U64 => format!("[uint64]{value}"),
            Prim::I64 => format!("[int64]{value}"),
            Prim::Isize => format!("[IntPtr]{value}"),
            Prim::Usize => format!("[UIntPtr][uint64]{value}"),
            _ => value.to_string(),
        }
    }

    fn float(&self, text: &str, ty: Prim) -> String {
        let t = if ty == Prim::F64 { "double" } else { "float" };
        match text {
            "nan" => format!("[{t}]::NaN"),
            "inf" => format!("[{t}]::PositiveInfinity"),
            "-inf" => format!("[{t}]::NegativeInfinity"),
            _ if ty == Prim::F64 => text.to_string(),
            _ => format!("[float]{text}"),
        }
    }

    fn boolean(&self, b: bool) -> String {
        String::from(if b { "$true" } else { "$false" })
    }

    fn string(&self, s: &str) -> Doc {
        Doc::text(format!("(New-CssString {})", ps_string(s)))
    }

    fn call(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(
            format!("[Azul.NativeMethods]::Az{class}_{}", snake_to_lower_camel(method)),
            args,
            broken,
        )
    }

    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, broken: bool) -> Doc {
        match shape {
            EnumShape::CLike => Doc::text(format!("[{}]::{variant}", ty_name(ty))),
            EnumShape::Tagged => Doc::call(
                format!("[Azul.NativeMethods]::Az{ty}_{}", variant_ctor_method(variant)),
                args,
                broken,
            ),
            EnumShape::TaggedShadowed | EnumShape::Generic { .. } => {
                let mut inner = vec![Doc::text(format!("tag = [Azul.Az{ty}_Tag]::{variant}"))];
                if let Some(payload) = args.into_iter().next() {
                    inner.push(Doc::cat(vec![Doc::text("payload = "), payload]));
                }
                hashtable(
                    &format!("Azul.Az{ty}"),
                    vec![Doc::cat(vec![
                        Doc::text(format!("{variant} = ")),
                        hashtable(&format!("Azul.Az{ty}Variant_{variant}"), inner, broken),
                    ])],
                    broken,
                )
            }
        }
    }

    fn strukt(&self, ty: &str, fields: Vec<(String, Doc)>, broken: bool) -> Doc {
        let fields = fields
            .into_iter()
            .map(|(k, v)| Doc::cat(vec![Doc::text(format!("{k} = ")), v]))
            .collect();
        hashtable(&format!("Azul.Az{ty}"), fields, broken)
    }

    fn vec(&self, ty: &str, elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        if items.is_empty() {
            return Doc::text(format!("[Azul.NativeMethods]::Az{ty}_create()"));
        }
        Doc::cat(vec![
            Doc::text(format!(
                "(New-CssVec 'Az{ty}_copyFromPtr' ([{}]) ",
                ty_name(elem)
            )),
            Doc::list("@(", items, ", ", ")", false, broken, false),
            Doc::text(")"),
        ])
    }

    fn unsupported(&self, what: &str) -> Doc {
        Doc::text(format!("$(throw {})", ps_string(&format!("not expressible: {what}"))))
    }

    fn dom_limitation(&self) -> Option<&'static str> {
        None
    }

    /// `[Azul.NativeMethods]::AzDom_withChild(recv, child)`: the C function
    /// takes `self` first; a chain nests.
    fn method(&self, recv: Doc, class: &str, method: &str, args: Vec<Doc>, layout: MethodLayout) -> Doc {
        let mut all = vec![recv];
        all.extend(args);
        Doc::call(
            format!("[Azul.NativeMethods]::Az{class}_{}", snake_to_lower_camel(method)),
            all,
            layout.node_tall,
        )
    }

    fn param(&self, name: &Ident) -> Doc {
        Doc::text(format!("(New-CssString {})", ps_param(name)))
    }

    /// `(New-CssString ('by ' + $Author))`.
    fn concat(&self, parts: &[ConcatPart<'_>]) -> Doc {
        Doc::text(format!("(New-CssString {})", ps_joined(parts)))
    }

    fn item_call_limitation(&self) -> Option<&'static str> {
        None
    }

    /// Formats a parenthesized PowerShell command invocation `(Get-RenderCard 'Hi' $Title)`.
    ///
    /// Positional arguments stay on one line so command syntax is not split across lines.
    fn item_call(&self, item: &Ident, _params: &[Ident], args: Vec<Doc>, _broken: bool) -> Doc {
        let name = fn_name_of(item);
        if args.is_empty() {
            return Doc::text(format!("({name})"));
        }
        Doc::list(&format!("({name} "), args, " ", ")", false, false, false)
    }

    /// A `PowerShell` string as a command argument: a literal, a parameter
    /// passed on, or `('by ' + $Author)`.
    fn native_string(&self, parts: &[ConcatPart<'_>]) -> Doc {
        match parts {
            [] => Doc::text(ps_string("")),
            [ConcatPart::Lit(s)] => Doc::text(ps_string(s)),
            [ConcatPart::Param(p)] => Doc::text(ps_param(p)),
            _ => Doc::text(ps_joined(parts)),
        }
    }
}

/// `('by ' + $Author)`: a string joined from `parts`, parenthesized.
fn ps_joined(parts: &[ConcatPart<'_>]) -> String {
    let parts: Vec<String> = parts
        .iter()
        .map(|p| match p {
            ConcatPart::Lit(s) => ps_string(s),
            ConcatPart::Param(i) => ps_param(i),
        })
        .collect();
    format!("({})", parts.join(" + "))
}

/// Formats the `param(...)` block and `$null = $X` suppressions for unused parameters, or
/// an empty string if the item has no parameters.
fn param_block(item: &Item) -> String {
    if item.params.is_empty() {
        return String::new();
    }
    let params: Vec<String> = item
        .params
        .iter()
        .map(|p| {
            let ty = if p.ty == "String" {
                "string".to_string()
            } else {
                ty_name(&p.ty)
            };
            match &p.default {
                Some(Expr::Str(d)) if p.ty == "String" => {
                    format!("[{ty}]{} = {}", ps_param(&p.name), ps_string(d))
                }
                Some(d) => format!("[{ty}]{} = {}", ps_param(&p.name), expr_doc(&PowerShell, d).flat()),
                None => format!("[{ty}]{}", ps_param(&p.name)),
            }
        })
        .collect();
    let mut out = format!("    param({})
", params.join(", "));
    for p in unused_params(item) {
        let _ = writeln!(out, "    $null = {}", ps_param(&p.name));
    }
    out
}

const HELPERS: &str = r"# Copies the items into native memory and lets the C API build the Vec
# (Az<Vec>_copyFromPtr clones them).
function New-CssVec([string]$Copy, [type]$Type, [object[]]$Items) {
    $n = [UIntPtr][uint64]$Items.Count
    if ($Type.IsEnum) {
        [uint32[]]$raw = @($Items | ForEach-Object { [uint32]$_ })
        $handle = [System.Runtime.InteropServices.GCHandle]::Alloc($raw, 'Pinned')
        try { return [Azul.NativeMethods]::$Copy($handle.AddrOfPinnedObject(), $n) }
        finally { $handle.Free() }
    }
    $size = [System.Runtime.InteropServices.Marshal]::SizeOf([type]$Type)
    $buf = [System.Runtime.InteropServices.Marshal]::AllocHGlobal([Math]::Max(1, $size * $Items.Count))
    try {
        for ($i = 0; $i -lt $Items.Count; $i++) {
            [System.Runtime.InteropServices.Marshal]::StructureToPtr($Items[$i], [IntPtr]($buf.ToInt64() + $i * $size), $false)
        }
        return [Azul.NativeMethods]::$Copy($buf, $n)
    }
    finally { [System.Runtime.InteropServices.Marshal]::FreeHGlobal($buf) }
}
";

const NEW_CSS_STRING: &str = r"# An AzString holding the UTF-8 bytes of $S.
function New-CssString([string]$S) {
    $bytes = [System.Text.Encoding]::UTF8.GetBytes($S)
    $buf = [System.Runtime.InteropServices.Marshal]::AllocHGlobal([Math]::Max(1, $bytes.Length))
    try {
        [System.Runtime.InteropServices.Marshal]::Copy($bytes, 0, $buf, $bytes.Length)
        return [Azul.NativeMethods]::AzString_fromUtf8($buf, [UIntPtr][uint64]$bytes.Length)
    }
    finally { [System.Runtime.InteropServices.Marshal]::FreeHGlobal($buf) }
}
";

fn fn_name(item: &Item) -> String {
    fn_name_of(&item.name)
}

/// Emits the app entry point for `m.app`, registering a `LayoutCallbackInvokerDelegate`
/// script block that writes the root DOM node (wrapped in `body` when `is_body` is false).
// `{value}` is a placeholder of the main-file text, filled by `str::replace`: not a format string.
#[allow(clippy::literal_string_with_formatting_args)]
fn ps_app_main(m: &Module) -> String {
    let Some(app) = &m.app else {
        return String::new();
    };
    let root = format!("({})", fn_name_of(&app.root));
    let value = if app.is_body {
        root
    } else {
        format!(
            "[Azul.NativeMethods]::AzDom_withChild([Azul.NativeMethods]::AzDom_createBody(), {root})"
        )
    };
    PS_APP_MAIN
        .replace("{value}", &value)
        .replace("{title_str}", &ps_string(&app.title))
        .replace("{title}", &one_line(&app.title))
}

/// [`fn_name`] of the item named `name`.
fn fn_name_of(name: &Ident) -> String {
    format!("Get-{}", name.upper_camel())
}

/// [`ps_app_main`]'s text (`{title}`, `{value}`, `{title_str}` are replaced).
const PS_APP_MAIN: &str = r"# {title} - generated by AzBuilder (azul-css codegen, PowerShell).
# Copy target/codegen/Azul.psd1 + Azul.psm1 and libazul here, then: pwsh ./main.ps1
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
Import-Module (Join-Path $PSScriptRoot 'Azul.psd1') -Force
Set-AzulLibraryPath -Path $PSScriptRoot
. (Join-Path $PSScriptRoot 'ui.ps1')

# The layout callback: writes the root item into the engine's return slot.
$script:Layout = [Azul.HostInvoker+LayoutCallbackInvokerDelegate]{
    param([uint64]$Id, [IntPtr]$DataPtr, [IntPtr]$InfoPtr, [IntPtr]$OutPtr)
    [System.Runtime.InteropServices.Marshal]::StructureToPtr({value}, $OutPtr, $false)
}

$wco = [Azul.NativeMethods]::AzWindowCreateOptions_createDefault()
$ws = $wco.window_state
$ws.layout_callback = [Azul.HostInvoker]::RegisterLayoutCallback($script:Layout)
$ws.title = (New-CssString {title_str})
$wco.window_state = $ws

$app = [Azul.NativeMethods]::AzApp_create([Azul.HostInvoker]::RefanyCreate([PSCustomObject]@{}), [Azul.NativeMethods]::AzAppConfig_create())
$appPtr = [System.Runtime.InteropServices.Marshal]::AllocHGlobal([System.Runtime.InteropServices.Marshal]::SizeOf([type][Azul.AzApp]))
[System.Runtime.InteropServices.Marshal]::StructureToPtr($app, $appPtr, $false)
[Azul.NativeMethods]::AzApp_run($appPtr, $wco)
";

/// What the registration calls (only when a component takes parameters).
const REGISTRATION_HELPERS: &str = r"# The .NET string of an AzString.
function ConvertFrom-CssString([Azul.AzString]$S) {
    $n = [int]$S.vec.len.ToUInt64()
    if ($n -eq 0) { return '' }
    $bytes = New-Object byte[] $n
    [System.Runtime.InteropServices.Marshal]::Copy($S.vec.ptr, $bytes, 0, $n)
    return [System.Text.Encoding]::UTF8.GetString($bytes)
}

# The String value of the data-model field $Name (the model at $Model), or $Fallback.
function Get-ModelString([IntPtr]$Model, [string]$Name, [string]$Fallback) {
    $m = [System.Runtime.InteropServices.Marshal]::PtrToStructure($Model, [type][Azul.AzComponentDataModel])
    foreach ($f in $m.fields.ToArray()) {
        if ((ConvertFrom-CssString $f.name) -ne $Name) { continue }
        $some = $f.default_value.Some
        if ($some.tag -eq [Azul.AzOptionComponentDefaultValue_Tag]::Some -and
            $some.payload.String.tag -eq [Azul.AzComponentDefaultValue_Tag]::String) {
            return (ConvertFrom-CssString $some.payload.String.payload)
        }
    }
    return $Fallback
}

# A String field of a component's data model.
function New-StringField([string]$Name, [string]$Value, [string]$Description) {
    return [Azul.AzComponentDataField]@{
        name = (New-CssString $Name)
        field_type = [Azul.NativeMethods]::AzComponentFieldType_string()
        default_value = [Azul.NativeMethods]::AzOptionComponentDefaultValue_some([Azul.NativeMethods]::AzComponentDefaultValue_string((New-CssString $Value)))
        required = $false
        description = (New-CssString $Description)
    }
}
";

/// One component of the library: what is written for it, and the call that makes its
/// `ComponentDef`.
fn ps_component(s: &mut String, lib: &LibrarySpec, c: &ComponentSpec, item: &Item) -> String {
    let az = |s: &str| format!("(New-CssString {})", ps_string(s));
    let item_fn = fn_name(item);
    let cu = Ident::from_text(&c.name).upper_camel();
    let defaults: Vec<String> = item.params.iter().map(|p| ps_string(p.default_text())).collect();
    let default_call = if defaults.is_empty() {
        item_fn.clone()
    } else {
        format!("{item_fn} {}", defaults.join(" "))
    };
    let _ = write!(
        s,
        "\n# `{}:{}` with its default arguments.\nfunction {item_fn}Default {{\n    return \
         ({default_call})\n}}\n",
        one_line(&lib.name),
        one_line(&c.name)
    );
    let args: Vec<String> = item
        .params
        .iter()
        .map(|p| {
            format!(
                "(Get-ModelString $Model {} {})",
                ps_string(&p.name.snake()),
                ps_string(p.default_text())
            )
        })
        .collect();
    let render_call = if args.is_empty() {
        item_fn.clone()
    } else {
        format!("{item_fn} {}", args.join(" "))
    };
    let _ = write!(
        s,
        "\n$script:{cu}RenderFn = [Azul.AzComponentRenderFn]{{\n    param([IntPtr]$Def, \
         [IntPtr]$Model, [IntPtr]$Map)\n    $dom = {render_call}\n    return \
         [Azul.NativeMethods]::AzResultStyledDomRenderDomError_ok([Azul.NativeMethods]::\
         AzStyledDom_createFromDom($dom))\n}}\n"
    );
    let fields = if item.params.is_empty() {
        "[Azul.NativeMethods]::AzComponentDataFieldVec_create()".to_string()
    } else {
        let items: Vec<String> = item
            .params
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let desc = c.field_descriptions.get(i).map_or("", String::as_str);
                format!(
                    "        (New-StringField {} {} {})",
                    ps_string(&p.name.snake()),
                    ps_string(p.default_text()),
                    ps_string(desc)
                )
            })
            .collect();
        format!(
            "(New-CssVec 'AzComponentDataFieldVec_copyFromPtr' ([Azul.AzComponentDataField]) \
             @(\n{}\n    ))",
            items.join(",\n")
        )
    };
    let _ = write!(
        s,
        "\nfunction Get-{cu}Def {{\n    $fields = {fields}\n    return \
         [Azul.AzComponentDef]@{{\n        id = [Azul.NativeMethods]::AzComponentId_create({}, \
         {})\n        display_name = {}\n        description = {}\n        # The CSS is \
         applied per node by {item_fn}.\n        css = {}\n        source = \
         [Azul.ComponentSource]::UserDefined\n        data_model = [Azul.AzComponentDataModel]@{{ \
         name = {}; description = {}; fields = $fields }}\n        render_fn = \
         [System.Runtime.InteropServices.Marshal]::GetFunctionPointerForDelegate($script:\
         {cu}RenderFn)\n        codegen = \
         [Azul.NativeMethods]::AzComponentCodegen_renderFunction()\n        render_fn_source = \
         [Azul.NativeMethods]::AzOptionString_none()\n    }}\n}}\n",
        az(&lib.name),
        az(&c.name),
        az(&c.display_name),
        az(&c.description),
        az(""),
        az(&c.data_model),
        az(&c.data_model_description),
    );
    format!("(Get-{cu}Def)")
}

/// Emits component-library registration for `m.library`: default-arguments wrapper, retained
/// C# render delegate script block, `ComponentDef`, and `Add-<Library>Library`
/// (`AzAppConfig_addComponentLibraryStruct`), skipping items absent from `m`.
fn ps_registration(m: &Module, lib: &LibrarySpec) -> String {
    let lu = Ident::from_text(&lib.name).upper_camel();
    let az = |s: &str| format!("(New-CssString {})", ps_string(s));
    let components: Vec<(&ComponentSpec, &Item)> = lib
        .components
        .iter()
        .filter_map(|c| m.item(&c.item).map(|i| (c, i)))
        .collect();
    let mut s = String::from("\n# -- registration --\n");
    if components.iter().any(|(_, i)| !i.params.is_empty()) {
        s.push('\n');
        s.push_str(REGISTRATION_HELPERS);
    }
    let mut defs: Vec<String> = Vec::new();
    for (c, item) in &components {
        defs.push(ps_component(&mut s, lib, c, item));
    }
    let components = if defs.is_empty() {
        "[Azul.NativeMethods]::AzComponentDefVec_create()".to_string()
    } else {
        format!(
            "(New-CssVec 'AzComponentDefVec_copyFromPtr' ([Azul.AzComponentDef]) @({}))",
            defs.join(", ")
        )
    };
    let _ = write!(
        s,
        "\n# The component library `{}` (the function libazul calls once).\n\
         $script:{lu}Library = [Azul.AzRegisterComponentLibraryFnType]{{\n    return \
         [Azul.AzComponentLibrary]@{{\n        name = {}\n        version = {}\n        \
         description = {}\n        components = {components}\n        exportable = $true\n        \
         modifiable = $false\n        data_models = \
         [Azul.NativeMethods]::AzComponentDataModelVec_create()\n        enum_models = \
         [Azul.NativeMethods]::AzComponentEnumModelVec_create()\n    }}\n}}\n\n# Registers the \
         library on the app config at $Config (an IntPtr to an AzAppConfig).\nfunction \
         Add-{lu}Library([IntPtr]$Config) {{\n    $fn = [Azul.AzRegisterComponentLibraryFn]@{{\n        \
         cb = [System.Runtime.InteropServices.Marshal]::GetFunctionPointerForDelegate($script:\
         {lu}Library)\n        ctx = [Azul.NativeMethods]::AzOptionRefAny_none()\n    }}\n    \
         [Azul.NativeMethods]::AzAppConfig_addComponentLibraryStruct($Config, {}, $fn)\n}}\n",
        one_line(&lib.name),
        az(&lib.name),
        az(&lib.version),
        az("Exported from AzBuilder"),
        az(&lib.name),
    );
    s
}

fn item_fn(item: &Item) -> (bool, String) {
    let mut out = String::new();
    for line in &item_comments(&PowerShell, item) {
        let _ = writeln!(out, "# {line}");
    }
    let name = fn_name(item);
    match item_doc(&PowerShell, item) {
        Ok(doc) => {
            let _ = write!(
                out,
                "function {name} {{\n{}    return {}\n}}\n",
                param_block(item),
                render(&doc, "    ", 1)
            );
            (true, out)
        }
        Err(reason) => {
            let _ = writeln!(
                out,
                "# {name}: not expressible with the PowerShell bindings: {reason}"
            );
            (false, out)
        }
    }
}

impl CodegenBackend for PowerShell {
    fn lang(&self) -> &'static str {
        "powershell"
    }

    fn aliases(&self) -> &'static [&'static str] {
        &["pwsh", "ps1"]
    }

    fn display_name(&self) -> &'static str {
        "PowerShell"
    }

    fn extension(&self) -> &'static str {
        "ps1"
    }

    fn emit_module(&self, m: &Module) -> String {
        let mut out = String::from(
            "# Generated by azul-css codegen (PowerShell). Do not edit by hand.\n# Dot-source \
             after Import-Module Azul.psd1: . ./styles.ps1\n",
        );
        let registration = m.library.is_some();
        if registration || module_any(m, &|e| matches!(e, Expr::Vec { .. })) {
            out.push('\n');
            out.push_str(HELPERS);
        }
        if registration
            || m.app.is_some()
            || module_any(m, &|e| matches!(e, Expr::Str(_) | Expr::Param(_) | Expr::Concat(_)))
        {
            out.push('\n');
            out.push_str(NEW_CSS_STRING);
        }
        for item in &m.items {
            out.push('\n');
            out.push_str(&item_fn(item).1);
        }
        if let Some(lib) = &m.library {
            out.push_str(&ps_registration(m, lib));
        }
        out
    }

    fn exports_dom(&self) -> bool {
        true
    }

    fn emit_project_files(&self, m: &Module) -> Vec<GeneratedFile> {
        if m.app.is_some() {
            return vec![
                GeneratedFile {
                    path: "ui.ps1".to_string(),
                    contents: self.emit_module(m),
                },
                GeneratedFile {
                    path: "main.ps1".to_string(),
                    contents: ps_app_main(m),
                },
            ];
        }
        let mut main = String::from(
            "# Copy target/codegen/Azul.psd1 + Azul.psm1 and libazul here, then: pwsh \
             ./main.ps1\nImport-Module ./Azul.psd1\n. ./styles.ps1\n\n",
        );
        for item in m.items.iter().filter(|i| item_fn(i).0) {
            let name = fn_name(item);
            let var = item.name.lower_camel();
            let _ = write!(
                main,
                "${var} = {name}\nWrite-Host \"{name}: $(${var}.len) properties\"\n"
            );
        }
        vec![
            GeneratedFile {
                path: "styles.ps1".to_string(),
                contents: self.emit_module(m),
            },
            GeneratedFile {
                path: "main.ps1".to_string(),
                contents: main,
            },
        ]
    }
}
