//! The docs pages of the Storage Server (`/storage/docs`) and of the Sync SDK (`/sdk/docs`).
//!
//! The product pages say in a few lines what the products are. These two pages hold the long
//! material: for the Storage Server the downloads with their checksums, setup, AzCtl page by page,
//! the commands, the numbers; for the Sync SDK the use cases, the login, the keys, spaces, sync,
//! sharing and the API. Each page is one Markdown file (`doc/storage_pages/storage_docs.md`,
//! `doc/sync_sdk/docs.md`) drawn by `docgen::product_docs`. This module makes what the files ask
//! for with their `<!-- insert:name -->` lines.

use super::server::{self, Content};
use super::{downloads, SDK_PRODUCT, SERVER_PRODUCT};
use crate::docgen::product_docs::{self, Docs};
use crate::docgen::site_map::{Product, SiteMap};
use crate::docgen::sync_sdk::model::{Api, Class, EnumDef, Method, Ret, Ty, ERROR_CLASS};
use crate::docgen::sync_sdk::{self, parse};
use std::borrow::Cow;

/// The ids of the two docs pages in the site map.
pub const STORAGE_RELEASES_PAGE: &str = "storage-releases";
pub const STORAGE_DOCS_PAGE: &str = "storage-docs";
pub const SDK_DOCS_PAGE: &str = "sdk-docs";

/// The Markdown files, compiled into the binary.
pub static STORAGE_MD: &str = include_str!("../../../storage_pages/storage_docs.md");
pub static SDK_MD: &str = include_str!("../../../sync_sdk/docs.md");

/// The Markdown of the Storage Server docs, as the generator reads it: the file of the checkout in
/// live mode, the compiled-in copy otherwise.
pub fn storage_markdown() -> Cow<'static, str> {
    crate::live_templates::data("storage_pages/storage_docs.md", STORAGE_MD)
}

/// The Markdown of the Sync SDK docs, read the same way.
pub fn sdk_markdown() -> Cow<'static, str> {
    crate::live_templates::data("sync_sdk/docs.md", SDK_MD)
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A picture of AzCtl in the place where the text talks about it.
pub fn figure_html(content: &Content, id: &str) -> Result<String, String> {
    let p = content
        .picture(id)
        .ok_or_else(|| format!("there is no picture `{id}` in storage_server.toml"))?;
    Ok(format!(
        "<figure class=\"pd-figure\"><img src=\"/{}/{}\" alt=\"{}\" width=\"{}\" height=\"{}\" loading=\"lazy\"></figure>\n",
        server::IMAGE_DIR,
        esc(&p.file),
        esc(&p.alt),
        p.width,
        p.height
    ))
}

/// What the Storage Server docs ask for: `downloads` and `figure:<id>`.
fn storage_insert(content: &Content, name: &str) -> Result<String, String> {
    if name == "downloads" {
        let settings = content
            .downloads
            .as_ref()
            .ok_or_else(|| "storage_server.toml has no [downloads]".to_string())?;
        return Ok(downloads::table_html(settings, &content.download, &content.extra_files));
    }
    if let Some(id) = name.strip_prefix("figure:") {
        return figure_html(content, id);
    }
    Err("the Storage Server docs know `downloads` and `figure:<id>`".to_string())
}

fn type_name(ty: &Ty) -> String {
    match ty {
        Ty::Str => "string".to_string(),
        Ty::U64 => "u64".to_string(),
        Ty::Enum(name) => name.clone(),
        Ty::Other(text) => text.clone(),
    }
}

/// What a call gives back, in words: `nothing`, a class, `list <class>`, or a plain type; a call that
/// can fail adds `or SyncError`.
fn returns_text(ret: &Ret, fallible: bool) -> String {
    let base = match ret {
        Ret::Unit => "nothing".to_string(),
        Ret::Class(c) | Ret::Other(c) => c.clone(),
        Ret::List(c) => format!("list {c}"),
    };
    if fallible {
        format!("{base} or {ERROR_CLASS}")
    } else {
        base
    }
}

/// Lines of code as a block, in the markup of a fenced block: the docs shell puts its Copy button on it
/// and the sheet lets it scroll sideways inside the column.
fn code_block(lines: &[String]) -> String {
    format!("<pre><code>{}</code></pre>\n", esc(&lines.join("\n")))
}

/// An enum with one variant on each line.
fn enum_lines(e: &EnumDef) -> Vec<String> {
    let mut lines = vec![format!("enum {} {{", e.name)];
    lines.extend(e.variants.iter().map(|v| format!("    {v}")));
    lines.push("}".to_string());
    lines
}

/// A class with one field on each line.
fn fields_lines(class: &Class) -> Vec<String> {
    let mut lines = vec![format!("class {} {{", class.name)];
    lines.extend(
        class
            .fields
            .iter()
            .map(|f| format!("    {}: {}", f.name, type_name(&f.ty))),
    );
    lines.push("}".to_string());
    lines
}

