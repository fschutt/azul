//! Network test verifying the built-in speech model download against the real host.
//!
//! Ignored unless the feature `real-network-tests` is on (it fetches 16.9 MB; run with
//! `cargo test -p azul-dll --test speech_model_download --features real-network-tests`); checks redirects, ranged download/cancel/resume,
//! and the pinned byte size and SHA-256 verification.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use azul::desktop::extra::speech::builtin::{DownloadPolicy, LayoutFetch, ModelPhase, ModelStore, WHISTLE};

fn wait(store: &ModelStore, what: &str, done: impl Fn(&azul::desktop::extra::speech::builtin::ModelState) -> bool) {
    let began = Instant::now();
    loop {
        let state = store.state();
        if done(&state) {
            return;
        }
        assert!(began.elapsed() < Duration::from_secs(600), "waited for {what}: {state:?}");
        assert_ne!(state.phase, ModelPhase::Failed, "{what}: {}", state.message);
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[cfg_attr(not(feature = "real-network-tests"), ignore = "needs the network: it fetches the 16.9 MB model from huggingface.co")]
fn the_real_model_is_fetched_stopped_resumed_and_checked_against_its_pin() {
    let dir = std::env::temp_dir().join(format!("azul-speech-model-real-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&dir));
    let store = ModelStore::new(&WHISTLE, Arc::new(LayoutFetch), Some(dir.clone()));
    store.set_policy(DownloadPolicy::Automatic);
    assert_eq!(store.state().phase, ModelPhase::Missing);

    // The first need starts it; stop it once a few windows are on disk.
    store.request();
    wait(&store, "the first megabytes", |s| s.bytes_done >= 3 * 1024 * 1024 || s.phase == ModelPhase::Present);
    store.cancel();
    wait(&store, "the stop", |s| s.phase != ModelPhase::Downloading);
    // The download ends at its next window (a megabyte): give it the time, so that the next one is a resume.
    std::thread::sleep(Duration::from_secs(5));
    let partial = dir.join(format!("{}.partial", WHISTLE.file_name));
    let kept = std::fs::metadata(&partial).map(|m| m.len()).unwrap_or(0);
    println!("stopped with {kept} bytes on disk");
    assert!(kept >= 3 * 1024 * 1024 || dir.join(WHISTLE.file_name).exists(), "what came stays for the resume");

    // The user says yes again: it goes on from there and ends with the pinned file.
    store.allow();
    wait(&store, "the model", |s| s.phase == ModelPhase::Present);
    let state = store.state();
    let file = state.path.expect("the model's path");
    assert_eq!(std::fs::metadata(&file).expect("the model").len(), WHISTLE.bytes);
    assert!(!partial.exists(), "the partial file became the model");
    println!("the model is {} ({} bytes)", file.display(), WHISTLE.bytes);
    drop(std::fs::remove_dir_all(&dir));
}
