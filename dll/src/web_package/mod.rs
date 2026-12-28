//! `AZ_BACKEND=target/MyApp.sdt ./MyApp`: a desktop program packs itself as a web app. No window opens. The program renders each of its
//! routes to a page, writes them with their styles, pictures and fonts as the folder of a site, and `azproxy package` makes one signed file
//! of it. `azproxy serve --file target/MyApp.sdt` shows it, `azproxy deploy target/MyApp.sdt` puts it online.
//!
//! - `target`: the value of `AZ_BACKEND`, the name and the host
//! - `package_settings`: what the environment says about the lifter and the search path
//! - `restart`: the start with the library that has the lifter
//! - `frames`: the windows without a screen that the pages are made of
//! - `page`, `css`, `sheet`: the elements, their styles, light and dark and the widths, as HTML and CSS without a script
//! - `files`: pictures and fonts, named by their content
//! - `lifter`: the one place where the code of the callbacks comes in (nothing today)

pub mod css;
pub mod files;
pub mod frames;
pub mod lifter;
pub mod package_settings;
pub mod page;
pub mod restart;
pub mod sheet;
pub mod target;

use std::{
    collections::BTreeSet,
    ffi::OsStr,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

use azlin_run_program::{Env, Program, Run, Time, DESKTOP, SYSTEM};
use azlin_sdt::{
    appdesc::{hash_token, AppDescription, AppPage, IdleControl, RouteDesc},
    appdesc_write::write_app_folder,
    limits::Limits,
};
use azul_core::{
    callbacks::LayoutCallback,
    icon::SharedIconProvider,
    resources::{match_route, AppConfig, RawImage, RawImageData, RawImageFormat, RouteMatch},
    xml::html::{encode_attribute, encode_text},
};
use azul_css::system::DarkLightMode;

use files::{slug, Store};
use frames::Stage;
use package_settings::PackageSettings;
use page::{render, Control, Rendered};
use sheet::{combine, looks_for, Look};
use target::Target;

/// The file that a person writes for the site, in the folder the program is started in.
static SITE_FILE: &str = "azproxy.json";
/// The largest such file that is read.
const SITE_FILE_MAX: u64 = 4 * 1024 * 1024;
/// The most lines of the list of controls on the terminal.
const LISTED: usize = 20;
static BASE_CSS: &str = include_str!("base.css");

/// One route: its pattern and its layout.
#[derive(Clone)]
struct Route {
    pattern: String,
    layout: LayoutCallback,
}

/// A page that is ready.
struct Page {
    title: Option<String>,
    lang: Option<String>,
    html_body: String,
    style: String,
    controls: Vec<Control>,
}

/// What was made, for the lines on the terminal.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Report {
    pub pages: Vec<String>,
    pub idle_controls: Vec<IdleControl>,
    pub notes: Vec<String>,
    /// The routes that the person's `azproxy.json` did not name.
    pub added: Vec<String>,
    pub files: usize,
    pub bytes: u64,
}

/// Runs the program as its own packager, when `AZ_BACKEND` asks for it. Gives whether it did: then no window opens.
pub fn run_if_asked(backend: Option<&str>, settings: &PackageSettings, stage: impl FnOnce() -> Stage) -> bool {
    let Some(target) = target::target(backend) else { return false };
    if let Err(sentence) = start(&target, settings, stage) {
        eprintln!("[azul] {}: {sentence}", target.file.display());
        std::process::exit(1);
    }
    true
}

