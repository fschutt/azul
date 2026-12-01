//! Unified `Pdf` handle. See [`crate::unified`].

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
use azul_core::dom::Dom;
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
use azul_core::json::Json;
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
use azul_css::U8Vec;

#[cfg(az_desktop)]
pub use crate::desktop::extra::pdf::*;

/// wasm stub of the desktop `Pdf` handle (stateless; no printpdf backend).
/// Identical `#[repr(C)]` layout to the real type (a single reserved byte).
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pdf {
    pub _reserved: u8,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Default for Pdf {
    fn default() -> Self {
        Pdf::new()
    }
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Pdf {
    pub fn new() -> Self {
        Pdf { _reserved: 0 }
    }
    /// No PDF backend on wasm: returns an empty byte vec.
    pub fn write_json(&self, _json: Json) -> U8Vec {
        U8Vec::from_vec(Vec::new())
    }
    /// No PDF backend on wasm: returns a JSON null.
    pub fn read_json(&self, _bytes: U8Vec) -> Json {
        Json::null()
    }
    /// Renders `dom` to multi-page PDF bytes at the given logical pixel page dimensions. Returns empty bytes if unavailable or on failure.
    pub fn from_dom(&self, _dom: Dom, _page_width_px: f32, _page_height_px: f32) -> U8Vec {
        U8Vec::from_vec(Vec::new())
    }
    /// Renders `dom` to PDF bytes using the running window's active fonts and images (returns empty on failure or without the `pdf` feature).
    pub fn from_dom_in_callback(
        &self,
        _callback_info: &azul_layout::callbacks::CallbackInfo,
        _dom: Dom,
        _page_width_px: f32,
        _page_height_px: f32,
    ) -> U8Vec {
        U8Vec::from_vec(Vec::new())
    }
    /// Computes page count, Y positions, and page break points for `styled_dom` without rendering page bitmaps.
    /// Returns an empty snapshot (0 pages) on failure or when built without the `pdf` feature.
    pub fn compute_pagination(
        &self,
        _styled_dom: azul_core::styled_dom::StyledDom,
        _page_width_px: f32,
        _page_height_px: f32,
        _font_cache: &azul_layout::resource_handles::FontCacheSnapshot,
        _image_cache: &azul_layout::resource_handles::ImageCacheSnapshot,
    ) -> azul_layout::resource_handles::PaginationSnapshot {
        azul_layout::resource_handles::PaginationSnapshot::empty()
    }
    /// Computes pagination for `styled_dom` obeying `policy` line, widow/orphan, `break-inside: avoid`, and table-row rules without rendering page bitmaps.
    pub fn compute_pagination_with_policy(
        &self,
        _styled_dom: azul_core::styled_dom::StyledDom,
        _page_width_px: f32,
        _page_height_px: f32,
        _font_cache: &azul_layout::resource_handles::FontCacheSnapshot,
        _image_cache: &azul_layout::resource_handles::ImageCacheSnapshot,
        _policy: azul_layout::solver3::page_breaks::BreakPolicy,
    ) -> azul_layout::resource_handles::PaginationSnapshot {
        azul_layout::resource_handles::PaginationSnapshot::empty()
    }
    /// Renders `page_count` pages starting at `first_page` from `styled_dom` stacked vertically into a single `RawImage` at `dpi_factor` over `background`.
    /// Pages past the end of the document are omitted; returns `None` if nothing could be rendered.
    #[allow(clippy::too_many_arguments)]
    pub fn render_pages_with_policy(
        &self,
        _styled_dom: azul_core::styled_dom::StyledDom,
        _page_width_px: f32,
        _page_height_px: f32,
        _font_cache: &azul_layout::resource_handles::FontCacheSnapshot,
        _image_cache: &azul_layout::resource_handles::ImageCacheSnapshot,
        _policy: azul_layout::solver3::page_breaks::BreakPolicy,
        _first_page: usize,
        _page_count: usize,
        _dpi_factor: f32,
        _background: azul_css::props::basic::color::ColorU,
    ) -> azul_core::resources::OptionRawImage {
        azul_core::resources::OptionRawImage::None
    }
    /// Converts PDF bytes into one standalone SVG document string per page, or returns empty on failure or without the `pdf` feature.
    pub fn to_svg_pages(&self, _bytes: &[u8]) -> azul_css::StringVec {
        azul_css::StringVec::from_vec(Vec::new())
    }
    /// Renders an already-styled `StyledDom` to PDF bytes using supplied font and image snapshots (falls back to system resources if empty).
    pub fn from_styled_dom_with_resources(
        &self,
        _styled_dom: azul_core::styled_dom::StyledDom,
        _page_width_px: f32,
        _page_height_px: f32,
        _font_cache: &azul_layout::resource_handles::FontCacheSnapshot,
        _image_cache: &azul_layout::resource_handles::ImageCacheSnapshot,
    ) -> U8Vec {
        U8Vec::from_vec(Vec::new())
    }
}

/// wasm stub of the desktop `PdfPageSize` (identical `#[repr(C)]` layout).
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct PdfPageSize {
    pub width_pt: f32,
    pub height_pt: f32,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl PdfPageSize {
    /// The size in CSS px (96 per inch).
    pub fn to_logical_size(&self) -> azul_core::geom::LogicalSize {
        azul_core::geom::LogicalSize {
            width: self.width_pt * 96.0 / 72.0,
            height: self.height_pt * 96.0 / 72.0,
        }
    }
}

/// wasm stub of the desktop `ParsedPdf` (no printpdf backend on wasm): every
/// handle is empty and not valid. Identical `#[repr(C)]` layout.
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
#[repr(C)]
#[derive(Debug)]
pub struct ParsedPdf {
    pub ptr: *mut core::ffi::c_void,
    pub run_destructor: bool,
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Clone for ParsedPdf {
    fn clone(&self) -> Self {
        ParsedPdf::default()
    }
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Default for ParsedPdf {
    fn default() -> Self {
        ParsedPdf {
            ptr: core::ptr::null_mut(),
            run_destructor: false,
        }
    }
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl Drop for ParsedPdf {
    fn drop(&mut self) {}
}

#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
impl ParsedPdf {
    /// No PDF backend on wasm: an empty handle.
    pub fn create_from_bytes(_bytes: &[u8]) -> Self {
        ParsedPdf::default()
    }
    pub fn is_valid(&self) -> bool {
        false
    }
    pub fn get_error(&self) -> azul_css::AzString {
        azul_css::AzString::from_const_str("no PDF support on wasm")
    }
    pub fn get_warnings(&self) -> azul_css::StringVec {
        Vec::<String>::new().into()
    }
    pub fn get_title(&self) -> azul_css::AzString {
        azul_css::AzString::from_const_str("")
    }
    pub fn page_count(&self) -> usize {
        0
    }
    pub fn page_size(&self, _index: usize) -> PdfPageSize {
        PdfPageSize::default()
    }
    pub fn page_to_svg(&self, _index: usize) -> azul_css::OptionString {
        azul_css::OptionString::None
    }
    /// Converts page `index` to an SVG document using `options` (for example, to include or omit form field values).
    pub fn page_to_svg_with(
        &self,
        _index: usize,
        _options: azul_core::pdf_form::PdfPageSvgOptions,
    ) -> azul_css::OptionString {
        azul_css::OptionString::None
    }
    /// No PDF backend on wasm: no form.
    pub fn form_fields(&self) -> azul_core::pdf_form::PdfFormFieldVec {
        azul_core::pdf_form::PdfFormFieldVec::from_vec(Vec::new())
    }
    /// Fills PDF form fields (`values`) and applies page `stamps`, optionally flattening them into static page content (`flatten`).
    /// Unknown field names are ignored. Call from a background thread for large documents.
    pub fn fill_form(
        &self,
        _values: azul_core::pdf_form::PdfFieldValueVec,
        _stamps: azul_core::pdf_form::PdfStampVec,
        _flatten: bool,
    ) -> azul_layout::callbacks::ResultU8VecString {
        azul_layout::callbacks::ResultU8VecString::from(Err(azul_css::AzString::from(
            "PDF forms have no wasm backend",
        )))
    }
    pub fn page_text(&self, _index: usize) -> azul_css::StringVec {
        Vec::<String>::new().into()
    }
    pub fn outline_count(&self) -> usize {
        0
    }
    pub fn outline_title(&self, _index: usize) -> azul_css::AzString {
        azul_css::AzString::from_const_str("")
    }
    pub fn outline_page(&self, _index: usize) -> usize {
        0
    }
}
