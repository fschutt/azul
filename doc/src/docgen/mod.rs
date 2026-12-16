mod agentic;
mod apidocs;
pub mod app_copy;
pub mod apps;
pub mod blog;
pub mod blog_header;
pub mod closing_band;
pub mod display_p3;
pub mod embed;
pub mod example_block;
pub mod favicon;
pub mod notify;
pub mod orb;
pub mod docs_chrome;
pub mod donate;
pub mod dropcap;
pub mod guide;
pub mod hero_devices;
pub mod html_scan;
pub mod img_dims;
pub mod markdown;
pub mod markdown_lines;
pub mod product_docs;
pub mod product_page;
pub mod release_downloads;
pub mod sharedot_hero;
mod search;
mod serde_defaults;
pub mod site_map;
pub mod site_nav;
pub mod site_pictures;
pub mod site_screens;
pub mod site_urls;
pub mod widgets;
pub use site_urls::{absolute_url, site_relative};
pub mod storage_pages;
pub mod sync_sdk;
pub mod tool_docs;
pub mod tool_pages;
use std::{collections::BTreeMap, path::Path};

use serde_derive::{Deserialize, Serialize};

use crate::{
    api::{ApiData, Language, LoadedExample},
    l10n,
};

// Site path configuration. To rename azul.rs -> azlin.io, or relocate the docs
// under a different sub-path, change SITE_ROOT / UI_PATH here: every asset URL,
// sidebar link, search source and font path derives from them, so a move never
// silently breaks the CSS/asset links again. (HTML_ROOT is kept as the
// fully-qualified docs root; the test below guards it against drift.)
pub const SITE_ROOT: &str = "https://azul.rs";
/// Sub-path the docs/UI site is served under. The marketing landing lives at the
/// domain root; the whole generated docs site lives under SITE_ROOT + UI_PATH.
pub const UI_PATH: &str = "/ui";
/// Fully-qualified root of the generated docs/UI site (`SITE_ROOT` + `UI_PATH`), for text that
/// leaves the site: the agent files and the commands a reader copies. Links and images on a page
/// start at `UI_PATH` instead. See `site_urls`.
pub const HTML_ROOT: &str = "https://azul.rs/ui";

#[test]
fn html_root_matches_site_and_ui() {
    assert_eq!(HTML_ROOT, format!("{SITE_ROOT}{UI_PATH}"));
}

/// Generate all documentation files
///
/// # Arguments
/// * `inline_css` - If true, CSS will be inlined into index.html to prevent FOUC. If false, only a
///   link to main.css is used (faster for development).
/// * `hostname` - Base URL used to interpolate `$HOSTNAME` markers inside
///   installation commands. Production: `https://azul.rs`;
///   debug deploy: `http://localhost:8000`.
pub fn generate_docs(
    api_data: &ApiData,
    imageoutput_path: &Path,
    imageoutput_url: &str,
    inline_css: bool,
    hostname: &str,
) -> anyhow::Result<BTreeMap<String, String>> {
    let mut docs = BTreeMap::new();

    // Generate main index.html
    docs.insert(
        "index.html".to_string(),
        generate_index_html(
            api_data,
            imageoutput_path,
            imageoutput_url,
            inline_css,
            hostname,
        )?,
    );

    // Generate API documentation for each version: the index, one page for each
    // module (a long module has several), and the map from a class to its page.
    for version in api_data.get_sorted_versions() {
        docs.extend(apidocs::generate_api_site(api_data, &version));

        // Per-version client-side search index. Consumed by azul-search.js
        // and small enough (~tens of KB gzipped) that we inline-load it on
        // first focus rather than streaming over range requests.
        if let Some(version_data) = api_data.get_version(&version) {
            let json = search::generate_search_index(&version, version_data);
            docs.insert(format!("api/{}.search.json", version), json);
        }
    }

    // Manifest so the search panel can auto-discover the latest version
    // without every page having to know the current version string.
    if let Some(latest) = api_data.get_latest_version_str() {
        let versions = api_data.get_sorted_versions();
        let manifest = serde_json::json!({ "latest": latest, "versions": versions }).to_string();
        docs.insert("api/index.json".to_string(), manifest);
    }

    // The stylesheet and the scripts that every page of the reference shares.
    docs.extend(apidocs::api_assets());

    // Generate combined API page
    docs.insert(
        "api.html".to_string(),
        apidocs::generate_api_index(api_data),
    );

    let latest_version = api_data.get_latest_version_str().unwrap();

    // Generate guide pages (version-agnostic, only one master version).
    // Each page ships as both `.html` and `.md` at the same URL stem so
    // readers (and tooling) can fetch the raw markdown directly.
    for guide in guide::get_guide_list() {
        let guide_html = guide::generate_guide_html(&guide, latest_version);
        docs.insert(format!("guide/{}.html", guide.file_name), guide_html);
        docs.insert(
            format!("guide/{}.md", guide.file_name),
            guide.content.clone(),
        );
    }

    // Generate combined guide page
    docs.insert(
        "guide.html".to_string(),
        guide::generate_guide_mainpage(latest_version),
    );

    // The guide's own search index. Same shape as the api one, so the
    // existing `api-index` adapter reads it unchanged - and the box that says
    // "Search guide" searches the guide.
    docs.insert(
        "guide/search.json".to_string(),
        search::generate_guide_index(&guide::get_guide_list()),
    );

    // The blog is no page of /ui: it is written at the root of the site (`blog::pages`, by `marketing::write_site`).

    // Agentic release bundle: artefacts that let a coding agent write
    // high-quality azul apps. Built from the same guide list + api_data so
    // they stay in sync with the rest of the site.
    docs.insert("llms.txt".to_string(), agentic::generate_llms_txt(api_data));
    docs.insert(
        "llms-full.txt".to_string(),
        agentic::generate_llms_full_txt(),
    );
    let skill = agentic::generate_skill_md(api_data);
    docs.insert("skill.md".to_string(), skill.clone());
    docs.insert(".well-known/azul-skill.md".to_string(), skill);

    Ok(docs)
}

/// The SHIPPED tier: the languages the site shows install tabs for, links a
/// guide for, and whose hello-world the CI gate (`--gate-shipped` in
/// scripts/e2e_language_matrix.sh, SHIPPED_LANGS) must pass on every OS.
/// ONE list, in ONE place: a language is either verified and shipped, or it
/// is generated and downloadable but says "experimental" wherever it
/// appears. The unit test below keeps this equal to the script's list.
///
/// Languages NOT here still get codegen, a bundle and a release-page tile —
/// labelled experimental — so nothing is hidden, and nothing is claimed.
pub const SHIPPED_LANGUAGES: &[&str] = &[
    "c", "cpp", "rust", "csharp", "java", "kotlin", "lua", "ruby", "node", "ocaml", "zig", "go",
    "pascal", "scala", "fortran", "haskell", "python",
    // Promoted 2026-09-19 from the beta tier: idiomatic bindings, guides, and
    // a hello-world lane that now gates on every OS.
    "d", "crystal", "swift",
];

/// True if `lang` (an api.json language or dialect-group key) is shipped.
pub fn is_shipped_language(lang: &str) -> bool {
    SHIPPED_LANGUAGES.contains(&lang)
}

/// The C++ standards the C++ dropdown offers. They carry `dialectOf: "cpp"` in
/// api.json and are never a tab of their own, but the installation JSON needs
/// them so the version selector can populate.
const CPP_DIALECTS: &[&str] = &["cpp03", "cpp11", "cpp14", "cpp17", "cpp20", "cpp23"];

/// True if `lang` may appear on the azul.rs frontpage install tabs: exactly the
/// shipped tier, plus the C++ dialect variants its dropdown needs.
///
/// This is the single gate: both the server-rendered tab HTML
/// (`generate_language_tabs_html`) and the client-side installation JSON
/// (`generate_installation_json`) filter against it, so even if api.json's
/// `tabOrder` lists another language, the frontpage stays restricted to what
/// CI proves. A visitor cannot tell a gated tab from an ungated one, so an
/// ungated tab would be a claim.
fn is_frontpage_language(lang: &str) -> bool {
    is_shipped_language(lang) || CPP_DIALECTS.contains(&lang)
}

