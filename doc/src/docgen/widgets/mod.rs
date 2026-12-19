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
pub mod definition;
pub mod eval;
pub mod events;
pub mod fixtures;
pub mod groups;
pub mod images;
pub mod page;
pub mod related;
pub mod render;
pub mod snippets;

#[cfg(test)]
#[path = "catalog_test.rs"]
mod catalog_test;

/// The colors of a preview picture at most; the encoder keeps fewer if the picture has fewer.
const PICTURE_COLORS: usize = 128;

/// The app of the note at the top of the page: its package in the demo list. The address of its releases page comes
/// from the site map (`apps::releases_link`).
pub const BUILDER_PACKAGE: &str = "AzBuilder";
/// The page of the guide that the note points to: its name in the guide, as the guide lists it. The address comes from
/// the guide (`guide::guide_link`), which fails the build for a page that is not there.
pub const BUILDER_GUIDE: &str = "architecture/gui-builder";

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
    // The programming languages of the site, then the two formats of the definition.
    let mut languages = snippets::languages();
    languages.extend(definition::languages());
    let groups = groups::load(&groups::path())?;
    groups::check(
        &groups,
        &catalog
            .widgets
            .iter()
            .map(|w| w.class.clone())
            .collect::<Vec<_>>(),
    )?;
    let related = related::resolve(
        version,
        &related::load(&related::path())?,
        &events::event_names(version),
    )?;
    let event_sections = events::sections(version, &events::load(&events::path())?, &related)?;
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
    let hrefs = crate::docgen::apidocs::class_hrefs(api, latest);
    // The events link to the enums they are in and to `CallbackInfo`: each has an entry in the API pages.
    let missing: Vec<String> = event_sections
        .iter()
        .flat_map(|s| s.bullets.iter())
        .flat_map(|b| b.filters.iter().map(|f| f.class.as_str()))
        .chain([related::CLASS])
        .filter(|class| !hrefs.contains_key(*class))
        .map(str::to_string)
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "no entry in the API pages for {}",
            missing.join(", ")
        ));
    }
    let class_href = |class: &str| {
        hrefs
            .get(class)
            .cloned()
            .unwrap_or_else(|| format!("{}/api/{latest}", crate::docgen::UI_PATH))
    };
    // The note at the top points to the downloads of the Builder and to its page in the guide: the addresses come from
    // the site map and from the guide, so a rename of either follows.
    let builder = page::BuilderLink {
        releases_href: crate::docgen::apps::releases_link(BUILDER_PACKAGE)?,
        guide_href: crate::docgen::guide::guide_link(BUILDER_GUIDE)?,
    };
    let html = page::page(
        &cards,
        &groups,
        &event_sections,
        &languages,
        &class_href,
        Some(&builder),
    );
    let stats = related.stats();
    println!(
        "  [widgets] {} widgets, {} languages, {} pictures ({} bytes), snippets {} bytes, page {} bytes",
        cards.len(),
        languages.len(),
        site.images.len(),
        picture_bytes,
        snippet_bytes,
        html.len()
    );
    println!(
        "  [widgets] related: {} events, {} with methods ({} methods, {} listed), {} with none, {} methods with no doc in api.json",
        stats.events,
        stats.with_methods,
        stats.methods,
        stats.entries,
        stats.without,
        stats.no_doc
    );
    site.docs.insert("widgets.html".to_string(), html);
    Ok(site)
}

struct Built {
    card: page::Card,
    snippets: String,
    images: Vec<(String, Vec<u8>)>,
}

