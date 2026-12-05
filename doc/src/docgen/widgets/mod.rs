//! The widgets page of the UI framework: one card per widget of api.json.
//!
//! A card shows the widget drawn by the CPU renderer in each look (Flora or flat, light or
//! dark), the code to copy in every language, the XML definition with every customization,
//! and a link to the API entry.
//!
//! One definition file per widget (`doc/widgets/<name>.xml`, see [`def`]) is the only input
//! next to api.json. Its XML instance is parsed by the parser of the framework and lowered by
//! `azul_core::codegen` to the codegen IR. The printers of `azul_css::codegen` turn the IR
//! into the code of each language; [`eval`] turns the same IR into a `Dom` with the real
//! widget constructors, and the CPU renderer draws that `Dom`.

use std::collections::BTreeMap;

use crate::{api::ApiData, settings::ToolSettings};

pub mod catalog;
pub mod def;
pub mod eval;
pub mod images;
pub mod page;
pub mod render;
pub mod snippets;

#[cfg(test)]
#[path = "catalog_test.rs"]
mod catalog_test;

/// The colors of a preview picture at most; the encoder keeps fewer if the picture has fewer.
const PICTURE_COLORS: usize = 128;

/// What the widgets page adds to the site.
#[derive(Debug, Default)]
pub struct Site {
    /// Text files below the docs root: `widgets.html` and `widgets/snippets/<Class>.json`.
    pub docs: BTreeMap<String, String>,
    /// Picture files below the docs root: `widgets/img/<name>.<look>.png`.
    pub images: Vec<(String, Vec<u8>)>,
}

/// Builds the page, the code files and the pictures.
///
/// # Errors
/// A definition is wrong, a widget cannot be built, laid out or drawn, or a snippet cannot be
/// printed. The message lists every widget that failed.
pub fn build(api: &ApiData, settings: &ToolSettings) -> Result<Site, String> {
    let latest = api
        .get_latest_version_str()
        .ok_or_else(|| "api.json has no version".to_string())?;
    let version = api
        .get_version(latest)
        .ok_or_else(|| format!("api.json has no version {latest}"))?;
    let defs = def::load_defs(&def::defs_dir())?;
    let catalog = catalog::build(version, &defs)?;
    let languages = snippets::languages();
    let renderer = render::Renderer::new(settings)?;

    let mut site = Site::default();
    let mut cards = Vec::new();
    let mut errors = Vec::new();
    let (mut picture_bytes, mut snippet_bytes) = (0usize, 0usize);
    for widget in &catalog.widgets {
        match build_widget(&catalog, widget, &renderer) {
            Ok(done) => {
                picture_bytes += done.images.iter().map(|(_, b)| b.len()).sum::<usize>();
                snippet_bytes += done.snippets.len();
                if widget.gap.is_none() {
                    site.docs.insert(
                        format!("{}/{}.json", page::SNIPPET_DIR, widget.class),
                        done.snippets,
                    );
                }
                site.images.extend(done.images);
                cards.push(done.card);
            }
            Err(e) => errors.push(format!("{}: {e}", widget.class)),
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    let html = page::page(&cards, &languages, latest);
    println!(
        "  [widgets] {} widgets, {} languages, {} pictures ({} bytes), snippets {} bytes, page {} bytes",
        cards.len(),
        languages.len(),
        site.images.len(),
        picture_bytes,
        snippet_bytes,
        html.len()
    );
    site.docs.insert("widgets.html".to_string(), html);
    Ok(site)
}

struct Built {
    card: page::Card,
    snippets: String,
    images: Vec<(String, Vec<u8>)>,
}

fn build_widget(
    catalog: &catalog::Catalog,
    widget: &catalog::Widget,
    renderer: &render::Renderer,
) -> Result<Built, String> {
    if let Some(reason) = &widget.gap {
        return Ok(Built {
            card: page::Card {
                class: widget.class.clone(),
                summary: widget.summary.clone(),
                xml: String::new(),
                fields: 0,
                code_only: 0,
                shots: Vec::new(),
                gap: Some(reason.clone()),
            },
            snippets: String::new(),
            images: Vec::new(),
        });
    }
    let module = catalog.module(widget, false)?;

    let mut code = serde_json::Map::new();
    for (id, snippet) in snippets::print_all(&module) {
        match snippet {
            snippets::Snippet::Code(text) => {
                code.insert(id, serde_json::Value::String(text));
            }
            snippets::Snippet::Limited(reason) => {
                code.insert(id, serde_json::json!({ "limit": reason }));
            }
            snippets::Snippet::NoDom => {}
        }
    }
    let snippets = serde_json::to_string(&serde_json::Value::Object(code))
        .map_err(|e| format!("snippets: {e}"))?;

    let stem = catalog::file_stem(&widget.class);
    let mut images = Vec::new();
    let mut shots = Vec::new();
    for look in render::Look::ALL {
        let shot = renderer
            .render(&module, widget.stage, look)
            .map_err(|e| format!("{}: {e}", look.name()))?;
        let png = images::encode_png(&shot, PICTURE_COLORS)?;
        let file = format!("{stem}.{}.png", look.name());
        shots.push(page::ShotRef {
            look,
            file: file.clone(),
            width: shot.css_width(),
            height: shot.css_height(),
        });
        images.push((format!("{}/{file}", page::IMAGE_DIR), png));
    }
    Ok(Built {
        card: page::Card {
            class: widget.class.clone(),
            summary: widget.summary.clone(),
            xml: widget.documented_xml(),
            fields: widget.fields.len(),
            code_only: widget.code_only,
            shots,
            gap: None,
        },
        snippets,
        images,
    })
}

#[cfg(test)]
#[path = "render_test.rs"]
mod render_test;

#[cfg(test)]
#[path = "snippets_check_test.rs"]
mod snippets_check_test;
