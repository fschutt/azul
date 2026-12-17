//! The C-ABI layout of IR types lives in the shared `codegen::v2::c_layout`;
//! this module adds the Fortran spelling of an opaque blob of that layout.

pub(crate) use super::super::c_layout::{mono_layout, type_layout, AbiLayout};

/// Emit the single Fortran component declaration for an ABI-opaque blob of
/// the given layout: an array of the widest integer kind matching the
/// alignment. `size` is always a multiple of `align` for C aggregates.
pub(crate) fn blob_field_decl(l: AbiLayout) -> String {
    match l.align {
        8 => format!("integer(c_int64_t) :: opaque_({})", l.size / 8),
        4 => format!("integer(c_int32_t) :: opaque_({})", l.size / 4),
        2 => format!("integer(c_int16_t) :: opaque_({})", l.size / 2),
        _ => format!("integer(c_int8_t) :: opaque_({})", l.size),
    }
}

/// The component declarations of an ABI-opaque blob whose eightbytes the
/// C ABI may classify SSE (`sse[eightbyte]`, see
/// `c_layout::sse_eightbytes`). An SSE eightbyte is a `real` component:
/// gfortran then passes and returns it in an `xmm` register as C does,
/// where an integer component would take it from `rdx`. Without an SSE
/// eightbyte this is the one line of [`blob_field_decl`].
pub(crate) fn blob_field_decls(l: AbiLayout, sse: &[bool]) -> Vec<String> {
    if l.align < 4 || !sse.iter().any(|f| *f) {
        return vec![blob_field_decl(l)];
    }
    let mut runs: Vec<(bool, usize)> = Vec::new();
    for eightbyte in 0..l.size.div_ceil(8) {
        let bytes = (l.size - eightbyte * 8).min(8);
        let float = sse.get(eightbyte) == Some(&true);
        match runs.last_mut() {
            Some((f, n)) if *f == float => *n += bytes,
            _ => runs.push((float, bytes)),
        }
    }
    runs.iter()
        .enumerate()
        .map(|(i, (float, bytes))| {
            let name = if i == 0 {
                "opaque_".to_string()
            } else {
                format!("opaque_{}_", i)
            };
            match (float, l.align) {
                (true, 8) => format!("real(c_double) :: {}({})", name, bytes / 8),
                (true, _) => format!("real(c_float) :: {}({})", name, bytes / 4),
                (false, 8) => format!("integer(c_int64_t) :: {}({})", name, bytes / 8),
                (false, _) => format!("integer(c_int32_t) :: {}({})", name, bytes / 4),
            }
        })
        .collect()
}
