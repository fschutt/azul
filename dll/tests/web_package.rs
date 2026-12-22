//! `AZ_BACKEND=target/App.sdt ./App`: a program packs itself as a web app. A whole app runs in a process of its own and writes its folder; the
//! rest looks at the parts: the elements a browser can read, the styles of light and dark and of the widths, the start with a lifter.
//!
//! `cargo test -p azul-dll --features web-package --test web_package`

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use azul::web_package::{
    css::{difference, family_name, NodeStyle, Style},
    files::Store,
    idle_sentence,
    package_settings::PackageSettings,
    page::{render, Piece, Rendered, Trees},
    restart::{plan, Plan, Start},
    sheet::{combine, looks_for, Look},
    target::target,
};
use azul_core::{
    a11y::SmallAriaInfo,
    callbacks::{CoreCallback, LayoutCallbackInfo, Update},
    dom::{Dom, DomId},
    events::{EventFilter, HoverEventFilter},
    id::NodeId,
    refany::RefAny,
    resources::AppConfig,
    styled_dom::StyledDom,
};
use azul_layout::window_state::WindowCreateOptions;

// The app that is packed

struct Counter {
    #[allow(dead_code)]
    secret: String,
}

extern "C" fn on_save(_: RefAny, _: azul_layout::callbacks::CallbackInfo) -> Update {
    panic!("a callback ran while the app was packed");
}

fn button(text: &str) -> Dom {
    Dom::create_button(text, SmallAriaInfo::label(text)).with_callback(EventFilter::Hover(HoverEventFilter::MouseUp), RefAny::new(0u32), CoreCallback::from(on_save as usize))
}

fn link(to: &str, text: &str) -> Dom {
    Dom::create_a(to, text, SmallAriaInfo::label(text)).with_css("color: #0000ff; :hover { color: #ff0000; }")
}

extern "C" fn home(_: RefAny, info: LayoutCallbackInfo) -> Dom {
    let phone = info.window_width_less_than(600.0);
    let dark = info.get_mode() == azul_css::system::DarkLightMode::Dark;
    let side = if phone { Dom::create_p_with_text("the phone shows a line") } else { Dom::create_div().with_css("width: 200px;").with_child(Dom::create_p_with_text("the desktop shows a side")) };
    Dom::create_body()
        .with_css(if dark { "background: #101010;" } else { "background: #fafafa;" })
        .with_child(Dom::create_h1_with_text("Hello & <welcome>"))
        .with_child(link("/about", "About"))
        .with_child(link("/user/7", "User 7"))
        .with_child(link("javascript:alert(1)", "Bad"))
        .with_child(side)
        .with_child(button("Save"))
}

extern "C" fn about(_: RefAny, _: LayoutCallbackInfo) -> Dom {
    Dom::create_body().with_child(Dom::create_h1_with_text("About us")).with_child(link("/", "Home"))
}

extern "C" fn user(_: RefAny, info: LayoutCallbackInfo) -> Dom {
    let id = info.get_route_param("id").map(|id| id.as_str().to_string()).unwrap_or_default();
    Dom::create_body().with_child(Dom::create_h1_with_text(format!("User #{id}")))
}

/// No test: the program that the tests start.
#[test]
#[ignore = "the program that the tests start"]
fn the_app() {
    let mut config = AppConfig::create();
    config.set_app_id("org.example.hello".into());
    config.add_route("/", home as azul_core::callbacks::LayoutCallbackType);
    config.add_route("/about", about as azul_core::callbacks::LayoutCallbackType);
    config.add_route("/user/:id", user as azul_core::callbacks::LayoutCallbackType);
    let app = azul::desktop::app::App::create(RefAny::new(Counter { secret: "s3cr3t-of-the-model".to_string() }), config);
    app.run(WindowCreateOptions::create(home as azul_core::callbacks::LayoutCallbackType));
}

