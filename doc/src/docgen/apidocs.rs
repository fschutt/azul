use std::collections::{BTreeMap, BTreeSet};

use super::UI_PATH;
use crate::{
    api::{ApiData, ClassData, VersionData},
    utils::{
        analyze::{
            analyze_type, enum_is_union, has_recursive_destructor, is_primitive_arg,
            search_for_class_by_class_name,
        },
        string::render_doc_block,
    },
};

/// How many types the "Commonly used" row offers.
const COMMON_LIMIT: usize = 30;

/// Modules that start FOLDED. These three are generated container types -
/// one `Vec`, one `Option` and one error per type in the API - so they are
/// the three longest modules on the page (303 + 232 + 81 types) and the ones
/// a reader almost never scrolls to on purpose.
const FOLDED_MODULES: &[&str] = &["vec", "option", "error"];

/// Generate API documentation HTML for a specific version.
///
/// Rendered in the azlin docs shell (see `docgen::azlin_page`); the API
/// listing styles live in `templates/docs-api.css` - NO inline CSS here.
pub fn generate_api_html(api_data: &ApiData, version: &str) -> String {
    let version_data = api_data.get_version(version).unwrap();

    let title = format!("API v{version}");
    let lang_bar = crate::docgen::render_language_picker_widget(
        &version_data.installation,
        " api-lang-bar",
        "",
    );
    let jump = quick_jump(version_data);
    let content = generate_api_content(version_data);
    let prism_script = crate::docgen::get_prism_script();
    let search_script = crate::docgen::get_search_init(crate::docgen::PageKind::Api);
    let details_script = reveal_script();
    let lang_picker_script = crate::docgen::get_language_picker_script();
    let lang_script = api_language_script();

    let main_html = format!(
        r#"<section class="docs-hero" id="top">
      <div class="container">
        <h1>{title}</h1>
      </div>
    </section>
    <section class="docs-body">
      <div class="container">
        <div class="docs-layout">
          <div class="docs-content docs-wide">
{lang_bar}
            <div id="api">
            {content}
            </div>
            <p class="api-backlink"><a href="{UI_PATH}/api">Back to API index</a></p>
          </div>
          <aside class="docs-search-rail">
            <div id="azul-search-mount" data-azs-inline></div>
{jump}
          </aside>
        </div>
      </div>
    </section>"#
    );

    let page = crate::docgen::AzlinPage {
        title,
        active_nav: "api",
        head_extra: format!(
            "{prism_script}\n{search_script}\n{details_script}\n{lang_picker_script}\n{lang_script}"
        ),
        page_css: Some(crate::live_templates::join(&[
            ("docs-api.css", include_str!("../../templates/docs-api.css")),
            (
                "docs-guide.css",
                include_str!("../../templates/docs-guide.css"),
            ),
        ])),
        main_html,
    };

    // The old shell hardcoded linked (non-inlined) shared CSS for API pages
    // (get_common_head_tags(false)); keep that behavior - the family
    // stylesheet above is inlined by the shell either way.
    crate::docgen::azlin_page(&page, false)
}

// ===========================================================================
// Quick jump
// ===========================================================================

/// The rail under the search box: the types the guide actually leans on, one
/// link per module, and the way back to the top.
///
/// In the RAIL rather than above the listing, because a jump list that
/// scrolls away with the page is only useful for the first screen - this one
/// is sticky, so it is there at type 1400 as well. It is hidden below the
/// breakpoint where the rail stops being a column (see docs-api.css).
///
/// Lives OUTSIDE `#api` on purpose - the listing resets links and paragraphs
/// to the mono face, which would repaint these buttons.
fn quick_jump(version_data: &VersionData) -> String {
    let mut out = String::from("            <section class=\"api-jump\">\n");

    let common = commonly_used(version_data);
    if !common.is_empty() {
        out.push_str(
            "              <h2>Commonly used</h2>\n              <div class=\"guide-links\">\n",
        );
        for name in &common {
            out.push_str(&format!(
                "                <a class=\"guide-link at\" data-raw=\"{name}\" href=\"#st.{name}\">{name}</a>\n"
            ));
        }
        out.push_str("              </div>\n");
    }

    out.push_str("              <h2>Modules</h2>\n              <div class=\"guide-links\">\n");
    // Same order as the listing below it, or the index lies about the page.
    for (module_name, _) in by_priority(&version_data.api, |m| m.priority.unwrap_or(0.0)) {
        out.push_str(&format!(
            "                <a class=\"guide-link an\" data-kind=\"mod\" data-raw=\"{module_name}\" href=\"#m.{module_name}\">{module_name}</a>\n"
        ));
    }
    out.push_str("              </div>\n            </section>\n");
    // A plain anchor, so it works with the keyboard and without script; the
    // target is the page heading, which is where "top" means. It sits AFTER
    // the scrolling list, not inside it - on a short screen the list scrolls
    // and this stays put.
    out.push_str("            <a class=\"api-top\" href=\"#top\">Scroll to top</a>\n");
    out
}

/// The API types the guide names, ranked by how many CHAPTERS name them.
///
/// Document frequency, not raw count: a chapter that writes `Dom` forty times
/// is one chapter that needs `Dom`, and raw counts would rank whatever the
/// longest page happens to repeat. The curated `default-search-keys` of each
/// page count as a mention, which is how a type a chapter is *about* ranks
/// even when the prose spells it in a code sample.
fn commonly_used(version_data: &VersionData) -> Vec<String> {
    let mut classes: BTreeSet<&str> = BTreeSet::new();
    for module in version_data.api.values() {
        for class_name in module.classes.keys() {
            classes.insert(class_name.as_str());
        }
    }

    let guides = crate::docgen::guide::get_guide_list();
    let mut freq: BTreeMap<&str, usize> = BTreeMap::new();
    for guide in &guides {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for key in &guide.default_search_keys {
            // `Dom` and `Dom.add_callback` both count for `Dom`.
            let head = key.split('.').next().unwrap_or("");
            if let Some(name) = classes.get(head) {
                seen.insert(name);
            }
        }
        for word in identifiers(&guide.content) {
            if let Some(name) = classes.get(word) {
                seen.insert(name);
            }
        }
        for name in seen {
            *freq.entry(name).or_default() += 1;
        }
    }

    let mut ranked: Vec<(&str, usize)> = freq.into_iter().collect();
    // Frequency first, then alphabetical so the row is stable between builds.
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    ranked
        .into_iter()
        .take(COMMON_LIMIT)
        .map(|(name, _)| name.to_string())
        .collect()
}

