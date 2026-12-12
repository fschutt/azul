//! What the generated Rust bindings say so that `cargo clippy -p azul-dll` has no finding in them.
//!
//! The internal bindings (`dll_api_internal.rs`) are 450,000 lines. The first run of clippy over them reported 70,590
//! findings in a few clusters: `missing_safety_doc`, `unnecessary_cast`, `useless_transmute`, `useless_conversion`,
//! `redundant_field_names`. Each test holds one cluster at zero by looking at the text the generator writes. The
//! count of findings itself is the gate of the clippy job (`scripts/ci/clippy_dll.sh gate`).

use crate::api::ApiData;
use crate::codegen::v2::{generate_dll_dynamic, generate_dll_internal};

fn api() -> ApiData {
    ApiData::from_str(include_str!("../../../../api.json")).expect("api.json parses")
}

fn internal() -> String {
    generate_dll_internal(&api()).expect("the internal API generates")
}

fn external() -> String {
    generate_dll_dynamic(&api()).expect("the external API generates")
}

/// The attribute and doc lines directly above line `at`.
fn lines_above<'a>(lines: &[&'a str], at: usize) -> Vec<&'a str> {
    let mut above = Vec::new();
    let mut i = at;
    while i > 0 {
        let line = lines[i - 1].trim_start();
        if line.starts_with("#[") || line.starts_with("///") {
            above.push(line);
            i -= 1;
        } else {
            break;
        }
    }
    above
}

#[test]
fn every_exported_unsafe_function_has_a_safety_section() {
    let out = internal();
    let lines: Vec<&str> = out.lines().collect();
    let mut sites = 0;
    for (at, line) in lines.iter().enumerate() {
        if line.trim_start().starts_with("pub unsafe extern \"C\" fn ") {
            sites += 1;
            assert!(
                lines_above(&lines, at).contains(&"/// # Safety"),
                "line {}: `{}` has no `# Safety` section in its doc",
                at + 1,
                line.trim().chars().take(100).collect::<String>()
            );
        }
    }
    assert!(sites > 5000, "only {sites} exported functions found: the scan does not read the generated file");
}

#[test]
fn the_safety_section_says_who_owns_the_arguments() {
    let out = internal();
    assert!(
        out.contains("The value is dropped in place: the caller must not use it again."),
        "the `delete` functions say nothing about the value after the call"
    );
    assert!(
        out.contains("Arguments passed by value are moved into the function."),
        "the functions that take pointers say nothing about the arguments passed by value"
    );
}

#[test]
fn the_c_abi_trait_functions_cast_their_pointers_once() {
    // `x as *const AzFoo as *const azul_core::Foo` is what `clippy::unnecessary_cast` reports when `x` is already a
    // `*const AzFoo`: the argument of `AzFoo_delete`, `_partialEq`, `_hash` and the like. (The trait impls of the
    // mirror cast `self`, a reference, and that chain is the shape that stays.)
    let out = internal();
    let mut sites = 0;
    let mut chains = Vec::new();
    for (at, line) in out.lines().enumerate() {
        let Some(name) = line.split("extern \"C\" fn ").nth(1) else { continue };
        if !["_delete(", "_deepCopy(", "_partialEq(", "_partialCmp(", "_cmp(", "_hash(", "_toDbgString("]
            .iter()
            .any(|suffix| name.contains(suffix))
        {
            continue;
        }
        sites += 1;
        for marker in [" as *const Az", " as *mut Az"] {
            let mut rest = line;
            while let Some(found) = rest.find(marker) {
                let after = &rest[found + marker.len()..];
                let name_len = after.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(after.len());
                let tail = &after[name_len..];
                if tail.starts_with(" as *const ") || tail.starts_with(" as *mut ") {
                    chains.push(format!("line {}: {}", at + 1, line.trim().chars().take(160).collect::<String>()));
                }
                rest = after;
            }
        }
    }
    assert!(sites > 1000, "only {sites} trait functions found: the scan does not read the generated file");
    assert!(chains.is_empty(), "{} pointers are cast to the mirror type and on, the first: {}", chains.len(), chains[0]);
}

