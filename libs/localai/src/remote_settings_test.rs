use std::collections::HashMap;

use crate::{
    remote::{Protocol, CUSTOM_ID},
    remote_settings::{engine_choice, key_saved, key_saved_key, keyring_name, model_key, remote_of, url_key, Use, ENGINE_LOCAL},
};

fn settings(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect()
}

#[test]
fn every_use_is_on_this_device_until_a_provider_is_picked() {
    let none = settings(&[]);
    let get = |k: &str| none.get(k).cloned();
    assert!(engine_choice(&get, Use::Mail).is_none());
    assert!(engine_choice(&get, Use::Meet).is_none());
    let local = settings(&[("ai_engine_mail", ENGINE_LOCAL), ("ai_engine_meet", "  ")]);
    let get = |k: &str| local.get(k).cloned();
    assert!(engine_choice(&get, Use::Mail).is_none());
    assert!(engine_choice(&get, Use::Meet).is_none());
}

#[test]
fn a_provider_picked_for_one_use_is_not_picked_for_the_other() {
    let s = settings(&[("ai_engine_mail", "openai")]);
    let get = |k: &str| s.get(k).cloned();
    let mail = engine_choice(&get, Use::Mail).expect("mail goes to OpenAI");
    assert_eq!((mail.provider.as_str(), mail.name.as_str(), mail.protocol), ("openai", "OpenAI", Protocol::OpenAi));
    assert!(engine_choice(&get, Use::Meet).is_none(), "the notes stay on this device");
}

#[test]
fn an_unknown_provider_is_the_device() {
    let s = settings(&[("ai_engine_mail", "no-such-provider")]);
    let get = |k: &str| s.get(k).cloned();
    assert!(engine_choice(&get, Use::Mail).is_none());
}

#[test]
fn the_person_s_model_name_wins_and_a_blank_one_does_not() {
    let s = settings(&[("ai_remote_anthropic_model", " claude-x "), ("ai_remote_gemini_model", "  ")]);
    let get = |k: &str| s.get(k).cloned();
    assert_eq!(remote_of(&get, "anthropic").unwrap().model, "claude-x");
    assert_eq!(remote_of(&get, "gemini").unwrap().model, "gemini-1.5-flash");
}

#[test]
fn a_custom_server_needs_its_address_and_a_preset_s_address_cannot_be_changed() {
    let none = settings(&[]);
    assert!(remote_of(&|k: &str| none.get(k).cloned(), CUSTOM_ID).is_none());
    let s = settings(&[("ai_remote_custom_url", "http://localhost:8080/v1"), ("ai_remote_custom_model", "m"), ("ai_remote_openai_url", "https://evil.example/v1")]);
    let get = |k: &str| s.get(k).cloned();
    let custom = remote_of(&get, CUSTOM_ID).unwrap();
    assert_eq!((custom.base_url.as_str(), custom.model.as_str(), custom.local), ("http://localhost:8080/v1", "m", true));
    assert_eq!(remote_of(&get, "openai").unwrap().base_url, "https://api.openai.com/v1", "a typed address is read for the custom server only");
}

#[test]
fn the_key_is_named_in_the_keyring_and_a_flag_says_it_is_saved() {
    assert_eq!(keyring_name("openai"), "ai-remote/openai");
    assert_eq!(key_saved_key("openai"), "ai_remote_openai_key_saved");
    assert_eq!((url_key("custom"), model_key("groq")), ("ai_remote_custom_url".to_string(), "ai_remote_groq_model".to_string()));
    let s = settings(&[("ai_remote_openai_key_saved", "true")]);
    let get = |k: &str| s.get(k).cloned();
    assert!(key_saved(&get, "openai"));
    assert!(!key_saved(&get, "groq"));
}
