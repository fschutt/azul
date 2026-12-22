//! The members of a Platypus record, laid out like the C struct.
//!
//! Platypus hands a record to libffi as bytes plus a list of scalars. The callee reads what the C compiler of libazul
//! laid out, so three things have to be right: the size (a struct over 16 bytes is copied to the stack, and one byte too
//! many moves every argument behind it), the offset of each member, and, up to 16 bytes, the scalars themselves, because
//! they decide between integer and float registers. All of it comes from [`c_layout`]; nothing is guessed here.
//!
//! `record_layout_1` takes no record as a member and adds no padding at the end. So a nested type in a large struct is
//! `string(N)`, N bytes without a type, and the gaps are members of their own (`_b8`, named after their offset). The
//! typed getters and setters of the fields are in `wrappers.rs`; they work with the same offsets.

use super::{
    super::{
        c_layout::{field_layouts, sse_eightbytes, type_layout, union_payload_layout, AbiLayout},
        ir::{CodegenIR, FieldDef, FieldRefKind, MonomorphizedKind},
    },
    types::{perl_field_name, primitive_to_ffi_name},
};

/// A struct up to this size travels in registers.
const IN_REGISTERS: usize = 16;

/// One member of a `record_layout_1`: its Platypus type and its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Member {
    pub spec: String,
    pub name: String,
}

enum Shape<'a> {
    Fields(&'a [FieldDef]),
    Union,
}

/// A scalar of a small struct, or a stretch of a tagged union in it (`spec` is `None`): bytes whose type depends on the tag.
struct Part {
    offset: usize,
    size: usize,
    spec: Option<&'static str>,
    float: bool,
    name: Option<String>,
}

/// The members of the record for the struct, tagged union or instantiated generic `name`. `None`: its layout is unknown.
pub(crate) fn record_members(name: &str, ir: &CodegenIR) -> Option<Vec<Member>> {
    let abi = type_layout(name, ir)?;
    if let Some(spec) = scalar(name, FieldRefKind::Owned, ir) {
        // An instantiated generic without a payload: only its tag.
        return Some(vec![Member {
            spec: spec.to_string(),
            name: "tag".to_string(),
        }]);
    }
    if abi.size > IN_REGISTERS {
        in_memory(name, abi, ir)
    } else {
        in_registers(name, abi, ir)
    }
}

fn shape<'a>(name: &str, ir: &'a CodegenIR) -> Option<Shape<'a>> {
    if let Some(s) = ir.find_struct(name) {
        return Some(Shape::Fields(&s.fields));
    }
    if let Some(e) = ir.find_enum(name) {
        return e.is_union.then_some(Shape::Union);
    }
    match &ir.find_type_alias(name)?.monomorphized_def.as_ref()?.kind {
        MonomorphizedKind::Struct { fields } => Some(Shape::Fields(fields)),
        MonomorphizedKind::TaggedUnion { .. } => Some(Shape::Union),
        MonomorphizedKind::SimpleEnum { .. } => None,
    }
}

/// The Platypus type of a member that is one scalar in C.
fn scalar(type_name: &str, ref_kind: FieldRefKind, ir: &CodegenIR) -> Option<&'static str> {
    let name = type_name.trim();
    if ref_kind != FieldRefKind::Owned
        || name.starts_with('*')
        || name.starts_with('&')
        || ir.is_callback_typedef(name)
    {
        return Some("opaque");
    }
    if let Some(spec) = primitive_to_ffi_name(name) {
        return Some(spec);
    }
    if let Some(e) = ir.find_enum(name) {
        return (!e.is_union).then_some("sint32");
    }
    let alias = ir.find_type_alias(name)?;
    match alias.monomorphized_def.as_ref().map(|m| &m.kind) {
        Some(MonomorphizedKind::SimpleEnum { .. }) => Some("sint32"),
        Some(_) => None,
        None => scalar(&alias.target, ref_kind, ir),
    }
}

fn tag_spec(size: usize) -> &'static str {
    if size == 1 {
        "uint8"
    } else {
        "sint32"
    }
}

fn blob(size: usize, name: String) -> Member {
    Member {
        spec: format!("string({size})"),
        name,
    }
}

fn gap(from: usize, to: usize, out: &mut Vec<Member>) {
    if to > from {
        out.push(blob(to - from, format!("_b{from}")));
    }
}