/// Generate the HTML for language tabs based on tabOrder configuration.
///
/// Every shipped language is one flat button, in `tabOrder` order; there is no
/// "more" overflow, because everything on the frontpage is equally gated.
/// Dialect groups (e.g. C++) render as a single dropdown.
///
/// Only [`is_frontpage_language`] languages are ever rendered, even if
/// `tabOrder` lists more — non-whitelisted entries are skipped (NOT appended),
/// so a half-working binding can't leak onto the frontpage.
pub(crate) fn generate_language_tabs_html(installation: &crate::api::Installation) -> String {
    // Use tabOrder if specified, otherwise use default order. Either way,
    // restrict to the frontpage whitelist so broken bindings stay hidden.
    let tab_order: Vec<String> = if installation.tab_order.is_empty() {
        SHIPPED_LANGUAGES.iter().map(|s| s.to_string()).collect()
    } else {
        installation.tab_order.clone()
    };
    let tab_order: Vec<String> = tab_order
        .into_iter()
        .filter(|lang| is_frontpage_language(lang))
        .collect();

    let render_lang_button = |lang: &str| -> Option<String> {
        if let Some(dialect) = installation.dialects.get(lang) {
            let default_variant = &dialect.default;
            let mut variants: Vec<_> = dialect.variants.iter().collect();
            // Reverse sort so newest dialect (e.g. cpp23) is first.
            variants.sort_by(|a, b| b.0.cmp(a.0));
            let mut options_html = String::new();
            for (var_key, var_config) in variants {
                options_html.push_str(&format!(
                    "<option value=\"{}\"{}>{}</option>",
                    var_key,
                    if var_key == default_variant {
                        " selected"
                    } else {
                        ""
                    },
                    var_config.display_name
                ));
            }
            Some(format!(
                r#"<div class="lang-tab-dropdown" data-lang="{}">
                    <select class="dialect-select" onchange="selectLanguage(this.value)">{}</select>
                </div>"#,
                lang, options_html
            ))
        } else if let Some(lang_config) = installation.languages.get(lang) {
            if lang_config.dialect_of.is_some() {
                return None; // handled by the parent dialect group
            }
            Some(language_button_html(lang, &lang_config.display_name))
        } else {
            None
        }
    };

    tab_order
        .iter()
        .filter_map(|lang| render_lang_button(lang))
        .collect::<Vec<_>>()
        .join("\n        ")
}

/// One button of the language picker: the shared markup of every page that picks a language.
pub(crate) fn language_button_html(lang: &str, display_name: &str) -> String {
    format!(
        r#"<button data-lang="{lang}" onclick="selectLanguage('{lang}')">{display_name}</button>"#
    )
}

/// Shared language picker widget (`.tab-bar` + `.lang-grid`, styled in `flora.css`)
/// reused across both `ui.html` and the API reference pages.
pub(crate) fn render_language_picker_widget(
    installation: &crate::api::Installation,
    extra_class: &str,
    trailing_html: &str,
) -> String {
    let tabs = generate_language_tabs_html(installation);
    language_picker_html(&tabs, extra_class, trailing_html)
}

/// The frame of the shared language picker around the buttons `tabs` (the buttons of
/// [`generate_language_tabs_html`], or of [`language_button_html`]).
pub(crate) fn language_picker_html(tabs: &str, extra_class: &str, trailing_html: &str) -> String {
    format!(
        "<div class=\"tab-bar{extra_class}\">\n  <div class=\"lang-grid\" data-i18n-en>\n    \
         {tabs}\n  </div>{trailing_html}\n</div>"
    )
}

/// Shared client-side controller for the `.tab-bar > .lang-grid` language picker widget.
/// Persists selection in `localStorage` (`azul-lang`, `azul-cpp-version`), syncs active
/// pill/dropdown states across tabs, and notifies registered page hooks via `onChange`.
pub(crate) fn get_language_picker_script() -> &'static str {
    r#"<script>
(function () {
  var currentLang = 'rust';
  var currentCppVersion = 'cpp23';
  var listeners = [];

  function resolveCpp(lang) {
    return lang === 'cpp' ? (currentCppVersion || 'cpp23') : lang;
  }

  function readFromStorage() {
    try {
      var savedCpp = localStorage.getItem('azul-cpp-version');
      if (savedCpp && savedCpp.indexOf('cpp') === 0) currentCppVersion = savedCpp;
      var savedLang = localStorage.getItem('azul-lang');
      if (savedLang) currentLang = resolveCpp(savedLang);
    } catch (e) {}
  }

  function updateWidgetUI() {
    var base = currentLang.indexOf('cpp') === 0 ? 'cpp' : currentLang;
    document.querySelectorAll('.lang-grid button').forEach(function (btn) {
      var lang = btn.getAttribute('data-lang');
      btn.classList.toggle('active', lang === currentLang || lang === base);
    });
    document.querySelectorAll('.lang-tab-dropdown').forEach(function (dropdown) {
      var lang = dropdown.getAttribute('data-lang');
      var isGroup = lang === currentLang || lang === base;
      dropdown.classList.toggle('active', isGroup);
      var sel = dropdown.querySelector('.dialect-select');
      if (sel && isGroup) sel.value = currentLang;
    });
  }

  function notify() {
    updateWidgetUI();
    for (var i = 0; i < listeners.length; i++) {
      listeners[i](currentLang, currentCppVersion);
    }
  }

  readFromStorage();

  window.selectLanguage = function (lang) {
    currentLang = resolveCpp(lang || 'rust');
    if (currentLang.indexOf('cpp') === 0) {
      currentCppVersion = currentLang;
    }
    try {
      localStorage.setItem('azul-lang', currentLang);
      if (currentLang.indexOf('cpp') === 0) {
        localStorage.setItem('azul-cpp-version', currentLang);
      }
    } catch (e) {}
    notify();
  };

  window.AzulLangPicker = {
    getLang: function () { return currentLang; },
    getCppVersion: function () { return currentCppVersion; },
    onChange: function (fn) {
      if (typeof fn === 'function') listeners.push(fn);
    },
    sync: function () {
      readFromStorage();
      notify();
    }
  };

  window.addEventListener('storage', function (ev) {
    if (ev.key === 'azul-lang' || ev.key === 'azul-cpp-version') {
      readFromStorage();
      notify();
    }
  });

  if (document.readyState !== 'loading') notify();
  else document.addEventListener('DOMContentLoaded', notify);
})();
</script>"#
}

/// Rendered example with all code variants for JavaScript.
///
/// Code fields are stored RAW (not HTML-escaped) for JSON serialization;
/// use `escape_code()` when inserting into HTML templates.
///
/// The named `code_*` fields cover the languages baked into the renderer
/// (`c`, `rust`, `python`, the C++ standards). Every other language declared
/// in api.json's `code` block (ada, csharp, lua, ruby, ...) is surfaced via
/// the flattened `code_extra` map — each entry serializes as `code_<lang>`,
/// matching the `examples[id]['code_' + currentLang]` lookup the index JS
/// already does.
#[derive(Debug, Serialize, Deserialize, Clone)]
struct ExampleRendered {
    id: String,
    #[serde(skip)]
    title: String, // Joined with <br> for multiline display
    #[serde(skip)]
    description: String,
    alt: String,
    #[serde(rename = "showOnIndex")]
    show_on_index: bool,
    #[serde(skip)]
    screenshot_windows_light: String,
    #[serde(skip)]
    screenshot_windows_dark: String,
    #[serde(skip)]
    screenshot_linux_light: String,
    #[serde(skip)]
    screenshot_linux_dark: String,
    #[serde(skip)]
    screenshot_mac_light: String,
    #[serde(skip)]
    screenshot_mac_dark: String,
    code_c: String,
    code_cpp: String,
    code_cpp03: String,
    code_cpp11: String,
    code_cpp14: String,
    code_cpp17: String,
    code_cpp20: String,
    code_cpp23: String,
    code_python: String,
    code_rust: String,
    /// All other languages (`code_<lang>`) — flattened so the JS lookup
    /// `examples[id]['code_' + currentLang]` works without renaming.
    #[serde(flatten)]
    code_extra: BTreeMap<String, String>,
}