fn start(target: &Target, settings: &PackageSettings, stage: impl FnOnce() -> Stage) -> Result<(), String> {
    if !target.folder().is_dir() {
        return Err(format!("the folder {} does not exist", target.folder().display()));
    }
    let mut why = None;
    if let Some(start) = restart::Start::of_process(settings) {
        match restart::plan(&start, restart::has_lifter())? {
            restart::Plan::Here(sentence) => why = sentence,
            restart::Plan::Again(library) => std::process::exit(restart::again(&start, &library, target.folder())?),
        }
    }
    let own = Path::new(SITE_FILE);
    let beside = target.folder().join(SITE_FILE);
    let made_here = was_made_by_a_run(&beside);
    let is_beside = same_file(&beside, own);
    // The file beside the target is build output, and a person's file is never written over: it is told apart by what the last run noted.
    if beside.exists() && !made_here && !is_beside {
        return Err(format!("{} was written or changed by a person, and this run would replace it: start the program in that folder, so that the file is used, or move it away", beside.display()));
    }
    let person = if is_beside && made_here { None } else { read_site_file(own)? };
    let is_the_persons = is_beside && person.is_some();
    let site = target.site();
    let work = target.folder().join(format!(".{}.build-{}", target.name, std::process::id()));
    let made = pack(stage(), target, person.as_deref(), &work);
    let (mut report, site_file) = match made {
        Ok(made) => made,
        Err(sentence) => {
            let _ = std::fs::remove_dir_all(&work);
            return Err(sentence);
        }
    };
    report.notes.extend(why);
    if !is_the_persons {
        let failed = |e: std::io::Error| format!("{} cannot be written: {e}", beside.display());
        std::fs::write(&beside, &site_file).map_err(failed)?;
        std::fs::write(note_of(&beside), hash_token(site_file.as_bytes())).map_err(failed)?;
    }
    let signed = finish(target, &work, &site, find_azproxy(&settings.path))?;
    // The file is written, also when nobody reads the lines any more.
    let _ = std::io::stdout().write_all(lines(target, &report, signed, (!is_the_persons).then_some(beside.as_path())).as_bytes());
    Ok(())
}

/// Where a run notes what it wrote to the `azproxy.json` beside the target: `.azproxy.json.made`.
fn note_of(beside: &Path) -> PathBuf {
    beside.with_file_name(format!(".{SITE_FILE}.made"))
}

/// Whether the file is what the last run wrote, letter by letter.
fn was_made_by_a_run(beside: &Path) -> bool {
    matches!((std::fs::read(beside), std::fs::read_to_string(note_of(beside))), (Ok(text), Ok(note)) if note.trim() == hash_token(&text))
}

/// Whether this app was started to pack itself.
#[must_use]
pub fn packs(backend: Option<&str>) -> bool {
    target::target(backend).is_some()
}

/// The settings of an app that packs itself: what this computer says about colours, modes and user style sheets stays out of the pages.
#[must_use]
pub fn settings_for_packing(mut settings: crate::desktop::app_settings::AppSettings) -> crate::desktop::app_settings::AppSettings {
    if packs(settings.shell.backend.as_deref()) {
        settings.css = azul_css::settings::CssSettings { ricing: azul_css::system::RicingMode::Off, ..Default::default() };
    }
    settings
}

/// The window's menu bar as a part of the page, on every system the same: a desktop shows it in a bar of its own or at the top of the screen.
#[must_use]
pub fn with_menu_bar(page: azul_core::dom::Dom) -> azul_core::dom::Dom {
    let Some(menu) = page.root.get_menu_bar().cloned() else { return page };
    let bar = azul_layout::widgets::menubar::build_menubar_dom(&menu);
    azul_layout::widgets::menubar::page_below_the_bar(bar, page)
}

fn same_file(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// The `azproxy.json` of the person, or `None` when there is none.
fn read_site_file(path: &Path) -> Result<Option<String>, String> {
    let size = match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => meta.len(),
        _ => return Ok(None),
    };
    if size > SITE_FILE_MAX {
        return Err(format!("{} is {size} bytes and the most that is read is {SITE_FILE_MAX}", path.display()));
    }
    std::fs::read_to_string(path).map(Some).map_err(|e| format!("{} cannot be read: {e}", path.display()))
}

