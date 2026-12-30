//! What an app knows of the updates without a check of its own.

use azul_app_release::marks::Marks;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    about::AboutInfo,
    args::{AppArgs, AppSpec},
    azlin_config::Channel,
    ui::{create_kit_in, KitWorld},
};

const SPEC: AppSpec = AppSpec { name: "AzTest", binary: "aztest", summary: "a test", screens: &["window"], files_help: "" };
const ABOUT: AboutInfo = AboutInfo { name: "AzTest", version: "0", summary: "a test", license: "MIT", app_folder: "aztest" };

/// AzWorkspace saw a list with the level 2. AzNotes makes no check of its own, and its documents ask for the level all the same. Who follows the beta has
/// the lists of the beta.
#[test]
fn an_app_hears_the_level_of_documents_that_another_one_saw() {
    let home = TempDir::new("update-level");
    let azlin = home.path().join(".azlin");
    let args = AppArgs { data_dir: Some(home.path().join("data")), ..AppArgs::default() };
    let world = KitWorld { home: Some(home.path().to_path_buf()), ..KitWorld::default() };
    let kit = create_kit_in(SPEC, ABOUT, &[], &[], args, &world);
    assert_eq!(released_document_level(&kit, "aznotes"), 0, "no list was seen");

    let other = AppPaths::new(&azlin, &azlin.join("apps"), MANAGER_KEY);
    let seen = Marks { issued: 500, document_level: 2, ..Marks::default() };
    seen.raise(&other.marks(Channel::Stable)).unwrap();
    assert_eq!(released_document_level(&kit, "aznotes"), 2);

    std::fs::write(azlin.join("config.json"), r#"{"updates":{"channel":"beta"}}"#).unwrap();
    assert_eq!(released_document_level(&kit, "aznotes"), 0);
    assert_eq!(released_document_level(&RefAny::new(()), "aznotes"), 0, "no app kit at all");
}