/// Draws the widgets `classes` alone, in the light Flora look (`dark` adds the dark Flora look), once in their own stage and once
/// in each of `stages` (width x height; 0 = the room the widget needs), and writes `<out>/<Class>.<stage>.<look>.png`: the
/// pictures of one widget for a look at its stretching, without the whole site. Returns the files written.
///
/// # Errors
/// A class is not on the page, or a widget cannot be built, laid out or drawn.
pub fn shots(
    api: &ApiData,
    settings: &ToolSettings,
    classes: &[String],
    stages: &[(u32, u32)],
    dark: bool,
    out: &std::path::Path,
) -> Result<Vec<std::path::PathBuf>, String> {
    let latest = api
        .get_latest_version_str()
        .ok_or_else(|| "api.json has no version".to_string())?;
    let version = api
        .get_version(latest)
        .ok_or_else(|| format!("api.json has no version {latest}"))?;
    let defs = def::load_defs(&def::defs_dir())?;
    let catalog = catalog::build(version, &defs)?;
    let renderer = render::Renderer::new(settings)?;
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let looks: Vec<render::Look> = render::Look::ALL
        .into_iter()
        .filter(|l| l.flora && (dark || !l.dark))
        .collect();
    let mut written = Vec::new();
    for class in classes {
        let widget = catalog
            .widgets
            .iter()
            .find(|w| &w.class == class)
            .ok_or_else(|| format!("{class}: no such widget on the page"))?;
        let module = catalog.module(widget, false)?;
        let mut all_stages = vec![("own".to_string(), widget.stage)];
        all_stages.extend(stages.iter().map(|&(w, h)| (format!("{w}x{h}"), (w, h))));
        for (stage_name, stage) in &all_stages {
            for look in &looks {
                let rendered = renderer
                    .render(&module, *stage, widget.surface, widget.backdrop.as_deref(), widget.frame, *look)
                    .map_err(|e| format!("{class} {stage_name} {}: {e}", look.name()))?;
                if let render::Rendered::Picture(shot) = rendered {
                    let png = images::encode_png(&shot, 256)?;
                    let path = out.join(format!("{class}.{stage_name}.{}.png", look.name()));
                    std::fs::write(&path, png).map_err(|e| format!("{}: {e}", path.display()))?;
                    written.push(path);
                }
            }
        }
    }
    Ok(written)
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
                shots: Vec::new(),
                gap: Some(reason.clone()),
                blank: None,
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
                let shown = crate::docgen::example_block::tidy(&text).into_owned();
                code.insert(id, serde_json::Value::String(shown));
            }
            snippets::Snippet::Limited(reason) => {
                code.insert(id, serde_json::json!({ "limit": reason }));
            }
            snippets::Snippet::NoDom => {}
        }
    }
    code.insert(
        "xml".to_string(),
        serde_json::Value::String(
            crate::docgen::example_block::tidy(&widget.documented_xml()).into_owned(),
        ),
    );
    code.insert(
        "json".to_string(),
        serde_json::Value::String(
            crate::docgen::example_block::tidy(&definition::json_of(widget)?).into_owned(),
        ),
    );
    let snippets = serde_json::to_string(&serde_json::Value::Object(code))
        .map_err(|e| format!("snippets: {e}"))?;

    let stem = catalog::file_stem(&widget.class);
    let mut images = Vec::new();
    let mut shots = Vec::new();
    let mut blank_looks: Vec<&str> = Vec::new();
    for look in render::Look::ALL {
        match renderer
            .render(
                &module,
                widget.stage,
                widget.surface,
                widget.backdrop.as_deref(),
                widget.frame,
                look,
            )
            .map_err(|e| format!("{}: {e}", look.name()))?
        {
            render::Rendered::Blank => blank_looks.push(look.name()),
            render::Rendered::Picture(shot) => {
                let png = images::encode_png(&shot, PICTURE_COLORS)?;
                let file = format!("{stem}.{}.png", look.name());
                shots.push(page::ShotRef {
                    look,
                    ground: shot.ground_hex(),
                    file: file.clone(),
                    width: shot.css_width(),
                    height: shot.css_height(),
                });
                images.push((format!("{}/{file}", page::IMAGE_DIR), png));
            }
        }
    }
    match (&widget.blank, blank_looks.len()) {
        (None, 0) | (Some(_), 4) => {}
        (None, n) => {
            return Err(format!(
                "the picture is blank in {n} of 4 looks ({}): add <blank reason=\"..\"/> to the definition if the widget draws nothing in the page",
                blank_looks.join(", ")
            ));
        }
        (Some(_), n) => {
            return Err(format!(
                "the definition says the widget draws nothing, but it draws something in {} of 4 looks: remove its <blank>",
                4 - n
            ));
        }
    }
    Ok(Built {
        card: page::Card {
            class: widget.class.clone(),
            summary: widget.summary.clone(),
            shots,
            gap: None,
            blank: widget.blank.clone(),
        },
        snippets,
        images,
    })
}

#[cfg(test)]
#[path = "definition_test.rs"]
mod definition_test;

#[cfg(test)]
#[path = "fixtures_test.rs"]
mod fixtures_test;

#[cfg(test)]
#[path = "links_test.rs"]
mod links_test;

#[cfg(test)]
#[path = "page_test.rs"]
mod page_test;

#[cfg(test)]
#[path = "query_test.rs"]
mod query_test;

#[cfg(test)]
#[path = "render_test.rs"]
mod render_test;

#[cfg(test)]
#[path = "snippets_check_test.rs"]
mod snippets_check_test;
