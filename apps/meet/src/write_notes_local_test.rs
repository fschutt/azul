//! The notes written by a writer model installed on this computer: which one is used, and what the room's view says when it cannot write.

use std::{fs, path::Path};

use azul_localai::{
    ask::{AiError, Flow, GenLimits, Generated, Generator},
    catalog::{ModelSpec, QWEN3_0_6B},
    store::ModelStore,
    summary::Source,
};

use crate::write_notes::{write_notes_checked, write_notes_here, write_with, Failure, KeptWriter};

const TRANSCRIPT: &str = concat!(
    r#"{"t0_us":1000000,"t1_us":4000000,"speaker":"Dana","text":"We will ship the new release on Friday after the final review."}"#,
    "\n",
    r#"{"t0_us":5000000,"t1_us":9000000,"speaker":"Sam","text":"I will send the budget to finance by Monday so they can plan."}"#,
    "\n",
);

/// The files of a model with the sizes of the catalog and a manifest that names no pin: the store lists the model as installed, and a
/// load of it fails with a sentence (no weights are in the files).
fn hollow(models: &Path, spec: &ModelSpec) {
    let dir = ModelStore::at(models).dir(spec);
    fs::create_dir_all(&dir).expect("folder");
    for file in spec.files {
        let path = dir.join(file.name);
        fs::create_dir_all(path.parent().expect("a folder")).expect("folder of the file");
        fs::File::create(&path).and_then(|f| f.set_len(file.bytes)).expect("a file with the size of the catalog");
    }
    fs::write(dir.join("MANIFEST.json"), b"{\"sample\":true}\n").expect("manifest");
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("azmeet-local-notes-{}-{name}", std::process::id()));
    drop(fs::remove_dir_all(&dir));
    fs::create_dir_all(&dir).expect("temp folder");
    dir
}

#[test]
fn with_no_writer_installed_the_key_sentences_are_written_and_nothing_is_said_of_a_model() {
    let _words = crate::l10n::in_english();
    let models = temp("none");
    let (out, problem) = write_notes_here((std::path::Path::new(&models), Some(16_000), &KeptWriter::default()), "Launch", TRANSCRIPT, None, &|| false).expect("notes");
    assert_eq!(out.source, Source::Extractive);
    assert_eq!(problem, None);
    assert!(out.markdown.contains(&azul_appkit::l10n::t("ai-summary-footer-extractive")), "{}", out.markdown);
    drop(fs::remove_dir_all(models));
}

#[test]
fn a_run_with_no_model_writes_the_key_sentences_and_names_no_problem() {
    let _words = crate::l10n::in_english();
    let (out, problem) = write_with(None, "Launch", TRANSCRIPT, None, &|| false).expect("notes");
    assert_eq!((out.source, problem), (Source::Extractive, None));
}

#[test]
fn a_writer_that_cannot_be_loaded_gives_the_key_sentences_and_its_sentence() {
    let _words = crate::l10n::in_english();
    let models = temp("hollow");
    hollow(&models, &QWEN3_0_6B);
    let (out, problem) = write_notes_here((std::path::Path::new(&models), Some(16_000), &KeptWriter::default()), "Launch", TRANSCRIPT, None, &|| false).expect("notes");
    assert_eq!(out.source, Source::Extractive, "the model failed, so the key sentences wrote the notes");
    assert!(out.markdown.contains(&azul_appkit::l10n::t("ai-summary-footer-extractive")), "{}", out.markdown);
    let why = problem.expect("the room's view says why");
    assert!(why.contains("qwen3-0.6b"), "{why}");
    drop(fs::remove_dir_all(models));
}

#[test]
fn a_stop_ends_the_run_before_any_model_is_loaded() {
    let models = temp("stop");
    hollow(&models, &QWEN3_0_6B);
    assert_eq!(write_notes_here((std::path::Path::new(&models), None, &KeptWriter::default()), "Launch", TRANSCRIPT, None, &|| true).err(), Some(Failure::Stopped));
    drop(fs::remove_dir_all(models));
}

/// A writer that fails the way a runtime does.
struct Broken;

impl Generator for Broken {
    fn version(&self) -> &str {
        "broken@1"
    }

    fn generate(&mut self, _s: &str, _u: &str, _l: &GenLimits, _cancel: &dyn Fn() -> bool, _on_text: &mut dyn FnMut(&str) -> Flow) -> Result<Generated, AiError> {
        Err(AiError::Backend("out of memory".to_string()))
    }
}

#[test]
fn a_writer_that_fails_while_it_writes_leaves_the_key_sentences_and_the_key_of_its_error() {
    let _words = crate::l10n::in_english();
    let mut broken = Broken;
    let (out, error) = write_notes_checked("Launch", TRANSCRIPT, None, Some(&mut broken), &|| false).expect("notes");
    assert_eq!(out.source, Source::Extractive);
    assert_eq!(error, Some("ai-error-backend"));
    let (out, error) = write_notes_checked("Launch", TRANSCRIPT, None, None, &|| false).expect("notes");
    assert_eq!((out.source, error), (Source::Extractive, None));
}