impl ExampleRendered {
    fn from_loaded(e: LoadedExample, imageoutput_path: &Path, imageoutput_url: &str) -> Self {
        let name = &e.name;

        // Write screenshot files
        let _ = std::fs::write(
            imageoutput_path.join(format!("{name}.windows.light.png")),
            &e.screenshot.windows_light,
        );
        let _ = std::fs::write(
            imageoutput_path.join(format!("{name}.windows.dark.png")),
            &e.screenshot.windows_dark,
        );
        let _ = std::fs::write(
            imageoutput_path.join(format!("{name}.linux.light.png")),
            &e.screenshot.linux_light,
        );
        let _ = std::fs::write(
            imageoutput_path.join(format!("{name}.linux.dark.png")),
            &e.screenshot.linux_dark,
        );
        let _ = std::fs::write(
            imageoutput_path.join(format!("{name}.mac.light.png")),
            &e.screenshot.mac_light,
        );
        let _ = std::fs::write(
            imageoutput_path.join(format!("{name}.mac.dark.png")),
            &e.screenshot.mac_dark,
        );

        // Get C++ code for each version (fall back to legacy cpp if not available)
        // Note: store RAW code, not HTML-escaped - escape when inserting into HTML
        let get_cpp_code = |lang: Language| -> String {
            e.code
                .get(lang)
                .map(|b| String::from_utf8_lossy(b).to_string())
                .unwrap_or_else(|| String::from_utf8_lossy(&e.code.cpp).to_string())
        };

        // Promote every extra language (ada, csharp, lua, ...) to a
        // `code_<lang>` key so the JS picks it up without any extra plumbing.
        let code_extra: BTreeMap<String, String> = e
            .code
            .extra
            .iter()
            .map(|(lang, bytes)| {
                (
                    format!("code_{lang}"),
                    String::from_utf8_lossy(bytes).to_string(),
                )
            })
            .collect();

        ExampleRendered {
            id: name.clone(),
            title: e.title.join("<br>"), // Join multiline titles with <br>
            description: comrak::markdown_to_html(
                &guide::transform_german_quotes(&e.description.join("\r\n")),
                &comrak::Options::default(),
            ),
            alt: e.alt.clone(),
            show_on_index: e.show_on_index,
            screenshot_windows_light: format!("{imageoutput_url}/{name}.windows.light.png"),
            screenshot_windows_dark: format!("{imageoutput_url}/{name}.windows.dark.png"),
            screenshot_linux_light: format!("{imageoutput_url}/{name}.linux.light.png"),
            screenshot_linux_dark: format!("{imageoutput_url}/{name}.linux.dark.png"),
            screenshot_mac_light: format!("{imageoutput_url}/{name}.mac.light.png"),
            screenshot_mac_dark: format!("{imageoutput_url}/{name}.mac.dark.png"),
            code_c: String::from_utf8_lossy(&e.code.c).to_string(),
            code_cpp: String::from_utf8_lossy(e.code.get_cpp()).to_string(),
            code_cpp03: get_cpp_code(Language::Cpp03),
            code_cpp11: get_cpp_code(Language::Cpp11),
            code_cpp14: get_cpp_code(Language::Cpp14),
            code_cpp17: get_cpp_code(Language::Cpp17),
            code_cpp20: get_cpp_code(Language::Cpp20),
            code_cpp23: get_cpp_code(Language::Cpp23),
            code_python: String::from_utf8_lossy(&e.code.python).to_string(),
            code_rust: String::from_utf8_lossy(&e.code.rust).to_string(),
            code_extra,
        }
    }
}

/// Generate the main index.html page - imageoutput_path is the folder where all the screenshots go
///
/// # Arguments
/// * `inline_css` - If true, CSS from main.css will be inlined into a <style> tag. If false, only a
///   <link> to main.css is used.
fn generate_index_html(
    api_data: &ApiData,
    imageoutput_path: &Path,
    imageoutput_url: &str,
    inline_css: bool,
    hostname: &str,
) -> anyhow::Result<String> {
    let latest_version_str = api_data.get_latest_version_str().unwrap();
    let latest_version = api_data.get_version(latest_version_str).unwrap();
    let latest_version_date = &latest_version.date;

    let imagepath = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../examples/assets/screenshots"
    );
    let examples_path = concat!(env!("CARGO_MANIFEST_DIR"), "/../examples");
    let imageoutput_path = Path::new(imageoutput_path);

    assert!(Path::new(imagepath).exists());
    assert!(Path::new(examples_path).exists());
    assert!(imageoutput_path.exists());

    let examples = latest_version
        .examples
        .iter()
        .map(|s| s.load(examples_path, imagepath))
        .collect::<anyhow::Result<Vec<LoadedExample>>>()?;

    let ex: Vec<ExampleRendered> = examples
        .into_iter()
        .map(|e| ExampleRendered::from_loaded(e, imageoutput_path, imageoutput_url))
        .collect();

    // Filter examples for index display
    let index_examples: Vec<&ExampleRendered> = ex.iter().filter(|e| e.show_on_index).collect();

    let index_html_template = crate::live_templates::get(
        "index.template.html",
        include_str!("../../templates/index.template.html"),
    )
    .replace("<!-- HEAD -->", &get_landing_head_tags(inline_css))
    .replace("<!-- NAV -->", &azlin_nav("overview"))
    .replace("<!-- FOOTER -->", &azlin_footer())
    .replace("<!-- LANG_PICKER_SCRIPT -->", get_language_picker_script())
    .replace(
        "<!-- PRISM_SCRIPT -->",
        &format!(
            "{}\n{}",
            get_prism_script(),
            get_search_init(PageKind::Other)
        ),
    );

    // Generate language tabs HTML from configuration
    let language_tabs_html = generate_language_tabs_html(&latest_version.installation);

    let index_example_html_template = crate::live_templates::template!("index.section.template.html");

    let examples_html = index_examples
        .iter()
        .enumerate()
        .map(|(idx, ex)| {
            let is_first = idx == 0;
            index_example_html_template
                .replace("$$EXAMPLE_TITLE$$", &ex.title)
                .replace("$$EXAMPLE_DESCRIPTION$$", &ex.description)
                .replace("$$EXAMPLE_ID$$", &ex.id)
                .replace("$$EXAMPLE_IMAGE_ALT$$", &ex.alt)
                .replace(
                    "$$EXAMPLE_IMAGE_SOURCE_LINUX_LIGHT$$",
                    &ex.screenshot_linux_light,
                )
                .replace(
                    "$$EXAMPLE_IMAGE_SOURCE_LINUX_DARK$$",
                    &ex.screenshot_linux_dark,
                )
                .replace(
                    "$$EXAMPLE_IMAGE_SOURCE_MAC_LIGHT$$",
                    &ex.screenshot_mac_light,
                )
                .replace("$$EXAMPLE_IMAGE_SOURCE_MAC_DARK$$", &ex.screenshot_mac_dark)
                .replace(
                    "$$EXAMPLE_IMAGE_SOURCE_WINDOWS_LIGHT$$",
                    &ex.screenshot_windows_light,
                )
                .replace(
                    "$$EXAMPLE_IMAGE_SOURCE_WINDOWS_DARK$$",
                    &ex.screenshot_windows_dark,
                )
                .replace("$$IS_FIRST$$", if is_first { "true" } else { "false" })
                // The right column is the one component of the examples, see example_block.
                .replace(
                    "$$EXAMPLE_CODE_COLUMN$$",
                    &example_block::code_column_html(
                        &language_tabs_html,
                        &ex.id,
                        &escape_code(&ex.code_python),
                        if is_first { "" } else { "display:none;" },
                    ),
                )
        })
        .collect::<Vec<_>>()
        .join("\r\n");

    // Generate JSON with all examples (including C++ versions)
    let ex_json = serde_json::to_string(
        &ex.iter()
            .map(|s| (s.id.clone(), s))
            .collect::<BTreeMap<_, _>>(),
    )
    .unwrap_or_default();

    // Generate installation instructions JSON
    let installation_json = generate_installation_json(
        &latest_version.installation,
        latest_version_str,
        hostname,
        true,
    );

    Ok(index_html_template
        .replace("$$INDEX_SECTION_EXAMPLES$$", &examples_html)
        .replace(
            "<!-- EXAMPLE_BLOCKS_SCRIPT -->",
            &example_block::script_html(&ex_json, &installation_json),
        )
        .replace("$$LATEST_VERSION$$", latest_version_str)
        .replace("$$LATEST_DATE$$", latest_version_date))
}

