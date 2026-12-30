use std::path::Path;

use super::{
    find_runtime_in, kev_onnx_only, open_runtime_in, pick_writer, runtime_candidates, runtime_file_name, LocalKev, LocalWriter, Said,
    FRAMEWORKS_DIR, RUNTIME_DIR,
};
use crate::{
    ask::{AiError, Classifier, GenLimits, Generator},
    catalog::{ModelSpec, KEV_0_6B, KEV_0_6B_GGUF, QWEN3_0_6B, QWEN3_1_7B, QWEN3_4B},
    fetch::CopyFetch,
    sample,
    store::{Consent, ModelStore, Progress, Status},
    testdir::TestDir,
};

fn only<'a>(ids: &'a [&'a str]) -> impl Fn(&ModelSpec) -> bool + 'a {
    move |spec| ids.contains(&spec.id)
}

/// A model that has its manifest and files of the right size, with no weights in them (holes): the store calls it installed, and a load
/// of it fails with a sentence.
fn hollow(store: &ModelStore, spec: &ModelSpec) {
    sample::write_installed(store, spec).expect("hollow files");
}

#[test]
fn the_runtime_is_looked_for_in_the_folders_of_the_app_and_nowhere_else() {
    let places = runtime_candidates(None, Some(Path::new("/app/bin")));
    let of_the_app = [RUNTIME_DIR, FRAMEWORKS_DIR].map(|folder| Path::new("/app/bin").join(folder).join(runtime_file_name()));
    assert_eq!(places, of_the_app);
    // The program of a macOS app has it beside it, inside the `.app`.
    let bundle = Path::new("/Applications/Azlin Mail.app/Contents/MacOS");
    assert_eq!(runtime_candidates(None, Some(bundle))[0], bundle.join(runtime_file_name()));
    // The variable of a measurement comes first. One that is empty or blank names nothing; no executable folder is no place.
    let places = runtime_candidates(Some("/opt/azul/runtime.so"), Some(Path::new("/app/bin")));
    assert_eq!(places[0], Path::new("/opt/azul/runtime.so"));
    assert_eq!(places[1..], of_the_app);
    assert!(runtime_candidates(Some("  "), None).is_empty());
}

/// Another program of the account put a library into the folder of the models, where the app itself only writes models.
#[cfg(not(feature = "bench-inputs"))] // a measurement names its library in the environment
#[test]
fn a_library_in_the_folder_of_the_models_is_never_opened() {
    let dir = TestDir::new("local-runtime-models");
    let store = ModelStore::at(dir.path());
    hollow(&store, &QWEN3_0_6B);
    let theirs = dir.path().join(RUNTIME_DIR);
    std::fs::create_dir_all(&theirs).expect("folder");
    std::fs::write(theirs.join(runtime_file_name()), b"not a library").expect("file");
    let Err(AiError::RuntimeMissing { places, .. }) = super::open_runtime() else { panic!("the test has no runtime beside it") };
    assert!(!places.is_empty() && places.iter().all(|place| !Path::new(place).starts_with(dir.path())), "{places:?}");
}

#[test]
fn the_runtime_file_has_the_name_of_the_platform() {
    let name = runtime_file_name();
    if cfg!(windows) {
        assert_eq!(name, "azul_localai_candle.dll");
    } else if cfg!(target_vendor = "apple") {
        assert_eq!(name, "libazul_localai_candle.dylib");
    } else {
        assert_eq!(name, "libazul_localai_candle.so");
    }
}

#[test]
fn only_a_file_counts_as_the_runtime_and_a_missing_one_says_where_it_looked() {
    let dir = TestDir::new("local-runtime");
    let root = dir.path();
    assert_eq!(find_runtime_in(None, Some(root)), None);
    // A folder of that name is not a library.
    let place = root.join(RUNTIME_DIR).join(runtime_file_name());
    std::fs::create_dir_all(&place).expect("folder");
    assert_eq!(find_runtime_in(None, Some(root)), None);
    let Err(AiError::RuntimeMissing { file, places }) = open_runtime_in(None, Some(root)) else { panic!("no runtime is an error with the places") };
    assert_eq!(file, runtime_file_name());
    assert!(places.iter().any(|p| Path::new(p) == place), "{places:?}");
    // A file that is not a library is refused by the system loader, with its sentence.
    std::fs::remove_dir(&place).expect("remove the folder");
    std::fs::write(&place, b"not a library").expect("file");
    assert_eq!(find_runtime_in(None, Some(root)), Some(place));
    let Err(AiError::Backend(why)) = open_runtime_in(None, Some(root)) else { panic!("a file that is not a library is refused") };
    assert!(why.starts_with("the runtime cannot be opened"), "{why}");
}

#[test]
fn a_runtime_that_ships_next_to_the_app_or_in_its_frameworks_is_found_there() {
    let dir = TestDir::new("local-runtime-shipped");
    let app = dir.path().join("app");
    std::fs::create_dir_all(&app).expect("app folder");
    assert_eq!(find_runtime_in(None, Some(&app)), None);
    let frameworks = app.join(FRAMEWORKS_DIR);
    std::fs::create_dir_all(&frameworks).expect("frameworks folder");
    std::fs::write(frameworks.join(runtime_file_name()), b"x").expect("library");
    assert_eq!(find_runtime_in(None, Some(&app)), Some(frameworks.join(runtime_file_name())));
    // `runtime/` comes before Frameworks, and a file that lies loose beside the program is not taken: a web page can save one there.
    let ours = app.join(RUNTIME_DIR);
    std::fs::create_dir_all(&ours).expect("runtime folder");
    std::fs::write(app.join(runtime_file_name()), b"x").expect("library");
    assert_eq!(find_runtime_in(None, Some(&app)), Some(frameworks.join(runtime_file_name())));
    std::fs::write(ours.join(runtime_file_name()), b"x").expect("library");
    assert_eq!(find_runtime_in(None, Some(&app)), Some(ours.join(runtime_file_name())));
}

/// The proof of the packaging: the library as the bundles carry it (`scripts/ci/localai_runtime.sh` made it, `AZLIN_LOCALAI_SHIPPED_RUNTIME`
/// names the staged file), put next to a program under the name the apps look for, is found there and opens. A computer that lacks AVX2
/// is told so (`NoModel`) and nothing crashes.
#[test]
#[cfg_attr(not(feature = "bench-inputs"), ignore = "needs the runtime library made by scripts/ci/localai_runtime.sh (feature bench-inputs; AZLIN_LOCALAI_SHIPPED_RUNTIME names the file)")]
fn the_runtime_as_the_bundles_carry_it_is_found_next_to_the_program_and_opens() {
    let staged = std::env::var("AZLIN_LOCALAI_SHIPPED_RUNTIME").expect("AZLIN_LOCALAI_SHIPPED_RUNTIME names the library");
    let dir = TestDir::new("local-runtime-shipped-real");
    let app = dir.path().join("app");
    let ours = app.join(RUNTIME_DIR);
    std::fs::create_dir_all(&ours).expect("app folder");
    std::fs::copy(&staged, ours.join(runtime_file_name())).expect("the library in the folder of the app");
    assert_eq!(find_runtime_in(None, Some(&app)), Some(ours.join(runtime_file_name())));
    match open_runtime_in(None, Some(&app)) {
        Ok(runtime) => {
            assert!(runtime.cpu_ok());
            println!("AZLIN_PROOF_RUNTIME opened {} next to the program", runtime_file_name());
        }
        Err(AiError::NoModel) => println!("AZLIN_PROOF_RUNTIME found next to the program; this processor cannot run it (said, no crash)"),
        Err(other) => panic!("the library as the bundles carry it must open: {other:?}"),
    }
}

#[test]
fn a_missing_runtime_is_said_in_the_words_of_the_app_with_the_place_next_to_the_app() {
    let dir = TestDir::new("local-runtime-words");
    let app = dir.path().join("app");
    let Err(error) = open_runtime_in(None, Some(&app)) else { panic!("no runtime on this device") };
    assert_eq!(error.key(), "ai-error-runtime-missing");
    assert!(crate::words::keys().contains(&error.key()), "the key is one of the words of the crate");
    let args = error.args();
    assert_eq!(args[0], ("file", runtime_file_name().to_string()));
    assert_eq!(args[1].0, "places");
    assert!(args[1].1.contains(&app.display().to_string()), "{}", args[1].1);
    assert_eq!(Said::of(&error), Some(Said { key: "ai-error-runtime-missing", args }));
    // another failure has no words of its own: the app says the sentence of the runtime
    assert_eq!(Said::of(&AiError::Backend("x".to_string())), None);
}

#[test]
fn the_largest_writer_that_fits_in_the_free_memory_is_the_one_picked() {
    let all = ["qwen3-4b", "qwen3-1.7b", "qwen3-0.6b"];
    let pick = |free| pick_writer(only(&all), free).map(|s| s.id);
    assert_eq!(pick(Some(16_000)), Some("qwen3-4b"));
    assert_eq!(pick(Some(7_200)), Some("qwen3-4b"), "the figure of the catalog is enough");
    assert_eq!(pick(Some(7_199)), Some("qwen3-1.7b"));
    assert_eq!(pick(Some(3_400)), Some("qwen3-1.7b"));
    assert_eq!(pick(Some(3_399)), Some("qwen3-0.6b"));
    assert_eq!(pick(Some(1_800)), Some("qwen3-0.6b"));
    // The system does not say: nothing is too big.
    assert_eq!(pick(None), Some("qwen3-4b"));
}

#[test]
fn when_no_writer_fits_the_smallest_one_that_is_there_is_still_used_and_never_none() {
    let both = ["qwen3-4b", "qwen3-1.7b"];
    assert_eq!(pick_writer(only(&both), Some(500)).map(|s| s.id), Some("qwen3-1.7b"));
    let big = ["qwen3-4b"];
    assert_eq!(pick_writer(only(&big), Some(500)).map(|s| s.id), Some("qwen3-4b"));
    let none: [&str; 0] = [];
    assert_eq!(pick_writer(only(&none), Some(64_000)), None);
    // Kev is a classifier: it is never a writer.
    assert_eq!(pick_writer(only(&["kev-0.6b", "kev-0.6b-gguf"]), None), None);
}

#[test]
fn a_writer_is_there_only_when_its_files_are_there_and_a_half_download_is_not() {
    let dir = TestDir::new("local-writer-of");
    let store = ModelStore::at(dir.path());
    assert!(LocalWriter::of(&store, None).is_none());
    // A model that is half there, and the sorter of an earlier version: no writer.
    let part = store.dir(&QWEN3_0_6B).join(format!("{}.partial", QWEN3_0_6B.files[0].name));
    std::fs::create_dir_all(part.parent().expect("the folder of the model")).expect("folder");
    std::fs::write(&part, b"the first bytes").expect("partial");
    hollow(&store, &KEV_0_6B);
    assert!(LocalWriter::of(&store, None).is_none());
    hollow(&store, &QWEN3_0_6B);
    let writer = LocalWriter::of(&store, Some(4_000)).expect("the 0.6B writer is there");
    assert_eq!(writer.spec().id, QWEN3_0_6B.id);
    assert_eq!(writer.version(), QWEN3_0_6B.version);
    hollow(&store, &QWEN3_1_7B);
    assert_eq!(LocalWriter::of(&store, Some(4_000)).expect("the 1.7B is the larger").spec().id, QWEN3_1_7B.id);
    assert_eq!(LocalWriter::of(&store, Some(3_000)).expect("only the smaller fits").spec().id, QWEN3_0_6B.id);
    hollow(&store, &QWEN3_4B);
    assert_eq!(LocalWriter::of(&store, None).expect("the 4B").spec().id, QWEN3_4B.id);
}

#[test]
fn a_writer_whose_files_are_hollow_fails_with_a_sentence_and_keeps_it() {
    let dir = TestDir::new("local-writer-fails");
    let store = ModelStore::at(dir.path());
    hollow(&store, &QWEN3_0_6B);
    let mut writer = LocalWriter::of(&store, None).expect("there");
    assert_eq!(writer.problem(), None);
    let limits = GenLimits { max_prompt_tokens: 100, max_new_tokens: 8 };
    let error = writer.generate("system", "user", &limits, &|| false, &mut |_| crate::ask::Flow::Continue).expect_err("hollow weights");
    let AiError::Backend(why) = error else { panic!("a failed load is a backend error") };
    assert!(why.contains("qwen3-0.6b"), "{why}");
    assert_eq!(writer.problem(), Some(why.as_str()));
}

#[test]
fn the_kev_classifier_is_there_only_with_the_gguf_file_and_the_onnx_file_is_named_for_what_it_is() {
    let dir = TestDir::new("local-kev");
    let store = ModelStore::at(dir.path());
    assert!(LocalKev::of(&store).is_none());
    assert_eq!(kev_onnx_only(&store), None);
    // The ONNX file of an earlier version: no runtime of this one reads it.
    hollow(&store, &KEV_0_6B);
    assert!(LocalKev::of(&store).is_none());
    let said = kev_onnx_only(&store).expect("the sentence");
    assert!(said.contains("ONNX") && said.contains("GGUF"), "{said}");
    hollow(&store, &KEV_0_6B_GGUF);
    assert_eq!(kev_onnx_only(&store), None, "with the GGUF there is nothing to say");
    let kev = LocalKev::of(&store).expect("the GGUF is there");
    assert_eq!(kev.version(), KEV_0_6B_GGUF.version);
}

#[test]
fn a_kev_whose_files_are_hollow_fails_with_a_sentence_and_keeps_it() {
    let dir = TestDir::new("local-kev-fails");
    let store = ModelStore::at(dir.path());
    hollow(&store, &KEV_0_6B_GGUF);
    let mut kev = LocalKev::of(&store).expect("there");
    assert_eq!(kev.problem(), None);
    let error = kev.ask("Invoice 4711", &["Is this an invoice?"], &|| false).expect_err("hollow weights");
    let AiError::Backend(why) = error else { panic!("a failed load is a backend error") };
    assert!(why.contains("Kev files"), "{why}");
    assert_eq!(kev.problem(), Some(why.as_str()));
}

fn no_progress(_: Progress) {}

/// The documented install of models that were made or fetched outside the store, on a runner (`bench/run.sh apps-proof`):
/// `AZLIN_PROOF_SOURCE` holds one folder per model id, with the files under their catalog names; `AZLIN_LOCALAI_PROOF_MODELS` is the
/// models folder to install into. Every file is checked against the SHA-384 pin of the catalog, so a file that is not the catalog's is
/// refused.
#[test]
#[cfg_attr(not(feature = "bench-inputs"), ignore = "installs the model files a runner made (feature bench-inputs, bench/run.sh apps-proof sets AZLIN_PROOF_SOURCE and AZLIN_LOCALAI_PROOF_MODELS)")]
fn proof_install_the_models_from_folders_and_check_them_against_the_pins() {
    let source = std::path::PathBuf::from(std::env::var("AZLIN_PROOF_SOURCE").expect("AZLIN_PROOF_SOURCE"));
    let models = std::path::PathBuf::from(std::env::var("AZLIN_LOCALAI_PROOF_MODELS").expect("AZLIN_LOCALAI_PROOF_MODELS"));
    let store = ModelStore::at(&models);
    for spec in [&KEV_0_6B_GGUF, &QWEN3_0_6B, &QWEN3_1_7B] {
        let from = source.join(spec.id);
        if !from.is_dir() {
            println!("AZLIN_PROOF_INSTALL {} not made on this run: nothing installed", spec.id);
            continue;
        }
        store
            .download(spec, &Consent::given_for(spec), None, &CopyFetch { dir: &from }, &no_progress, &|| false)
            .unwrap_or_else(|e| panic!("{}: {e}", spec.id));
        assert!(matches!(store.status(spec), Status::Installed { .. }));
        store.verify_all(spec).unwrap_or_else(|e| panic!("{}: {e}", spec.id));
        println!("AZLIN_PROOF_INSTALL {} installed and checked against the catalog pins ({} bytes)", spec.id, spec.total_bytes());
    }
}