#[test]
fn the_room_says_that_the_model_of_this_computer_did_not_write_and_why() {
    let _words = crate::l10n::in_english();
    let said = crate::data_tree::say("azmeet-notes-local-problem", &[("why", crate::Arg::from("out of memory"))]);
    let text = crate::t_text(&said);
    assert!(text.contains("the model on this computer failed") && text.contains("the most important sentences") && text.contains("out of memory"), "{text}");
}

/// A small meeting: a release, a budget, a date.
const MEETING: &str = concat!(
    r#"{"t0_us":1000000,"t1_us":6000000,"speaker":"Dana","text":"Let us go through the release. The review is finished and the build is green, so I propose that we ship on Friday."}"#,
    "\n",
    r#"{"t0_us":7000000,"t1_us":11000000,"speaker":"Sam","text":"Agreed, Friday works for me. I will send the budget to finance by Monday so that they can plan the invoices."}"#,
    "\n",
    r#"{"t0_us":12000000,"t1_us":17000000,"speaker":"Dana","text":"Good. Ravi, can you update the website with the new price list before Friday? Nobody knows yet who tells the customers."}"#,
    "\n",
    r#"{"t0_us":18000000,"t1_us":21000000,"speaker":"Ravi","text":"Yes, I will update the price list on Thursday. We still have to decide who writes to the customers."}"#,
    "\n",
);

fn proof_models() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("AZLIN_LOCALAI_PROOF_MODELS").expect("AZLIN_LOCALAI_PROOF_MODELS"))
}

/// The proof of the wiring: the notes of a small meeting written by the real writer model. A runner has the runtime library and the
/// files (`libs/localai/bench/run.sh apps-proof`): `AZLIN_LOCALAI_PROOF_MODELS` is its models folder, `AZLIN_LOCALAI_RUNTIME`
/// the runtime. With enough free memory the largest installed writer is used.
#[test]
#[cfg_attr(not(feature = "bench-inputs"), ignore = "needs the runtime library and the writer files (feature bench-inputs, bench/run.sh apps-proof sets AZLIN_LOCALAI_PROOF_MODELS and AZLIN_LOCALAI_RUNTIME)")]
fn the_writer_model_writes_the_notes_of_a_small_meeting() {
    let _words = crate::l10n::in_english();
    let started = std::time::Instant::now();
    let free = azul_appkit::ai_page::free_ram_mb();
    let (out, problem) = write_notes_here((std::path::Path::new(&proof_models()), free, &KeptWriter::default()), "Release night", MEETING, None, &|| false).expect("notes");
    println!("AZLIN_PROOF_NOTES free memory {free:?} MB, took {} ms, problem {problem:?}", started.elapsed().as_millis());
    println!("AZLIN_PROOF_NOTES source {:?}\n{}", out.source, out.markdown);
    assert_eq!(problem, None);
    let Source::Model { version } = &out.source else { panic!("the model wrote the notes, not the key sentences: {:?}", out.source) };
    assert!(version.starts_with("qwen3-"), "{version}");
    assert!(out.markdown.contains("Written on this device by qwen3-"), "{}", out.markdown);
    assert!(!out.markdown.contains(&azul_appkit::l10n::t("ai-summary-footer-extractive")));
    let summary = out.markdown.split("## Summary").nth(1).expect("a Summary heading");
    let words = summary.lines().find(|l| !l.trim().is_empty()).map_or(0, |l| l.split_whitespace().count());
    assert!(words >= 5, "the summary has text: {summary}");
}

/// With little free memory the smaller writer is the one that runs (the same files, the pick is by what is free).
#[test]
#[cfg_attr(not(feature = "bench-inputs"), ignore = "needs the runtime library and the writer files (feature bench-inputs, bench/run.sh apps-proof sets AZLIN_LOCALAI_PROOF_MODELS and AZLIN_LOCALAI_RUNTIME)")]
fn the_smaller_writer_writes_the_notes_when_the_free_memory_is_short() {
    let _words = crate::l10n::in_english();
    let started = std::time::Instant::now();
    let (out, problem) = write_notes_here((std::path::Path::new(&proof_models()), Some(2_000), &KeptWriter::default()), "Release night", MEETING, None, &|| false).expect("notes");
    println!("AZLIN_PROOF_NOTES small writer took {} ms, problem {problem:?}", started.elapsed().as_millis());
    println!("AZLIN_PROOF_NOTES source {:?}\n{}", out.source, out.markdown);
    assert_eq!(problem, None);
    assert_eq!(out.source, Source::Model { version: QWEN3_0_6B.version.to_string() });
    assert!(out.markdown.contains("## Summary"), "{}", out.markdown);
}