/// Generate JavaScript-compatible installation instructions. With `routes` false the languages
/// carry no install routes: a page whose product has no package yet shows the tabs and no lines.
pub(crate) fn generate_installation_json(
    installation: &crate::api::Installation,
    version: &str,
    hostname: &str,
    routes: bool,
) -> String {
    use crate::api::InstallationStep;

    #[derive(Serialize)]
    struct InstallationConfig {
        version: String,
        hostname: String,
        /// Order of language tabs
        #[serde(rename = "tabOrder")]
        tab_order: Vec<String>,
        /// Dialect groups (e.g., cpp -> { displayName, default, variants })
        dialects: BTreeMap<String, DialectJson>,
        /// Language configurations
        languages: BTreeMap<String, LanguageInstall>,
    }

    #[derive(Serialize)]
    struct DialectJson {
        #[serde(rename = "displayName")]
        display_name: String,
        default: String,
        variants: BTreeMap<String, VariantJson>,
    }

    #[derive(Serialize)]
    struct VariantJson {
        #[serde(rename = "displayName")]
        display_name: String,
        #[serde(rename = "altText")]
        alt_text: String,
    }

    #[derive(Serialize)]
    struct LanguageInstall {
        #[serde(rename = "displayName")]
        display_name: String,
        /// If this is a dialect of another language group
        #[serde(rename = "dialectOf", skip_serializing_if = "Option::is_none")]
        dialect_of: Option<String>,
        /// The documented routes, in dropdown order.
        install: Vec<RouteJson>,
    }

    /// One `install[]` entry of api.json, interpolated for the frontpage.
    #[derive(Serialize)]
    struct RouteJson {
        id: String,
        label: String,
        os: Vec<String>,
        steps: Vec<StepJson>,
    }

    #[derive(Serialize, Clone)]
    struct StepJson {
        #[serde(rename = "type")]
        step_type: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        language: Option<String>,
        content: String,
    }

    fn convert_steps(steps: &[InstallationStep], hostname: &str, version: &str) -> Vec<StepJson> {
        steps
            .iter()
            .map(|step| {
                let interpolated = step.interpolate(hostname, version);
                match interpolated {
                    InstallationStep::Code {
                        language, content, ..
                    } => StepJson {
                        step_type: "code".to_string(),
                        language: Some(language),
                        content,
                    },
                    InstallationStep::Command { content } => StepJson {
                        step_type: "command".to_string(),
                        language: None,
                        content,
                    },
                    InstallationStep::Text { content } => StepJson {
                        step_type: "text".to_string(),
                        language: None,
                        content,
                    },
                }
            })
            .collect()
    }

    // Convert dialects. Only whitelisted dialect groups (e.g. `cpp`) are
    // emitted so the frontpage install panel matches the rendered tabs.
    let mut dialects = BTreeMap::new();
    for (key, dialect) in &installation.dialects {
        if !is_frontpage_language(key) {
            continue;
        }
        let mut variants = BTreeMap::new();
        for (var_key, var) in &dialect.variants {
            variants.insert(
                var_key.clone(),
                VariantJson {
                    display_name: var.display_name.clone(),
                    alt_text: var.alt_text.clone(),
                },
            );
        }
        dialects.insert(
            key.clone(),
            DialectJson {
                display_name: dialect.display_name.clone(),
                default: dialect.default.clone(),
                variants,
            },
        );
    }

    // Convert languages. Restrict to the frontpage whitelist (including the
    // cpp dialect variants the dropdown needs) so no broken-binding install
    // steps ship to the frontpage. The full `languages` data still lives in
    // api.json and still drives codegen — this only trims the frontpage JSON.
    let mut languages = BTreeMap::new();
    for (lang_key, lang_config) in &installation.languages {
        if !is_frontpage_language(lang_key) {
            continue;
        }
        let install = lang_config
            .install
            .iter()
            .filter(|_| routes)
            .map(|v| RouteJson {
                id: v.id.clone(),
                label: v.label.clone(),
                os: v.os.clone(),
                steps: convert_steps(&v.steps, hostname, version),
            })
            .collect();

        languages.insert(
            lang_key.clone(),
            LanguageInstall {
                display_name: lang_config.display_name.clone(),
                dialect_of: lang_config.dialect_of.clone(),
                install,
            },
        );
    }

    let config = InstallationConfig {
        version: version.to_string(),
        hostname: hostname.to_string(),
        // Mirror the server-rendered tab filter: frontpage whitelist only.
        tab_order: installation
            .tab_order
            .iter()
            .filter(|lang| is_frontpage_language(lang))
            .cloned()
            .collect(),
        dialects,
        languages,
    };

    serde_json::to_string(&config).unwrap_or_else(|_| "{}".to_string())
}

fn escape_code(s: &str) -> String {
    s.replace("<", "&lt;").replace(">", "&gt;")
}

