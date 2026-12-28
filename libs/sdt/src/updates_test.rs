use std::collections::BTreeMap;

use super::*;

struct Site(PathBuf);

impl Site {
    fn new(name: &str) -> Site {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/sdt-updates-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let site = Site(dir);
        site.put("app/wp-includes/version.php", "<?php\n$wp_version = '7.1.2';\n$wp_db_version = 60717;\n");
        site
    }

    fn put(&self, path: &str, text: &str) {
        let file = self.0.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn what_every_template_knows_can_be_read_and_names_a_part_with_a_checksum() {
    for (template, text) in KNOWN {
        let knowledge = Knowledge::read(template, text).unwrap();
        let part = knowledge.newest_core().unwrap();
        assert!(part.sha256.is_some() && version_of_part(part).is_some(), "{template}");
        assert!(knowledge.pages.contains(&"/".to_string()));
    }
}

#[test]
fn a_site_says_its_core_and_its_additions() {
    let site = Site::new("found");
    site.put("app/wp-content/plugins/forms/readme.txt", "x");
    site.put("app/wp-content/plugins/forms/forms.php", "<?php\n/*\n * Plugin Name: Good Forms\n * Version: 5.9.3\n */");
    site.put("app/wp-content/plugins/nameless/a.php", "<?php");
    site.put("app/wp-content/themes/plain/style.css", "/*\nTheme Name: Plain\nVersion: 1.4\n*/");
    let knowledge = of_folder(&site.0).unwrap().unwrap();
    assert_eq!(core_in(&site.0, &knowledge.core), (Some("7.1.2".to_string()), Some("60717".to_string())));
    let found: Vec<Vec<Addon>> = knowledge.addons.iter().map(|kind| addons_in(&site.0, kind)).collect();
    assert_eq!(found[0], [Addon { slug: "forms".to_string(), name: "Good Forms".to_string(), version: Some("5.9.3".to_string()) }]);
    assert_eq!(found[1], [Addon { slug: "plain".to_string(), name: "Plain".to_string(), version: Some("1.4".to_string()) }]);
}

#[test]
fn a_folder_of_which_nothing_is_known_has_nothing() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    assert_eq!(of_folder(&dir).unwrap(), None);
}

#[test]
fn versions_are_compared_number_by_number() {
    for (older, newer) in [("6.9", "6.10"), ("6.9-beta1", "6.9"), ("6.9-RC1", "6.9.1"), ("1.0.0", "1.0.0.1"), ("7.1.2", "7.2"), ("2", "10")] {
        assert_eq!((order(older, newer), order(newer, older)), (Ordering::Less, Ordering::Greater), "{older} {newer}");
    }
    assert_eq!(order("7.2", "7.2.0"), Ordering::Equal);
}

#[test]
fn the_answer_of_a_directory_counts_only_for_a_file_of_that_directory() {
    let site = Site::new("answer");
    let plugins = of_folder(&site.0).unwrap().unwrap().addons.remove(0);
    let answer = |version: &str, url: &str| plugins.read_answer("forms", format!(r#"{{"version":"{version}","download_link":"{url}"}}"#).as_bytes());
    assert_eq!(answer("6.0", "https://downloads.wordpress.org/plugin/forms.6.0.zip").unwrap().version, "6.0");
    assert!(answer("6.0", "https://downloads.example.org/plugin/forms.6.0.zip").is_err());
    assert!(answer("6.0", "https://downloads.wordpress.org/plugin/../x.zip").is_err());
    assert!(answer("newest", "https://downloads.wordpress.org/plugin/forms.6.0.zip").is_err());
    assert!(plugins.read_answer("forms", b"no").is_err());
    assert_eq!(plugins.asks_at("a/../b"), None);
}

/// A zip file with stored entries.
fn zip(files: &[(&str, &str)]) -> Vec<u8> {
    let files: Vec<(&str, &[u8], bool, u32)> = files.iter().map(|(name, text)| (*name, text.as_bytes(), false, 0o100_644)).collect();
    crate::unzip::tests::zip(&files)
}

#[test]
fn an_addition_is_unpacked_into_its_own_folder_and_a_file_beside_it_is_refused() {
    let site = Site::new("unpack");
    let plugins = of_folder(&site.0).unwrap().unwrap().addons.remove(0);
    let unpack = |slug: &str, bytes: &[u8]| {
        let mut out = BTreeMap::new();
        plugins.unpack(slug, bytes, &mut |path, body| {
            out.insert(path.to_string(), String::from_utf8(body.to_vec()).unwrap());
            Ok(())
        })?;
        Ok::<_, SdtError>(out)
    };
    let good = unpack("forms", &zip(&[("forms/forms.php", "new")])).unwrap();
    assert_eq!(good.into_iter().collect::<Vec<_>>(), [("app/wp-content/plugins/forms/forms.php".to_string(), "new".to_string())]);
    assert!(unpack("forms", &zip(&[("forms/forms.php", "new"), ("other/x.php", "bad")])).is_err());
    assert!(unpack("forms", &zip(&[("forms/../../x.php", "bad")])).is_err());
}