/// The routes in the order they were registered. An app whose routes leave `/` out shows the layout of its first window there.
fn routes_of(config: &AppConfig, first: &LayoutCallback) -> Vec<Route> {
    let mut routes: Vec<Route> = config.routes.as_ref().iter().map(|route| Route { pattern: route.pattern.as_str().to_string(), layout: route.layout_callback.clone() }).collect();
    if config.match_route_for_path("/").is_none() {
        routes.insert(0, Route { pattern: "/".to_string(), layout: first.clone() });
    }
    routes
}

/// The place of the route that shows `path`, as the app chooses it: the most literal parts, then the first one.
fn route_of(routes: &[Route], path: &str) -> Option<usize> {
    let literal = |pattern: &str| pattern.split('/').filter(|part| !part.is_empty() && !part.starts_with(':')).count();
    let mut best: Option<(usize, usize)> = None;
    for (at, route) in routes.iter().enumerate().filter(|(_, route)| match_route(&route.pattern, path).is_some()) {
        let rank = literal(&route.pattern);
        if best.map_or(true, |(_, have)| rank > have) {
            best = Some((at, rank));
        }
    }
    best.map(|(at, _)| at)
}

/// `/about` for `//about/`: a path as the routes read it.
fn plain_path(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    format!("/{}", parts.join("/"))
}

/// The file that answers `/about`: `/about/index.html`.
fn file_of(path: &str) -> String {
    if path == "/" {
        "/index.html".to_string()
    } else {
        format!("{path}/index.html")
    }
}