/// Get the Prism.js syntax highlighting script tag.
/// Uses CDN-hosted Prism with autoloader for automatic language loading.
/// Should be included at the end of the body for code highlighting.
pub fn get_prism_script() -> String {
    format!(r#"<script src="{UI_PATH}/prism/prism.min.js" defer></script>"#)
}

/// CSS + JS that turns every `<h1>` … `<h4>` with an inner
/// `<a class="anchor" id="...">` (the comrak-emitted slug) into a
/// click target. Clicking the heading scrolls to it, updates
/// `location.hash`, and copies the absolute URL to the clipboard so
/// readers can paste a deep link straight into chat. A "#" glyph
/// fades in on hover to signal the affordance, plus a small toast
/// confirms the copy.
pub fn get_anchor_link_script() -> String {
    r##"<style>
.center main h1, .center main h2, .center main h3, .center main h4,
.docs-content h1, .docs-content h2, .docs-content h3, .docs-content h4 {
  position: relative;
}
.center main h1 .anchor, .center main h2 .anchor,
.center main h3 .anchor, .center main h4 .anchor,
.docs-content h1 .anchor, .docs-content h2 .anchor,
.docs-content h3 .anchor, .docs-content h4 .anchor {
  position: absolute;
  left: -1em;
  top: 0;
  bottom: 0;
  width: 1em;
  display: flex;
  align-items: center;
  justify-content: flex-start;
  color: #aaa;
  text-decoration: none;
  opacity: 0;
  transition: opacity 0.12s ease;
  font-weight: normal;
}
.center main h1:hover .anchor, .center main h2:hover .anchor,
.center main h3:hover .anchor, .center main h4:hover .anchor,
.docs-content h1:hover .anchor, .docs-content h2:hover .anchor,
.docs-content h3:hover .anchor, .docs-content h4:hover .anchor {
  opacity: 1;
}
.center main h1 .anchor::before, .center main h2 .anchor::before,
.center main h3 .anchor::before, .center main h4 .anchor::before,
.docs-content h1 .anchor::before, .docs-content h2 .anchor::before,
.docs-content h3 .anchor::before, .docs-content h4 .anchor::before {
  content: "#";
  font-size: 0.7em;
}
.azs-deeplink-toast {
  position: fixed;
  bottom: 24px;
  left: 50%;
  transform: translateX(-50%);
  background: rgba(0, 0, 0, 0.82);
  color: #fff;
  font-family: "Red Hat Display", -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
  font-size: 13px;
  padding: 8px 14px;
  border-radius: 6px;
  z-index: 10000;
  pointer-events: none;
  opacity: 0;
  transition: opacity 0.12s ease;
}
.azs-deeplink-toast[data-visible="true"] { opacity: 1; }
@media (prefers-color-scheme: dark) {
  .center main h1 .anchor, .center main h2 .anchor,
  .center main h3 .anchor, .center main h4 .anchor,
  .docs-content h1 .anchor, .docs-content h2 .anchor,
  .docs-content h3 .anchor, .docs-content h4 .anchor { color: #888; }
}
</style>
<script>
document.addEventListener('DOMContentLoaded', function () {
  // Comrak emits each heading as
  //   <h2><a class="anchor" id="slug" aria-hidden="true"></a>Title</h2>
  // The empty anchor is positioned to the left of the heading by the
  // CSS above and acts as the visible click target. We also make the
  // *whole heading* clickable for big-fingers users — clicking either
  // updates location.hash, scrolls smoothly, and copies the deep link
  // to the clipboard.
  var headings = document.querySelectorAll(
    '.center main h1 > a.anchor[id], .center main h2 > a.anchor[id], ' +
    '.center main h3 > a.anchor[id], .center main h4 > a.anchor[id], ' +
    '.docs-content h1 > a.anchor[id], .docs-content h2 > a.anchor[id], ' +
    '.docs-content h3 > a.anchor[id], .docs-content h4 > a.anchor[id]'
  );
  if (headings.length === 0) return;

  // Make sure the empty anchor element is still keyboard-focusable.
  // Comrak marks it aria-hidden="true" which screen readers honor;
  // sighted keyboard users still need tab access for deep links.
  headings.forEach(function (a) {
    a.setAttribute('href', '#' + a.id);
    a.setAttribute('aria-label', 'Link to this section');
    a.removeAttribute('aria-hidden');
  });

  var toast;
  function showToast(msg) {
    if (!toast) {
      toast = document.createElement('div');
      toast.className = 'azs-deeplink-toast';
      toast.setAttribute('role', 'status');
      document.body.appendChild(toast);
    }
    toast.textContent = msg;
    toast.dataset.visible = 'true';
    clearTimeout(toast._timer);
    toast._timer = setTimeout(function () {
      toast.dataset.visible = 'false';
    }, 1400);
  }

  function copyDeepLink(id) {
    var url = window.location.origin + window.location.pathname + '#' + id;
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(url).then(
        function () { showToast('Link copied'); },
        function () { showToast('Link: ' + url); }
      );
    } else {
      showToast('Link: ' + url);
    }
  }

  // Click on the heading body (not on any link inside it) deep-links.
  document.querySelectorAll('.center main h1, .center main h2, .center main h3, .center main h4')
    .forEach(function (h) {
      var anchor = h.querySelector(':scope > a.anchor[id]');
      if (!anchor) return;
      h.style.cursor = 'pointer';
      h.addEventListener('click', function (ev) {
        // Don't intercept clicks on links *inside* the heading text.
        if (ev.target !== h && ev.target !== anchor) {
          var t = ev.target;
          while (t && t !== h) {
            if (t.tagName === 'A') return;
            t = t.parentNode;
          }
        }
        ev.preventDefault();
        history.replaceState(null, '', '#' + anchor.id);
        copyDeepLink(anchor.id);
        // Jump the heading into view; the empty anchor has
        // no height so scrollIntoView wouldn't land on it.
        h.scrollIntoView({ behavior: 'auto', block: 'start' });
      });
    });
});
</script>"##
        .to_string()
}

/// Head tags for the /ui landing page ONLY. The landing uses the azlin.io
/// Flora Design system (flora.css: tokens, type stack, nav strip, stone
/// buttons and the CSS depth rig) plus ui-landing.css for the docs-specific
/// parts (release card, example sections, code panels) — NOT main.css.
///
/// Production (`inline_css == true`) inlines both stylesheets to prevent FOUC;
/// debug links them externally (flora.css + ui-landing.css are copied to the
/// deploy root by main.rs) so CSS edits don't need a docgen re-run.
pub fn get_landing_head_tags(inline_css: bool) -> String {
    // Search assets live under the docs sub-path, same rule as the docs head.
    let base_url: &str = UI_PATH;

    let css_tag = if inline_css {
        let flora_css = crate::live_templates::template!("flora.css");
        let landing_css = crate::live_templates::template!("ui-landing.css");
        format!("<style>\n{}\n{}\n</style>", flora_css, landing_css)
    } else {
        // Both files are copied to the deploy root (next to /foam.svg).
        "<link rel='stylesheet' type='text/css' href='/flora.css'>\n      <link rel='stylesheet' \
         type='text/css' href='/ui-landing.css'>"
            .to_string()
    };

    let common = head_common(base_url, &favicon::links_or("overview", &default_favicon(base_url)), &css_tag);
    format!("{common}\n      {}\n    ", review_tags(base_url))
}

/// The tags of the head that the landing page and the docs pages share: the meta tags, the theme
/// script, the font to preload, the icon, the stylesheets of the code and of the search, and the
/// styles of the page. The text ends with `css_tag`, and the caller adds its own tags after it.
fn head_common(base_url: &str, favicon: &str, css_tag: &str) -> String {
    format!(
        "
      <meta charset='utf-8'/>
      <meta name='viewport' content='width=device-width, initial-scale=1'>
      <meta http-equiv='Content-Type' content='text/html; charset=utf-8'/>
      <meta name='description' content='Azul is a standalone GUI library working on six platforms \
         (desktop, mobile, web), seventeen programming languages, two rendering modes (CPU / GPU) \
         and zero external dependencies.'>
      <meta name='keywords' content='gui, rust, user interface'>

      {theme_boot}
      <link rel='preload' as='font' href='{base_url}/fonts/CalmetUI-Regular.ttf' \
         type='font/ttf' crossorigin='anonymous'>
      {favicon}
      <link rel='stylesheet' href='{base_url}/prism/prism.min.css'>
      <link rel='stylesheet' href='{base_url}/azul-search.css'>
      {css_tag}",
        theme_boot = get_theme_boot_script()
    )
}

/// The script of the doc-review tool, with the comment that says when it goes.
fn review_tags(base_url: &str) -> String {
    format!(
        "<!-- TEMPORARY doc-review tool (remove this line + azul-review.js in a later release) -->
      <script defer src='{base_url}/azul-review.js'></script>"
    )
}

/// The icon of a page that belongs to no product: the one `favicon.ico` of the site.
fn default_favicon(base_url: &str) -> String {
    default_icon_links(base_url, '\'', "      ")
}

/// The pair of links to the one `favicon.ico` below `base_url`. `quote` is the quote of the
/// attributes, and `joint` is what the second link starts with after the line break.
pub fn default_icon_links(base_url: &str, quote: char, joint: &str) -> String {
    let q = quote;
    format!(
        "<link rel={q}icon{q} type={q}image/x-icon{q} href={q}{base_url}/favicon.ico{q}>\n{joint}\
         <link rel={q}shortcut icon{q} type={q}image/x-icon{q} href={q}{base_url}/favicon.ico{q}>"
    )
}

/// Script tag + init for the search panel.
///
/// `page_kind` controls behavior the JS layer can't infer:
///   - `Api`     — clicking a result stays on the same page (anchor jump). Searches the API index
///     only.
///   - `Guide`   — pagefind-only search over guide content. Defaults are frontmatter-driven entries
///     shown when the input is empty. Clicking opens the api page in a new tab.
///   - `Other`   — clicking navigates the same tab. Searches the API index.
///
/// The panel renders ONLY into an element with id `azul-search-mount`. A page
/// without one gets no search box - the box is something a page opts into,
/// not something the shell sprinkles on.
pub enum PageKind<'a> {
    Api,
    Guide(&'a [String]),
    /// Individual guide page. Uses the API search index (not pagefind) so the
    /// page's frontmatter `default_search_keys` resolve to real API entries,
    /// which the JS auto-expands on load as direct links to the API docs for
    /// the items mentioned on that page.
    GuidePage(&'a [String]),
    Other,
}

pub fn get_search_init(kind: PageKind<'_>) -> String {
    // Guide pages search guide content via pagefind only. API search lives
    // on the api page itself; guide readers don't need symbol search to
    // intrude on tutorial reading.
    let (on_api, link_target, defaults_json, source_json, placeholder) = match kind {
        PageKind::Api => (
            true,
            "_self",
            String::from("[]"),
            r#"{ type: 'api-default' }"#.to_string(),
            "Search API",
        ),
        PageKind::Guide(defaults) => (
            false,
            "_blank",
            serde_json::to_string(defaults).unwrap_or_else(|_| "[]".to_string()),
            // The guide's OWN index, generated by search::generate_guide_index.
            // This box says "Search guide"; pointing it at pagefind meant it
            // found nothing wherever the CLI was absent, and pairing it with
            // the api index meant it found the wrong corpus. The guide text
            // is in the generator, so it indexes itself.
            // The pages of the site map ride along, so a reader finds the
            // product pages from here too.
            format!(
                "[{{ type: 'api-index', url: '{UI_PATH}/guide/search.json' }}, \
                 {{ type: 'api-index', url: '/site.search.json' }}]"
            ),
            "Search guide",
        ),
        // Individual guide page: search the API index and open new tabs so a
        // click doesn't yank the reader off the tutorial. The frontmatter keys
        // ride in as `defaults`; the JS auto-expands them into API-doc links.
        PageKind::GuidePage(defaults) => (
            false,
            "_blank",
            serde_json::to_string(defaults).unwrap_or_else(|_| "[]".to_string()),
            r#"{ type: 'api-default' }"#.to_string(),
            "Search API",
        ),
        PageKind::Other => (
            false,
            "_self",
            String::from("[]"),
            r#"{ type: 'api-default' }"#.to_string(),
            "Search API",
        ),
    };

    format!(
        r#"<script src="{UI_PATH}/azul-search.js" defer></script>
<script>
// Set before the deferred search script runs so its api-index/search.json
// fetches resolve under the docs sub-path (/ui) instead of the domain root.
window.AZS_DOC_BASE = "{UI_PATH}";
document.addEventListener('DOMContentLoaded', function () {{
  if (!window.AzulSearch) return;
  // No mount, no search. The old fallback attached a floating pill to any
  // page that merely LOADED this script, which is how the API version picker
  // (where you have not picked a version yet), the blog post and the release
  // page each grew a search box nobody put there.
  var mount = document.getElementById('azul-search-mount');
  if (!mount) return;
  window.AzulSearch.mount({{
    source: {source_json},
    onApiPage: {on_api},
    linkTarget: '{link_target}',
    defaults: {defaults_json},
    placeholder: '{placeholder}',
    mount: mount,
    inline: true,
  }});
}});
</script>"#,
        source_json = source_json,
        on_api = on_api,
        link_target = link_target,
        defaults_json = defaults_json,
        placeholder = placeholder,
    )
}

// ====================================================================// Azlin docs shell (2026-07-04 CSS rearchitecture)
//
// ONE shell for every docs page: floating nav strip + airy opener +
// footer, styled by flora.css (tokens/nav/buttons) + azul-docs.css (docs
// content). Page families may add ONE family stylesheet (docs-*.css,
// passed as `page_css`); ad-hoc inline <style> blocks in Rust strings are
// forbidden - that patchwork is what produced the unreadable-blue-links /
// two-designs situation this replaces.
// ====================================================================
/// Everything `azlin_page` needs to assemble a full docs page.
pub struct AzlinPage {
    /// `<title>` content (" - Azul GUI framework" is NOT appended).
    pub title: String,
    /// Which navbar entry to mark active: "overview" | "releases" | "guide"
    /// | "api" | "reftests" | "blog" | "donate" (anything else: none).
    pub active_nav: &'static str,
    /// Extra tags appended to `<head>` (search init, prism script, family
    /// stylesheet links...). May be empty.
    pub head_extra: String,
    /// Optional page-family stylesheet CONTENT (resolved through
    /// `crate::live_templates::template!` / `templates_joined!`, e.g. docs-api.css). Inlined in
    /// prod, and ALSO inlined in debug (family css is not copied to the
    /// deploy root; only azul-docs.css is).
    pub page_css: Option<String>,
    /// Contents of `<main>` (typically `.docs-hero` + `.docs-body`).
    pub main_html: String,
}

/// Inline boot script for the light/dark switch. This MUST run before first
/// paint (it is emitted in `<head>`, not deferred): reading the stored choice
/// afterwards would flash the wrong ground for a frame.
///
/// Three states, matching the CSS: no attribute = follow the system,
/// `data-theme="light"` / `"dark"` = the reader has chosen.
pub fn get_theme_boot_script() -> &'static str {
    r#"<script>
      (function () {
        try {
          var t = localStorage.getItem('flora-theme');
          if (t === 'light' || t === 'dark') {
            document.documentElement.setAttribute('data-theme', t);
          }
        } catch (e) { /* private mode: fall back to the system preference */ }
      })();
    </script>"#
}

/// The lamp: a raised stone in the navbar that cycles light -> dark -> system.
/// Rendered inside `.nav-right` so it sits next to the links on desktop and
/// next to the hamburger on mobile.
pub fn azlin_theme_toggle() -> String {
    r##"<button class="fl-lamp" type="button" aria-label="{LABEL}" title="{TITLE}"
          onclick="(function(b){var r=document.documentElement;var c=r.getAttribute('data-theme');var sysDark=window.matchMedia('(prefers-color-scheme: dark)').matches;var next=(c==='dark'||(!c&&sysDark))?'light':'dark';if((next==='dark')===sysDark){r.removeAttribute('data-theme');try{localStorage.removeItem('flora-theme');}catch(e){}}else{r.setAttribute('data-theme',next);try{localStorage.setItem('flora-theme',next);}catch(e){}}})(this)">
          <svg class="fl-lamp-moon" viewBox="0 0 24 24" aria-hidden="true"><path d="M20 14.5A8.2 8.2 0 0 1 9.5 4 8.5 8.5 0 1 0 20 14.5z"/></svg>
          <svg class="fl-lamp-sun" viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="4.2"/><path d="M12 2.4v2.2M12 19.4v2.2M2.4 12h2.2M19.4 12h2.2M5.2 5.2l1.6 1.6M17.2 17.2l1.6 1.6M18.8 5.2l-1.6 1.6M6.8 17.2l-1.6 1.6"/></svg>
        </button>"##
        .replace("{LABEL}", &l10n::en("shell-lamp-label"))
        .replace("{TITLE}", &l10n::en("shell-lamp-title"))
}

/// Head tags for docs pages: fonts (Calmet, Red Hat Mono), favicon, prism theme, search css, flora.css +
///   azul-docs.css (linked in debug, inlined in prod - same rule as the /ui
///   landing). `page_id` is the id of the page that lights the navigation: the favicon is the one of
///   its product.
pub fn get_docs_head_tags(inline_css: bool, page_css: Option<&str>, page_id: &str) -> String {
    let base_url: &str = UI_PATH;

    let mut css_tag = if inline_css {
        let flora_css = crate::live_templates::template!("flora.css");
        let docs_css = crate::live_templates::template!("azul-docs.css");
        format!("<style>\n{}\n{}\n</style>", flora_css, docs_css)
    } else {
        "<link rel='stylesheet' type='text/css' href='/flora.css'>\n      <link rel='stylesheet' \
         type='text/css' href='/azul-docs.css'>"
            .to_string()
    };
    if let Some(family) = page_css {
        css_tag.push_str(&format!("\n      <style>\n{}\n</style>", family));
    }

    let common = head_common(base_url, &favicon::links_or(page_id, &default_favicon(base_url)), &css_tag);
    format!(
        "{common}\n      {anchor_link}\n      {review}\n      <script defer src='{base_url}/docs-justify.js'></script>\n    ",
        anchor_link = get_anchor_link_script(),
        review = review_tags(base_url),
    )
}

/// The navigation of every page: the strip with its tabs and flyovers, the beta banner, and the
/// drawer the logo orb opens on a phone. All of it is drawn from the site map
/// (`doc/site_map.toml`), so the pages of the site are listed in one place.
///
/// `active` is the id of the page being built, as the site map names it (`"guide"`,
/// `"workspace"`, ...). The tab of its product is lit and the page is marked in the flyover.
pub fn azlin_nav(active: &str) -> String {
    let map = apps::site_map();
    let tabs = site_nav::tabs_html(&map, active);
    let banner = site_nav::banner_html(&map, active);
    // The popover that the button of the banner opens. The banner brings the script and the styles.
    let notify_popover = notify::banner_popover(&banner);
    let drawer = site_nav::drawer_html(&map, active);
    let theme_toggle = azlin_theme_toggle();
    // On the pages of a product the glass disc of the orb takes its color. The blog belongs to no product: its
    // disc is blue with the liturgical wheel at its edge.
    let orb = if active == favicon::BLOG_ID {
        azlin_blog_orb()
    } else {
        azlin_orb(map.product_of(active).map(|p| p.accent.as_str()))
    };
    format!(
        r##"<a href="#main-content" class="skip-to-content">{skip}</a>
  <nav class="navbar" aria-label="{main_nav}">
    <div class="container">
      {tabs}
      <div class="nav-right">
        {theme_toggle}
        {orb}
      </div>
    </div>
  </nav>
  {banner}
  {notify_popover}
  <div class="nav-overlay" aria-hidden="true" onclick="document.body.classList.remove('nav-open')"></div>
  {drawer}
  <script src="/site-nav.js" defer></script>"##,
        skip = l10n::en("shell-skip"),
        main_nav = l10n::en("shell-main-nav"),
    )
}

/// The socket: the brand mark sunk into the nav strip at the top right,
/// overhanging its bottom edge.
///
/// TWO of them are emitted and CSS shows one. On desktop the strip already
/// carries the whole navigation as tabs, so a second menu behind the mark
/// would be a duplicate - there it is a plain link home. Below 900px the
/// tabs are gone, so there it is the menu trigger and replaces the old
/// hamburger. The click handler only flips a class; the open/close motion
/// is a CSS transition on `.mobile-menu`, so the widget port inherits the
/// timing.
/// It is built out of real layers rather than one box with a shadow list -
/// the well cut into the strip, the shadow its top lip casts down into it,
/// the light bouncing back off the far wall, a metal collar, the domed mark,
/// its gloss, and the reflection the well throws onto the mark's lower rim.
/// Each is its own element so the widget port can map one to one.
///
/// The mark is the logo as an inline SVG ([`orb::orb_mark`]), one copy for each orb with its own
/// ids. `accent` is the accent of the product of the page. Only the glass disc of the mark has
/// the color of the product. The well, the collar and the gold edge of the mark are the same on
/// every page.
pub fn azlin_orb(accent: Option<&str>) -> String {
    orb_socket(&orb::orb_mark(accent, "orb-h-"), &orb::orb_mark(accent, "orb-m-"))
}

/// The socket of the blog: the same layers around the mark of the blog ([`orb::blog_mark`]), whose disc is the blue
/// of the logo with the liturgical wheel, spun and blurred, at its edge and the white arrow on top.
pub fn azlin_blog_orb() -> String {
    orb_socket(&orb::blog_mark("orb-h-"), &orb::blog_mark("orb-m-"))
}

/// The two sockets around two copies of a mark, `home` for the link and `menu` for the button of a phone.
fn orb_socket(home: &str, menu: &str) -> String {
    let socket = |mark: &str| {
        format!(
            r##"          <span class="fl-orb-well" aria-hidden="true">
            <span class="fl-orb-well-shadow"></span>
            <span class="fl-orb-well-bounce"></span>
          </span>
          <span class="fl-orb-collar" aria-hidden="true"></span>
          <span class="fl-orb-stone">
            {mark}
            <span class="fl-orb-gloss" aria-hidden="true"></span>
            <span class="fl-orb-edge" aria-hidden="true"></span>
          </span>"##
        )
    };
    let (home, menu) = (socket(home), socket(menu));
    format!(
        r##"<a href="/" class="fl-orb fl-orb-home" aria-label="{home_label}">
{home}
        </a>
        <button class="fl-orb fl-orb-menu" type="button" aria-label="{menu_label}" aria-expanded="false" aria-controls="site-nav-panel"
          onclick="var o=document.body.classList.toggle('nav-open');this.setAttribute('aria-expanded',o);">
{menu}
        </button>"##,
        home_label = l10n::en("shell-home"),
        menu_label = l10n::en("shell-menu"),
    )
}

/// THE footer. Every page on the site gets this one - docs pages call it
/// directly, the landing templates carry a `<!-- FOOTER -->` marker that the
/// build fills in. It used to be copied by hand into five places, and a
/// change to the wording reached three of them.
///
/// The footer also carries `copy-button.js`, the one script of the Copy buttons: the buttons of
/// the code blocks, the buttons with `data-copy`, and `window.AzulCopy.copy(text, button)` for
/// the widgets page and the example blocks. It says "Copied!" on every button of the site.
pub fn azlin_footer() -> String {
    let copy_button = crate::live_templates::template!("copy-button.js");
    let credit = l10n::rich(
        "shell-footer",
        &[("amdg", r#"href="https://en.wikipedia.org/wiki/Ad_maiorem_Dei_gloriam" target="_blank" rel="noopener noreferrer""#)],
    );
    let mut footer = String::from(
        r#"<footer role="contentinfo" class="docs-footer">
    <div class="container">
      <p>{credit}</p>
    </div>
  </footer>
  <script>document.querySelectorAll('.mobile-menu a, .nav-links a').forEach(function(a){a.addEventListener('click',function(){document.body.classList.remove('nav-open');});});</script>
  <script>
"#
        .replace("{credit}", &credit),
    );
    footer.push_str(&copy_button);
    footer.push_str("  </script>");
    footer
}

/// Assemble a complete docs page in the azlin shell.
pub fn azlin_page(page: &AzlinPage, inline_css: bool) -> String {
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
  <title>{title}</title>
  {head}
  {head_extra}
</head>
<body class="docs">
  {nav}
  <main id="main-content" role="main">
{main}
  </main>
  {footer}
</body>
</html>"#,
        title = page.title,
        head = get_docs_head_tags(inline_css, page.page_css.as_deref(), page.active_nav),
        head_extra = page.head_extra,
        nav = azlin_nav(page.active_nav),
        main = dropcap::mark_main(&page.main_html, page.active_nav),
        footer = azlin_footer(),
    )
}

/// Write a docs page under BOTH `<dir>/<name>.html` (legacy inbound links)
/// and `<dir>/<name>/index.html` (serves the extensionless clean URL on
/// GitHub Pages and python -m http.server alike). Rendered pages link the
/// clean URL only; the .html twin is for old bookmarks/backlinks.
pub fn write_page_clean_url(dir: &std::path::Path, name: &str, html: &str) -> anyhow::Result<()> {
    use std::fs;
    fs::create_dir_all(dir)?;
    // a name such as `storage/docs` has a folder of its own
    if let Some(parent) = dir.join(name).parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(dir.join(format!("{name}.html")), html)?;
    let clean_dir = dir.join(name);
    fs::create_dir_all(&clean_dir)?;
    fs::write(clean_dir.join("index.html"), html)?;
    Ok(())
}

/// Guard against a stylesheet losing a section.
///
/// flora.css is ~3400 lines in one file, and it has been truncated three
/// times by an edit that replaced a marker-to-marker range whose end marker
/// had drifted past the middle of the file. Each time the site kept BUILDING
/// - CSS has no compile step, a missing rule is simply a rule that never
/// matches - and the damage only showed up as unstyled buttons and
/// UA-purple links in a screenshot.
///
/// So the stylesheets get a compile-time-ish contract instead: every section
/// that must exist is named here, and `cargo test -p azul-doc` fails if one
/// goes missing. Braces are counted too, since a half-eaten rule silently
/// swallows everything after it.
///
/// Add to these lists when you add a section. That is the point: the list is
/// the inventory, and losing an entry is now a test failure rather than a
/// visual regression someone has to notice.
#[cfg(test)]
mod stylesheet_contract {
    use super::heading_scale_test::{DOCS, FLORA, GUIDE, LANDING};

    const SEARCH: &str = include_str!("../../templates/azul-search.css");

    /// Sections of flora.css, in the order they appear. Every one of these has
    /// been lost at least once to an over-broad edit.
    const FLORA_REQUIRED: &[&str] = &[
        // tokens + the two dark blocks
        "--fl-pg:",
        "--fl-acc:",
        "--fl-rule-metal-bg:",
        "--fl-text:",
        ":root[data-theme=\"dark\"]",
        "prefers-color-scheme: dark",
        // chrome
        ".navbar {",
        ".navbar::after",
        ".fl-orb {",
        ".fl-orb-well",
        ".fl-lamp {",
        // the tabs, the flyover, the drawer, the beta banner and the feature blocks
        ".fl-tab.btn {",
        ".fl-fly {",
        ".fl-fly-in {",
        ".fl-m-head",
        ".fl-beta {",
        ".fl-beta-x {",
        ".pf-list {",
        ".shots {",
        ".docs-card-grid {",
        ".docs-card {",
        ".app-actions {",
        // the colours of the products
        "THE SITE ACCENTS",
        ":root[data-accent=\"green\"]",
        "--site-accent-violet-band:",
        // buttons - the section that keeps disappearing
        ".btn {",
        ".btn-primary {",
        ".btn-secondary {",
        ".btn-hero-primary {",
        ".btn-quiet {",
        // page structure
        ".hero {",
        ".hero::before",
        ".ui-hero::before",
        ".feature-card {",
        ".feature-media",
        ".faq-section {",
        ".docs-footer {",
        "footer {",
        // link colours - without these every link is UA purple
        "a:visited",
        ".btn-primary, .btn-primary:visited",
        // furniture, code, motion, the depth rig
        "::-webkit-scrollbar",
        ".token.comment",
        // a code block of a text, on every page (moved here from azul-docs.css, so the pages of the apps and the tools have it)
        ":is(.docs-content, .app-copy, .app-readme, .pd-section) pre,",
        "THE DROP PANEL",
        ".copy-btn,",
        ".docs-copy-btn {",
        "STONE RIG",
        "FLORA DESIGN - MOTION",
        "prefers-reduced-motion",
        // The language picker (moved here from ui-landing.css by the shared-picker commit a4e1553545).
        ".lang-grid button.active,",
    ];

    const DOCS_REQUIRED: &[&str] = &[
        "body.docs",
        ".docs-hero",
        ".docs-content p,",
        ".docs-content .docs-table {",
        "--docs-measure:",
        ".docs-list-item {",
        ".docs-layout",
    ];

    /// docs-guide.css - the guide index's cards live here.
    const GUIDE_REQUIRED: &[&str] = &[
        ".guide-grid",
        ".guide-card",
        ".guide-links",
        "a.guide-link",
        "a.guide-card-btn",
        ".guide-link-lead",
        ".azul-window",
        ".markdown-alert-warning",
        "@media print",
    ];

    const LANDING_REQUIRED: &[&str] = &[
        ".ui-hero {",
        // The GUI builder, the last section of the page (index.template.html #azbuilder).
        ".ui-builder {",
        ".ui-builder-grid {",
        ".feature-section {",
        ".code-panel {",
        ".example-code {",
        "#latestrelease {",
    ];

    const SEARCH_REQUIRED: &[&str] = &[
        ".azul-search {",
        ".azs-inline-row",
        ".azs-panel",
        ".azs-result a",
        ".azs-kind",
        "--azs-bg:",
    ];

    fn check(name: &str, css: &str, required: &[&str]) {
        let missing: Vec<_> = required.iter().filter(|s| !css.contains(**s)).collect();
        assert!(
            missing.is_empty(),
            "{name} lost {} section(s): {missing:?}\nA rule that is gone still compiles - it just \
             never matches. If you removed one on purpose, drop it from the list in the same \
             commit.",
            missing.len()
        );
        let open = css.matches('{').count();
        let close = css.matches('}').count();
        assert_eq!(
            open, close,
            "{name}: unbalanced braces ({open} open, {close} close)"
        );
    }

    /// The strip and the footer have exactly ONE source each. Both used to be
    /// copied by hand into the landing templates and the reftest report, and
    /// both drifted: /os kept an old tab label after the others were renamed,
    /// and a footer rewrite reached three of five copies. A template may carry
    /// the `<!-- NAV -->` / `<!-- FOOTER -->` marker; it may not carry the
    /// markup.
    #[test]
    fn nav_and_footer_have_one_source() {
        const TEMPLATES: &[(&str, &str)] = &[
            (
                "index.template.html",
                include_str!("../../templates/index.template.html"),
            ),
            (
                "azlin-index.template.html",
                include_str!("../../templates/azlin-index.template.html"),
            ),
            (
                "product.template.html",
                include_str!("../../templates/product.template.html"),
            ),
            (
                "report_template.html",
                include_str!("../reftest/report_template.html"),
            ),
        ];
        for (name, html) in TEMPLATES {
            assert!(
                !html.contains("<nav class=\"navbar\""),
                "{name} carries its own nav strip - use <!-- NAV --> and let                  \
                 docgen::azlin_nav render it"
            );
            assert!(
                !html.contains("class=\"docs-footer\""),
                "{name} carries its own footer - use <!-- FOOTER --> and let                  \
                 docgen::azlin_footer render it"
            );
            assert!(
                html.contains("<!-- NAV -->") && html.contains("<!-- FOOTER -->"),
                "{name} is missing a <!-- NAV --> or <!-- FOOTER --> marker"
            );
        }
    }

    #[test]
    fn stylesheets_keep_their_sections() {
        check("flora.css", &crate::css_palette::expanded(FLORA), FLORA_REQUIRED);
        check("azul-docs.css", DOCS, DOCS_REQUIRED);
        check("docs-guide.css", GUIDE, GUIDE_REQUIRED);
        check("ui-landing.css", LANDING, LANDING_REQUIRED);
        check("azul-search.css", &crate::css_palette::expanded(SEARCH), SEARCH_REQUIRED);
    }

    /// The dark palette is needed twice - once for the system preference, once for the explicit
    /// toggle - and the two have to agree, or choosing a theme silently gives you a different
    /// one. The stylesheets write the list once and the build writes it out twice
    /// (`css_palette`), so this reads the stylesheet as a visitor gets it. A name or a value that
    /// differs between the two blocks fails the test.
    #[test]
    fn dark_blocks_agree() {
        let flora = crate::css_palette::expanded(FLORA);
        if let Some(drift) = dark_drift(
            &flora,
            "@media (prefers-color-scheme: dark) {\n    :root:not([data-theme=\"light\"]) {",
            "\n    }\n}",
            ":root[data-theme=\"dark\"] {",
            "\n}",
        ) {
            panic!("flora.css: {drift}");
        }
        let search = crate::css_palette::expanded(SEARCH);
        if let Some(drift) = dark_drift(
            &search,
            "@media (prefers-color-scheme: dark) {\n  :root:not([data-theme=\"light\"]) .azul-search {",
            "\n  }\n}",
            ":root[data-theme=\"dark\"] .azul-search {",
            "\n}",
        ) {
            panic!("azul-search.css: {drift}");
        }
    }

    /// A value that differs in one of the two blocks is seen, and so is a name that is missing.
    #[test]
    fn a_dark_block_that_drifts_from_the_other_is_reported() {
        const MEDIA: &str = "@media (prefers-color-scheme: dark) {\n    :root:not([data-theme=\"light\"]) {";
        const MEDIA_END: &str = "\n    }\n}";
        const ATTR: &str = ":root[data-theme=\"dark\"] {";
        let flora = crate::css_palette::expanded(FLORA);
        let drift = |from: &str, to: &str| {
            let (media, attr) = flora.split_once(ATTR).expect("the toggle block");
            let attr = attr.replacen(from, to, 1);
            dark_drift(&format!("{media}{ATTR}{attr}"), MEDIA, MEDIA_END, ATTR, "\n}")
        };
        assert_eq!(drift("--fl-ink: #E7E7E7;", "--fl-ink: #E7E7E7;"), None);
        let value = drift("--fl-ink: #E7E7E7;", "--fl-ink: #E7E7E8;").expect("a changed value");
        assert!(value.contains("--fl-ink"), "{value}");
        let name = drift("--fl-ink2: #DCDCDC;", "--fl-ink3: #DCDCDC;").expect("a changed name");
        assert!(name.contains("--fl-ink2") || name.contains("--fl-ink3"), "{name}");
        let gone = drift("--fl-fld2: #242424;", "").expect("a missing declaration");
        assert!(gone.contains("--fl-fld2"), "{gone}");
    }

    /// The declarations of a block, in order, as (name, value): the comments are cut, and the
    /// white space of a value is one blank.
    fn declarations(block: &str) -> Vec<(String, String)> {
        let mut plain = String::new();
        let mut rest = block;
        while let Some(at) = rest.find("/*") {
            plain.push_str(&rest[..at]);
            rest = &rest[at..];
            let close = rest.find("*/").expect("a comment that never ends");
            rest = &rest[close + 2..];
        }
        plain.push_str(rest);
        plain
            .split(';')
            .filter_map(|d| d.split_once(':'))
            .map(|(name, value)| {
                (
                    name.trim().to_string(),
                    value.split_whitespace().collect::<Vec<_>>().join(" "),
                )
            })
            .collect()
    }

    /// `None` when the block of the system preference and the block of the toggle declare the same
    /// names with the same values in the same order. Else what differs first.
    fn dark_drift(
        css: &str,
        media_open: &str,
        media_close: &str,
        attr_open: &str,
        attr_close: &str,
    ) -> Option<String> {
        let media = declarations(
            css.split(media_open).nth(1).expect("the block of the system preference").split(media_close).next().unwrap(),
        );
        let attr = declarations(
            css.split(attr_open).nth(1).expect("the block of the toggle").split(attr_close).next().unwrap(),
        );
        for (m, a) in media.iter().zip(&attr) {
            if m != a {
                return Some(format!(
                    "the two dark blocks differ: the system preference has `{}: {}` where the toggle has `{}: {}`",
                    m.0, m.1, a.0, a.1
                ));
            }
        }
        if media.len() != attr.len() {
            let (more, which) = if media.len() > attr.len() { (&media, "system preference") } else { (&attr, "toggle") };
            let shorter = media.len().min(attr.len());
            return Some(format!(
                "the two dark blocks differ: only the {which} has `{}` and what follows it",
                more[shorter].0
            ));
        }
        None
    }
}

#[cfg(test)]
mod shipped_tier_tests {
    use super::*;

    /// scripts/e2e_language_matrix.sh's SHIPPED_LANGS is what CI gates on;
    /// SHIPPED_LANGUAGES is what the site claims. They must be the same set.
    #[test]
    fn the_site_ships_exactly_what_the_e2e_gate_gates() {
        let script = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../scripts/e2e_language_matrix.sh"
        ))
        .expect("scripts/e2e_language_matrix.sh next to the doc crate");
        let start = script
            .find("SHIPPED_LANGS=(")
            .expect("SHIPPED_LANGS=( in the script");
        let end = script[start..].find("\n)").expect("closing paren") + start;
        let mut gated: Vec<&str> = script[start + "SHIPPED_LANGS=(".len()..end]
            .lines()
            .map(|l| l.split('#').next().unwrap_or(""))
            .flat_map(|l| l.split_whitespace())
            .collect();
        gated.sort_unstable();
        let mut shipped: Vec<&str> = SHIPPED_LANGUAGES.to_vec();
        shipped.sort_unstable();
        assert_eq!(
            shipped, gated,
            "docgen::SHIPPED_LANGUAGES (what the site shows) != SHIPPED_LANGS in \
             scripts/e2e_language_matrix.sh (what CI gates). Change both, or neither."
        );
        let bstart = script
            .find("BETA_LANGS=(")
            .expect("BETA_LANGS=( in the script");
        let bend = script[bstart..].find(')').expect("closing paren") + bstart;
        let beta: Vec<&str> = script[bstart + "BETA_LANGS=(".len()..bend]
            .split_whitespace()
            .collect();
        for l in SHIPPED_LANGUAGES {
            assert!(
                !beta.contains(l),
                "{l} is in SHIPPED_LANGUAGES and in BETA_LANGS of the matrix script; a tier is one or the other"
            );
        }
    }
}