/// Every CamelCase-ish word in the text. Intersecting these with the real
/// class names is cheaper and more accurate than searching the text once per
/// class (2000 classes x 80 chapters of substring scans).
fn identifiers(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| w.len() >= 3 && w.starts_with(|c: char| c.is_ascii_uppercase()))
}

// ===========================================================================
// The listing
// ===========================================================================

/// api.json order, with whatever declares a `priority` pulled to the front.
///
/// A STABLE sort on the negated priority: everything unmarked keeps the file's
/// own order, so curating a level means naming the handful of entries that
/// belong at the top, not ranking all two hundred. Ordering here is a reading
/// aid only - codegen walks the file itself, where the order is ABI-relevant.
fn by_priority<K, V, P>(map: &indexmap::IndexMap<K, V>, priority: P) -> Vec<(&K, &V)>
where
    P: Fn(&V) -> f32,
{
    let mut entries: Vec<(&K, &V)> = map.iter().collect();
    entries.sort_by(|a, b| {
        priority(b.1)
            .partial_cmp(&priority(a.1))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    entries
}

fn esc_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

/// How the Python binding names a type in a signature, or `None` for a class that is a class there.
///
/// The Python binding has no class for an option, a vec, a slice or a result. They are plain values:
/// `Optional[T]`, `list[T]` (`bytes` for bytes) and the `Ok` type of a result, which raises the
/// exception of its error type. The shapes are the ones api.json gives its generated containers.
fn python_spelling(version_data: &VersionData, type_name: &str, depth: usize) -> Option<String> {
    if depth > 6 {
        return None;
    }
    let (module, class_name) = search_for_class_by_class_name(version_data, type_name)?;
    let class = version_data.get_class(module, class_name)?;

    if let Some(variants) = &class.enum_fields {
        let find = |name: &str| variants.iter().find_map(|m| m.get(name));
        if class_name.starts_with("Option") {
            let payload = find("Some")?.r#type.as_deref()?;
            find("None")?;
            return Some(format!("Optional[{}]", python_name(version_data, payload, depth + 1)));
        }
        if class_name.starts_with("Result") {
            let ok = find("Ok")?;
            let err = find("Err")?;
            let ok = ok
                .r#type
                .as_deref()
                .map_or_else(|| "None".to_string(), |t| python_name(version_data, t, depth + 1));
            let raises = match err.r#type.as_deref() {
                Some("String") => "AzulError".to_string(),
                Some(e) => format!("{e}Exception"),
                None => format!("{class_name}Exception"),
            };
            return Some(format!("{ok} (raises {raises})"));
        }
        return None;
    }

    let fields = class.struct_fields.as_ref()?;
    let field = |name: &str| fields.iter().find_map(|m| m.get(name));
    let element = field("ptr")?;
    let is_pointer = matches!(
        element.ref_kind,
        crate::api::RefKind::ConstPtr | crate::api::RefKind::MutPtr
    );
    if !is_pointer || field("len").is_none() {
        return None;
    }
    let is_vec = class_name.ends_with("Vec") && field("cap").is_some() && field("destructor").is_some();
    let is_slice = class_name.ends_with("VecSlice") && fields.iter().map(|m| m.len()).sum::<usize>() == 2;
    if !is_vec && !is_slice {
        return None;
    }
    if element.r#type == "u8" {
        return Some("bytes".to_string());
    }
    Some(format!("list[{}]", python_name(version_data, &element.r#type, depth + 1)))
}

/// A type as the Python binding names it: a Python builtin, a collection, or the class itself.
fn python_name(version_data: &VersionData, type_name: &str, depth: usize) -> String {
    match type_name {
        "String" => "str".to_string(),
        "bool" => "bool".to_string(),
        "f32" | "f64" => "float".to_string(),
        t if is_primitive_arg(t) => "int".to_string(),
        t => python_spelling(version_data, t, depth).unwrap_or_else(|| t.to_string()),
    }
}

/// A type reference: the class name links to its entry when the API declares
/// it, and the pointer/reference decoration around it is preserved.
///
/// The three-branch dance (primitive / known class / unknown) was written out
/// eight times in this file; every call site now shares one.
fn render_type(version_data: &VersionData, ty: &str) -> String {
    let (prefix, type_name, suffix) = analyze_type(ty);
    let ep = esc_attr(&prefix);
    let et = esc_attr(&type_name);
    let es = esc_attr(&suffix);
    let er = esc_attr(ty);
    if is_primitive_arg(&type_name) {
        return format!(
            "<span class=\"ap\" data-p=\"{ep}\" data-t=\"{et}\" data-s=\"{es}\" data-raw=\"{er}\">{er}</span>"
        );
    }
    match search_for_class_by_class_name(version_data, &type_name) {
        Some((_, class_name)) => {
            let ec = esc_attr(&class_name);
            let pre = if prefix.is_empty() {
                String::new()
            } else {
                format!("<span class=\"ax\" data-raw=\"{ep}\">{ep}</span>")
            };
            let suf = if suffix.is_empty() {
                String::new()
            } else {
                format!("<span class=\"ax\" data-raw=\"{es}\">{es}</span>")
            };
            // The Python view names a collection by its Python value (`list[Dom]`).
            let py = python_spelling(version_data, &type_name, 0)
                .map(|s| format!(" data-py=\"{}\"", esc_attr(&s)))
                .unwrap_or_default();
            format!(
                "{pre}<a href=\"#st.{type_name}\" class=\"at\" data-raw=\"{ec}\"{py}>{ec}</a>{suf}"
            )
        }
        None => format!(
            "<span class=\"ap\" data-p=\"{ep}\" data-t=\"{et}\" data-s=\"{es}\" data-raw=\"{er}\">{er}</span>"
        ),
    }
}

/// `1 variant` / `12 variants`.
fn count_label(n: usize, singular: &str) -> String {
    if n == 1 {
        format!("1 {singular}")
    } else {
        format!("{n} {singular}s")
    }
}

/// A collapsible group inside a class. Open unless told otherwise - the one
/// group that starts closed is an enum's variant list, which for the bigger
/// enums is a hundred lines of names between the reader and the next type.
fn group(summary: &str, body: &str, open: bool, extra_class: &str) -> String {
    if body.is_empty() {
        return String::new();
    }
    let open_attr = if open { " open" } else { "" };
    format!(
        "<details class=\"api-group{extra_class}\"{open_attr}><summary>{summary}</summary><div \
         class=\"api-group-body\">{body}</div></details>"
    )
}

fn generate_api_content(version_data: &VersionData) -> String {
    let mut html = String::new();
    html.push_str("<ul>\n");

    for (module_name, module) in by_priority(&version_data.api, |m| m.priority.unwrap_or(0.0)) {
        let mut body = String::new();
        if let Some(doc) = &module.doc {
            body.push_str(&render_doc_block("m", doc));
        }
        body.push_str("<ul>");
        for (class_name, class_data) in by_priority(&module.classes, |c| c.priority.unwrap_or(0.0))
        {
            body.push_str(&render_class(version_data, class_name, class_data));
        }
        body.push_str("</ul>");

        let open = if FOLDED_MODULES.contains(&module_name.as_str()) {
            ""
        } else {
            " open"
        };
        html.push_str("<li class=\"m\">");
        html.push_str(&format!(
            "<details class=\"api-mod\" id=\"m.{module_name}\"{open}><summary><h3><span \
             class=\"ak\" data-k=\"mod\">mod</span> <span class=\"an\" data-kind=\"mod\" \
             data-raw=\"{module_name}\">{module_name}</span></h3><span \
             class=\"api-n\">{}</span></summary>{body}</details>",
            count_label(module.classes.len(), "type"),
        ));
        html.push_str("</li>");
    }

    html.push_str("</ul>");
    html
}

/// One class: the heading is the summary, everything else is a group under it.
fn render_class(version_data: &VersionData, class_name: &str, class_data: &ClassData) -> String {
    let is_boxed_object = class_data.is_boxed_object;
    let treat_external_as_ptr = class_data.external.is_some() && is_boxed_object;
    let class_has_custom_destructor = class_data.custom_destructor.unwrap_or(false);
    let class_has_recursive_destructor = has_recursive_destructor(version_data, class_data);

    let destructor_warning =
        if class_has_custom_destructor || treat_external_as_ptr || class_has_recursive_destructor {
            "&nbsp;<span class=\"chd\">has destructor</span>"
        } else {
            ""
        };

    // What kind of thing is this, and what does its own body look like?
    let (li_class, kind_class, keyword, kind_key, body) =
        if let Some(enum_fields) = &class_data.enum_fields {
            let (keyword, kind_key) = if enum_is_union(enum_fields) {
                ("union enum", "union")
            } else {
                ("enum", "enum")
            };
            let mut rows = String::new();
            let mut count = 0usize;
            for variant_map in enum_fields {
                for (variant_name, variant_data) in variant_map {
                    count += 1;
                    if let Some(doc) = &variant_data.doc {
                        rows.push_str(&render_doc_block("v", doc));
                    }
                    let id = format!("v.{class_name}.{variant_name}");
                    let vn_html = format!(
                        "<span class=\"an\" data-kind=\"variant\" data-cls=\"{class_name}\" \
                         data-raw=\"{variant_name}\">{variant_name}</span>"
                    );
                    match &variant_data.r#type {
                        Some(variant_type) => rows.push_str(&format!(
                            "<p class=\"f\" id=\"{id}\">{vn_html}({})</p>",
                            render_type(version_data, variant_type)
                        )),
                        None => rows.push_str(&format!("<p class=\"f\" id=\"{id}\">{vn_html}</p>")),
                    }
                }
            }
            // The one group that starts CLOSED: some of these run to a hundred
            // variants, and a reader scrolling for the next type should not have
            // to scroll through all of them. Search still lands inside - the
            // reveal script opens whatever ancestor is holding the anchor.
            let body = group(
                &count_label(count, "variant"),
                &rows,
                false,
                " api-variants",
            );
            ("st e pbi", "api-enum", keyword, kind_key, body)
        } else if let Some(struct_fields) = &class_data.struct_fields {
            let mut rows = String::new();
            let mut count = 0usize;
            for field_map in struct_fields {
                for (field_name, field_data) in field_map {
                    count += 1;
                    if let Some(doc) = &field_data.doc {
                        rows.push_str(&render_doc_block("f", doc));
                    }
                    rows.push_str(&format!(
                        "<p class=\"f\" id=\"f.{class_name}.{field_name}\"><span class=\"an\" \
                         data-kind=\"field\" data-raw=\"{field_name}\">{field_name}</span>: {}</p>",
                        render_type(version_data, &field_data.r#type)
                    ));
                }
            }
            let body = group(&count_label(count, "field"), &rows, true, "");
            ("st s pbi", "api-struct", "struct", "struct", body)
        } else if let Some(callback_typedef) = &class_data.callback_typedef {
            let mut rows = String::new();
            for arg in &callback_typedef.fn_args {
                if let Some(doc) = &arg.doc {
                    rows.push_str(&render_doc_block("arg", doc));
                }
                let name_html = match &arg.name {
                    Some(name) => format!(
                        "<span class=\"an\" data-kind=\"arg\" data-raw=\"{name}\">{name}</span>: "
                    ),
                    None => String::new(),
                };
                let ref_prefix = arg.ref_kind.to_rust_prefix();
                let ref_html = if ref_prefix.is_empty() {
                    String::new()
                } else {
                    let ep = esc_attr(ref_prefix);
                    format!("<span class=\"ax\" data-raw=\"{ep}\">{ep}</span> ")
                };
                rows.push_str(&format!(
                    "<p class=\"fnty arg\"><span class=\"ak\" data-k=\"arg\">arg</span> \
                     {name_html}{ref_html}{}</p>",
                    render_type(version_data, &arg.r#type)
                ));
            }
            if let Some(returns) = &callback_typedef.returns {
                if let Some(doc) = &returns.doc {
                    rows.push_str(&render_doc_block("ret", doc));
                }
                rows.push_str(&format!(
                    "<p class=\"fnty ret\"><span class=\"ar\" \
                     data-raw=\"-&gt;\">-&gt;</span>&nbsp;{}</p>",
                    render_type(version_data, &returns.r#type)
                ));
            }
            let body = group("signature", &rows, true, "");
            ("pbi fnty", "api-fnty", "fnptr", "fnptr", body)
        } else if class_data.constructors.is_some() || class_data.functions.is_some() {
            // Methods only - no fields to show, but the class still gets an entry.
            ("st s pbi", "api-struct", "struct", "struct", String::new())
        } else {
            return String::new();
        };

    let mut inner = String::new();
    if let Some(doc) = &class_data.doc {
        inner.push_str(&render_doc_block("class", doc));
    }
    inner.push_str(&body);

    if let Some(constructors) = &class_data.constructors {
        let mut rows = String::from("<ul>");
        for (ctor_name, ctor) in by_priority(constructors, |c| c.priority.unwrap_or(0.0)) {
            rows.push_str(&render_member(
                version_data,
                class_name,
                ctor_name,
                ctor,
                "cn",
                "constructor",
            ));
        }
        rows.push_str("</ul>");
        inner.push_str(&group(
            &count_label(constructors.len(), "constructor"),
            &rows,
            true,
            "",
        ));
    }

    if let Some(functions) = &class_data.functions {
        let mut rows = String::from("<ul>");
        for (fn_name, function) in by_priority(functions, |f| f.priority.unwrap_or(0.0)) {
            rows.push_str(&render_member(
                version_data,
                class_name,
                fn_name,
                function,
                "fn",
                "fn",
            ));
        }
        rows.push_str("</ul>");
        inner.push_str(&group(
            &count_label(functions.len(), "method"),
            &rows,
            true,
            "",
        ));
    }

    // The Python binding has no class for a collection: its view of the page hides the entry.
    let li_class = if python_spelling(version_data, class_name, 0).is_some() {
        format!("{li_class} py-native")
    } else {
        li_class.to_string()
    };
    format!(
        "<li class=\"{li_class}\"><details class=\"api-class {kind_class}\" \
         id=\"st.{class_name}\" open><summary><h4><span class=\"ak\" \
         data-k=\"{kind_key}\">{keyword}</span> <span class=\"at\" \
         data-raw=\"{class_name}\">{class_name}</span></h4>{destructor_warning}</summary>{inner}</details></li>"
    )
}

/// A constructor or a method: signature rows under a linkable header.
fn render_member(
    version_data: &VersionData,
    class_name: &str,
    member_name: &str,
    member: &crate::api::FunctionData,
    css_class: &str,
    keyword: &str,
) -> String {
    let mut out = String::new();
    if let Some(doc) = &member.doc {
        out.push_str(&render_doc_block(css_class, doc));
    }
    out.push_str(&format!(
        "<li class=\"{css_class}\" id=\"{class_name}.{member_name}\"><p><span class=\"ak\" \
         data-k=\"{css_class}\">{keyword}</span> <a href=\"#{class_name}.{member_name}\" \
         class=\"am\" data-kind=\"{css_class}\" data-cls=\"{class_name}\" \
         data-raw=\"{member_name}\">{member_name}</a>:</p><ul>"
    ));

    // `self`, when the API declares one, reads first.
    let mut self_arg = String::new();
    let mut self_raw = String::new();
    for arg_map in &member.fn_args {
        for (arg_name, arg_type) in arg_map {
            if arg_name == "self" {
                self_raw = arg_type.clone();
                self_arg = match arg_type.as_str() {
                    "value" => "self".to_string(),
                    "ref" => "&self".to_string(),
                    "refmut" => "&mut self".to_string(),
                    _ => String::new(),
                };
            }
        }
    }
    if !self_arg.is_empty() {
        out.push_str(&format!(
            "<li><p class=\"arg aself\" data-self=\"{self_raw}\" \
             data-cls=\"{class_name}\">{self_arg}</p></li>"
        ));
    }

    for arg_map in &member.fn_args {
        for (arg_name, arg_type) in arg_map {
            if arg_name == "self" {
                continue;
            }
            out.push_str("<li>");
            if let Some(doc) = member.arg_docs.as_ref().and_then(|m| m.get(arg_name)) {
                out.push_str(&render_doc_block("arg", doc));
            }
            out.push_str(&format!(
                "<p class=\"arg\"><span class=\"ak\" data-k=\"arg\">arg</span> <span \
                 class=\"an\" data-kind=\"arg\" data-raw=\"{arg_name}\">{arg_name}</span>: {}</p></li>",
                render_type(version_data, arg_type)
            ));
        }
    }

    match &member.returns {
        Some(returns) => {
            out.push_str("<li>");
            if let Some(doc) = &returns.doc {
                out.push_str(&render_doc_block("ret", doc));
            }
            out.push_str(&format!(
                "<p class=\"{css_class} ret\"><span class=\"ar\" \
                 data-raw=\"-&gt;\">-&gt;</span>&nbsp;{}</p>",
                render_type(version_data, &returns.r#type)
            ));
            out.push_str("</li>");
        }
        // A constructor with no declared return builds its own class.
        None if css_class == "cn" => out.push_str(&format!(
            "<li><p class=\"ret\"><span class=\"ar\" \
             data-raw=\"-&gt;\">-&gt;</span>&nbsp;<a href=\"#st.{class_name}\" class=\"at\" \
             data-raw=\"{class_name}\">{class_name}</a></p></li>"
        )),
        None => {}
    }

    out.push_str("</ul></li>");
    out
}

/// Deep links have to survive the collapsing.
///
/// A `<details>` that is closed hides its content from layout, so the browser
/// scrolls to nothing when a link points inside one. This opens every
/// `<details>` on the path to the target (the target included) and re-scrolls,
/// which is what makes a search hit on an enum variant land on the variant.
/// Printing opens everything, since a closed section prints as its summary.
fn reveal_script() -> String {
    r#"<script>
(function () {
  function reveal() {
    var id = decodeURIComponent((location.hash || '').slice(1));
    if (!id) return;
    var el = document.getElementById(id);
    if (!el) return;
    for (var n = el; n; n = n.parentElement) {
      if (n.tagName === 'DETAILS') n.open = true;
    }
    el.scrollIntoView({ behavior: 'auto', block: 'start' });
  }
  window.addEventListener('hashchange', reveal);
  if (document.readyState !== 'loading') reveal();
  else document.addEventListener('DOMContentLoaded', reveal);

  var reopened = [];
  window.addEventListener('beforeprint', function () {
    reopened = [];
    document.querySelectorAll('#api details:not([open])').forEach(function (d) {
      reopened.push(d);
      d.open = true;
    });
  });
  window.addEventListener('afterprint', function () {
    reopened.forEach(function (d) { d.open = false; });
    reopened = [];
  });
})();
</script>"#
        .to_string()
}

/// Client-side language syntax transformer subscribed to the shared `AzulLangPicker` widget.
fn api_language_script() -> String {
    r#"<script>
(function () {
  var cache = null;
  var appliedLang = 'rust';

  function toCamel(s) {
    if (!s || /^_\d+$/.test(s)) return s;
    var out = s.replace(/_([a-zA-Z0-9])/g, function (_, c) { return c.toUpperCase(); });
    return out.charAt(0).toLowerCase() + out.slice(1);
  }
  function toPascal(s) {
    if (!s || /^_\d+$/.test(s)) return s;
    return s.split('_').filter(Boolean).map(function (p) {
      return p.charAt(0).toUpperCase() + p.slice(1);
    }).join('');
  }
  function toSnake(s) {
    if (!s) return s;
    return s.replace(/([a-z0-9])([A-Z])/g, '$1_$2').toLowerCase();
  }

  var LANG_SPECS = {
    rust: {
      kw: { mod: 'mod', struct: 'struct', enum: 'enum', union: 'union enum', fnptr: 'fnptr', cn: 'constructor', fn: 'fn', arg: 'arg' },
      cls: 'raw', method: 'raw', ctor: 'raw', field: 'raw', arg: 'raw', variant: 'raw', mod: 'raw', arrow: '->', selfMode: 'rust', refMode: 'rust', prim: 'rust'
    },
    c: {
      kw: { mod: 'module', struct: 'typedef struct', enum: 'typedef enum', union: 'typedef union', fnptr: 'typedef fn', cn: 'fn', fn: 'fn', arg: 'arg' },
      cls: 'az', method: 'c_sym', ctor: 'c_sym', field: 'snake', arg: 'snake', variant: 'c_enum', mod: 'snake', arrow: '->', selfMode: 'c', refMode: 'c', prim: 'c'
    },
    cpp03: {
      kw: { mod: 'namespace', struct: 'class', enum: 'enum', union: 'struct', fnptr: 'typedef', cn: 'static', fn: 'method', arg: 'arg' },
      cls: 'pascal', method: 'snake', ctor: 'snake', field: 'snake', arg: 'snake', variant: 'pascal', mod: 'snake', arrow: '->', selfMode: 'this', refMode: 'cpp', prim: 'cpp'
    },
    cpp11: {
      kw: { mod: 'namespace', struct: 'class', enum: 'enum class', union: 'struct', fnptr: 'using', cn: 'static', fn: 'method', arg: 'arg' },
      cls: 'pascal', method: 'snake', ctor: 'snake', field: 'snake', arg: 'snake', variant: 'pascal', mod: 'snake', arrow: '->', selfMode: 'this', refMode: 'cpp', prim: 'cpp'
    },
    python: {
      kw: { mod: 'module', struct: 'class', enum: 'enum', union: 'class', fnptr: 'Callable', cn: '@staticmethod def', fn: 'def', arg: 'param' },
      cls: 'pascal', method: 'snake', ctor: 'snake', field: 'snake', arg: 'snake', variant: 'pascal', mod: 'snake', arrow: '->', selfMode: 'self', refMode: 'strip', prim: 'python'
    },
    csharp: {
      kw: { mod: 'namespace', struct: 'class', enum: 'enum', union: 'abstract record', fnptr: 'delegate', cn: 'public static', fn: 'public', arg: 'arg' },
      cls: 'pascal', method: 'pascal', ctor: 'pascal', field: 'pascal', arg: 'camel', variant: 'pascal', mod: 'pascal', arrow: ':', selfMode: 'this', refMode: 'strip', prim: 'csharp'
    },
    java: {
      kw: { mod: 'package', struct: 'class', enum: 'enum', union: 'sealed class', fnptr: '@FunctionalInterface', cn: 'public static', fn: 'public', arg: 'arg' },
      cls: 'pascal', method: 'camel', ctor: 'camel', field: 'camel', arg: 'camel', variant: 'pascal', mod: 'snake', arrow: ':', selfMode: 'this', refMode: 'strip', prim: 'java'
    },
    kotlin: {
      kw: { mod: 'package', struct: 'class', enum: 'enum class', union: 'sealed class', fnptr: 'typealias', cn: 'fun', fn: 'fun', arg: 'val' },
      cls: 'pascal', method: 'camel', ctor: 'camel', field: 'camel', arg: 'camel', variant: 'pascal', mod: 'snake', arrow: ':', selfMode: 'this', refMode: 'strip', prim: 'kotlin'
    },
    scala: {
      kw: { mod: 'package', struct: 'class', enum: 'enum', union: 'sealed trait', fnptr: 'type', cn: 'def', fn: 'def', arg: 'val' },
      cls: 'pascal', method: 'camel', ctor: 'camel', field: 'camel', arg: 'camel', variant: 'pascal', mod: 'snake', arrow: ':', selfMode: 'this', refMode: 'strip', prim: 'kotlin'
    },
    node: {
      kw: { mod: 'namespace', struct: 'class', enum: 'enum', union: 'type', fnptr: 'type', cn: 'static', fn: 'method', arg: 'param' },
      cls: 'pascal', method: 'camel', ctor: 'camel', field: 'camel', arg: 'camel', variant: 'pascal', mod: 'snake', arrow: ':', selfMode: 'this', refMode: 'strip', prim: 'ts'
    },
    swift: {
      kw: { mod: 'module', struct: 'struct', enum: 'enum', union: 'enum', fnptr: 'typealias', cn: 'static func', fn: 'func', arg: 'param' },
      cls: 'pascal', method: 'camel', ctor: 'camel', field: 'camel', arg: 'camel', variant: 'camel', mod: 'pascal', arrow: '->', selfMode: 'self', refMode: 'strip', prim: 'swift'
    },
    go: {
      kw: { mod: 'package', struct: 'type struct', enum: 'type enum', union: 'type union', fnptr: 'type func', cn: 'func', fn: 'func', arg: 'arg' },
      cls: 'pascal', method: 'pascal', ctor: 'go_ctor', field: 'pascal', arg: 'camel', variant: 'go_enum', mod: 'snake', arrow: ':', selfMode: 'go', refMode: 'go', prim: 'go'
    },
    zig: {
      kw: { mod: 'const ns', struct: 'struct', enum: 'enum', union: 'union(enum)', fnptr: 'fn', cn: 'pub fn', fn: 'pub fn', arg: 'arg' },
      cls: 'pascal', method: 'camel', ctor: 'camel', field: 'snake', arg: 'snake', variant: 'pascal', mod: 'snake', arrow: '->', selfMode: 'self', refMode: 'zig', prim: 'zig'
    },
    d: {
      kw: { mod: 'module', struct: 'class', enum: 'enum', union: 'struct', fnptr: 'alias', cn: 'static', fn: 'method', arg: 'arg' },
      cls: 'pascal', method: 'camel', ctor: 'camel', field: 'camel', arg: 'camel', variant: 'camel', mod: 'snake', arrow: '->', selfMode: 'this', refMode: 'strip', prim: 'c'
    },
    crystal: {
      kw: { mod: 'module', struct: 'class', enum: 'enum', union: 'class', fnptr: 'alias', cn: 'def self.', fn: 'def', arg: 'arg' },
      cls: 'pascal', method: 'snake', ctor: 'snake', field: 'snake', arg: 'snake', variant: 'pascal', mod: 'pascal', arrow: ':', selfMode: 'self', refMode: 'strip', prim: 'crystal'
    },
    ruby: {
      kw: { mod: 'module', struct: 'class', enum: 'module', union: 'class', fnptr: 'Proc', cn: 'def self.', fn: 'def', arg: 'arg' },
      cls: 'pascal', method: 'snake', ctor: 'snake', field: 'snake', arg: 'snake', variant: 'pascal', mod: 'pascal', arrow: '->', selfMode: 'self', refMode: 'strip', prim: 'ruby'
    },
    lua: {
      kw: { mod: 'module', struct: 'class', enum: 'enum', union: 'class', fnptr: 'callback', cn: 'function', fn: 'function', arg: 'arg' },
      cls: 'pascal', method: 'snake', ctor: 'snake', field: 'snake', arg: 'snake', variant: 'pascal', mod: 'snake', arrow: '->', selfMode: 'self', refMode: 'strip', prim: 'ts'
    },
    ocaml: {
      kw: { mod: 'module', struct: 'type', enum: 'type', union: 'type', fnptr: 'type', cn: 'val', fn: 'val', arg: 'arg' },
      cls: 'pascal', method: 'snake', ctor: 'snake', field: 'snake', arg: 'snake', variant: 'pascal', mod: 'pascal', arrow: ':', selfMode: 'self', refMode: 'strip', prim: 'ocaml'
    },
    haskell: {
      kw: { mod: 'module', struct: 'data', enum: 'data', union: 'data', fnptr: 'type', cn: 'val', fn: 'val', arg: 'arg' },
      cls: 'pascal', method: 'camel', ctor: 'camel', field: 'camel', arg: 'camel', variant: 'pascal', mod: 'pascal', arrow: '->', selfMode: 'self', refMode: 'strip', prim: 'haskell'
    },
    pascal: {
      kw: { mod: 'unit', struct: 'class', enum: 'enum', union: 'record', fnptr: 'procedure', cn: 'class function', fn: 'function', arg: 'arg' },
      cls: 'pascal_t', method: 'pascal', ctor: 'pascal', field: 'pascal', arg: 'pascal', variant: 'az_pascal', mod: 'pascal', arrow: ':', selfMode: 'self', refMode: 'strip', prim: 'pascal'
    },
    fortran: {
      kw: { mod: 'module', struct: 'type', enum: 'enum', union: 'type', fnptr: 'abstract interface', cn: 'function', fn: 'function', arg: 'arg' },
      cls: 'fortran_t', method: 'fortran_fn', ctor: 'fortran_fn', field: 'snake', arg: 'snake', variant: 'go_enum', mod: 'snake', arrow: 'result', selfMode: 'self', refMode: 'strip', prim: 'fortran'
    }
  };
  ['cpp14', 'cpp17', 'cpp20', 'cpp23'].forEach(function (v) { LANG_SPECS[v] = LANG_SPECS.cpp11; });

  var PRIM_MAPS = {
    c: { u8:'uint8_t', u16:'uint16_t', u32:'uint32_t', u64:'uint64_t', usize:'size_t', i8:'int8_t', i16:'int16_t', i32:'int32_t', i64:'int64_t', isize:'ptrdiff_t', f32:'float', f64:'double', bool:'bool', c_void:'void', str:'const char*' },
    cpp: { u8:'uint8_t', u16:'uint16_t', u32:'uint32_t', u64:'uint64_t', usize:'std::size_t', i8:'int8_t', i16:'int16_t', i32:'int32_t', i64:'int64_t', isize:'std::ptrdiff_t', f32:'float', f64:'double', bool:'bool', c_void:'void', str:'std::string_view' },
    python: { u8:'int', u16:'int', u32:'int', u64:'int', usize:'int', i8:'int', i16:'int', i32:'int', i64:'int', isize:'int', f32:'float', f64:'float', bool:'bool', c_void:'int', str:'str' },
    csharp: { u8:'byte', u16:'ushort', u32:'uint', u64:'ulong', usize:'nuint', i8:'sbyte', i16:'short', i32:'int', i64:'long', isize:'nint', f32:'float', f64:'double', bool:'bool', c_void:'IntPtr', str:'string' },
    java: { u8:'byte', u16:'short', u32:'int', u64:'long', usize:'long', i8:'byte', i16:'short', i32:'int', i64:'long', isize:'long', f32:'float', f64:'double', bool:'boolean', c_void:'long', str:'String' },
    kotlin: { u8:'UByte', u16:'UShort', u32:'UInt', u64:'ULong', usize:'ULong', i8:'Byte', i16:'Short', i32:'Int', i64:'Long', isize:'Long', f32:'Float', f64:'Double', bool:'Boolean', c_void:'Long', str:'String' },
    ts: { u8:'number', u16:'number', u32:'number', u64:'bigint', usize:'number', i8:'number', i16:'number', i32:'number', i64:'bigint', isize:'number', f32:'number', f64:'number', bool:'boolean', c_void:'number', str:'string' },
    swift: { u8:'UInt8', u16:'UInt16', u32:'UInt32', u64:'UInt64', usize:'UInt', i8:'Int8', i16:'Int16', i32:'Int32', i64:'Int64', isize:'Int', f32:'Float', f64:'Double', bool:'Bool', c_void:'UnsafeMutableRawPointer', str:'String' },
    go: { u8:'uint8', u16:'uint16', u32:'uint32', u64:'uint64', usize:'uintptr', i8:'int8', i16:'int16', i32:'int32', i64:'int64', isize:'int', f32:'float32', f64:'float64', bool:'bool', c_void:'unsafe.Pointer', str:'string' },
    zig: { u8:'u8', u16:'u16', u32:'u32', u64:'u64', usize:'usize', i8:'i8', i16:'i16', i32:'i32', i64:'i64', isize:'isize', f32:'f32', f64:'f64', bool:'bool', c_void:'anyopaque', str:'[]const u8' },
    crystal: { u8:'UInt8', u16:'UInt16', u32:'UInt32', u64:'UInt64', usize:'LibC::SizeT', i8:'Int8', i16:'Int16', i32:'Int32', i64:'Int64', isize:'LibC::SSizeT', f32:'Float32', f64:'Float64', bool:'Bool', c_void:'Pointer(Void)', str:'String' },
    ruby: { u8:'Integer', u16:'Integer', u32:'Integer', u64:'Integer', usize:'Integer', i8:'Integer', i16:'Integer', i32:'Integer', i64:'Integer', isize:'Integer', f32:'Float', f64:'Float', bool:'Boolean', c_void:'Integer', str:'String' },
    ocaml: { u8:'int', u16:'int', u32:'int32', u64:'int64', usize:'nativeint', i8:'int', i16:'int', i32:'int32', i64:'int64', isize:'nativeint', f32:'float', f64:'float', bool:'bool', c_void:'nativeint', str:'string' },
    haskell: { u8:'Word8', u16:'Word16', u32:'Word32', u64:'Word64', usize:'CSize', i8:'Int8', i16:'Int16', i32:'Int32', i64:'Int64', isize:'Int', f32:'Float', f64:'Double', bool:'Bool', c_void:'Ptr ()', str:'String' },
    pascal: { u8:'Byte', u16:'Word', u32:'Cardinal', u64:'UInt64', usize:'NativeUInt', i8:'ShortInt', i16:'SmallInt', i32:'Integer', i64:'Int64', isize:'NativeInt', f32:'Single', f64:'Double', bool:'Boolean', c_void:'Pointer', str:'String' },
    fortran: { u8:'integer(c_int8_t)', u16:'integer(c_int16_t)', u32:'integer(c_int32_t)', u64:'integer(c_int64_t)', usize:'integer(c_size_t)', i8:'integer(c_int8_t)', i16:'integer(c_int16_t)', i32:'integer(c_int32_t)', i64:'integer(c_int64_t)', isize:'integer(c_intptr_t)', f32:'real(c_float)', f64:'real(c_double)', bool:'logical(c_bool)', c_void:'type(c_ptr)', str:'character(len=*)' }
  };

  function formatClass(spec, raw) {
    switch (spec.cls) {
      case 'az': return 'Az' + raw;
      case 'pascal_t': return 'T' + raw;
      case 'fortran_t': return toSnake(raw) + '_t';
      default: return raw;
    }
  }

  function formatIdent(mode, raw, cls) {
    switch (mode) {
      case 'camel': return toCamel(raw);
      case 'pascal': return toPascal(raw);
      case 'snake': return toSnake(raw);
      case 'c_sym': return 'Az' + cls + '_' + toCamel(raw);
      case 'c_enum': return 'Az' + cls + '_' + raw;
      case 'go_ctor': return cls + toPascal(raw);
      case 'go_enum': return cls + '_' + raw;
      case 'az_pascal': return 'az' + toPascal(raw);
      case 'fortran_fn': return toSnake(cls) + '_' + toSnake(raw);
      default: return raw;
    }
  }

  function formatRef(mode, raw) {
    if (mode === 'rust') return raw;
    if (mode === 'strip') return '';
    if (mode === 'c' || mode === 'cpp') {
      if (raw.indexOf('const') !== -1 || raw === '&') return 'const ';
      return '';
    }
    if (mode === 'go') {
      return raw.indexOf('&') !== -1 || raw.indexOf('*') !== -1 ? '*' : '';
    }
    if (mode === 'zig') {
      if (raw === '*const ') return '*const ';
      if (raw === '*mut ') return '*';
      return raw;
    }
    return raw;
  }

  function formatPrimitive(spec, el) {
    if (spec.prim === 'rust') return el.getAttribute('data-raw');
    var p = el.getAttribute('data-p') || '';
    var t = el.getAttribute('data-t') || '';
    var s = el.getAttribute('data-s') || '';
    var map = PRIM_MAPS[spec.prim];
    var mapped = (map && map[t]) ? map[t] : t;
    if (t === 'c_void' && p.indexOf('*') !== -1) {
      if (spec.prim === 'c' || spec.prim === 'cpp') {
        return p.indexOf('const') !== -1 ? 'const void*' : 'void*';
      }
      if (spec.prim === 'csharp') return 'IntPtr';
      if (spec.prim === 'go') return 'unsafe.Pointer';
      if (spec.prim === 'python') return 'int';
      if (spec.prim === 'zig') return p.indexOf('const') !== -1 ? '?*const anyopaque' : '?*anyopaque';
      if (spec.prim === 'pascal') return 'Pointer';
      if (spec.prim === 'fortran') return 'type(c_ptr)';
      if (spec.prim === 'swift') return p.indexOf('const') !== -1 ? 'UnsafeRawPointer' : 'UnsafeMutableRawPointer';
      if (spec.prim === 'java' || spec.prim === 'kotlin') return spec.prim === 'java' ? 'long' : 'Long';
      if (spec.prim === 'ts') return 'number';
    }
    var pre = formatRef(spec.refMode, p);
    var suf = ((spec.prim === 'c' || spec.prim === 'cpp') && p.indexOf('*') !== -1) ? '*' : s;
    return pre + mapped + suf;
  }

  function formatSelf(spec, rawSelf, cls) {
    if (spec.selfMode === 'rust') {
      if (rawSelf === 'value') return 'self';
      if (rawSelf === 'ref') return '&self';
      if (rawSelf === 'refmut') return '&mut self';
      return '';
    }
    if (spec.selfMode === 'this') return 'this';
    if (spec.selfMode === 'self') return 'self';
    if (spec.selfMode === 'c') {
      return rawSelf === 'ref' ? 'const Az' + cls + '* self' : 'Az' + cls + '* self';
    }
    if (spec.selfMode === 'go') return 'self *' + cls;
    return 'self';
  }

  function buildCache() {
    if (cache) return cache;
    cache = {
      ak: [].slice.call(document.querySelectorAll('#api .ak')),
      an: [].slice.call(document.querySelectorAll('#api .an, .api-jump .an')),
      at: [].slice.call(document.querySelectorAll('#api .at, .api-jump .at')),
      am: [].slice.call(document.querySelectorAll('#api .am')),
      ap: [].slice.call(document.querySelectorAll('#api .ap')),
      ax: [].slice.call(document.querySelectorAll('#api .ax')),
      ar: [].slice.call(document.querySelectorAll('#api .ar')),
      aself: [].slice.call(document.querySelectorAll('#api .aself'))
    };
    return cache;
  }

  function applyLanguageSyntax(lang) {
    if (!document.getElementById('api')) return;
    if (lang === appliedLang && lang === 'rust' && !cache) return;
    var spec = LANG_SPECS[lang] || LANG_SPECS.rust;
    appliedLang = LANG_SPECS[lang] ? lang : 'rust';
    var c = buildCache();
    var i, el;
    for (i = 0; i < c.ak.length; i++) {
      el = c.ak[i];
      el.textContent = spec.kw[el.getAttribute('data-k')] || el.getAttribute('data-k');
    }
    for (i = 0; i < c.at.length; i++) {
      el = c.at[i];
      // Python has no class for an option, a vec or a result: it names the value (`list[Dom]`).
      var py = lang === 'python' ? el.getAttribute('data-py') : null;
      el.textContent = py || formatClass(spec, el.getAttribute('data-raw'));
    }
    var natives = document.querySelectorAll('#api li.py-native');
    for (i = 0; i < natives.length; i++) {
      natives[i].style.display = lang === 'python' ? 'none' : '';
    }
    for (i = 0; i < c.am.length; i++) {
      el = c.am[i];
      var kind = el.getAttribute('data-kind');
      el.textContent = formatIdent(kind === 'cn' ? spec.ctor : spec.method, el.getAttribute('data-raw'), el.getAttribute('data-cls'));
    }
    for (i = 0; i < c.an.length; i++) {
      el = c.an[i];
      var ikind = el.getAttribute('data-kind');
      el.textContent = formatIdent(spec[ikind] || 'raw', el.getAttribute('data-raw'), el.getAttribute('data-cls') || '');
    }
    for (i = 0; i < c.ap.length; i++) {
      c.ap[i].textContent = formatPrimitive(spec, c.ap[i]);
    }
    for (i = 0; i < c.ax.length; i++) {
      el = c.ax[i];
      el.textContent = formatRef(spec.refMode, el.getAttribute('data-raw'));
    }
    for (i = 0; i < c.ar.length; i++) {
      c.ar[i].textContent = spec.arrow;
    }
    for (i = 0; i < c.aself.length; i++) {
      el = c.aself[i];
      el.textContent = formatSelf(spec, el.getAttribute('data-self'), el.getAttribute('data-cls'));
    }
  }

  if (window.AzulLangPicker) {
    window.AzulLangPicker.onChange(function (lang) {
      applyLanguageSyntax(lang);
    });
  }
})();
</script>"#
        .to_string()
}

/// Generate a combined API index page (version selector).
pub fn generate_api_index(api_data: &ApiData) -> String {
    let title = "Select API version".to_string();

    let lang_bar = api_data
        .get_latest_version_str()
        .and_then(|v| api_data.get_version(v))
        .map(|vd| {
            crate::docgen::render_language_picker_widget(&vd.installation, " api-lang-bar", "")
        })
        .unwrap_or_default();

    // Version selector: same links as before ({UI_PATH}/api/<version>),
    // rendered as azlin docs cards. Ordering = get_sorted_versions, unchanged.
    let mut content = String::new();
    for version in api_data.get_sorted_versions() {
        content.push_str(&format!(
            // The version IS the destination, so the whole card is the link -
            // same treatment as the releases overview.
            "<a class=\"guide-card-btn\" href=\"{}/api/{}\">v{}</a>\n",
            UI_PATH, version, version
        ));
    }

    let prism_script = crate::docgen::get_prism_script();
    let search_script = crate::docgen::get_search_init(crate::docgen::PageKind::Api);
    let lang_picker_script = crate::docgen::get_language_picker_script();
    let lang_script = api_language_script();

    let main_html = format!(
        r#"<section class="docs-hero">
      <div class="container">
        <h1>{title}</h1>
      </div>
    </section>
    <section class="docs-body">
      <div class="container">
        <div class="docs-content docs-wide">
{lang_bar}
          <div class="guide-grid api-version-grid">
          {content}
          </div>
        </div>
      </div>
    </section>"#
    );

    let page = crate::docgen::AzlinPage {
        title,
        active_nav: "api",
        head_extra: format!("{prism_script}\n{search_script}\n{lang_picker_script}\n{lang_script}"),
        page_css: Some(crate::live_templates::join(&[
            ("docs-api.css", include_str!("../../templates/docs-api.css")),
            (
                "docs-guide.css",
                include_str!("../../templates/docs-guide.css"),
            ),
        ])),
        main_html,
    };

    crate::docgen::azlin_page(&page, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_pages_render_shared_language_picker_and_syntax_tokens() {
        let json = serde_json::json!({
            "0.2.0": {
                "apiversion": 1,
                "git": "",
                "date": "",
                "installation": {
                    "languages": {
                        "rust": {"displayName": "Rust"},
                        "python": {"displayName": "Python"},
                        "csharp": {"displayName": "C#"}
                    }
                },
                "api": {
                    "dom": {
                        "classes": {
                            "Dom": {
                                "constructors": {
                                    "create_body": {
                                        "fn_args": []
                                    }
                                },
                                "functions": {
                                    "with_child": {
                                        "fn_args": [{"self": "value"}, {"child": "Dom"}],
                                        "returns": {"type": "Dom"}
                                    }
                                }
                            }
                        }
                    }
                }
            }
        });
        let api_data: ApiData = serde_json::from_value(json).expect("sample api parses");

        let api_html = generate_api_html(&api_data, "0.2.0");
        assert!(api_html.contains("class=\"tab-bar api-lang-bar\""));
        assert!(api_html.contains("onclick=\"selectLanguage('csharp')\""));
        assert!(api_html.contains("localStorage.getItem('azul-lang')"));
        assert!(api_html.contains("behavior: 'auto'"));
        assert!(!api_html.contains("behavior: 'smooth'"));
        assert!(api_html.contains("data-k=\"fn\""));
        assert!(api_html.contains("data-raw=\"with_child\""));

        let index_html = generate_api_index(&api_data);
        assert!(index_html.contains("class=\"tab-bar api-lang-bar\""));
        assert!(index_html.contains("selectLanguage"));
    }
}