/// Renders the app and writes the folder of the site to `work`. Gives what was made, and the text of the filled in `azproxy.json`.
///
/// # Errors
///
/// One sentence.
pub fn pack(mut stage: Stage, target: &Target, person: Option<&str>, work: &Path) -> Result<(Report, String), String> {
    // As every window without a screen: nothing is shown and no key of the desktop is taken.
    crate::desktop::notifications::use_headless_backend();
    crate::desktop::global_hotkey::install_simulated_backend();
    let program = env!("CARGO_PKG_VERSION");
    let icons = frames::icons(&mut stage.config);
    let routes = routes_of(&stage.config, &stage.window.window_state.layout_callback);
    let mut store = Store::new(stage.config.bundled_fonts.as_ref());
    let mut report = Report::default();
    let base = store.hashed("/az/fw/base", "css", BASE_CSS.as_bytes().to_vec(), "data");
    let icon = icon_file(&stage, &icons, &mut store);

    let mut pages: Vec<(String, Page)> = Vec::new();
    let mut described: Vec<RouteDesc> = Vec::new();
    let mut found: Vec<(String, Control)> = Vec::new();
    for (at, route) in routes.iter().enumerate() {
        let dynamic = route.pattern.split('/').any(|part| part.starts_with(':'));
        let path = plain_path(&route.pattern);
        let file = if dynamic { format!("/app/route/{}.html", slug(&route.pattern)) } else { file_of(&path) };
        if pages.iter().any(|(have, _)| *have == file) {
            return Err(format!("the routes {} and an earlier one have the page {file}: give one of them another name", route.pattern));
        }
        let page = render_route(&stage, &icons, route, &path, &mut store)?;
        let mut controls = page.controls.clone();
        let mut desc = RouteDesc { pattern: route.pattern.clone(), first_paint: Some(file.clone()), ..RouteDesc::default() };
        report.pages.push(if dynamic { route.pattern.clone() } else { path });
        pages.push((file, page));
        if dynamic {
            let values = azlin_sdt::sitefill::paths_of(person, &route.pattern, program).map_err(|e| e.to_string())?;
            if values.is_empty() {
                report.notes.push(format!("{}: one page for all values. Name the ones to render in azproxy.json: {{ \"match\": \"{}\", \"paths\": [\"{}\"] }}", route.pattern, route.pattern, example(&route.pattern)));
            }
            for value in values {
                let value = plain_path(&value);
                match route_of(&routes, &value) {
                    Some(other) if other != at => {
                        report.notes.push(format!("{value}: the route {} shows this address, not {}", routes[other].pattern, route.pattern));
                        continue;
                    }
                    Some(_) => {}
                    None => return Err(format!("azproxy.json: {value} is no address of the route {}", route.pattern)),
                }
                let file = file_of(&value);
                if desc.pages.iter().any(|page| page.path == value) {
                    continue;
                }
                let page = render_route(&stage, &icons, route, &value, &mut store)?;
                add_controls(&mut controls, &page.controls);
                pages.push((file.clone(), page));
                report.pages.push(value.clone());
                desc.pages.push(AppPage { path: value, file });
            }
        }
        found.extend(controls.into_iter().map(|control| (route.pattern.clone(), control)));
        described.push(desc);
    }

    // The code of the app. Without a lifter nothing comes back, and every control is on the list.
    let layouts: Vec<(String, LayoutCallback)> = routes.iter().map(|route| (route.pattern.clone(), route.layout.clone())).collect();
    let callbacks: Vec<usize> = found.iter().map(|(_, control)| control.callback).collect::<BTreeSet<_>>().into_iter().collect();
    let lifted = lifter::lift(&lifter::Wanted { app_data: &stage.app_data, layouts: &layouts, callbacks: &callbacks });
    for (pattern, runtime) in &lifted.layouts {
        if let Some(desc) = described.iter_mut().find(|desc| desc.pattern == *pattern) {
            desc.layout.clone_from(runtime);
        }
    }
    report.idle_controls = idle(&found, &lifted.callbacks);

    let config = &stage.config;
    let window_title = stage.window.window_state.title.as_str().trim();
    let title = pages.first().and_then(|(_, page)| page.title.clone()).or_else(|| Some(window_title.to_string()).filter(|title| !title.is_empty())).unwrap_or_else(|| target.name.clone());
    let own = frames::language(config).id.as_str().to_string();
    let lang = pages.first().and_then(|(_, page)| page.lang.clone()).unwrap_or_else(|| own.clone());
    for (file, page) in pages {
        let stem = format!("/az/css/{}", slug(file.trim_end_matches("index.html").trim_end_matches(".html")));
        let sheet = store.hashed(&stem, "css", page.style.into_bytes(), "data");
        let head = Head { title: page.title.as_deref().unwrap_or(&title), lang: page.lang.as_deref().unwrap_or(&own), icon: icon.as_deref(), sheets: [&base, &sheet], more: &lifted.head };
        store.named(&file, html(&head, &page.html_body).into_bytes(), "shell");
    }
    report.notes.extend(store.left_out.iter().map(|what| format!("Not in the pages: {what}")));

    let mut languages: Vec<String> = config.fluent_locales.as_ref().iter().map(|pair| pair.key.as_str().to_string()).collect();
    languages.dedup();
    let mut files = store.into_files();
    files.extend(lifted.files);
    let desc = AppDescription {
        name: target.name.clone(),
        app_id: config.app_id.as_str().to_string(),
        hosts: vec![target.host(config.app_id.as_str())],
        title: title.chars().take(200).collect(),
        lang,
        theme: slug_or_empty(config.theme.as_str()),
        mode: match config.mode {
            azul_core::window::OptionDarkLightMode::Some(DarkLightMode::Dark) => "dark".to_string(),
            azul_core::window::OptionDarkLightMode::Some(DarkLightMode::Light) => "light".to_string(),
            azul_core::window::OptionDarkLightMode::None => String::new(),
        },
        version: None,
        start: "/".to_string(),
        shell: "/index.html".to_string(),
        routes: described,
        files,
        runtimes: lifted.runtimes,
        persist: "none".to_string(),
        icon,
        languages,
        idle_controls: report.idle_controls.clone(),
        site_file: person.map(str::to_string),
        ..AppDescription::default()
    };
    let folder = write_app_folder(&desc, work, &Limits::default()).map_err(|e| e.to_string())?;
    report.files = folder.files;
    report.bytes = folder.bytes;
    report.added = folder.added;
    report.notes.extend(folder.warnings);
    Ok((report, folder.site_text))
}