/// One call of a class on one line: `StorageCancel.create() -> StorageCancel` for a function of the type,
/// `.cancel() -> nothing` for a method of a value.
fn call_line(class: &Class, m: &Method) -> String {
    let args: Vec<String> = m
        .params
        .iter()
        .map(|p| format!("{}: {}", p.name, type_name(&p.ty)))
        .collect();
    let head = if m.is_static {
        format!("{}.{}({})", class.name, m.name, args.join(", "))
    } else {
        format!(".{}({})", m.name, args.join(", "))
    };
    format!("{head} -> {}", returns_text(&m.ret, m.fallible))
}

/// The API of the Sync SDK as blocks of code: the enums, then each class with its fields and its calls. A
/// class with fields is one block that names it and lists its fields; the calls of a class are one block
/// with a line each, under the name of the class when no block of fields has said it. There is no table.
pub fn api_html(api: &Api) -> String {
    let mut out = String::new();
    for e in &api.enums {
        out.push_str(&code_block(&enum_lines(e)));
    }
    for class in &api.classes {
        if class.fields.is_empty() {
            out.push_str(&format!("<p><strong>{}</strong></p>\n", esc(&class.name)));
        } else {
            out.push_str(&code_block(&fields_lines(class)));
        }
        if !class.methods.is_empty() {
            let lines: Vec<String> = class.methods.iter().map(|m| call_line(class, m)).collect();
            out.push_str(&code_block(&lines));
        }
    }
    out
}

/// What the Sync SDK docs ask for: `use-cases` and `api`.
fn sdk_insert(name: &str) -> Result<String, String> {
    match name {
        "use-cases" => {
            let snippets = sync_sdk::embedded()?;
            let mut out = String::from("<ul>\n");
            for case in &snippets.cases {
                out.push_str(&format!(
                    "<li><strong>{}.</strong> {}</li>\n",
                    esc(&case.title),
                    esc(&case.text)
                ));
            }
            out.push_str("</ul>\n");
            Ok(out)
        }
        "api" => Ok(api_html(&parse::parse_api(sync_sdk::API_TEXT)?)),
        _ => Err("the Sync SDK docs know `use-cases` and `api`".to_string()),
    }
}

/// The page `/storage/releases`: ISO and AzCtl release downloads, checksums, and the link to Documentation.
pub fn storage_releases_page(product: &Product, content: &Content, docs_href: &str) -> String {
    let table = match &content.downloads {
        Some(s) => downloads::table_html(s, &content.download, &content.extra_files),
        None => String::new(),
    };
    let hero = crate::docgen::product_page::top_html(
        &format!("{} releases", product.name),
        Some("Boot ISO, AzCtl builds, and SHA-256 checksums."),
        &format!("<p class=\"app-links\"><a href=\"{}\">Documentation</a></p>\n", esc(docs_href)),
        "",
    );
    let body = format!(
        "<link rel=\"stylesheet\" href=\"/storage-pages.css\">\n\
         <section class=\"app-section\">\n<div class=\"container\">\n\
         <p class=\"app-links\"><a href=\"/storage\">&larr; {}</a></p>\n\
         <h2>Downloads</h2>\n{table}\
         <p>Check each download against its SHA-256 before using it.</p>\n\
         </div>\n</section>\n",
        esc(&product.name),
    );
    let main = format!("{hero}{body}");
    crate::docgen::product_page::shell(
        &format!("{} releases - Azlin", product.name),
        &product.accent,
        STORAGE_RELEASES_PAGE,
        &main,
    )
}

/// The page `/storage/docs`.
pub fn storage_docs_page(product: &Product, content: &Content) -> Result<String, String> {
    let markdown = storage_markdown();
    product_docs::page_html(&Docs {
        product,
        page_id: STORAGE_DOCS_PAGE,
        markdown: &markdown,
        resolve: &|name| storage_insert(content, name),
    })
}

/// The page `/sdk/docs`.
pub fn sdk_docs_page(product: &Product) -> Result<String, String> {
    let markdown = sdk_markdown();
    product_docs::page_html(&Docs {
        product,
        page_id: SDK_DOCS_PAGE,
        markdown: &markdown,
        resolve: &sdk_insert,
    })
}

/// The path of a page of a product, without the slashes at its ends.
fn path_of(product: &Product, page_id: &str) -> Result<String, String> {
    product
        .pages()
        .find(|p| p.id == page_id)
        .map(|p| p.path().trim_matches('/').to_string())
        .ok_or_else(|| format!("the site map has no page `{page_id}`"))
}

/// The address of a page of a product, with the slash at its start.
pub fn href_of(product: &Product, page_id: &str) -> Result<String, String> {
    Ok(format!("/{}", path_of(product, page_id)?))
}

/// The two docs pages as (path under the site root, html).
pub fn pages(map: &SiteMap, content: &Content) -> Result<Vec<(String, String)>, String> {
    let storage = map
        .product(SERVER_PRODUCT)
        .ok_or_else(|| format!("the site map has no product `{SERVER_PRODUCT}`"))?;
    let sdk = map
        .product(SDK_PRODUCT)
        .ok_or_else(|| format!("the site map has no product `{SDK_PRODUCT}`"))?;
    Ok(vec![
        (
            path_of(storage, STORAGE_DOCS_PAGE)?,
            storage_docs_page(storage, content)?,
        ),
        (path_of(sdk, SDK_DOCS_PAGE)?, sdk_docs_page(sdk)?),
    ])
}

#[cfg(test)]
#[path = "docs_test.rs"]
mod docs_test;
