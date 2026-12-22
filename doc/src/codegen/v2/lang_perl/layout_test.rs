//! The records of `Azul.pm` against the C layout, for every type of the real api.json.

use super::{
    super::{
        bug_classes::ir,
        c_layout::{field_offsets, sse_eightbytes, type_layout},
        config::CodegenConfig,
    },
    layout::{record_members, Member},
    types::{perl_field_name, should_emit_enum, should_emit_struct},
};

/// Size and alignment of a member as `FFI::Platypus::Record` sees it.
fn platypus(spec: &str) -> (usize, usize) {
    if let Some(n) = spec
        .strip_prefix("string(")
        .and_then(|s| s.strip_suffix(')'))
    {
        return (n.parse().unwrap(), 1);
    }
    let size = match spec {
        "uint8" | "sint8" => 1,
        "uint16" | "sint16" => 2,
        "uint32" | "sint32" | "float" => 4,
        "uint64" | "sint64" | "double" | "size_t" | "ssize_t" | "opaque" => 8,
        other => panic!("no size for the member type {other}"),
    };
    (size, size)
}

/// Where `record_layout` of Platypus puts each member, and the size of the record: it aligns a member and adds nothing at the end.
fn placed(members: &[Member]) -> (Vec<(usize, &Member)>, usize) {
    let mut at = 0usize;
    let mut out = Vec::new();
    for member in members {
        let (size, align) = platypus(&member.spec);
        at = at.next_multiple_of(align);
        out.push((at, member));
        at += size;
    }
    (out, at)
}

/// Every type that gets a record.
fn records() -> Vec<String> {
    let config = CodegenConfig::c_header();
    let structs = ir()
        .structs
        .iter()
        .filter(|s| should_emit_struct(s, &config))
        .map(|s| s.name.clone());
    let unions = ir()
        .enums
        .iter()
        .filter(|e| e.is_union && should_emit_enum(e, &config))
        .map(|e| e.name.clone());
    let generics = ir()
        .type_aliases
        .iter()
        .filter(|a| a.monomorphized_def.is_some() && config.should_include_type(&a.name))
        .map(|a| a.name.clone());
    structs.chain(unions).chain(generics).collect()
}

#[test]
fn every_record_has_the_size_of_the_c_struct() {
    let names = records();
    assert!(names.len() > 1000, "only {} records", names.len());
    let mut wrong = Vec::new();
    for name in &names {
        let c = type_layout(name, ir()).map(|l| l.size);
        let perl = record_members(name, ir()).map(|m| placed(&m).1);
        if c.is_none() || c != perl {
            wrong.push(format!("{name}: C {c:?}, Perl {perl:?}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {}:\n{}",
        wrong.len(),
        names.len(),
        wrong.join("\n")
    );
}

#[test]
fn every_named_field_sits_where_c_puts_it() {
    let mut seen = 0;
    for name in records() {
        let (Some(s), Some(offsets)) = (ir().find_struct(&name), field_offsets(&name, ir())) else {
            continue;
        };
        let members = record_members(&name, ir()).unwrap();
        let (members, _) = placed(&members);
        for (field, (offset, _)) in s.fields.iter().zip(offsets) {
            if let Some((at, _)) = members
                .iter()
                .find(|(_, m)| m.name == perl_field_name(&field.name))
            {
                assert_eq!(*at, offset, "{name}.{}", field.name);
                seen += 1;
            }
        }
    }
    assert!(seen > 2000, "only {seen} fields were looked at");
}

#[test]
fn the_names_in_a_record_are_different() {
    for name in records() {
        let mut names: Vec<String> = record_members(&name, ir())
            .unwrap()
            .into_iter()
            .map(|m| m.name)
            .collect();
        let count = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), count, "{name}");
    }
}

fn specs(name: &str) -> Vec<String> {
    record_members(name, ir())
        .unwrap()
        .into_iter()
        .map(|m| m.spec)
        .collect()
}

#[test]
fn a_small_struct_is_handed_over_as_its_scalars() {
    // two floats travel in one float register, four bytes in an integer register
    assert_eq!(specs("LogicalSize"), ["float", "float"]);
    assert_eq!(specs("ColorU"), ["uint8"; 4]);
    // a struct in a struct: the four floats of the two inside
    assert_eq!(specs("LogicalRect"), ["float"; 4]);
}

#[test]
fn a_float_behind_the_tag_of_a_small_union_stays_a_float() {
    // Option<LogicalPosition>: the tag and x in the first eight bytes, y alone in the next four
    let members = record_members("OptionLogicalPosition", ir()).unwrap();
    let (members, size) = placed(&members);
    assert_eq!(size, 12);
    let (at, y) = members.last().unwrap();
    assert_eq!((*at, y.spec.as_str()), (8, "float"));
    assert_eq!(members[0].1.name, "tag");
}

/// `collect` reads the float words of a union inside a small struct from the union's own eightbytes. That is right while such a union
/// starts at a multiple of 8. No type of the API has one anywhere else; the first one that does needs its eightbytes shifted.
#[test]
fn no_small_struct_has_a_union_with_floats_between_two_eightbytes() {
    let mut found = Vec::new();
    for name in records() {
        let (Some(s), Some(offsets)) = (ir().find_struct(&name), field_offsets(&name, ir())) else {
            continue;
        };
        if type_layout(&name, ir()).is_some_and(|l| l.size > 16) {
            continue;
        }
        for (field, (offset, _)) in s.fields.iter().zip(offsets) {
            if offset % 8 != 0 && sse_eightbytes(&field.type_name, ir()).contains(&true) {
                found.push(format!("{name}.{}", field.name));
            }
        }
    }
    assert!(found.is_empty(), "{found:?}");
}