/// `/user/1` for `/user/:id`.
fn example(pattern: &str) -> String {
    let parts: Vec<&str> = pattern.split('/').map(|part| if part.starts_with(':') { "1" } else { part }).collect();
    parts.join("/")
}

fn slug_or_empty(text: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        slug(text)
    }
}

/// Renders a route at an address: once for each width and mode that makes a difference.
fn render_route(stage: &Stage, icons: &SharedIconProvider, route: &Route, path: &str, store: &mut Store) -> Result<Page, String> {
    // The page for all values of a route has none: `get_route_param` gives an empty text.
    let matched = match_route(&route.pattern, path).filter(|_| !path.contains(':')).unwrap_or_else(|| RouteMatch { pattern: route.pattern.clone().into(), params: azul_core::window::StringPairVec::from_const_slice(&[]) });
    let modes = frames::modes(&stage.config);
    let width = stage.window.window_state.size.dimensions.width.clamp(320.0, 4096.0);
    let failed = |e: String| format!("the route {path} cannot be laid out: {e}");
    let first = stage.show(icons, &matched, &route.layout, width, modes[0]).map_err(failed)?;
    let layout = first.common.layout_window.as_ref().ok_or_else(|| failed("the window has no layout".to_string()))?;
    let mut wanted = looks_for(width, &frames::breaks(layout), &modes);
    let (media, ..) = wanted.remove(0);
    let mut looks = vec![Look { media, page: render(layout, store) }];
    drop(first);
    for (media, width, dark) in wanted {
        let window = stage.show(icons, &matched, &route.layout, width, dark).map_err(failed)?;
        if let Some(layout) = window.common.layout_window.as_ref() {
            looks.push(Look { media, page: render(layout, store) });
        }
    }
    let sheet = combine(&looks);
    let mut style = store.take_faces();
    style.push_str(&canvas(stage, &modes));
    style.push_str(&sheet.css);
    let mut controls: Vec<Control> = Vec::new();
    for look in &looks {
        add_controls(&mut controls, &look.page.controls);
    }
    let Rendered { title, lang, .. } = looks.swap_remove(0).page;
    Ok(Page { title, lang, html_body: sheet.body, style, controls })
}

/// Adds the controls of another look or another value of the same route: the same control is one, and two of the same name in one page are two.
fn add_controls(all: &mut Vec<Control>, page: &[Control]) {
    let mut left = all.clone();
    for control in page {
        match left.iter().position(|have| have == control) {
            Some(at) => drop(left.remove(at)),
            None => all.push(control.clone()),
        }
    }
}

/// The colour behind the page, as the window has it: the one the app names for each mode, or the one of the browser.
fn canvas(stage: &Stage, modes: &[bool]) -> String {
    let mut css = String::new();
    if let [dark] = modes {
        css.push_str(&format!(":root{{color-scheme:{}}}\n", if *dark { "dark" } else { "light" }));
    }
    let named = |dark: bool| if dark { stage.window.background_color_dark.as_option().copied() } else { stage.window.background_color_light.as_option().copied() };
    for dark in modes {
        if let Some(color) = named(*dark) {
            let rule = format!("html{{background:#{:02x}{:02x}{:02x}{:02x}}}\n", color.r, color.g, color.b, color.a);
            css.push_str(&if *dark && modes.len() > 1 { format!("@media (prefers-color-scheme: dark){{\n{rule}}}\n") } else { rule });
        }
    }
    css
}

