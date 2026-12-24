use super::*;
use crate::sitemeta::StaticRoute;

fn routes(list: &[(&str, Source)]) -> Routes {
    let text = "format = 2\n[site]\nname = \"T\"\nhosts = [\"t.example.org\"]\nkind = \"static\"\n";
    let options = crate::sitemeta::Options { mode: crate::sitemeta::Mode::Author, program_version: crate::pack::AZPROXY_VERSION.to_string() };
    let mut routes = crate::sitemeta::parse(text, &options, &crate::limits::Limits::default()).unwrap().routes;
    routes.statics = list.iter().map(|(prefix, from)| StaticRoute { prefix: (*prefix).to_string(), from: from.clone() }).collect();
    routes
}

fn at(routes: &Routes, address: &str) -> Vec<String> {
    routes.files_at(address).map(Cow::into_owned).collect()
}

#[test]
fn without_a_folder_the_address_of_a_file_is_its_path() {
    let routes = routes(&[("/css/", Source::Tree), ("/uploads/", Source::Mount("uploads".to_string()))]);
    assert!(!routes.has_folders() && !routes.in_folder("/css/a.css"));
    assert_eq!(at(&routes, "/css/a.css"), ["/css/a.css"]);
    assert_eq!(routes.address_of("/css/a.css"), "/css/a.css");
}

#[test]
fn the_files_of_a_folder_stand_below_the_prefix_and_nowhere_else() {
    let routes = routes(&[("/", Source::Folder("build/client".to_string())), ("/", Source::Folder("build/pages".to_string())), ("/docs/", Source::Folder("manual".to_string()))]);
    assert!(routes.has_folders());
    assert_eq!(at(&routes, "/a.js"), ["/build/client/a.js", "/build/pages/a.js", "/a.js"], "in the order of the file, then the path itself");
    assert_eq!(at(&routes, "/docs/x"), ["/build/client/docs/x", "/build/pages/docs/x", "/manual/x", "/docs/x"]);
    assert!(!at(&routes, "/build/client/a.js").contains(&"/build/client/a.js".to_string()), "no second address");
    for (path, address) in [("/build/client/a.js", "/a.js"), ("/build/pages/about.html", "/about.html"), ("/manual/x", "/docs/x"), ("/build/server/index.js", "/build/server/index.js"), ("/manuals/x", "/manuals/x")] {
        assert_eq!(routes.address_of(path), address, "{path}");
    }
}

#[test]
fn a_file_that_no_prefix_gives_is_for_the_app_alone() {
    let folder = || ("/", Source::Folder("public".to_string()));
    let routes_of = |more: Option<(&'static str, Source)>| routes(&[Some(folder()), more].into_iter().flatten().collect::<Vec<_>>());
    for (path, alone) in [("/public/a.js", false), ("/server/index.mjs", true), ("/publican/a.js", true)] {
        assert_eq!(routes_of(None).only_for_the_app(path), alone, "{path}");
    }
    assert!(!routes_of(Some(("/server/", Source::Tree))).only_for_the_app("/server/index.mjs"), "the site gives it");
    assert!(routes_of(Some(("/server/", Source::Mount("uploads".to_string())))).only_for_the_app("/server/index.mjs"), "a mount gives its own files, not the ones of the package");
    assert!(!routes(&[("/css/", Source::Tree)]).only_for_the_app("/index.php"), "without a folder nobody has said it");
}
