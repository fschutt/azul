use std::collections::BTreeMap;

use super::{
    super::{config::CodegenConfig, module_plan::test_fixture_ir},
    *,
};

fn generated() -> BTreeMap<String, String> {
    let ir = test_fixture_ir();
    let out = generate(&ir, &CodegenConfig::c_header()).expect("ocaml codegen");
    let mut files = BTreeMap::new();
    let mut cur: Option<String> = None;
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix(FILE_MARKER) {
            cur = Some(rest.trim_end_matches(END_MARKER).trim().to_string());
            files.insert(cur.clone().unwrap(), String::new());
        } else if let Some(p) = &cur {
            let f = files.get_mut(p).unwrap();
            f.push_str(line);
            f.push('\n');
        }
    }
    files
}

/// OCaml comments nest and parse strings inside themselves. A doc line
/// with a lone `"` or a `(*` did not compile; the sanitizer has to make
/// the line inert, not just escape `*)`.
#[test]
fn a_doc_line_cannot_open_or_close_the_comment_or_start_a_string() {
    let out = sanitize_doc(
        "an \"opening quote, (* a nested comment *), and a lone \" at the end\nnext line",
    );
    assert!(
        !out.contains('"'),
        "a quote starts a string inside an OCaml comment: {out}"
    );
    assert!(
        !out.contains("(*"),
        "a `(*` opens a nested comment: {out}"
    );
    assert!(
        !out.contains("*)"),
        "a `*)` ends the outer comment early: {out}"
    );
    assert!(!out.contains('\n'), "a doc comment is one line: {out}");
}

#[test]
fn types_split_per_module_with_opens() {
    let files = generated();
    let css = &files["azul_types_css.ml"];
    let dom = &files["azul_types_dom.ml"];
    assert!(css.contains("structure \"AzColor0\""), "{}", css);
    assert!(dom.contains("structure \"AzDom\""), "{}", dom);
    assert!(dom.contains("structure \"AzDomVec\""), "DomVec follows Dom");
    assert!(
        dom.contains("open Azul_types_css"),
        "dom embeds Color0:\n{}",
        dom
    );
    assert!(!css.contains("open Azul_types_dom"));
    assert!(
        dom.contains("let az_dom_field_color = field az_dom \"color\" az_color0"),
        "{}",
        dom
    );
}

#[test]
fn facade_includes_every_unit() {
    let files = generated();
    let ir = test_fixture_ir();
    let azul = &files["azul.ml"];
    for unit in unit_names(&ir) {
        assert!(
            files.contains_key(&format!("{}.ml", unit)),
            "unit {} not written",
            unit
        );
        if unit == "azul"
            || unit == "azul_types"
            || unit == "azul_ffi"
            || unit == "azul_enums"
            || unit == "azul_records"
            || unit.starts_with("azul_types_")
            || unit.starts_with("azul_ffi_")
        {
            // facades-of-facades are included as their parts; the raw
            // layers are aliased as a whole
            continue;
        }
        let needle = format!("include {}", unit_module(&unit));
        assert!(azul.contains(&needle), "azul.ml lacks {}", needle);
    }
    assert!(azul.contains("module Azul_types = Azul_types"));
    assert!(azul.contains("module Azul_ffi = Azul_ffi"));
    assert!(
        !azul.contains("include Azul_types") && !azul.contains("include Azul_ffi"),
        "the raw layers are aliased, not copied into the facade:\n{}",
        azul
    );
    assert!(files["azul_types.ml"].contains("include Azul_types_dom"));
    assert!(files["azul_ffi.ml"].contains("include Azul_ffi_dom"));
    assert!(
        azul.find("include Azul_records_dom").unwrap()
            < azul.find("include Azul_enums_dom").unwrap()
    );
    assert!(
        azul.find("include Azul_enums_dom").unwrap()
            < azul.find("include Azul_managed").unwrap()
    );
    assert!(
        azul.find("include Azul_managed").unwrap() < azul.find("include Azul_api_dom").unwrap()
    );
    assert!(files.contains_key("azul.opam") && files.contains_key("hello_world.ml"));
}