/// The icon of the app as a file of the site.
fn icon_file(stage: &Stage, icons: &SharedIconProvider, store: &mut Store) -> Option<String> {
    let spec = stage.app_icon.as_ref()?;
    let fonts = stage.font_manager.as_ref()?;
    let drawn = crate::desktop::tray::render_named_icon(spec.as_str(), 256, icons, fonts)?;
    let image = RawImage {
        pixels: RawImageData::U8(drawn.rgba.into()),
        width: drawn.width as usize,
        height: drawn.height as usize,
        premultiplied_alpha: false,
        data_format: RawImageFormat::RGBA8,
        tag: Vec::new().into(),
    };
    let bytes = azul_layout::image::encode::encode_png(&image).into_result().ok()?.into_library_owned_vec();
    Some(store.hashed("/az/icon", "png", bytes, "icon"))
}

/// The list of the controls whose callback is not in the browser.
fn idle(found: &[(String, Control)], lifted: &[usize]) -> Vec<IdleControl> {
    found.iter().filter(|(_, control)| !lifted.contains(&control.callback)).map(|(route, control)| IdleControl { route: route.clone(), control: control.shown.clone(), callback: function_name(control.callback) }).collect()
}

/// The name of a function of the program, for a person who looks for it. Empty when the program was built without names.
fn function_name(address: usize) -> String {
    let mut name = String::new();
    backtrace::resolve(address as *mut core::ffi::c_void, |symbol| {
        if name.is_empty() {
            if let Some(found) = symbol.name() {
                // Without the hash at the end, which differs from build to build.
                name = format!("{found:#}");
            }
        }
    });
    name
}

struct Head<'a> {
    title: &'a str,
    lang: &'a str,
    icon: Option<&'a str>,
    sheets: [&'a str; 2],
    more: &'a str,
}

fn html(head: &Head<'_>, body: &str) -> String {
    let mut text = format!(
        "<!DOCTYPE html>\n<html lang=\"{}\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{}</title>\n",
        encode_attribute(head.lang),
        encode_text(head.title)
    );
    if let Some(icon) = head.icon {
        text.push_str(&format!("<link rel=\"icon\" type=\"image/png\" href=\"{icon}\">\n<link rel=\"apple-touch-icon\" href=\"{icon}\">\n"));
    }
    for sheet in head.sheets {
        text.push_str(&format!("<link rel=\"stylesheet\" href=\"{sheet}\">\n"));
    }
    text.push_str(head.more);
    text.push_str(&format!("</head>\n<body><div class=\"az\">{body}</div></body>\n</html>\n"));
    text
}

/// How long `azproxy package` may take: it compresses every file of the site.
const PACKING: Duration = Duration::from_secs(30 * 60);

/// Makes the signed file with `azproxy`, when this computer has it. Without it the folder of the site stays, and `false` comes back.
///
/// The key that signs is the owner's, and this process never sees it: any program could be the one that is packed.
fn finish(target: &Target, work: &Path, site: &Path, azproxy: Option<PathBuf>) -> Result<bool, String> {
    let Some(azproxy) = azproxy else {
        put_in_place(work, site)?;
        return Ok(false);
    };
    let words = [OsStr::new("package"), work.as_os_str(), target.file.as_os_str()];
    // its settings and its keys are in the home of the person or in AZPROXY_HOME; the keyring of a Linux desktop is asked through DESKTOP. The library
    // with the lifter, which LD_PRELOAD names after a restart, is for this program and not for the one that signs
    let env = Env::ours(&[SYSTEM, DESKTOP, &["AZPROXY_HOME"]]);
    let sentence = match Run::new(Program::file(&azproxy), words, env, Time::AtMost(PACKING)).run() {
        Ok(ran) if ran.went_well() => {
            // What azproxy says about the page and about the key is for the person.
            // drop: the file is made, also when nobody reads our error output
            let _ = std::io::stderr().write_all(&ran.err.bytes);
            let _ = std::fs::remove_dir_all(work);
            // The folder of an earlier run without azproxy is not this version.
            if is_a_site_of_ours(site) {
                let _ = std::fs::remove_dir_all(site);
            }
            return Ok(true);
        }
        Ok(ran) => format!("it {}: {}", ran.end, ran.err.text().trim()),
        Err(e) => e.to_string(),
    };
    put_in_place(work, site)?;
    Err(format!("the site is in {}, and {} did not make a file of it: {sentence}", site.display(), azproxy.display()))
}

