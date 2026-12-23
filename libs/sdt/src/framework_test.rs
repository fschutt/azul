use super::*;

#[test]
fn the_table_is_in_the_order_of_the_enum_and_every_word_is_one_framework() {
    let mut seen = std::collections::HashSet::new();
    for (at, row) in ROWS.iter().enumerate() {
        assert_eq!(row.framework as usize, at, "{}", row.name);
        assert_eq!(row.framework.row().id, row.id);
        assert_eq!(Framework::of_id(row.id), Some(row.framework));
        assert!(seen.insert(row.id), "{} is there twice", row.id);
        assert!(row.id.bytes().all(|b| b.is_ascii_lowercase()), "{}", row.id);
    }
    assert_eq!((ids().len(), Framework::of_id("Astro"), Framework::of_id("")), (27, None, None));
}

#[test]
fn a_row_names_a_template_that_is_there_and_serves_static_files() {
    for row in &ROWS {
        let Served::Template(name) = row.served else {
            assert!(row.framework.template().is_none(), "{}", row.name);
            continue;
        };
        let template = row.framework.template().unwrap_or_else(|| panic!("{} names the template {name}, which is not there", row.name));
        assert_eq!(template.kind, "static", "{name}");
        // One name for one thing: a word of --framework is never the name of another framework's template.
        assert!(name == row.id || name == "spa", "{} is served by the template {name}", row.id);
        let site = template.files.iter().find(|file| file.path == crate::sitefile::FILE).unwrap();
        let meta = crate::sitefile::parse(&templates::fill(site.text, "docs", "docs"), crate::pack::AZPROXY_VERSION).unwrap().meta;
        assert_eq!(meta.routes.index, row.framework.start_pages(), "{name}");
    }
    for template in templates::names() {
        if let Some(framework) = Framework::of_id(template) {
            assert_eq!(framework.template().map(|found| found.name), Some(template));
        }
    }
}

#[test]
fn the_thirteen_of_the_first_group_have_a_template_and_an_output_folder() {
    let group = ["static", "docusaurus", "eleventy", "gatsby", "hexo", "hugo", "jekyll", "mkdocs", "pelican", "sphinx", "vitepress", "zola", "astro"];
    for id in group {
        let framework = Framework::of_id(id).unwrap_or_else(|| panic!("{id}"));
        let template = framework.template().unwrap_or_else(|| panic!("{id} has no template"));
        assert_eq!(template.name, id);
        let site = template.files.iter().find(|file| file.path == crate::sitefile::FILE).unwrap();
        let meta = crate::sitefile::parse(&templates::fill(site.text, "docs", "docs"), crate::pack::AZPROXY_VERSION).unwrap().meta;
        let root = meta.package.root.clone();
        assert!(framework.row().outputs.contains(&root.as_str()), "{id}: the template has the root {root}");
        assert_eq!(meta.routes.not_found, "/404.html", "{id}");
        assert_ne!(meta.optimize.hashed_names, crate::sitemeta::Hashed::Detect, "{id}: which files carry a hash is written down, never guessed");
    }
}

#[test]
fn the_command_that_builds_is_the_script_of_the_project_first() {
    assert_eq!(Framework::Astro.build_line(BuildScript::There).as_deref(), Some("npm run build"));
    assert_eq!(Framework::Astro.build_line(BuildScript::Missing).as_deref(), Some("npx astro build"));
    assert_eq!(Framework::Hugo.build_line(BuildScript::There).as_deref(), Some("hugo build --gc --minify"), "its package.json is for the css");
    assert_eq!(Framework::StaticHtml.build_line(BuildScript::There), None);
    assert_eq!(Framework::Hono.build_line(BuildScript::Missing), None);
}