/// The navigation is on a page once. The footer does not repeat it.
#[cfg(test)]
#[path = "nav_once_test.rs"]
mod nav_once_test;

#[cfg(test)]
#[path = "site_style_test.rs"]
mod site_style_test;

/// The italic of the site: its O, and the room before the ligatures of the letter f.
#[cfg(test)]
#[path = "calmet_italic_test.rs"]
mod calmet_italic_test;

/// One heading scale on /ui, the product pages and the front page.
#[cfg(test)]
#[path = "heading_scale_test.rs"]
mod heading_scale_test;

/// What the tests of several modules share: `api.json`, the catalog of the widgets, a deep stack.
#[cfg(test)]
mod test_support;

/// The head, the theme script and the footer that every page of the site gets.
#[cfg(test)]
#[path = "page_shell_test.rs"]
mod page_shell_test;

/// What the tests of the hero pictures and of the screenshots share: a WebP file with a header, a site folder.
#[cfg(test)]
#[path = "shot_fixtures_test.rs"]
mod shot_fixtures_test;

/// The tiles of the bands: the cross of the front page, and the damask, rosette and lattice of three products.
#[cfg(test)]
#[path = "band_tiles_test.rs"]
mod band_tiles_test;

/// Scripts of the site that run under node in the tests.
#[cfg(test)]
#[path = "node_harness_test.rs"]
mod node_harness_test;

/// The Copy buttons of the site: one script in the footer.
#[cfg(test)]
#[path = "copy_button_test.rs"]
mod copy_button_test;

/// The store of the review tool.
#[cfg(test)]
#[path = "azul_review_test.rs"]
mod azul_review_test;

/// The type table of the API reference against the code generators.
#[cfg(test)]
#[path = "api_lang_table_test.rs"]
mod api_lang_table_test;