/// A folder of this test, gone at the end.
struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("azul-web-package-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("target")).unwrap();
        Self(dir)
    }

    fn site(&self) -> PathBuf {
        self.0.join("target/Hello.sdt.folder")
    }

    /// Starts the app in this folder. `path` is the search path for `azproxy`.
    fn run(&self, backend: &str, path: &Path, more: &[(&str, &str)]) -> Output {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["--ignored", "--exact", "the_app", "--nocapture"]).current_dir(&self.0).env("AZ_BACKEND", backend).env("PATH", path).env("HOME", &self.0).env("XDG_CACHE_HOME", self.0.join("cache"));
        command.env_remove("AZ_LIFTER").env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY");
        for (name, value) in more {
            command.env(name, value);
        }
        command.output().unwrap()
    }

    fn pack(&self) -> String {
        let out = self.run("target/Hello.sdt", Path::new("/nowhere"), &[]);
        let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert_eq!(out.status.code(), Some(0), "{said}");
        said
    }

    fn read(&self, path: &str) -> String {
        let file = self.site().join(path);
        std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Every file below a folder, with its content.
fn all_files(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut open = vec![folder.to_path_buf()];
    while let Some(dir) = open.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                open.push(path);
            } else {
                found.insert(path.strip_prefix(folder).unwrap().to_path_buf(), std::fs::read(&path).unwrap());
            }
        }
    }
    found
}

#[test]
fn a_program_writes_its_routes_as_pages_that_work_without_a_script() {
    let work = Work::new("pages");
    let said = work.pack();
    assert!(said.contains("target/Hello.sdt.folder: 3 pages"), "{said}");
    assert!(said.contains("1 control does nothing in the browser yet") || said.contains("2 controls do nothing in the browser yet"), "{said}");
    assert!(said.contains("/ button \"Save\""), "{said}");
    assert!(said.contains("azproxy package"), "the step that is left is said: {said}");
    let index = work.read("index.html");
    assert!(index.contains("Hello &amp; &lt;welcome&gt;"), "{index}");
    assert!(index.contains("href=\"/about\"") && index.contains("href=\"/user/7\""), "links between routes are links: {index}");
    assert!(!index.contains("javascript:"), "{index}");
    for gone in ["<script", " style=", " onclick", "s3cr3t", "az-hydrate"] {
        assert!(!index.contains(gone), "{gone} is in {index}");
    }
    assert!(index.contains("aria-disabled=\"true\""), "{index}");
    assert!(work.read("about/index.html").contains("About us"));
    assert!(work.read("app/route/user-id.html").contains("User #"), "the page of the route for a value nobody named");
    // The shell of the app's routes, for the browser and for azproxy.
    let table = work.read("app/routes.json");
    assert!(table.contains("\"pattern\":\"/user/:id\""), "{table}");
    let site = std::fs::read_to_string(work.0.join("target/azproxy.json")).unwrap();
    assert_eq!(site, work.read("azproxy.json"));
    for part in ["hello.example.org", "\"kind\": \"app\"", "\"/user/:id\"", "Content-Security-Policy", "\"idle_controls\""] {
        assert!(site.contains(part), "{part}: {site}");
    }
    assert!(!work.0.join("target").read_dir().unwrap().any(|e| e.unwrap().file_name().to_string_lossy().contains("build-")), "no work folder stays");
}

#[test]
fn a_page_is_light_and_dark_and_another_one_on_a_phone() {
    let work = Work::new("looks");
    work.pack();
    let index = work.read("index.html");
    let sheet = index.split("href=\"/az/css/").nth(1).and_then(|rest| rest.split('"').next()).unwrap();
    let css = work.read(&format!("az/css/{sheet}"));
    assert!(css.contains("prefers-color-scheme: dark"), "{css}");
    assert!(css.contains(":hover{"), "{css}");
    for broken in ["system:", "NaN", "font-ref", "-azul-", "url(file"] {
        assert!(!css.contains(broken), "{broken} is in {css}");
    }
    // The app builds other elements below 600 pixels: both stand in the page, and the width shows one of them.
    assert!(index.contains("the desktop shows a side") && index.contains("the phone shows a line"), "{index}");
    assert!(css.contains("max-width: 600.00px"), "{css}");
    // What comes from Azul is apart from what comes from the app.
    let files = all_files(&work.site());
    let framework: Vec<_> = files.keys().filter(|path| path.starts_with("az/fw")).collect();
    assert_eq!(framework.len(), 1, "{framework:?}");
}

#[test]
fn the_same_program_gives_the_same_files() {
    let (one, two) = (Work::new("same-1"), Work::new("same-2"));
    one.pack();
    two.pack();
    let (a, b) = (all_files(&one.site()), all_files(&two.site()));
    assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
    for (path, bytes) in &a {
        assert!(b[path] == *bytes, "{} differs", path.display());
    }
    // A second run over the first replaces the folder.
    one.pack();
    assert_eq!(all_files(&one.site()).len(), a.len());
}