/// The two type arguments of a `core::mem::transmute::<From, To>(` that starts at `from_at`.
fn transmute_types(line: &str, from_at: usize) -> Option<(&str, &str)> {
    let args = &line[from_at..];
    let mut depth = 0usize;
    let mut comma = None;
    for (i, c) in args.char_indices() {
        match c {
            '<' => depth += 1,
            '>' if depth == 0 => return Some((args[..comma?].trim(), args[comma? + 1..i].trim())),
            '>' => depth -= 1,
            ',' if depth == 0 && comma.is_none() => comma = Some(i),
            _ => {}
        }
    }
    None
}

#[test]
fn a_type_is_not_transmuted_into_itself() {
    // `X11Visual` is `*const c_void` on both sides, `GLuint` is `u32`: a `transmute` between them is `useless_transmute`.
    let out = internal();
    assert!(
        !out.contains("window::X11Visual = core::mem::transmute("),
        "the pointer alias X11Visual is transmuted into itself"
    );
    let marker = "core::mem::transmute::<";
    let mut seen = 0;
    for (at, line) in out.lines().enumerate() {
        let mut from = 0;
        while let Some(found) = line[from..].find(marker) {
            let start = from + found + marker.len();
            if let Some((source, target)) = transmute_types(line, start) {
                seen += 1;
                assert!(source != target, "line {}: `{source}` is transmuted into `{target}`", at + 1);
            }
            from = start;
        }
    }
    assert!(seen > 1000, "only {seen} transmutes with their types found: the scan does not read the generated file");
}

#[test]
fn a_string_converts_with_from_not_into() {
    for (which, out) in [("internal", internal()), ("external", external())] {
        assert!(
            !out.contains("impl Into<alloc::string::String> for AzString"),
            "{which}: `Into<String>` is written by hand (clippy: from_over_into)"
        );
    }
    assert!(
        internal().contains("impl From<AzString> for alloc::string::String"),
        "the internal bindings have no `From<AzString> for String`"
    );
}

#[test]
fn an_option_mirror_derives_its_default_where_it_can() {
    let out = internal();
    let lines: Vec<&str> = out.lines().collect();
    let mut derived = 0;
    for (at, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        let Some(name) = trimmed.strip_prefix("pub enum ") else { continue };
        let name = name.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).next().unwrap_or("");
        if !name.starts_with("AzOption") {
            continue;
        }
        // `#[derive(Default)]` stands above the enum and `#[default]` above `None`; the hand-written impl is not written then
        let above = lines_above(&lines, at);
        if above.contains(&"#[derive(Default)]") {
            derived += 1;
            assert!(
                !out.contains(&format!("impl Default for {name} {{")),
                "{name} derives `Default` and has an `impl Default` as well"
            );
            let body_end = lines[at..].iter().position(|l| l.trim() == "}").map_or(lines.len(), |p| at + p);
            assert!(
                lines[at..body_end].iter().any(|l| l.trim() == "#[default]"),
                "{name} derives `Default` and marks no variant with `#[default]`"
            );
        }
    }
    assert!(derived > 50, "only {derived} Option mirrors derive `Default`");
}

#[test]
fn into_option_does_not_forget_self() {
    // `mem::forget` of a type without drop glue is `clippy::forget_non_drop`; `ManuallyDrop` says the same and is quiet.
    let out = internal();
    let lines: Vec<&str> = out.lines().collect();
    let mut sites = 0;
    for (at, line) in lines.iter().enumerate() {
        if line.trim_start().starts_with("pub fn into_option(self) -> Option<") {
            sites += 1;
            assert_eq!(
                lines[at + 1].trim(),
                "let this = core::mem::ManuallyDrop::new(self);",
                "line {}: `into_option` does not hold `self` in a `ManuallyDrop`",
                at + 1
            );
        }
    }
    assert!(sites > 50, "only {sites} `into_option` found");
}