#[test]
fn per_class_surface_is_grouped_by_module_and_sealed() {
    let files = generated();
    assert!(files["azul_ffi_widgets.ml"].contains("foreign \"AzButton_dom\""));
    assert!(!files["azul_ffi_dom.ml"].contains("AzButton_"));
    assert!(files["azul_records_dom.ml"].contains("type dom = { mutable raw"));
    assert!(files["azul_api_widgets.mli"].contains("module Button : sig"));
    // Every returned wrapped struct comes back as its record (finaliser
    // armed), own class or not: `Azul_records` (the facade of every
    // record unit) is open in every api unit.
    assert!(
        files["azul_api_widgets.mli"].contains("val dom : t -> dom"),
        "{}",
        files["azul_api_widgets.mli"]
    );
    // Enum modules live in their own layer, below the class modules.
    assert!(files["azul_enums_dom.ml"].contains("module Update = struct"));
    assert!(files["azul_enums_dom.ml"].contains("| RefreshDom"));
    assert!(!files["azul_api_dom.mli"].contains("module Update"));
    assert!(files["azul_api_dom.ml"].contains("open Azul_records"));
    assert!(files["azul_api_dom.ml"].contains("open Azul_enums"));
    // The records are below the enum modules, whose variant constructors
    // take them: the enum unit opens them, the record unit cannot open
    // an enum unit back.
    assert!(files["azul_enums_dom.ml"].contains("open Azul_records"));
    assert!(!files["azul_records_dom.ml"].contains("Azul_enums"));
    for unit in ["azul_ffi_dom.ml", "azul_managed.ml"] {
        assert!(
            files[unit].contains("Azul_loader.ensure ()"),
            "{} must load libazul first",
            unit
        );
    }
}

#[test]
fn the_record_units_come_before_the_enum_units() {
    let names = unit_names(&test_fixture_ir());
    let at = |n: &str| {
        names
            .iter()
            .position(|u| u == n)
            .unwrap_or_else(|| panic!("no unit {}", n))
    };
    assert!(at("azul_records_dom") < at("azul_records"));
    assert!(at("azul_records") < at("azul_enums_dom"));
    assert!(at("azul_enums_dom") < at("azul_enums"));
    assert!(at("azul_enums") < at("azul_managed"));
    let text = generate(&test_fixture_ir(), &CodegenConfig::c_header()).expect("ocaml codegen");
    let written = |unit: &str| {
        text.find(&format!("{}{}.ml{}", FILE_MARKER, unit, END_MARKER))
            .unwrap_or_else(|| panic!("unit {} not written", unit))
    };
    assert!(written("azul_records") < written("azul_enums_dom"));
    assert!(written("azul_enums") < written("azul_managed"));
}

#[test]
fn smart_constructors_and_tag_helpers_derive_from_the_ir() {
    let files = generated();
    let widgets_mli = &files["azul_api_widgets.mli"];
    let widgets_ml = &files["azul_api_widgets.ml"];
    let dom_mli = &files["azul_api_dom.mli"];
    let dom_ml = &files["azul_api_dom.ml"];
    // The IR constructor stays reachable 1:1; the smart `create` of a
    // class with a `dom()` conversion returns the DOM record.
    assert!(widgets_mli.contains("val create_raw : unit -> t"), "{}", widgets_mli);
    assert!(widgets_mli.contains("val create : unit -> dom"), "{}", widgets_mli);
    assert!(widgets_ml.contains("dom __obj"), "{}", widgets_ml);
    // `create_<tag>()` + `with_child` -> `<tag> ~children`.
    assert!(dom_mli.contains("val body : children:t list -> t"), "{}", dom_mli);
    // An Owned wrapped arg is its record and is consumed after the call.
    assert!(dom_mli.contains("val with_child : t -> dom -> t"), "{}", dom_mli);
    assert!(dom_ml.contains("child.disposed <- true"), "{}", dom_ml);
    assert!(dom_ml.contains("self.disposed <- true"), "{}", dom_ml);
    assert!(!dom_ml.contains("azul_consume"), "generated code consumes typed records");
}