#[test]
fn the_file_of_the_person_names_the_users_and_wins() {
    let work = Work::new("person");
    let mine = "{ \"format\": 3, \"site\": { \"hosts\": [\"mine.example.org\"] },\n  \"pages\": [{ \"match\": \"/user/:id\", \"paths\": [\"/user/7\", \"/user/8/\"] }] }";
    std::fs::write(work.0.join("azproxy.json"), mine).unwrap();
    let said = work.pack();
    assert!(said.contains("5 pages") && said.contains("(added: /, /about)"), "{said}");
    assert!(work.read("user/7/index.html").contains("User #7") && work.read("user/8/index.html").contains("User #8"));
    let site = work.read("azproxy.json");
    assert!(site.contains("mine.example.org") && !site.contains("hello.example.org"), "{site}");
    assert_eq!(std::fs::read_to_string(work.0.join("azproxy.json")).unwrap(), mine, "the file of the person is not touched");
}

#[test]
fn what_cannot_be_packed_is_one_sentence_and_no_file() {
    let work = Work::new("refused");
    let refused = |backend: &str| {
        let out = work.run(backend, Path::new("/nowhere"), &[]);
        assert_eq!(out.status.code(), Some(1), "{backend}");
        String::from_utf8_lossy(&out.stderr).into_owned()
    };
    assert!(refused("nowhere/Hello.sdt").contains("the folder nowhere does not exist"));
    std::fs::write(work.0.join("azproxy.json"), "{ \"format\": 3,\n \"pages\": [{ \"match\": \"/about\",\n \"render\": \"5m\" }] }").unwrap();
    let said = refused("target/Hello.sdt");
    assert!(said.contains("azproxy.json line 3"), "{said}");
    std::fs::write(work.0.join("azproxy.json"), "{ \"format\": 3, \"pages\": [{ \"match\": \"/user/:id\", \"paths\": [\"/team/7\"] }] }").unwrap();
    assert!(refused("target/Hello.sdt").contains("/team/7"), "an address of no route");
    assert_eq!(work.0.join("target").read_dir().unwrap().count(), 0, "nothing was written");
    // A folder that is not ours is not replaced.
    std::fs::remove_file(work.0.join("azproxy.json")).unwrap();
    std::fs::create_dir(work.site()).unwrap();
    std::fs::write(work.site().join("letter.txt"), "mine").unwrap();
    assert!(refused("target/Hello.sdt").contains("move it away"));
    assert_eq!(work.read("letter.txt"), "mine");
}

