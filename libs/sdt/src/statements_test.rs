use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    keys::OwnerKeys,
    limits::Limits,
    pack::{pack, FixedLedger, Request},
    sdtfile::{self, OpenOptions},
    source::FileSource,
    suite::Suite,
};

static LIST: &str = "format = \"azl-statement-manifest\"\nversion = 1\n\n[[stmt]]\nhandle = \"0123456789ab\"\nname = \"latest\"\nkind = \"read\"\nparams = 0\n";

fn folder(dir: &Path, files: &[(&str, &str)]) {
    let meta = "format = 2\n[site]\nname = \"T\"\nhosts = [\"t.test\"]\nkind = \"static\"\n";
    for (name, text) in [("sdt.toml", meta), ("index.html", "<!doctype html><title>x</title><p>x")].iter().chain(files) {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

fn packed(dir: &Path) -> Result<Option<String>> {
    let out = dir.parent().unwrap().join("t.sdt");
    let request = Request { folder: dir, out: &out, version: None, allow: &[], now: 1_800_000_000, until: None, generator: "azproxy", program_version: crate::pack::AZPROXY_VERSION, browser: None };
    pack(&request, &mut FixedLedger { site_id: [7; 16], highest: None }, &OwnerKeys::generate(Suite::DEFAULT, &mut OsRng).unwrap(), &Limits::default(), &mut OsRng)?;
    let source = FileSource::open(&out)?;
    let file = sdtfile::open(&source, &OpenOptions { limits: Limits::default(), program_version: crate::pack::AZPROXY_VERSION.to_string(), publisher: None })?;
    assert!(!file.index.entries.iter().any(|entry| entry.name.contains(TEXT_FILE) || entry.name == "files/statements.toml"), "neither the SQL nor a second copy is in the file");
    manifest_text(&file, &source)
}

#[test]
fn the_list_next_to_sdt_toml_is_signed_with_the_site_and_its_sql_stays_at_home() {
    let dir = TempDir::new("statements");
    let site = dir.path().join("site");
    folder(&site, &[(FILE, LIST), (TEXT_FILE, "the sql")]);
    assert_eq!(packed(&site).unwrap().as_deref(), Some(LIST));
    std::fs::remove_file(site.join(FILE)).unwrap();
    assert_eq!(packed(&site).unwrap(), None);
}

#[test]
fn a_list_that_is_none_or_holds_sql_is_refused_and_so_is_a_file_in_the_place_of_the_proxy() {
    let dir = TempDir::new("statements");
    for (name, text, why) in [
        (FILE, "format = \"other\"\n", "does not begin with"),
        (FILE, "format = \n", "line 1"),
        (FILE, &format!("{LIST}template = \"SELECT 1\"\n"), "not packaged"),
        (FILE, "format = \"azl-statement-manifest\"\n[[stmt]]\nname = \"x\"\n", "no handle"),
        ("_azl/client.js", "x", "belongs to the proxy"),
        ("sub/statements.text.toml", "x", "stays on this computer"),
    ] {
        let site = dir.path().join(format!("{}-{}", why.len(), name.replace('/', "-")));
        folder(&site, &[(name, text)]);
        let error = packed(&site).unwrap_err();
        assert_eq!(error.code, "sdt-pack-statements", "{error}");
        assert!(error.to_string().contains(why), "{error}");
    }
}