/// Whether `site` is a folder that an earlier run wrote: it is replaced, any other is not.
fn is_a_site_of_ours(site: &Path) -> bool {
    site.join("app").join("routes.json").is_file()
}

fn put_in_place(work: &Path, site: &Path) -> Result<(), String> {
    if site.exists() {
        if !is_a_site_of_ours(site) {
            let _ = std::fs::remove_dir_all(work);
            return Err(format!("{} is there and is no site of this program: move it away", site.display()));
        }
        std::fs::remove_dir_all(site).map_err(|e| format!("{} cannot be replaced: {e}", site.display()))?;
    }
    std::fs::rename(work, site).map_err(|e| format!("{} cannot be written: {e}", site.display()))
}

/// The program `azproxy`: in the search path, or beside this program.
fn find_azproxy(path: &std::ffi::OsStr) -> Option<PathBuf> {
    let name = if cfg!(windows) { "azproxy.exe" } else { "azproxy" };
    let beside = std::env::current_exe().ok().and_then(|program| program.parent().map(Path::to_path_buf));
    std::env::split_paths(path).chain(beside).filter(|folder| folder.is_absolute()).map(|folder| folder.join(name)).find(|file| file.is_file())
}

fn count(number: usize, word: &str) -> String {
    if number == 1 {
        format!("1 {word}")
    } else {
        format!("{number} {word}s")
    }
}

/// `12 controls do nothing in the browser yet`
#[must_use]
pub fn idle_sentence(number: usize) -> Option<String> {
    match number {
        0 => None,
        1 => Some("1 control does nothing in the browser yet".to_string()),
        _ => Some(format!("{number} controls do nothing in the browser yet")),
    }
}

/// The lines on the terminal.
#[must_use]
pub fn lines(target: &Target, report: &Report, signed: bool, site_file: Option<&Path>) -> String {
    let file = target.file.display();
    let made = if signed { file.to_string() } else { target.site().display().to_string() };
    let mut text = format!("{made}: {}, {}, {} KB\n", count(report.pages.len(), "page"), count(report.files, "file"), report.bytes.div_ceil(1024));
    for page in &report.pages {
        text.push_str(&format!("  {page}\n"));
    }
    if let Some(sentence) = idle_sentence(report.idle_controls.len()) {
        text.push_str(&format!("{sentence}:\n"));
        for control in report.idle_controls.iter().take(LISTED) {
            let name = if control.callback.is_empty() { String::new() } else { format!(" ({})", control.callback) };
            text.push_str(&format!("  {} {}{name}\n", control.route, control.control));
        }
        if report.idle_controls.len() > LISTED {
            text.push_str(&format!("  and {} more\n", report.idle_controls.len() - LISTED));
        }
    }
    for note in &report.notes {
        text.push_str(&format!("{note}\n"));
    }
    if let Some(site_file) = site_file {
        let added = if report.added.is_empty() { String::new() } else { format!(" (added: {})", report.added.join(", ")) };
        text.push_str(&format!("{}{added}\n", site_file.display()));
    } else if !report.added.is_empty() {
        text.push_str(&format!("In the package and not in {SITE_FILE}: {}\n", report.added.join(", ")));
    }
    if signed {
        text.push_str(&format!("See it: azproxy serve --file {file}\nPut it online: azproxy deploy {file}\n"));
    } else {
        text.push_str(&format!("Not signed yet, azproxy is not on this computer. Where it is: azproxy package {made} {file}\n"));
    }
    text
}
