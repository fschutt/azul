//! Embedded Material Icons font owned by `azul-dll` to avoid a build cycle between `azul-doc` (codegen) and `azul-layout`.

/// Brotli-compressed Material Icons TTF (~348 KB raw -> ~130 KB compressed), decompressed on first use.
#[cfg(feature = "icons")]
static MATERIAL_ICONS_BR: &[u8] = include_bytes!(concat!(
    env!("AZ_CODEGEN_DIR_RESOLVED"),
    "/material_icons.ttf.br"
));

#[cfg(feature = "icons")]
static MATERIAL_ICONS_DECOMPRESSED: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();

/// Raw TTF bytes of the embedded Material Icons font (brotli-decompressed
/// on first access), or `None` when the `icons` feature is off.
#[cfg(feature = "icons")]
pub fn get_material_icons_font_bytes() -> Option<&'static [u8]> {
    Some(MATERIAL_ICONS_DECOMPRESSED.get_or_init(|| {
        let mut output = Vec::new();
        brotli_decompressor::BrotliDecompress(&mut &MATERIAL_ICONS_BR[..], &mut output)
            .expect("Failed to decompress Material Icons font");
        output
    }))
}

#[cfg(not(feature = "icons"))]
pub fn get_material_icons_font_bytes() -> Option<&'static [u8]> {
    None
}