/// Over 16 bytes the struct is copied: only its size and the offsets count.
fn in_memory(name: &str, abi: AbiLayout, ir: &CodegenIR) -> Option<Vec<Member>> {
    let mut out = Vec::new();
    match shape(name, ir)? {
        Shape::Union => {
            let tag = union_payload_layout(name, ir)?.tag.size;
            out.push(Member {
                spec: tag_spec(tag).to_string(),
                name: "tag".to_string(),
            });
            out.push(blob(abi.size - tag, "payload".to_string()));
        }
        Shape::Fields(fields) => {
            let mut at = 0;
            for (field, (offset, layout)) in fields.iter().zip(field_layouts(fields, ir)?) {
                gap(at, offset, &mut out);
                let name = perl_field_name(&field.name);
                out.push(match scalar(&field.type_name, field.ref_kind, ir) {
                    Some(spec) => Member {
                        spec: spec.to_string(),
                        name,
                    },
                    None => blob(layout.size, name),
                });
                at = offset + layout.size;
            }
            gap(at, abi.size, &mut out);
        }
    }
    Some(out)
}

/// Up to 16 bytes: every scalar as itself, down through the nested types.
fn in_registers(name: &str, abi: AbiLayout, ir: &CodegenIR) -> Option<Vec<Member>> {
    let mut parts = Vec::new();
    collect(name, 0, true, ir, &mut parts)?;
    parts.sort_by_key(|p| p.offset);

    // The unused bytes of an eightbyte that holds floats only are floats too, or libffi takes it for an integer.
    let float_at = |offset: usize| {
        let (from, to) = (offset / 8 * 8, offset / 8 * 8 + 8);
        let mut inside = parts
            .iter()
            .filter(|p| p.offset < to && p.offset + p.size > from)
            .peekable();
        inside.peek().is_some() && inside.all(|p| p.float)
    };
    let mut out = Vec::new();
    let mut at = 0;
    for part in &parts {
        words(at, part.offset, abi.align, float_at, &mut out);
        match part.spec {
            Some(spec) => out.push(Member {
                spec: spec.to_string(),
                name: part
                    .name
                    .clone()
                    .unwrap_or_else(|| format!("_b{}", part.offset)),
            }),
            None => words(
                part.offset,
                part.offset + part.size,
                abi.align,
                |_| part.float,
                &mut out,
            ),
        }
        at = part.offset + part.size;
    }
    words(at, abi.size, abi.align, float_at, &mut out);
    Some(out)
}

/// Bytes without a type of their own as the largest words that fit, none wider than the struct is aligned.
fn words(
    from: usize,
    to: usize,
    align: usize,
    float: impl Fn(usize) -> bool,
    out: &mut Vec<Member>,
) {
    let mut at = from;
    while at < to {
        let size = [8, 4, 2, 1]
            .into_iter()
            .find(|s| *s <= align && at % s == 0 && at + s <= to)
            .unwrap_or(1);
        let spec = match size {
            8 if float(at) => "double",
            4 if float(at) => "float",
            8 => "uint64",
            4 => "uint32",
            2 => "uint16",
            _ => "uint8",
        };
        out.push(Member {
            spec: spec.to_string(),
            name: format!("_b{at}"),
        });
        at += size;
    }
}

fn collect(
    name: &str,
    base: usize,
    outermost: bool,
    ir: &CodegenIR,
    out: &mut Vec<Part>,
) -> Option<()> {
    match shape(name, ir)? {
        Shape::Fields(fields) => {
            for (field, (offset, layout)) in fields.iter().zip(field_layouts(fields, ir)?) {
                match scalar(&field.type_name, field.ref_kind, ir) {
                    Some(spec) => out.push(Part {
                        offset: base + offset,
                        size: layout.size,
                        spec: Some(spec),
                        float: matches!(spec, "float" | "double"),
                        name: outermost.then(|| perl_field_name(&field.name)),
                    }),
                    None => collect(field.type_name.trim(), base + offset, false, ir, out)?,
                }
            }
        }
        Shape::Union => {
            let layout = union_payload_layout(name, ir)?;
            let tag = layout.tag.size;
            out.push(Part {
                offset: base,
                size: tag,
                spec: Some(tag_spec(tag)),
                float: false,
                name: outermost.then(|| "tag".to_string()),
            });
            let float = sse_eightbytes(name, ir);
            let mut at = tag;
            while at < layout.abi.size {
                let to = (at / 8 * 8 + 8).min(layout.abi.size);
                let float = float.get(at / 8).copied().unwrap_or(false) && base % 8 == 0;
                out.push(Part {
                    offset: base + at,
                    size: to - at,
                    spec: None,
                    float,
                    name: None,
                });
                at = to;
            }
        }
    }
    Some(())
}