#[test]
fn only_the_bodies_with_into_carry_the_conversion_allow() {
    // The body of a function comes from api.json. `.into()` in it can be the identity (the real type is the C type), and
    // the generator cannot see that, so it allows `useless_conversion` there and on no other function.
    let out = internal();
    let lines: Vec<&str> = out.lines().collect();
    let mut allowed = 0;
    for (at, line) in lines.iter().enumerate() {
        if !line.contains("clippy::useless_conversion") {
            continue;
        }
        allowed += 1;
        // the function is the next `extern "C" fn`; its body runs to the line before the one after it
        let first = lines[at..].iter().position(|l| l.contains("extern \"C\" fn ")).map_or(at, |p| at + p);
        let last = lines[first + 1..].iter().position(|l| l.contains("extern \"C\" fn ")).map_or(lines.len(), |p| first + 1 + p);
        assert!(
            lines[first..last].iter().any(|l| l.contains(".into()")),
            "line {}: the allow stands above a function whose body has no `.into()`: {}",
            at + 1,
            lines[first].trim().chars().take(100).collect::<String>()
        );
    }
    assert!(allowed > 0, "no function carries the allow: the bodies with `.into()` are gone from api.json or the scan is wrong");
}

#[test]
fn a_callback_wrapper_names_the_field_once() {
    // `Wrapper { cb: cb, ctx }` is `clippy::redundant_field_names`
    let out = internal();
    assert!(!out.contains("{ cb: cb,"), "a callback pair is built with `cb: cb`");
    assert!(!out.contains("{ cb: cb }"), "a callback pair is built with `cb: cb`");
}

#[test]
fn the_header_allows_the_style_lints_by_name_and_no_group() {
    for (which, out) in [("internal", internal()), ("external", external())] {
        let header = out.lines().take_while(|line| !line.contains("pub mod dll {")).collect::<Vec<_>>().join("\n");
        // the layout of an FFI enum is api.json's, and the shapes are the generator's
        for lint in ["clippy::large_enum_variant,", "clippy::use_self,", "clippy::must_use_candidate,"] {
            assert!(header.contains(lint), "{which}: the header does not allow {lint}");
        }
        // a group would hide the lints that nobody has looked at, and the default groups must report
        for group in ["clippy::all", "clippy::pedantic", "clippy::nursery", "clippy::style", "clippy::perf", "clippy::correctness"] {
            assert!(
                !header.lines().any(|l| l.trim().trim_end_matches(',') == group),
                "{which}: the header allows the whole group {group}"
            );
        }
        // none of the lints that the generator was changed for may be allowed again
        for fixed in ["missing_safety_doc", "unnecessary_cast", "useless_transmute", "useless_conversion", "redundant_field_names"] {
            assert!(!header.contains(&format!("clippy::{fixed}")), "{which}: the header allows {fixed} again");
        }
    }
}

#[test]
fn the_external_bindings_follow_the_same_lints() {
    // the shapes that only the `link-dynamic` bindings have: the RAII guards of RefAny and the `Hash` of a mirror
    let out = external();
    assert!(!out.contains("impl<'a, T> Drop for AzRef"), "a guard names a lifetime that it uses once");
    assert!(out.contains("impl<T> Drop for AzRef<'_, T>"), "the guard of a shared borrow is gone");
    assert!(out.contains("impl<T> Drop for AzRefMut<'_, T>"), "the guard of a mutable borrow is gone");
    assert!(out.contains("u64::from(*b) << (i * 8)"), "the type id is not folded with `u64::from`");
    assert!(!out.contains("downcast_ref<'a"), "`downcast_ref` names a lifetime that it uses once");
    assert!(!out.contains("downcast_mut<'a"), "`downcast_mut` names a lifetime that it uses once");
    let mut hashes = 0;
    for (at, line) in out.lines().enumerate() {
        if line.trim_start().starts_with("core::hash::Hasher::write_u64(state, unsafe") {
            hashes += 1;
            assert!(line.trim_end().ends_with(';'), "line {}: the `Hash` body has no semicolon", at + 1);
        }
    }
    assert!(hashes > 50, "only {hashes} `Hash` impls found");
}