/// `azproxy` holds the key, so it makes the file; the program hands it the folder.
#[cfg(unix)]
#[test]
fn azproxy_signs_the_folder_when_it_is_there() {
    use std::os::unix::fs::PermissionsExt;
    let work = Work::new("signed");
    let bin = work.0.join("bin");
    std::fs::create_dir(&bin).unwrap();
    let program = |text: &str| {
        std::fs::write(bin.join("azproxy"), text).unwrap();
        std::fs::set_permissions(bin.join("azproxy"), std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    program("#!/bin/sh\n[ \"$1\" = package ] && [ -f \"$2/azproxy.json\" ] && [ -f \"$2/index.html\" ] && echo signed > \"$3\"\n");
    let out = work.run("target/Hello.sdt", &bin, &[]);
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(out.status.code(), Some(0), "{said}");
    assert!(said.contains("target/Hello.sdt: 3 pages") && said.contains("azproxy deploy target/Hello.sdt"), "{said}");
    assert_eq!(std::fs::read_to_string(work.0.join("target/Hello.sdt")).unwrap(), "signed\n");
    assert!(!work.site().exists(), "the folder is in the file");
    program("#!/bin/sh\necho 'azproxy: the key is locked' >&2\nexit 2\n");
    let out = work.run("target/Hello.sdt", &bin, &[]);
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(said.contains("the key is locked") && work.site().join("index.html").exists(), "{said}");
}

/// The library is there and does not take the place of the Azul in this test program: one second start, one sentence, and the app is packed.
#[cfg(target_os = "linux")]
#[test]
fn a_program_that_the_lifter_cannot_reach_says_so_and_is_packed_without_it() {
    let work = Work::new("lifter");
    // A library that can be loaded and has nothing of Azul in it.
    let library = ["/lib/x86_64-linux-gnu/libm.so.6", "/lib/aarch64-linux-gnu/libm.so.6", "/usr/lib/libm.so.6"].into_iter().find(|path| Path::new(path).exists()).expect("a libm");
    let mine = work.0.join("libazulwithremill.so");
    std::fs::copy(library, &mine).unwrap();
    let out = work.run("target/Hello.sdt", Path::new("/nowhere"), &[("AZ_LIFTER", mine.to_str().unwrap())]);
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert_eq!(out.status.code(), Some(0), "{said}");
    assert_eq!(said.matches("did not take the place of the libazul").count(), 1, "{said}");
    assert!(work.site().join("index.html").exists());
    let out = work.run("target/Hello.sdt", Path::new("/nowhere"), &[("AZ_LIFTER", "/nowhere/x.so")]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("there is no such file"));
}

// The start with a lifter

fn start(folder: &Path) -> Start {
    let settings = PackageSettings { cache: Some(folder.join("cache")), ..PackageSettings::default() };
    Start { program: folder.join("MyApp"), arguments: vec!["--open".into(), "a b.txt".into()], settings }
}

fn library_name() -> &'static str {
    if cfg!(target_os = "windows") {
        "azulwithremill.dll"
    } else if cfg!(target_os = "macos") {
        "libazulwithremill.dylib"
    } else {
        "libazulwithremill.so"
    }
}

#[test]
fn the_lifter_is_looked_for_beside_the_program_then_in_the_cache_and_there_is_no_third_start() {
    let work = Work::new("plan");
    let mut start = start(&work.0);
    assert_eq!(plan(&start, false), Ok(Plan::Here(None)), "there is none");
    assert_eq!(plan(&start, true), Ok(Plan::Here(None)), "this build has it");
    std::fs::create_dir(work.0.join("cache")).unwrap();
    let cached = work.0.join("cache").join(library_name());
    std::fs::write(&cached, "").unwrap();
    assert_eq!(plan(&start, false), Ok(Plan::Again(cached)));
    let beside = work.0.join(library_name());
    std::fs::write(&beside, "").unwrap();
    assert_eq!(plan(&start, false), Ok(Plan::Again(beside.clone())));
    start.settings.restarted = true;
    assert!(matches!(plan(&start, false), Ok(Plan::Here(Some(why))) if why.contains("Azul is built into the program")));
    start.settings.lifter = Some(work.0.join("other.so"));
    assert!(plan(&start, false).unwrap_err().contains("there is no such file"));
}

#[test]
fn the_second_start_has_the_words_of_the_first() {
    let work = Work::new("command");
    let start = start(&work.0);
    std::fs::write(&start.program, "").unwrap();
    let library = work.0.join(library_name());
    std::fs::write(&library, "lifter").unwrap();
    let command = start.command(&library, &work.0.join("links")).unwrap();
    assert_eq!(command.get_args().collect::<Vec<_>>(), ["--open", "a b.txt"]);
    let value = |name: &str| command.get_envs().find(|(key, _)| *key == name).and_then(|(_, value)| value).map(|value| value.to_string_lossy().into_owned());
    assert_eq!(value("AZ_LIFTER_STARTED").as_deref(), Some("1"));
    if cfg!(target_os = "macos") {
        assert!(value("DYLD_LIBRARY_PATH").unwrap().starts_with(work.0.join("links").to_str().unwrap()));
        assert_eq!(std::fs::read_to_string(work.0.join("links/libazul.dylib")).unwrap(), "lifter");
    } else if cfg!(target_os = "linux") {
        assert!(value("LD_PRELOAD").unwrap().starts_with(library.to_str().unwrap()));
    }
}

// The value of AZ_BACKEND

#[test]
fn a_value_that_ends_in_sdt_is_a_file() {
    let file = target(Some("target/My App.sdt")).unwrap();
    assert_eq!((file.name.as_str(), file.folder()), ("My-App", Path::new("target")));
    assert_eq!(file.site(), Path::new("target/My App.sdt.folder"));
    assert_eq!(target(Some("App.SDT")).unwrap().folder(), Path::new("."));
    for other in ["cpu", "web://127.0.0.1:80", "http://a/b.sdt", "sdt", ""] {
        assert_eq!(target(Some(other)), None, "{other}");
    }
    assert_eq!(target(None), None);
}

#[test]
fn the_host_comes_from_the_id_of_the_app() {
    let file = target(Some("My_App.sdt")).unwrap();
    assert_eq!(file.host("org.example.Notes"), "notes.example.org");
    for id in ["", "notes", "org.notes", "org..notes", "org.ex ample.notes"] {
        assert_eq!(file.host(id), "my-app.localhost", "{id:?}");
    }
}

#[test]
fn the_sentence_about_idle_controls_counts_them() {
    assert_eq!(idle_sentence(0), None);
    assert_eq!(idle_sentence(1).unwrap(), "1 control does nothing in the browser yet");
    assert_eq!(idle_sentence(12).unwrap(), "12 controls do nothing in the browser yet");
}

// The elements

struct One(StyledDom);

impl Trees for One {
    fn tree(&self, id: DomId) -> Option<&StyledDom> {
        (id == DomId::ROOT_ID).then_some(&self.0)
    }
    fn view(&self, _: DomId, _: NodeId) -> Option<DomId> {
        None
    }
}

/// The elements of a tree without their classes.
fn html(dom: Dom) -> String {
    let page = render(&One(StyledDom::create_from_dom(dom)), &mut Store::new(&[]));
    page.pieces.iter().filter_map(|piece| if let Piece::Text(text) = piece { Some(text.as_str()) } else { None }).collect()
}

#[test]
fn a_browser_reads_the_same_tree_that_the_app_built() {
    // A block ends a paragraph for the parser, so the paragraph is a box.
    let page = html(Dom::create_body().with_child(Dom::create_p().with_child(Dom::create_div().with_child(Dom::create_p_with_text("in")))));
    assert_eq!(page, "<div><div><div><p>in</p></div></div></div>");
    // A link in a link would end the first.
    let page = html(Dom::create_body().with_child(Dom::create_a_no_a11y("/a".into(), azul_css::OptionString::None).with_child(Dom::create_a_no_a11y("/b".into(), azul_css::OptionString::Some("b".into())))));
    assert!(page.contains("<a href=\"/a\"><div role=\"link\""), "{page}");
    // A list item without a list.
    assert!(html(Dom::create_body().with_child(Dom::create_li_with_text("x"))).contains("<div role=\"listitem\">x</div>"));
}

/// The background of the body covers the window, as a browser and Azul do it, and not only the box of the body.
#[test]
fn the_background_of_the_body_is_the_one_of_the_page() {
    let dom = Dom::create_body().with_css("background: #123456; color: #ffffff;").with_child(Dom::create_p_with_text("x"));
    let page = render(&One(StyledDom::create_from_dom(dom)), &mut Store::new(&[]));
    assert!(page.canvas.values().any(|value| value.contains("123456")), "{:?}", page.canvas);
    assert!(page.styles.iter().all(|style| style.rest.keys().all(|name| !name.starts_with("background"))), "{:?}", page.styles);
    let light = Look { media: String::new(), page };
    let mut dark = render(&One(StyledDom::create_from_dom(Dom::create_body().with_child(Dom::create_p_with_text("x")))), &mut Store::new(&[]));
    dark.canvas.insert("background", "#000000ff".to_string());
    let sheet = combine(&[light, Look { media: "(prefers-color-scheme: dark)".into(), page: dark }]);
    assert!(sheet.css.contains("html{background"), "{}", sheet.css);
    assert_eq!(sheet.css.matches("html{").count(), 2, "{}", sheet.css);
}

#[test]
fn a_link_leads_to_a_page_or_it_is_none() {
    for (href, kept) in [("/about", true), ("about?a=b:c#d", true), ("#top", true), ("https://example.org/", true), ("mailto:a@example.org", true), ("javascript:alert(1)", false), (" JaVaScript:alert(1)", false), ("data:text/html,x", false), ("file:///etc/passwd", false), ("java\nscript:x", false), ("", false)] {
        let page = html(Dom::create_body().with_child(Dom::create_a_no_a11y(href.into(), azul_css::OptionString::Some("x".into()))));
        assert_eq!(page.contains("href="), kept, "{href:?}: {page}");
    }
}

// The styles

fn style(pairs: &[(&'static str, &str)]) -> Style {
    pairs.iter().map(|(name, value)| (*name, (*value).to_string())).collect()
}

fn page(text: &str, rest: &[(&'static str, &str)], hover: &[(&'static str, &str)]) -> Rendered {
    let states = if hover.is_empty() { Vec::new() } else { vec![("hover", style(hover))] };
    Rendered { pieces: vec![Piece::Text("<p".into()), Piece::Class(0), Piece::Id("top".into()), Piece::Text(format!(">{text}</p>"))], styles: vec![NodeStyle { rest: style(rest), states }], ..Rendered::default() }
}

#[test]
fn looks_with_the_same_elements_share_them_and_differ_in_their_styles() {
    let looks = [
        Look { media: String::new(), page: page("a", &[("color", "black"), ("width", "1px")], &[("color", "red")]) },
        Look { media: "(prefers-color-scheme: dark)".into(), page: page("a", &[("color", "white")], &[]) },
    ];
    let sheet = combine(&looks);
    assert_eq!((sheet.body.as_str(), sheet.texts), ("<p class=\"a0\" id=\"top\">a</p>", 1));
    assert_eq!(sheet.css, ".a0{color:black;width:1px}\n.a0:hover{color:red}\n@media (prefers-color-scheme: dark){\n.a0{color:white;width:unset}\n.a0:hover{color:white}\n}\n");
}

#[test]
fn a_look_with_other_elements_is_a_second_text_and_an_id_is_there_once() {
    let looks = [Look { media: String::new(), page: page("wide", &[("color", "black")], &[]) }, Look { media: "(max-width: 600px)".into(), page: page("narrow", &[("color", "black")], &[]) }];
    let sheet = combine(&looks);
    assert_eq!(sheet.texts, 2);
    assert_eq!(sheet.body, "<div class=\"az-t az-t0\"><p class=\"a0\" id=\"top\">wide</p></div><div class=\"az-t az-v az-t1\"><p class=\"a1\">narrow</p></div>");
    assert!(sheet.css.contains("@media (max-width: 600px){\n.az .az-t1{display:flow-root}\n.az .az-t0{display:none}\n}"), "{}", sheet.css);
}

/// Every width and mode has exactly one look, and the one of the window needs no condition.
#[test]
fn the_conditions_of_the_looks_exclude_each_other() {
    let looks = looks_for(800.0, &[600.0, 1200.0], &[false, true]);
    assert_eq!(looks.len(), 6);
    assert_eq!((looks[0].1, looks[0].2), (800.0, false));
    let holds = |media: &str, width: f32, dark: bool| {
        media.split(" and ").all(|part| {
            let part = part.trim_matches(['(', ')']);
            match part.split_once(": ").unwrap() {
                ("min-width", px) => width >= px.trim_end_matches("px").parse::<f32>().unwrap(),
                ("max-width", px) => width <= px.trim_end_matches("px").parse::<f32>().unwrap(),
                ("prefers-color-scheme", mode) => (mode == "dark") == dark,
                other => panic!("{other:?}"),
            }
        })
    };
    for width in [100.0, 599.0, 600.0, 601.0, 800.0, 1200.0, 1201.0, 3000.0] {
        for dark in [false, true] {
            assert_eq!(looks.iter().filter(|look| holds(&look.0, width, dark)).count(), 1, "{width} {dark}");
        }
    }
    for (media, width, dark) in &looks {
        assert!(holds(media, *width, *dark), "a look is rendered at a width of its own: {media} {width}");
    }
    assert_eq!(looks_for(800.0, &[], &[true]).len(), 1);
    assert_eq!(looks_for(800.0, &[300.0, 400.0, 500.0, 600.0, 700.0], &[false]).len(), 4, "three widths at most");
}

#[test]
fn a_style_that_goes_away_goes_back() {
    let (from, to) = (style(&[("color", "red"), ("top", "1px")]), style(&[("color", "red"), ("left", "2px")]));
    assert_eq!(difference(&from, &to), style(&[("left", "2px"), ("top", "unset")]));
    assert!(difference(&from, &from).is_empty());
    assert_eq!(family_name("Source \"Serif\" Pro"), "\"Source Serif Pro\"");
    assert_eq!(family_name("sans-serif"), "sans-serif");
}
